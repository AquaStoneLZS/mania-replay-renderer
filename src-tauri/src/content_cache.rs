//! Content-addressed cache between the native side and the webview preview.
//!
//! The preview keeps what it decoded (skin and lazer images, scene font
//! faces) keyed by the MD5 of the file bytes. Each load tells the native
//! side which keys it still holds ([`Cache::held`]); a file with one of those
//! keys is shipped as a short marker ([`marker`]) in place of its bytes, so
//! the transport (base64 strings in the same places) stays as it was and the
//! decoders resolve the marker from the cache.
//!
//! Stable images and faces age by session: building a preview session starts a generation,
//! and once the session is built ([`Cache::begin`]) what the session it
//! replaces did not use is dropped (memory holds one session's files besides
//! the one being built). A build that fails drops only what it decoded and
//! returns to the previous generation, so the live session keeps its files. The keys
//! reported to the native side are exactly those that survive the next
//! `begin`, so a marker always resolves. A lazer scene can be replaced
//! independently. Its shorter-lived keys can only be used by a scene load.

use std::collections::HashMap;

/// A marker never starts like an image or font file (PNG `\x89`, JPEG
/// `\xFF`, TrueType `\0\x01` / `true` / `OTTO`).
const MARKER_PREFIX: &[u8] = b"\0osr-cache:";

