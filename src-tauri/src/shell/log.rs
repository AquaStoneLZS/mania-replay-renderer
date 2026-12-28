// Diagnostic log of the GUI. The release exe has no console, so its stderr and
// stdout are pointed at one file per process under
// <app local data dir>\logs\, next to timestamped lines for key events and
// front-end errors. "Copy diagnostics" reads the file's tail back.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const KEEP_LOGS: usize = 5;
const TAIL_LINES: usize = 200;
const TAIL_BYTES: usize = 64 * 1024;
const FRONTEND_CHARS: usize = 4000;

struct Session {
    header: String,
    /// The open log file, or why there is none.
    log: Result<Log, String>,
}

struct Log {
    path: PathBuf,
    file: File,
}

/// Statics are never dropped: the file handle stays open for the whole process
/// on purpose, because the std handles point at it.
static SESSION: OnceLock<Session> = OnceLock::new();

/// Open this process's log and send stderr / stdout to it. A failure leaves
/// the app running without a log. `identifier` is the Tauri config identifier.
pub fn init(identifier: &str) {
    let session = SESSION.get_or_init(|| Session {
        header: header(local_time()),
        log: log_dir(identifier)
            .ok_or_else(|| "no local app data folder".to_string())
            .and_then(|dir| open(&dir, local_time())),
    });
    if let Ok(log) = &session.log {
        redirect_std_handles(&log.file);
        let _ = (&log.file).write_all(session.header.as_bytes());
    }
}

/// Only the active log can be revealed by the diagnostics panel.
pub fn current_path() -> Option<&'static Path> {
    Some(SESSION.get()?.log.as_ref().ok()?.path.as_path())
}

/// Add one entry, prefixed with the local time.
pub fn line(text: &str) {
    if let Some(Session { log: Ok(log), .. }) = SESSION.get() {
        // One write per entry, so entries from several threads do not mix.
        let _ = (&log.file).write_all(entry(local_time(), text).as_bytes());
    }
}

/// An error or warning reported by the page.
pub fn frontend(level: &str, message: &str) {
    line(&frontend_text(level, message));
}

pub fn export_started(job: &crate::export::job::ExportJob) {
    let (width, height) = job.video.size();
    line(&format!(
        "export started: {width}x{height}, {} fps, {} Mbps, full power {}, supersample {}, textures {:?}, stable skin {:?}, render {:?}, score {}",
        job.video.fps, job.video.bitrate_mbps, job.video.full_power, job.video.supersample,
        job.texture_mode, job.stable_skin_source, job.render.render_mode, job.render.score_mode,
    ));
}

pub fn export_ended<T>(result: &Result<T, String>, cancelled: bool, wall: Duration) {
    let seconds = wall.as_secs_f64();
    line(&match result {
        Ok(_) => format!("export finished in {seconds:.1} s"),
        Err(_) if cancelled => format!("export cancelled after {seconds:.1} s"),
        Err(e) => format!("export failed after {seconds:.1} s: {e}"),
    });
}

/// The text behind "copy diagnostics": header, environment and the log's tail,
/// with the user's profile folder replaced.
pub fn diagnostics(stable_found: bool, lazer_found: bool, render_mode: &str) -> String {
    let session = SESSION.get();
    let yes_no = |found: bool| if found { "yes" } else { "no" };
    let mut text = format!(
        "{}osu!stable found: {}\nosu!lazer found: {}\nrender mode: {render_mode}\n",
        session.map_or_else(|| header(local_time()), |s| s.header.clone()),
        yes_no(stable_found),
        yes_no(lazer_found),
    );
    match session.map(|s| &s.log) {
        Some(Ok(log)) => match read_tail(&log.path) {
            Ok(tail) => text.push_str(&format!("--- log ---\n{tail}")),
            Err(e) => text.push_str(&format!("log unreadable: {e}\n")),
        },
        Some(Err(e)) => text.push_str(&format!("no log file: {e}\n")),
        None => text.push_str("no log file\n"),
    }
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    // Windows also knows the folder by an 8.3 alias (`C:\Users\EXAMPL~1`).
    let alias = short_path(&profile).unwrap_or_default();
    redact(&redact(&text, &profile), &alias)
}

