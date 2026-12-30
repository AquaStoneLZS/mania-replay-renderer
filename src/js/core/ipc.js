// The ONLY doorway to Tauri from the frontend. Backend commands answer
// {success:true, data} | {success:false, error}; unwrap() surfaces failures
// as exceptions so callers can catch and route them to the status line.
// Parameter names stay camelCase — Tauri maps them to snake_case.

export function invoke(cmd, args) {
  return window.__TAURI__.core.invoke(cmd, args);
}

export function unwrap(res) {
  if (!res || res.success === false) {
    const error = new Error(res?.error || 'unknown error');
    if (res?.code) error.code = res.code;
    throw error;
  }
  return res.data ?? {};
}

export async function saveConfig(patch) {
  unwrap(await invoke('config_save', { patch }));
}

// asset: protocol URL for audio fetch (CSP keeps asset: alive for this).
export function convertFileSrc(path) {
  return window.__TAURI__.core.convertFileSrc(path);
}

export async function pickFile(filters) {
  return window.__TAURI__.dialog.open({ multiple: false, filters });
}

// Several files at once (resolves to an array, or null when cancelled).
export async function pickFiles(filters) {
  return window.__TAURI__.dialog.open({ multiple: true, filters });
}

export function pickDirectory() {
  return window.__TAURI__.dialog.open({ directory: true });
}

// Save dialog: resolves to the chosen path, or null when cancelled. The OS
// dialog itself asks before overwriting an existing file.
export function pickSaveFile(defaultPath, filters) {
  return window.__TAURI__.dialog.save({ defaultPath, filters });
}

export function videoDir() {
  return window.__TAURI__.path.videoDir();
}

export function revealInFolder(path) {
  return window.__TAURI__.opener.revealItemInDir(path);
}

// Opens in the user's default browser.
export function openUrl(url) {
  return window.__TAURI__.opener.openUrl(url);
}

export function appVersion() {
  return window.__TAURI__.app.getVersion();
}

// Streaming command reply (export progress): pass the returned channel as a
// command argument; every backend send() lands in onMessage.
export function channel(onMessage) {
  const ch = new window.__TAURI__.core.Channel();
  ch.onmessage = onMessage;
  return ch;
}

// Backend errors a new user can hit (release 1 unzip-and-run check),
// matched on the backend's wording and shown through I18N; anything else
// passes through verbatim.
const KNOWN_ERRORS = [
  [/^stable skin destination unavailable$/, () => ['import.noStable']],
  [/^skin selection changed$/, () => ['import.changed']],
  [/^skin (staging directory|directory|destination|install):/, () => ['import.folder']],
  [/^(bad skin directory|invalid skin folder)$/, () => ['import.folder']],
  [/^(not a skin package|empty skin package|bad skin name)$/, () => ['import.invalid']],
  [/^library: (path|overlap|index|not-empty|io)(?::|$)/, (m) => ['library.error.' + m[1]]],
  [/^missing bundled FFmpeg: (.+?) \(or use --ffmpeg\)$/, (m) => ['error.ffmpegMissing', { path: m[1] }]],
  [/^beatmap MD5 not found/, () => ['error.beatmapNotFound']],
  [/^osu! installation not found/, () => ['status.noOsuPath']],
  [/^not a lazer data folder: (.+)$/, (m) => ['error.notLazerDir', { path: m[1] }]],
  [/^not an osu! folder: (.+)$/, (m) => ['error.notOsuDir', { path: m[1] }]],
  [/^the beatmap is not an osu!mania chart$/, () => ['error.notMania']],
  [/^the replay is not an osu!mania replay$/, () => ['error.notManiaReplay']],
  [/^cannot read \.osr file$/, () => ['error.cannotReadReplay']],
  [/^cannot read chart(?: file|:.*)$/, () => ['error.cannotReadChart']],
  [/^chart parse failed:/, () => ['error.invalidChart']],
  [/^songselect: invalid scene payload$/, () => ['error.invalidSongselect']],
  [/^replay parse failed:/, () => ['error.invalidReplay']],
  [/^invalid replay beatmap MD5$/, () => ['error.invalidReplayHash']],
  [/^the replay has no input frames$/, () => ['error.noFrames']],
  [/^beatmap contents do not match the replay/, () => ['match.mismatch']],
  [/^temporary beatmap unavailable$/, () => ['match.unavailable']],
  [/^no usable H\.264 encoder/, () => ['error.noEncoder']],
  [/^export GPU initialization failed:/, () => ['error.exportGpu']],
  [/^already in the export queue: (.+)$/, (m) => ['error.outputQueued', { path: m[1] }]],
  [/^unsupported key count: (\d+)K/, (m) => ['error.tooManyKeys', { keys: m[1] }]],
  [/^Random \(RD\) replay cannot be restored/, () => ['error.random']],
  [/^(.*osu!\.db): .*\(os error 2\)$/, (m) => ['error.osuDbMissing', { path: m[1] }]],
];

export function localizeError(message) {
  const text = String(message ?? '');
  for (const [pattern, toKey] of KNOWN_ERRORS) {
    const m = text.match(pattern);
    if (m) {
      const [key, vars] = toKey(m);
      return window.I18N.t(key, vars);
    }
  }
  return text;
}

// Shared status-line formatting: "出错了: <message>".
export function errorMessage(e) {
  return `${window.I18N.t('error.prefix')}: ${localizeError(e?.message ?? e)}`;
}