/// The cache key of a file: its MD5, lower-case hex.
pub fn key(bytes: &[u8]) -> String {
    use md5::{Digest, Md5};
    Md5::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// The bytes shipped in place of a cached file.
pub fn marker(key: &str) -> Vec<u8> {
    [MARKER_PREFIX, key.as_bytes()].concat()
}

/// The key a marker stands for; `None` for ordinary file bytes.
pub fn marker_key(bytes: &[u8]) -> Option<&str> {
    std::str::from_utf8(bytes.strip_prefix(MARKER_PREFIX)?).ok()
}

/// `bytes`, or its marker when the preview holds the same content.
pub fn ship(bytes: Vec<u8>, held: &std::collections::HashSet<String>) -> Vec<u8> {
    ship_image(bytes, held, false)
}

/// Scene-only entries must not be promised to a deferred stable image.
fn lazer_key(key: &str) -> String {
    format!("lazer:{key}")
}

#[cfg(any(not(target_arch = "wasm32"), test))]
pub(crate) fn ship_lazer(bytes: Vec<u8>, held: &std::collections::HashSet<String>) -> Vec<u8> {
    ship_image(bytes, held, true)
}

fn ship_image(bytes: Vec<u8>, held: &std::collections::HashSet<String>, lazer: bool) -> Vec<u8> {
    if held.is_empty() {
        return bytes;
    }
    let key = key(&bytes);
    if held.contains(&key) || (lazer && held.contains(&lazer_key(&key))) { marker(&key) } else { bytes }
}

/// Values by key, aged by session generation.
pub struct Cache<T> {
    /// value, generation that last used it, generation that inserted it
    entries: HashMap<String, (T, u64, u64)>,
}

impl<T: Clone> Cache<T> {
    pub fn new() -> Self {
        Cache { entries: HashMap::new() }
    }

    /// Drops what the session ending at `generation - 1` did not use.
    pub fn begin(&mut self, generation: u64) {
        self.entries.retain(|_, (_, used, _)| *used + 1 >= generation);
    }

    /// The build at `generation` failed: drop what it inserted, and count
    /// what it used as used by the live session (`generation - 1`).
    pub fn abort(&mut self, generation: u64) {
        self.entries.retain(|_, (_, _, born)| *born != generation);
        for (_, used, _) in self.entries.values_mut() {
            if *used == generation {
                *used = generation - 1;
            }
        }
    }

    pub fn get(&mut self, key: &str, generation: u64) -> Option<T> {
        let (value, used, _) = self.entries.get_mut(key)?;
        *used = generation;
        Some(value.clone())
    }

    pub fn insert(&mut self, key: String, value: T, generation: u64) {
        self.entries.insert(key, (value, generation, generation));
    }

    /// The keys still present after the next [`Cache::begin`].
    pub fn held(&self, generation: u64) -> impl Iterator<Item = &str> {
        self.entries.iter().filter(move |(_, (_, used, _))| *used >= generation).map(|(k, _)| k.as_str())
    }
}

impl<T: Clone> Default for Cache<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// The preview's caches (the webview runs one thread).
#[cfg(any(target_arch = "wasm32", test))]
pub mod preview {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::sync::Arc;
    use tiny_skia::Pixmap;

    use super::Cache;

    // Bound only unused pixels. A large live skin must always be drawable.
    const RECENT_BYTES: usize = 32 * 1024 * 1024;
    const RECENT_IMAGES: usize = 512;

    #[derive(Default)]
    pub(super) struct LazerCache {
        active: HashMap<String, Arc<Pixmap>>,
        recent: HashMap<String, Arc<Pixmap>>,
        previous_session: bool,
    }

    impl LazerCache {
        pub(super) fn get(&self, key: &str) -> Option<Arc<Pixmap>> {
            self.active.get(key).or_else(|| self.recent.get(key)).cloned()
        }

        pub(super) fn keys(&self) -> impl Iterator<Item = &String> {
            self.active.keys().chain(self.recent.keys())
        }

        // Commit only once all markers in the incoming scene have resolved.
        // Prefer last scene's pixels to older entries on a hot switch back.
        pub(super) fn replace(&mut self, active: HashMap<String, Arc<Pixmap>>, mut bytes: usize, limit: usize) {
            self.previous_session = false;
            let old = std::mem::replace(&mut self.active, active);
            let recent = std::mem::take(&mut self.recent);
            for (key, pm) in old.into_iter().chain(recent) {
                if self.recent.len() == limit { break; }
                if self.active.contains_key(&key) || pm.data().len() > bytes { continue; }
                bytes -= pm.data().len();
                self.recent.insert(key, pm);
            }
        }

        // The new session's scene arrives after its stable assets. Keep
        // the last live set available through that handover only.
        pub(super) fn next_session(&mut self) {
            self.recent.clear();
            if self.previous_session {
                self.active.clear();
            }
            self.previous_session = true;
        }
    }

    thread_local! {
        static GENERATION: Cell<u64> = const { Cell::new(1) };
        // A cache hit must not copy the RGBA buffer while two sessions coexist.
        static PIXMAPS: RefCell<Cache<Arc<tiny_skia::Pixmap>>> = RefCell::new(Cache::new());
        static FACES: RefCell<Cache<Arc<crate::text::Face>>> = RefCell::new(Cache::new());
        static LAZER: RefCell<LazerCache> = RefCell::new(LazerCache::default());
    }

    fn generation() -> u64 {
        GENERATION.with(Cell::get)
    }

    /// A preview session starts building: what it uses is marked with the
    /// new generation. Nothing is dropped until [`commit_session`].
    pub fn begin_session() {
        GENERATION.with(|g| g.set(g.get() + 1));
    }

    /// The session built: drop what the session it replaces did not use.
    pub fn commit_session() {
        let g = generation();
        PIXMAPS.with(|c| c.borrow_mut().begin(g));
        FACES.with(|c| c.borrow_mut().begin(g));
        LAZER.with(|c| c.borrow_mut().next_session());
    }

    /// The build failed: drop what it decoded; the live session stays, so
    /// does its generation and everything it may still load.
    pub fn abort_session() {
        let g = generation();
        PIXMAPS.with(|c| c.borrow_mut().abort(g));
        FACES.with(|c| c.borrow_mut().abort(g));
        GENERATION.with(|g| g.set(g.get() - 1));
    }

    /// Keys of every cached file the native side may send as a marker.
    pub fn held_keys() -> Vec<String> {
        let g = generation();
        let mut keys: Vec<String> = PIXMAPS.with(|c| c.borrow().held(g).map(str::to_string).collect());
        FACES.with(|c| keys.extend(c.borrow().held(g).map(str::to_string)));
        LAZER.with(|c| keys.extend(c.borrow().keys().map(|key| super::lazer_key(key))));
        keys
    }

    pub(crate) fn lazer_pixmap(key: &str) -> Option<Arc<Pixmap>> {
        session_pixmap(key).or_else(|| LAZER.with(|c| c.borrow().get(key)))
    }

    // A mode exit also ends the hot skin-switch and session handover windows.
    pub(crate) fn clear_lazer() {
        LAZER.with(|c| *c.borrow_mut() = LazerCache::default());
    }

    pub(crate) fn replace_lazer(mut active: HashMap<String, Arc<Pixmap>>) {
        // A late stable upload can have promoted even an older scene image.
        // Do not charge the history budget for pixels already held there.
        PIXMAPS.with(|stable| LAZER.with(|lazer| {
            let stable = stable.borrow();
            let mut lazer = lazer.borrow_mut();
            let exclusive = |key: &String, _: &mut Arc<Pixmap>| !stable.entries.contains_key(key);
            active.retain(exclusive);
            lazer.active.retain(exclusive);
            lazer.recent.retain(exclusive);
            lazer.replace(active, RECENT_BYTES, RECENT_IMAGES);
        }));
    }

    fn session_pixmap(key: &str) -> Option<Arc<Pixmap>> {
        PIXMAPS.with(|c| c.borrow_mut().get(key, generation()))
    }

    pub fn pixmap(key: &str) -> Option<Arc<Pixmap>> {
        if let Some(shared) = session_pixmap(key) {
            return Some(shared);
        }
        // A late stable upload may use a scene texture. Give it a stable
        // cache entry as well, without decoding a second copy. Keep the
        // original usable if a session under construction aborts.
        let shared = LAZER.with(|c| c.borrow().get(key))?;
        store_pixmap(key.to_string(), Arc::clone(&shared));
        Some(shared)
    }

    pub fn store_pixmap(key: String, pixmap: Arc<tiny_skia::Pixmap>) {
        PIXMAPS.with(|c| c.borrow_mut().insert(key, pixmap, generation()));
    }

    /// Count only cache allocations not already owned by live upload slots.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn visit_pixels(mut visit: impl FnMut(&Arc<Pixmap>)) {
        PIXMAPS.with(|c| {
            for (pm, _, _) in c.borrow().entries.values() {
                visit(pm);
            }
        });
        LAZER.with(|c| {
            let cache = c.borrow();
            cache.active.values().chain(cache.recent.values()).for_each(visit);
        });
    }

    pub fn face(key: &str) -> Option<Arc<crate::text::Face>> {
        FACES.with(|c| c.borrow_mut().get(key, generation()))
    }

    pub fn store_face(key: String, face: Arc<crate::text::Face>) {
        FACES.with(|c| c.borrow_mut().insert(key, face, generation()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn shared_lazer_pixels_survive_abort_and_promote_to_session_markers() {
        use std::sync::Arc;
        let k = key(b"also-stable");
        let pm = Arc::new(tiny_skia::Pixmap::new(2, 1).unwrap());
        let scene = HashMap::from([(k.clone(), pm.clone())]);
        preview::replace_lazer(scene.clone());
        preview::begin_session();
        assert!(Arc::ptr_eq(&pm, &preview::pixmap(&k).unwrap()));
        preview::abort_session();
        assert!(preview::held_keys().contains(&lazer_key(&k)));
        assert!(!preview::held_keys().contains(&k));

        preview::begin_session();
        preview::commit_session();
        assert!(Arc::ptr_eq(&pm, &preview::pixmap(&k).unwrap()));
        preview::replace_lazer(scene);
        preview::replace_lazer(HashMap::new());
        assert!(preview::held_keys().contains(&k));
        assert!(!preview::held_keys().contains(&lazer_key(&k)));
        assert!(Arc::ptr_eq(&pm, &preview::pixmap(&k).unwrap()));
    }

    #[test]
    fn lazer_history_is_bounded_without_evicting_live_or_deferred_files() {
        use std::sync::Arc;
        let mut cache = preview::LazerCache::default();
        let image = |width| Arc::new(tiny_skia::Pixmap::new(width, 1).unwrap());
        let first = HashMap::from([
            ("large".into(), image(9)), ("a".into(), image(1)), ("b".into(), image(1)),
        ]);
        cache.replace(first, 4, 10);
        assert_eq!(cache.get("large").unwrap().width(), 9);
        cache.replace(HashMap::from([("next".into(), image(10))]), 4, 10);
        assert!(cache.get("large").is_none());
        assert_eq!(cache.keys().count(), 2);
        assert_eq!(cache.get("next").unwrap().width(), 10);
        cache.replace(HashMap::from([("last".into(), image(2))]), 1000, 1);
        assert_eq!(cache.keys().count(), 2);
        assert!(cache.get("next").is_some());
        cache.next_session();
        assert!(cache.get("last").is_some());
        assert!(cache.get("next").is_none());
        cache.next_session();
        assert_eq!(cache.keys().count(), 0);

        // Stable/deferred loads must only receive session-lived markers.
        let k = key(b"lazer");
        let held = HashSet::from([lazer_key(&k)]);
        assert_eq!(ship(b"lazer".to_vec(), &held), b"lazer");
        assert_eq!(ship_lazer(b"lazer".to_vec(), &held), marker(&k));
        assert_eq!(ship_lazer(b"lazer".to_vec(), &HashSet::from([k.clone()])), marker(&k));
    }

    #[test]
    fn markers_round_trip_and_never_match_file_bytes() {
        let k = key(b"abc");
        assert_eq!(k, "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(marker_key(&marker(&k)), Some(k.as_str()));
        assert_eq!(marker_key(b"\x89PNG\r\n\x1a\n"), None);
        assert_eq!(marker_key(b""), None);
    }

    #[test]
    fn ship_replaces_only_held_content() {
        let held: HashSet<String> = [key(b"held")].into_iter().collect();
        assert_eq!(ship(b"held".to_vec(), &held), marker(&key(b"held")));
        assert_eq!(ship(b"other".to_vec(), &held), b"other");
        assert_eq!(ship(b"held".to_vec(), &HashSet::new()), b"held");
    }

    #[test]
    fn reported_keys_survive_the_next_session() {
        let mut cache = Cache::new();
        cache.insert("a".into(), 1, 1); // used by session 1
        cache.insert("b".into(), 2, 2); // used by session 2
        cache.insert("c".into(), 3, 3); // used by session 3 (current)
        let held: Vec<String> = cache.held(3).map(str::to_string).collect();
        assert_eq!(held, ["c"]);
        cache.begin(4);
        for k in &held {
            assert!(cache.get(k, 4).is_some(), "{k} reported but evicted");
        }
        assert_eq!(cache.get("a", 4), None);
        assert_eq!(cache.get("b", 4), None);
    }

    #[test]
    fn a_failed_build_keeps_the_live_session_files() {
        // Session A (generation 1) decoded `deferred`, and reported it while
        // session B was loading; B (generation 2) built without decoding it
        // yet (its deferred skin load comes later), and committed.
        let mut cache = Cache::new();
        cache.insert("deferred".into(), 1, 1);
        cache.insert("shared".into(), 2, 1);
        cache.begin(2);
        // Building C (generation 3) decodes `bg` and reuses `shared`, then
        // fails: abort instead of commit.
        cache.insert("bg".into(), 3, 3);
        assert_eq!(cache.get("shared", 3), Some(2));
        cache.abort(3);
        // Nothing is left marked with the aborted generation.
        assert_eq!(cache.held(3).count(), 0);
        // B is still live at generation 2: its deferred load resolves.
        assert_eq!(cache.get("deferred", 2), Some(1));
        // What C decoded is gone; what it reused belongs to B again.
        assert_eq!(cache.get("bg", 2), None);
        let mut held: Vec<&str> = cache.held(2).collect();
        held.sort_unstable();
        assert_eq!(held, ["deferred", "shared"]);
        // Committing generation 3 instead would have
        // dropped `deferred` before B loaded it.
        let mut committed = Cache::new();
        committed.insert("deferred".into(), 1, 1);
        committed.begin(2);
        committed.begin(3);
        assert_eq!(committed.get("deferred", 2), None);
    }

    #[test]
    fn an_entry_used_every_session_never_ages_out() {
        let mut cache = Cache::new();
        cache.insert("font".into(), 0, 1);
        for g in 2..10 {
            cache.begin(g);
            assert_eq!(cache.get("font", g), Some(0));
        }
    }
}
