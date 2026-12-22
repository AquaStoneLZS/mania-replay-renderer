//! The app's export queue: jobs wait in line and run one at a time, in the
//! order they were added.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};

/// One queued job. `id` is the caller's own; `output` is where it writes.
pub struct Item<J> {
    pub id: u32,
    pub output: PathBuf,
    pub job: J,
}

/// What a worker does next.
pub enum Next<J> {
    /// Run this job, watching its cancel flag.
    Job(Item<J>, Arc<AtomicBool>),
    /// End: the line is empty. `closing`: the app waits for this worker to
    /// close the window.
    End { closing: bool },
}

struct Running {
    id: u32,
    output: String,
    cancel: Arc<AtomicBool>,
}

struct Line<J> {
    /// Each job with its [`output_key`].
    waiting: VecDeque<(String, Item<J>)>,
    running: Option<Running>,
    /// A worker is taking jobs ([`Queue::next`]).
    working: bool,
    closing: bool,
}

pub struct Queue<J>(Mutex<Line<J>>);

impl<J> Default for Queue<J> {
    fn default() -> Self {
        Self(Mutex::new(Line { waiting: VecDeque::new(), running: None, working: false, closing: false }))
    }
}

/// One name for every spelling of an output path: links and `..` in its
/// folder resolved, separators and letter case ignored. Windows compares
/// names by a character-to-character upper-case table, so a letter whose
/// upper case is several characters stays itself.
fn output_key(path: &Path) -> String {
    let folder = path.parent().and_then(|dir| std::fs::canonicalize(dir).ok());
    let path = match (folder, path.file_name()) {
        (Some(folder), Some(name)) => folder.join(name),
        _ => path.to_path_buf(),
    };
    let upper = |c: char| {
        let mut mapped = c.to_uppercase();
        mapped.next().filter(|_| mapped.next().is_none()).unwrap_or(c)
    };
    path.to_string_lossy().replace('/', "\\").chars().map(upper).collect()
}

impl<J> Queue<J> {
    fn line(&self) -> MutexGuard<'_, Line<J>> {
        // Every change below is complete before it can panic.
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Adds a job at the end. `Ok(true)`: no worker is taking jobs, so the
    /// caller starts one, or calls [`Self::abandon`] if it cannot. Two
    /// unfinished jobs never share an output file.
    pub fn push(&self, item: Item<J>) -> Result<bool, String> {
        let output = output_key(&item.output);
        let mut line = self.line();
        if line.closing {
            return Err("the app is closing".into());
        }
        let mut outputs = line.waiting.iter().map(|(key, _)| key).chain(line.running.iter().map(|r| &r.output));
        if outputs.any(|key| *key == output) {
            return Err(format!("already in the export queue: {}", item.output.display()));
        }
        line.waiting.push_back((output, item));
        Ok(!std::mem::replace(&mut line.working, true))
    }

    /// The worker's next job; an [`Next::End`] ends the worker.
    pub fn next(&self) -> Next<J> {
        let mut line = self.line();
        line.running = None;
        let Some((output, item)) = line.waiting.pop_front() else {
            line.working = false;
            return Next::End { closing: line.closing };
        };
        let cancel = Arc::new(AtomicBool::new(false));
        line.running = Some(Running { id: item.id, output, cancel: cancel.clone() });
        Next::Job(item, cancel)
    }

    /// No worker could be started: hands the waiting jobs back, and tells
    /// whether the app waits for the window to close.
    pub fn abandon(&self) -> (Vec<Item<J>>, bool) {
        let mut line = self.line();
        line.working = false;
        (line.waiting.drain(..).map(|(_, item)| item).collect(), line.closing)
    }

    /// Cancels a job. A waiting one leaves the queue and is returned; the
    /// running one gets its flag set and ends by itself.
    pub fn cancel(&self, id: u32) -> Option<Item<J>> {
        let mut line = self.line();
        if let Some(running) = line.running.as_ref().filter(|r| r.id == id) {
            running.cancel.store(true, Ordering::Relaxed);
            return None;
        }
        let index = line.waiting.iter().position(|(_, item)| item.id == id)?;
        line.waiting.remove(index).map(|(_, item)| item)
    }

    /// The app is closing: drops the waiting jobs and cancels the running
    /// one. `true`: a worker is still cleaning up, and closes the window
    /// itself when it ends.
    pub fn close(&self) -> bool {
        let mut line = self.line();
        line.closing = line.working;
        line.waiting.clear();
        if let Some(running) = &line.running {
            running.cancel.store(true, Ordering::Relaxed);
        }
        line.working
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32) -> Item<()> {
        Item { id, output: format!("C:/Videos/{id}.mp4").into(), job: () }
    }