fn header([year, month, day, hour, minute, second]: [u16; 6]) -> String {
    format!(
        "Mania Replay Renderer {} (build {}, profile {})\n{}\n\
         started {year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}\n",
        env!("CARGO_PKG_VERSION"),
        env!("OSR_BUILD_HASH"),
        env!("OSR_PROFILE"),
        os_version(),
    )
}

/// `HH:MM:SS text`. Further lines of `text` are indented, so nothing inside a
/// message can pass for another entry.
fn entry([.., hour, minute, second]: [u16; 6], text: &str) -> String {
    let body = text
        .replace("\r\n", "\n")
        .split(['\n', '\r', '\u{2028}', '\u{2029}'])
        .map(|line| line.replace(|c: char| c.is_control() && c != '\t', " "))
        .collect::<Vec<_>>()
        .join("\n    ");
    format!("{hour:02}:{minute:02}:{second:02} {body}\n")
}

fn frontend_text(level: &str, message: &str) -> String {
    let level = match level {
        "warn" => "warn",
        "status" => "status",
        _ => "error",
    };
    let message: String = message.chars().take(FRONTEND_CHARS).collect();
    format!("[ui {level}] {message}")
}

fn open(dir: &Path, [year, month, day, hour, minute, second]: [u16; 6]) -> Result<Log, String> {
    fs::create_dir_all(dir).map_err(|e| format!("log folder: {e}"))?;
    let path = dir.join(format!(
        "log-{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}-{}.txt",
        std::process::id()
    ));
    // std opens files non-inheritable, so child processes do not get it.
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    // Others may read it while we run, but not delete it (see `prune`).
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ);
    }
    let file = options.open(&path).map_err(|e| format!("log file: {e}"))?;
    prune(dir, KEEP_LOGS);
    Ok(Log { path, file })
}

/// Delete all but the newest `keep` log files; the names start with the start
/// time. A file another instance still holds cannot be deleted and stays.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut logs: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| is_log_name(&entry.file_name().to_string_lossy()))
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| entry.path())
        .collect();
    logs.sort_unstable_by(|a, b| b.cmp(a));
    for old in logs.into_iter().skip(keep) {
        let _ = fs::remove_file(old);
    }
}

/// Whether `open` made a file of this name: `log-YYYYMMDD-HHMMSS-<pid>.txt`.
fn is_log_name(name: &str) -> bool {
    let Some(stem) = name.strip_prefix("log-").and_then(|rest| rest.strip_suffix(".txt")) else { return false };
    let parts: Vec<&str> = stem.split('-').collect();
    parts.iter().all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        && matches!(parts[..], [date, time, _] if date.len() == 8 && time.len() == 6)
}

fn read_tail(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    // One byte more than the limit shows whether the cut falls on a line start.
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES as u64 + 1)))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(tail(&String::from_utf8_lossy(&bytes), TAIL_LINES, TAIL_BYTES).to_string())
}

/// The last whole lines of `text`, at most `max_lines` and `max_bytes`. A
/// single line longer than the limit is cut at a character boundary instead.
fn tail(text: &str, max_lines: usize, max_bytes: usize) -> &str {
    let mut cut = text;
    if text.len() > max_bytes {
        let mut start = text.len() - max_bytes;
        while !text.is_char_boundary(start) {
            start += 1;
        }
        cut = &text[start..];
        if !text[..start].ends_with('\n') {
            match cut.find('\n') {
                Some(end) if end + 1 < cut.len() => cut = &cut[end + 1..],
                _ => {}
            }
        }
    }
    let extra = cut.split_inclusive('\n').count().saturating_sub(max_lines);
    let skipped: usize = cut.split_inclusive('\n').take(extra).map(str::len).sum();
    &cut[skipped..]
}

/// Replace the user's profile folder with `%USERPROFILE%`: any letter case,
/// `\`, `/` or escaped `\\` separators, and percent-encoded characters (as in
/// `asset:` URLs).
fn redact(text: &str, profile: &str) -> String {
    let parts: Vec<&str> = profile.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    // A bare drive or an unset variable would match nearly any path.
    if parts.len() < 2 {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        // Plain first: a folder name may itself contain what reads as an encoding.
        if let Some(after) = strip_path(rest, &parts, false).or_else(|| strip_path(rest, &parts, true)) {
            out.push_str("%USERPROFILE%");
            rest = after;
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// What follows the path made of `parts`, if `text` starts with it;
/// `encoded`: reading `text` as percent-encoded.
fn strip_path<'a>(text: &'a str, parts: &[&str], encoded: bool) -> Option<&'a str> {
    let mut rest = text;
    for (index, part) in parts.iter().enumerate() {
        if index > 0 {
            let start = rest.len();
            while let Some(after) = strip_char(rest, '\\', encoded).or_else(|| strip_char(rest, '/', encoded)) {
                rest = after;
            }
            if rest.len() == start {
                return None;
            }
        }
        for expected in part.chars() {
            rest = strip_char(rest, expected, encoded)?;
        }
    }
    // `C:\Users\Li` is not a prefix of `C:\Users\Lily`.
    (!rest.starts_with(|c: char| c.is_ascii_alphanumeric())).then_some(rest)
}

/// What follows the first character of `text`, if that is `expected` in any
/// letter case. `encoded`: a percent-encoded character counts as what it
/// stands for.
fn strip_char(text: &str, expected: char, encoded: bool) -> Option<&str> {
    let plain = || text.chars().next().map(|c| (c, &text[c.len_utf8()..]));
    let (c, rest) = encoded.then(|| percent_decoded(text)).flatten().or_else(plain)?;
    c.to_lowercase().eq(expected.to_lowercase()).then_some(rest)
}

/// The percent-encoded UTF-8 character `text` starts with, and what follows.
fn percent_decoded(text: &str) -> Option<(char, &str)> {
    let mut rest = text;
    let mut bytes = Vec::with_capacity(4);
    while bytes.len() < 4 {
        bytes.push(u8::from_str_radix(rest.strip_prefix('%')?.get(..2)?, 16).ok()?);
        rest = &rest[3..];
        if let Ok(decoded) = std::str::from_utf8(&bytes) {
            return Some((decoded.chars().next()?, rest));
        }
    }
    None
}

/// The 8.3 form of an existing folder; the same path where the drive keeps
/// no such names.
#[cfg(windows)]
fn short_path(path: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::GetShortPathNameW;
    let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
    let mut buffer = [0u16; 1024];
    // SAFETY: `wide` is NUL-terminated, and the buffer's length is passed.
    let len = unsafe { GetShortPathNameW(wide.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    // 0 = failed; a length over the buffer = too long.
    (len > 0 && len < buffer.len()).then(|| String::from_utf16_lossy(&buffer[..len]))
}

#[cfg(not(windows))]
fn short_path(_path: &str) -> Option<String> {
    None
}

/// `<app local data dir>\logs`, from the same known folder Tauri's
/// `app_local_data_dir` uses; needed before there is an `AppHandle`.
#[cfg(windows)]
fn log_dir(identifier: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath};

    let mut raw = std::ptr::null_mut();
    // SAFETY: on success `raw` is a NUL-terminated wide string that we own;
    // it must be freed with CoTaskMemFree whether or not the call succeeded.
    let local = unsafe {
        let status = SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, std::ptr::null_mut(), &mut raw);
        let local = (status == 0).then(|| {
            let len = (0..).take_while(|&i| *raw.add(i) != 0).count();
            PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(raw, len)))
        });
        CoTaskMemFree(raw.cast());
        local
    };
    Some(local?.join(identifier).join("logs"))
}

#[cfg(not(windows))]
fn log_dir(_identifier: &str) -> Option<PathBuf> {
    None
}

/// Point stdout / stderr at the log where the process has no usable handle of
/// its own (the windowless release exe). std looks the handle up on every
/// write, so `println!`, `eprintln!` and panic messages follow. A console or a
/// redirection stays as it is.
#[cfg(windows)]
fn redirect_std_handles(file: &File) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
    };

    for id in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: GetFileType accepts any handle value and reports a missing
        // or invalid one as unknown; `file` outlives the process's writes.
        unsafe {
            if GetFileType(GetStdHandle(id)) == FILE_TYPE_UNKNOWN {
                SetStdHandle(id, file.as_raw_handle());
            }
        }
    }
}

#[cfg(not(windows))]
fn redirect_std_handles(_file: &File) {}