    fn next(queue: &Queue<()>) -> Option<(u32, Arc<AtomicBool>)> {
        match queue.next() {
            Next::Job(item, cancel) => Some((item.id, cancel)),
            Next::End { .. } => None,
        }
    }

    fn next_id(queue: &Queue<()>) -> Option<u32> {
        next(queue).map(|(id, _)| id)
    }

    #[test]
    fn jobs_run_in_order_under_one_worker() {
        let queue = Queue::default();
        assert_eq!(queue.push(item(1)), Ok(true), "the first job starts the worker");
        assert_eq!(queue.push(item(2)), Ok(false));
        assert_eq!(next_id(&queue), Some(1));
        assert_eq!(queue.push(item(3)), Ok(false), "still the same worker");
        assert_eq!(next_id(&queue), Some(2));
        assert_eq!(next_id(&queue), Some(3));
        assert_eq!(next_id(&queue), None);
        assert_eq!(queue.push(item(4)), Ok(true), "the worker ended, so a new one starts");
    }

    #[test]
    fn cancel_touches_only_its_own_job() {
        let queue = Queue::default();
        for id in 1..=3 {
            queue.push(item(id)).unwrap();
        }
        let (_, first) = next(&queue).unwrap();
        assert_eq!(queue.cancel(2).map(|item| item.id), Some(2), "a waiting job leaves the queue");
        assert!(!first.load(Ordering::Relaxed));
        assert!(queue.cancel(1).is_none() && first.load(Ordering::Relaxed), "the running job is flagged");
        assert!(queue.cancel(9).is_none());
        let (third, flag) = next(&queue).unwrap();
        assert_eq!(third, 3);
        assert!(!flag.load(Ordering::Relaxed), "each job has its own flag");
    }

    #[test]
    fn unfinished_jobs_never_share_an_output() {
        let queue = Queue::default();
        let to = |id, path: &str| Item { id, output: path.into(), job: () };
        queue.push(to(1, "C:/Videos/a.mp4")).unwrap();
        assert!(queue.push(to(2, "c:/videos/A.MP4")).is_err(), "waiting");
        assert!(queue.push(to(2, r"C:\Videos\a.mp4")).is_err(), "other separators");
        next(&queue).unwrap();
        assert!(queue.push(to(3, "C:/Videos/a.mp4")).is_err(), "running");
        queue.push(to(4, "C:/Videos/b.mp4")).unwrap();
        next(&queue).unwrap();
        queue.push(to(5, "C:/Videos/a.mp4")).unwrap();
        // Letter pairs that only meet in upper case, and one that must not
        // turn into two letters.
        queue.push(to(8, "C:/Videos/\u{3c3}.mp4")).unwrap();
        assert!(queue.push(to(9, "C:/Videos/\u{3c2}.mp4")).is_err());
        queue.push(to(10, "C:/Videos/\u{df}.mp4")).unwrap();
        queue.push(to(11, "C:/Videos/ss.mp4")).unwrap();
        // An existing folder under another spelling.
        let root = env!("CARGO_MANIFEST_DIR");
        queue.push(to(6, &format!("{root}/src/c.mp4"))).unwrap();
        assert!(queue.push(to(7, &format!("{root}/tests/../src/C.mp4"))).is_err());
    }

    #[test]
    fn a_worker_that_cannot_start_leaves_an_idle_queue() {
        let queue = Queue::default();
        assert_eq!(queue.push(item(1)), Ok(true));
        let (jobs, closing) = queue.abandon();
        assert_eq!((jobs.len(), closing), (1, false));
        assert!(!queue.close(), "no worker to wait for");
        assert_eq!(queue.push(item(2)), Ok(true), "the next job tries again");
    }

    #[test]
    fn closing_drops_the_line_and_waits_for_the_running_job() {
        let queue = Queue::<()>::default();
        assert!(!queue.close(), "nothing to wait for");
        queue.push(item(1)).unwrap();
        // A worker that ended before the close must not close the window.
        assert_eq!(next_id(&queue), Some(1));
        assert!(matches!(queue.next(), Next::End { closing: false }));
        queue.push(item(2)).unwrap();
        queue.push(item(3)).unwrap();
        let (_, running) = next(&queue).unwrap();
        assert!(queue.close());
        assert!(running.load(Ordering::Relaxed));
        assert!(queue.push(item(4)).is_err());
        assert!(matches!(queue.next(), Next::End { closing: true }));
    }
}