/// Local time as year, month, day, hour, minute, second.
#[cfg(windows)]
fn local_time() -> [u16; 6] {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: GetLocalTime only fills the struct.
    let time = unsafe {
        let mut time = std::mem::zeroed();
        GetLocalTime(&mut time);
        time
    };
    [time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond]
}

#[cfg(not(windows))]
fn local_time() -> [u16; 6] {
    [0; 6]
}

/// `GetVersionEx` answers with the manifest's compatibility version, so ask
/// the kernel (`RtlGetVersion`).
#[cfg(windows)]
fn os_version() -> String {
    use windows_sys::Wdk::System::SystemServices::RtlGetVersion;
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;

    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is writable and carries its own size.
    if unsafe { RtlGetVersion(&mut info) } != 0 {
        return "Windows (version unknown)".to_string();
    }
    format!("Windows {}.{}.{}", info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber)
}

#[cfg(not(windows))]
fn os_version() -> String {
    std::env::consts::OS.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIME: [u16; 6] = [2001, 2, 3, 4, 5, 6];

    /// A per-test folder under the repo's `temp/`, removed by the caller.
    fn test_dir(name: &str) -> PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../temp")
            .join(format!("log-{name}-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn redaction_covers_case_separators_and_escapes() {
        let profile = r"C:\Users\Some One";
        for path in [
            r"C:\Users\Some One\Videos\a.mp4",
            r"c:\users\SOME ONE\Videos\a.mp4",
            "C:/Users/Some One/Videos/a.mp4",
            r"C:\\Users\\Some One\\Videos\\a.mp4",
            r"C:\Users/some one\Videos",
        ] {
            let redacted = redact(&format!("open {path}: failed"), profile);
            assert!(redacted.starts_with("open %USERPROFILE%"), "{redacted}");
            assert!(!redacted.to_lowercase().contains("some one"), "{redacted}");
        }
        assert_eq!(redact(r"C:\Users\Some One", profile), "%USERPROFILE%");
        assert_eq!(
            redact("asset.localhost/C%3A%5CUsers%5CSome%20One%5Ca.ogg", profile),
            "asset.localhost/%USERPROFILE%%5Ca.ogg"
        );
        let both = redact(r"C:\Users\Some One\a; C:\Users\Some One\b", profile);
        assert_eq!(both, r"%USERPROFILE%\a; %USERPROFILE%\b");
    }

    #[test]
    fn redaction_handles_non_ascii_names_and_leaves_others() {
        let profile = r"D:\Profiles\Ünal 张三";
        assert_eq!(redact(r"d:\profiles\üNAL 张三\osu!", profile), r"%USERPROFILE%\osu!");
        assert_eq!(redact(r#"{:?} "D:\\Profiles\\Ünal 张三""#, profile), r#"{:?} "%USERPROFILE%""#);
        // Percent-encoded, in both letter cases (Ü = C3 9C, ü = C3 BC).
        for name in ["%C3%9Cnal%20%E5%BC%A0%E4%B8%89", "%c3%bcNAL%20%e5%bc%a0%e4%b8%89"] {
            assert_eq!(redact(&format!("D%3A%5CProfiles%5C{name}%5Cx"), profile), "%USERPROFILE%%5Cx");
        }
        // A name with a percent sign, plain, encoded and looking encoded.
        for (profile, text) in [
            (r"C:\Users\A%B", r"C:\Users\A%B\x"),
            (r"C:\Users\A%B", "C%3A%5CUsers%5CA%25B%5Cx"),
            (r"C:\Users\A%25B", r"C:\Users\A%25B\x"),
        ] {
            assert!(redact(text, profile).starts_with("%USERPROFILE%"), "{text}");
        }
        // Truncated or invalid encodings are left alone.
        for broken in ["D%3A%5CProfiles%5C%C3", "D%3A%5CProfiles%5C%C3%", "D%3A%5CProfiles%5C%ZZ", "100%"] {
            assert_eq!(redact(broken, profile), broken);
        }

        // Another user whose name only starts the same, and unrelated paths.
        let other = r"C:\Users\Lily\a C:\Windows\b";
        assert_eq!(redact(other, r"C:\Users\Li"), other);
        for unusable in ["", r"C:\"] {
            assert_eq!(redact(other, unusable), other);
        }
    }

    #[test]
    fn the_short_alias_is_a_path_of_its_own() {
        let text = r"open C:\Users\EXAMPL~1\AppData\Local\Temp\a.osr and c:/users/exampl~1/b";
        assert_eq!(
            redact(text, r"C:\Users\EXAMPL~1"),
            r"open %USERPROFILE%\AppData\Local\Temp\a.osr and %USERPROFILE%/b"
        );
        // An existing folder has a short form; a missing one has none.
        assert!(short_path(env!("CARGO_MANIFEST_DIR")).is_some_and(|short| Path::new(&short).is_dir()));
        assert_eq!(short_path(r"C:\no such folder\x"), None);
    }

    #[test]
    fn tail_cuts_at_line_and_character_boundaries() {
        // A short file comes back whole.
        assert_eq!(tail("a\nb\n", 200, 64), "a\nb\n");
        assert_eq!(tail("", 200, 64), "");
        // Line limit, with and without a final newline.
        assert_eq!(tail("a\nb\nc\n", 2, 64), "b\nc\n");
        assert_eq!(tail("a\nb\nc", 2, 64), "b\nc");
        // Byte limit: a partial line is dropped, a whole one is kept.
        assert_eq!(tail("first\nsecond\nlast\n", 200, 8), "last\n");
        assert_eq!(tail("first\nsecond\nlast\n", 200, 12), "second\nlast\n");
        // The byte limit falls inside a three-byte character.
        assert_eq!(tail("一二三\n四\n", 200, 9), "四\n");
        assert_eq!(tail("一二三四", 200, 7), "三四");
        assert_eq!(tail("一二三四\n", 200, 8), "三四\n");
    }

    #[test]
    fn tail_is_read_from_the_end_of_a_large_file() {
        let dir = test_dir("tail");
        let path = dir.join("big.txt");
        let text: String = (0..5000).map(|i| format!("line {i} 测试测试测试测试\n")).collect();
        fs::write(&path, &text).unwrap();
        let tail = read_tail(&path).unwrap();
        assert!(tail.len() <= TAIL_BYTES);
        assert_eq!(tail.lines().count(), TAIL_LINES);
        assert!(tail.starts_with("line 4800 "));
        assert!(text.ends_with(&tail));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pruning_keeps_the_newest_logs_and_leaves_other_files() {
        let dir = test_dir("prune");
        let names: Vec<String> = (1..=7).map(|day| format!("log-2000010{day}-000000-9.txt")).collect();
        let foreign = [
            "config.json", "log-notes.md", "old-log-1.txt", "log-000-notes.txt", "log-20000101-000000.txt",
            "log-2000010-0000000-9.txt", "log-20000101-000000-9-copy.txt", "log-20000101-000000-.txt",
        ];
        for name in names.iter().map(String::as_str).chain(foreign) {
            fs::write(dir.join(name), b"x").unwrap();
        }
        // Opening a log prunes: the new file plus the four newest old ones.
        let log = open(&dir, TIME).unwrap();
        let mut left: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        let new = log.path.file_name().unwrap().to_str().unwrap().to_string();
        assert!(new.starts_with("log-20010203-040506-"));
        let mut expected: Vec<String> = names[3..].to_vec();
        expected.push(new);
        expected.extend(foreign.map(String::from));
        expected.sort();
        assert_eq!(left, expected);
        // Readable while still open for writing.
        (&log.file).write_all(b"held\n").unwrap();
        assert_eq!(read_tail(&log.path).unwrap(), "held\n");
        drop(log);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn frontend_messages_cannot_forge_entries_and_are_capped() {
        let forged = frontend_text("warn", "a\r\n12:00:00 export finished\rb\u{2028}c\u{1b}[0m");
        assert_eq!(
            entry(TIME, &forged),
            "04:05:06 [ui warn] a\n    12:00:00 export finished\n    b\n    c [0m\n"
        );
        assert!(frontend_text("]\n", "x").starts_with("[ui error] "));
        let long = frontend_text("status", &"张".repeat(FRONTEND_CHARS + 100));
        assert_eq!(long.chars().filter(|&c| c == '张').count(), FRONTEND_CHARS);
    }
}
