//! `.osr` replay parsing.
//!
//! Port of Wieku/rplpa `replay.go` (Go, MIT), with stable-mania quirks
//! cross-checked against YAVSRG prelude `Data/OsuClientInterop/Replays.fs`
//! (F#, MIT) and verified against the two real stable replays committed as
//! `tests/fixtures/` (from the MIT-licensed YAVSRG repo).
//!
//! File layout (all little-endian):
//! i8 mode → i32 osu version → 3 strings (beatmap md5, player, replay md5)
//! → 6×u16 counts (300/100/50/geki/katu/miss) → i32 score → u16 max combo
//! → u8 full combo → u32 mods → string lifebar → i64 timestamp (Windows
//! ticks, 100 ns since 0001-01-01) → i32 frame-blob length + LZMA blob
//! → i64 online score id → [lazer only] i32 blob length + LZMA'd JSON.
//!
//! osu! string: single 0x00 byte = empty; otherwise 0x0b + ULEB128 byte
//! length + UTF-8 payload.
//!
//! Mania quirk (prelude reads it the same
//! way): inside the frame list the pressed-column bitmask lives in the **x**
//! field, the cursor-Y noise keeps floating in y, buttons stay 0, and the
//! list ends with a `-12345|0|0|<rng seed>` marker frame. Frames are kept
//! raw here; interpretation belongs to the judgement layer.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct Replay {
    /// 0 = osu!standard, 3 = osu!mania.
    pub mode: u8,
    pub osu_version: i32,
    pub beatmap_md5: String,
    pub player_name: String,
    pub replay_md5: String,
    pub count_300: u16,
    pub count_100: u16,
    pub count_50: u16,
    pub count_geki: u16,
    pub count_katu: u16,
    pub count_miss: u16,
    pub total_score: i32,
    pub max_combo: u16,
    pub full_combo: bool,
    /// Raw mods bitfield (DT = 1<<6, HT = 1<<8, EZ = 1<<1, HR = 1<<4).
    pub mods: u32,
    /// Kept raw (`t|hp,t|hp,...`) so round-trips are lossless; parsing it
    /// belongs to consumers.
    pub lifebar_raw: String,
    pub timestamp_ticks: i64,
    pub frames: Vec<Frame>,
    pub score_id: i64,
    /// Lazer replays only: decompressed ScoreInfo JSON, kept raw.
    pub score_info_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// Milliseconds since the previous frame (osu snaps inputs to integer ms).
    pub delta_ms: i32,
    /// Standard mode: cursor X. **Mania: pressed-column bitmask.**
    pub x: f32,
    /// Standard mode: cursor Y. Mania: idle cursor noise, unused.
    pub y: f32,
    /// Standard mode: mouse button bits. Mania: 0 except the trailing
    /// `-12345` marker frame, which carries the RNG seed here.
    pub buttons: i32,
}

#[derive(Debug)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "osr parse error: {}", self.0)
    }
}

impl std::error::Error for ParseError {}

fn err<T>(msg: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError(msg.into()))
}

fn take<'a>(data: &'a [u8], pos: &mut usize, n: usize) -> Result<&'a [u8], ParseError> {
    if *pos >= data.len() || data.len() - *pos < n {
        return err(format!(
            "unexpected end of file at offset {} (wanted {} more bytes, have {})",
            pos,
            n,
            data.len().saturating_sub(*pos)
        ));
    }
    let slice = &data[*pos..*pos + n];
    *pos += n;
    Ok(slice)
}

pub(crate) fn read_u8(data: &[u8], pos: &mut usize) -> Result<u8, ParseError> {
    Ok(take(data, pos, 1)?[0])
}

pub(crate) fn read_i8(data: &[u8], pos: &mut usize) -> Result<i8, ParseError> {
    Ok(read_u8(data, pos)? as i8)
}

pub(crate) fn read_u16(data: &[u8], pos: &mut usize) -> Result<u16, ParseError> {
    Ok(u16::from_le_bytes(take(data, pos, 2)?.try_into().unwrap()))
}

pub(crate) fn read_i16(data: &[u8], pos: &mut usize) -> Result<i16, ParseError> {
    Ok(i16::from_le_bytes(take(data, pos, 2)?.try_into().unwrap()))
}

pub(crate) fn read_i32(data: &[u8], pos: &mut usize) -> Result<i32, ParseError> {
    Ok(i32::from_le_bytes(take(data, pos, 4)?.try_into().unwrap()))
}

pub(crate) fn read_u32(data: &[u8], pos: &mut usize) -> Result<u32, ParseError> {
    Ok(u32::from_le_bytes(take(data, pos, 4)?.try_into().unwrap()))
}

pub(crate) fn read_i64(data: &[u8], pos: &mut usize) -> Result<i64, ParseError> {
    Ok(i64::from_le_bytes(take(data, pos, 8)?.try_into().unwrap()))
}

pub(crate) fn read_f32(data: &[u8], pos: &mut usize) -> Result<f32, ParseError> {
    Ok(f32::from_le_bytes(take(data, pos, 4)?.try_into().unwrap()))
}

pub(crate) fn read_f64(data: &[u8], pos: &mut usize) -> Result<f64, ParseError> {
    Ok(f64::from_le_bytes(take(data, pos, 8)?.try_into().unwrap()))
}

/// ULEB128, as used inside osu! strings.
pub(crate) fn read_uleb128(data: &[u8], pos: &mut usize) -> Result<u64, ParseError> {
    let mut value: u64 = 0;
    let mut shift = 0;
    loop {
        let byte = read_u8(data, pos)?;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
        shift += 7;
    }
}

/// osu! string: 0x00 = empty, 0x0b + ULEB128 length + UTF-8 payload.
pub(crate) fn read_osu_string(data: &[u8], pos: &mut usize) -> Result<String, ParseError> {
    match read_u8(data, pos)? {
        0x00 => Ok(String::new()),
        0x0b => {
            let len = read_uleb128(data, pos)? as usize;
            let bytes = take(data, pos, len)?;
            String::from_utf8(bytes.to_vec())
                .map_err(|e| ParseError(format!("invalid UTF-8 in string: {e}")))
        }
        other => err(format!("bad string tag {other:#x} at offset {}", *pos - 1)),
    }
}

fn write_uleb128(buf: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            buf.push(byte);
            return;
        }
        buf.push(byte | 0x80);
    }
}

fn write_osu_string(buf: &mut Vec<u8>, s: &str) {
    if s.is_empty() {
        buf.push(0x00);
        return;
    }
    buf.push(0x0b);
    write_uleb128(buf, s.len() as u64);
    buf.extend_from_slice(s.as_bytes());
}

/// Decompress a replay LZMA blob (standard .lzma-alone: 5B props + 8B size).
fn lzma_decompress(blob: &[u8]) -> Result<Vec<u8>, ParseError> {
    let blob = &mut &blob[..];
    let mut out = Vec::new();
    lzma_rs::lzma_decompress(blob, &mut out)
        .map_err(|e| ParseError(format!("LZMA decompression failed: {e:?}")))?;
    Ok(out)
}

fn lzma_compress(data: &[u8]) -> Result<Vec<u8>, ParseError> {
    let data = &mut &data[..];
    let mut out = Vec::new();
    lzma_rs::lzma_compress(data, &mut out)
        .map_err(|e| ParseError(format!("LZMA compression failed: {e:?}")))?;
    Ok(out)
}

/// Parse frame text (`w|x|y|z,w|x|y|z,...`).
///
/// rplpa parses every field as float; we keep `w`/`z` as i32 because osu
/// snaps inputs to integer milliseconds and stable writes both as integers
/// (a fractional delta fails loudly instead of being silently truncated).
fn parse_frames(blob: &[u8]) -> Result<Vec<Frame>, ParseError> {
    let text = lzma_decompress(blob)?;
    let text = String::from_utf8(text)
        .map_err(|e| ParseError(format!("frame data is not UTF-8: {e}")))?;

    let mut frames = Vec::new();
    for part in text.split(',').filter(|p| !p.is_empty()) {
        let mut fields = part.split('|');
        let (w, x, y, z) = match (fields.next(), fields.next(), fields.next(), fields.next()) {
            (Some(w), Some(x), Some(y), Some(z)) => (w, x, y, z),
            _ => err(format!("frame {part:?} has fewer than 4 fields"))?,
        };
        let delta_ms: i32 = w
            .parse()
            .map_err(|_| ParseError(format!("non-integer frame delta {w:?}")))?;
        let x: f32 = x
            .parse()
            .map_err(|_| ParseError(format!("bad frame x {x:?}")))?;
        let y: f32 = y
            .parse()
            .map_err(|_| ParseError(format!("bad frame y {y:?}")))?;
        let buttons: i32 = z
            .parse()
            .map_err(|_| ParseError(format!("non-integer frame buttons {z:?}")))?;
        frames.push(Frame {
            delta_ms,
            x,
            y,
            buttons,
        });
    }
    Ok(frames)
}

/// rplpa's `SerializeFrames`, minus the lossy `%f` (6-decimal) formatting:
/// Rust's float Display prints the shortest round-tripping representation,
/// so mania's integer masks and cursor noise survive byte-faithfully.
fn serialize_frames(frames: &[Frame]) -> String {
    frames
        .iter()
        .map(|f| format!("{}|{}|{}|{}", f.delta_ms, f.x, f.y, f.buttons))
        .collect::<Vec<_>>()
        .join(",")
}

/// The replay's rate-adjust mod (DT/NC/HT/DC) with its settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RateMod {
    pub acronym: &'static str,
    /// `SpeedChange`.
    pub speed: f64,
    /// `AdjustPitch` (DT/HT). NC and DC have no such setting.
    pub adjust_pitch: bool,
}

impl RateMod {
    /// `SpeedChange`'s default and range. Lazer source:
    /// osu.Game/Rulesets/Mods/Mod{DoubleTime,Nightcore,HalfTime,Daycore}.cs.
    fn speed_range(acronym: &str) -> Option<(f64, f64, f64)> {
        match acronym {
            "DT" | "NC" => Some((1.5, 1.01, 2.0)),
            "HT" | "DC" => Some((0.75, 0.5, 0.99)),
            _ => None,
        }
    }

    /// `SpeedChange.IsDefault`.
    pub fn default_speed(&self) -> bool {
        Self::speed_range(self.acronym).is_some_and(|(default, ..)| self.speed == default)
    }
}

impl Replay {
    /// A native lazer score, not a stable replay viewed with lazer graphics.
    /// osu.Game/Scoring/Legacy/{LegacyScoreEncoder,LegacyReplaySoloScoreInfo}.cs:
    /// the extended statistics retain the full counts beyond the u16 header.
    pub fn lazer_counts(&self) -> Option<[u32; 6]> {
        let info: serde_json::Value = serde_json::from_str(self.score_info_json.as_deref()?).ok()?;
        let stats = info.get("statistics")?.as_object()?;
        let mut counts = [0; 6];
        for (index, key) in ["perfect", "great", "good", "ok", "meh", "miss"].iter().enumerate() {
            if let Some(value) = stats.get(*key) {
                counts[index] = u32::try_from(value.as_u64()?).ok()?;
            }
        }
        let header = [self.count_geki, self.count_300, self.count_katu, self.count_100, self.count_50, self.count_miss];
        (counts.map(|n| n as u16) == header).then_some(counts)
    }

    /// Lazer source (2026.1117.0-lazer, MIT):
    /// osu.Game.Rulesets.Mania/Scoring/ManiaScoreMultiplierCalculator.cs and
    /// osu.Game/Rulesets/Scoring/ScoreMultiplierCalculator.cs. The mod list
    /// in osu.Game/Scoring/Legacy/LegacyReplaySoloScoreInfo.cs supersedes the
    /// legacy mask, which cannot represent Daycore or custom speed settings.
    pub fn lazer_score_multiplier(&self) -> Option<f64> {
        if self.mode != 3 {
            return None;
        }
        let info: serde_json::Value = serde_json::from_str(self.score_info_json.as_deref()?).ok()?;
        let mut seen = std::collections::HashSet::new();
        let mut multiplier = 1.0;
        for item in info.get("mods")?.as_array()? {
            let acronym = item.get("acronym")?.as_str()?;
            if acronym.is_empty() || !seen.insert(acronym) {
                return None;
            }
            multiplier *= match acronym {
                "EZ" | "NF" | "DA" | "WU" | "WD" | "AS" => 0.5,
                "NR" | "CS" | "HO" => 0.9,
                "HT" | "DC" => {
                    let (default, min, max) = RateMod::speed_range(acronym)?;
                    let speed = match item.get("settings") {
                        Some(settings) => match settings.as_object()?.get("speed_change") {
                            Some(speed) => speed.as_f64()?.clamp(min, max),
                            None => default,
                        },
                        None => default,
                    };
                    // Preserve the two subexpressions in f64. At 0.75x the
                    // result is just below 0.3, which affects half-point ties.
                    0.6 + ((speed * 10.0).trunc() / 10.0 - 1.0)
                }
                "CL" if self.osu_version < 30_000_017 => 0.96,
                "1K" | "2K" | "3K" | "4K" | "5K" | "6K" | "7K" | "8K" | "9K" | "10K" => {
                    self.lazer_key_multiplier(info.get("client_version").and_then(|v| v.as_str()))
                }
                _ => 1.0,
            };
        }
        Some(multiplier)
    }

    // ManiaScoreMultiplierCalculator.keyModMultiplier uses the client
    // build for local scores and the UTC timestamp for older server replays.
    fn lazer_key_multiplier(&self, client: Option<&str>) -> f64 {
        let old = if let Some(version) = client.filter(|s| !s.is_empty()) {
            let mut parts = version.split('.');
            let year = parts.next().and_then(|s| s.parse::<i32>().ok());
            let month_day = parts.next().and_then(|s| s.parse::<i32>().ok());
            year.zip(month_day).is_some_and(|build| build < (2025, 718))
        } else {
            self.timestamp_ticks < 638_883_936_000_000_000 // 2025-07-18 00:00 UTC
        };
        if old { 1.0 } else { 0.9 }
    }

    /// The rate mod as `LegacyScoreDecoder` reads it: lazer's score info
    /// replaces the legacy mask; settings it omits keep their defaults.
    /// A stable mask has NC over DT (DT bit set alongside), then HT.
    pub fn rate_mod(&self) -> Option<RateMod> {
        if let Some(json) = self.score_info_json.as_deref() {
            let info: serde_json::Value = serde_json::from_str(json).ok()?;
            return info.get("mods")?.as_array()?.iter().find_map(|m| {
                let acronym = ["DT", "NC", "HT", "DC"].into_iter().find(|&a| m.get("acronym") == Some(&a.into()))?;
                let (default, min, max) = RateMod::speed_range(acronym)?;
                let settings = m.get("settings");
                let speed = settings.and_then(|s| s.get("speed_change")).and_then(|v| v.as_f64())
                    .filter(|v| v.is_finite()).map_or(default, |v| v.clamp(min, max));
                let adjust_pitch = matches!(acronym, "DT" | "HT")
                    && settings.and_then(|s| s.get("adjust_pitch")).and_then(|v| v.as_bool()).unwrap_or(false);
                Some(RateMod { acronym, speed, adjust_pitch })
            });
        }
        use crate::mods::bits::{DOUBLE_TIME, HALF_TIME, NIGHTCORE};
        let acronym = if self.mods & NIGHTCORE != 0 {
            "NC"
        } else if self.mods & DOUBLE_TIME != 0 {
            "DT"
        } else if self.mods & HALF_TIME != 0 {
            "HT"
        } else {
            return None;
        };
        Some(RateMod { acronym, speed: RateMod::speed_range(acronym)?.0, adjust_pitch: false })
    }

    /// Mod acronyms for the UI tags. A lazer replay lists the acronyms of its
    /// score info (the same source as `rate_mod`, JSON order kept); otherwise
    /// the legacy mask. The mask's co-op (KeyCoop) is lazer's Dual Stages, so
    /// it reads "DS" — "CO" is lazer's Cover (lazer 源码:
    /// osu.Game.Rulesets.Mania/Mods/ManiaModDualStages.cs, ManiaModCover.cs).
    pub fn display_mods(&self) -> Vec<String> {
        let lazer = self.score_info_json.as_deref()
            .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
            .and_then(|info| {
                let mods = info.get("mods")?.as_array()?;
                Some(mods.iter().filter_map(|m| Some(m.get("acronym")?.as_str()?.to_string())).collect::<Vec<_>>())
            });
        lazer.unwrap_or_else(|| {
            crate::mods::ReplayMods(self.mods).acronyms().into_iter()
                .map(|a| if a == "CO" { "DS" } else { a }.to_string())
                .collect()
        })
    }

    /// Playback rate (`ModRateAdjust.ApplyToRate`): the rate mod's speed.
    pub fn rate(&self) -> f32 {
        self.rate_mod().map_or(1.0, |m| m.speed as f32)
    }

    /// The column each chart column was played in (Mirror, Random). lazer's
    /// score info replaces the legacy mask, and its mods apply in list order
    /// (lazer source osu.Game/Beatmaps/WorkingBeatmap.cs). Fails for more
    /// keys than a replay's mask holds, and for a Random replay whose order
    /// cannot be known: judging either would be wrong.
    pub fn column_order(&self, keys: usize) -> Result<Vec<usize>, String> {
        use crate::{columns, mods::bits::{MIRROR, RANDOM}};
        const NO_SEED: &str = "Random (RD) replay cannot be restored: it has no random seed";
        crate::judge::check_keys(keys)?;
        let random = self.mods & RANDOM != 0;
        let mirror = |order: &mut Vec<usize>| order.iter_mut().for_each(|column| *column = keys - 1 - *column);
        let mut order: Vec<usize> = (0..keys).collect();
        let lazer_mods = self.score_info_json.as_deref()
            .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
            .and_then(|info| info.get("mods")?.as_array().cloned());
        if let Some(mods) = lazer_mods {
            let mut shuffled_once = false;
            for m in &mods {
                match m.get("acronym").and_then(|a| a.as_str()) {
                    Some("MR") => mirror(&mut order),
                    Some("RD") => {
                        let seed = m.get("settings").and_then(|s| s.get("seed")).and_then(|v| v.as_i64())
                            .and_then(|seed| i32::try_from(seed).ok()).ok_or(NO_SEED)?;
                        let shuffled = columns::lazer_random(seed, keys);
                        order.iter_mut().for_each(|column| *column = shuffled[*column]);
                        shuffled_once = true;
                    }
                    _ => {}
                }
            }
            if random && !shuffled_once {
                return Err(NO_SEED.into());
            }
            return Ok(order);
        }
        match (random, self.mods & MIRROR != 0) {
            (false, false) => {}
            (false, true) => mirror(&mut order),
            (true, false) => {
                // Only stable writes the seed into the marker frame. A replay
                // with score info is lazer's, and its seed was in the mods.
                let seed = self.mania_rng_seed().filter(|_| self.score_info_json.is_none()).ok_or(NO_SEED)?;
                order = columns::stable_random(seed, keys);
            }
            // No known replay has both, so which one stable applies first is unknown.
            (true, true) => return Err("Random (RD) replay cannot be restored: it also has Mirror".into()),
        }
        Ok(order)
    }

    /// The scoring system the replay was played under, as the preview's
    /// score-mode key: a lazer replay (appended ScoreInfo) → "lazer"; a
    /// stable replay with the ScoreV2 mod (1 << 29, lazer source
    /// osu.Game/Beatmaps/Legacy/LegacyMods.cs) → "v2"; otherwise "v1".
    pub fn native_score_mode(&self) -> &'static str {
        if self.score_info_json.is_some() {
            "lazer"
        } else if self.mods & (1 << 29) != 0 {
            "v2"
        } else {
            "v1"
        }
    }

    /// Port of rplpa `ParseReplay`, including its short-file fallbacks:
    /// score id degrades i64 → i32 → absent, ScoreInfo is only read when a
    /// positive length follows.
    pub fn parse(data: &[u8]) -> Result<Replay, ParseError> {
        let mut pos = 0usize;
        let mut replay = Self::read_header(data, &mut pos)?;

        let blob_len = read_i32(data, &mut pos)?;
        if blob_len > 0 {
            let blob = take(data, &mut pos, blob_len as usize)?;
            replay.frames = parse_frames(blob)?;
        }

        // Short-file fallbacks, mirroring rplpa.
        replay.score_id = if data.len() - pos >= 8 {
            read_i64(data, &mut pos)?
        } else if data.len() - pos >= 4 {
            i64::from(read_i32(data, &mut pos)?)
        } else {
            0
        };

        // Lazer replays append a compressed ScoreInfo JSON block.
        if data.len() - pos >= 4 {
            let info_len = read_i32(data, &mut pos)?;
            if info_len > 0 {
                let blob = take(data, &mut pos, info_len as usize)?;
                let json = lzma_decompress(blob)?;
                replay.score_info_json = Some(String::from_utf8(json)
                    .map_err(|e| ParseError(format!("ScoreInfo is not UTF-8: {e}")))?);
            }
        }

        Ok(replay)
    }

    /// Header only: the fields of rplpa `ParseReplay` up to and including
    /// the timestamp (same reads as [`Replay::parse`]), without touching the
    /// LZMA frame blob. `frames` is empty, `score_id` 0 and
    /// `score_info_json` `None` — those live after the blob. `data` may be a
    /// file prefix; a prefix too short for the lifebar string fails with an
    /// end-of-file error.
    pub fn parse_header(data: &[u8]) -> Result<Replay, ParseError> {
        Self::read_header(data, &mut 0)
    }

    fn read_header(data: &[u8], pos: &mut usize) -> Result<Replay, ParseError> {
        let mode = read_i8(data, pos)? as u8;
        let osu_version = read_i32(data, pos)?;
        let beatmap_md5 = read_osu_string(data, pos)?;
        let player_name = read_osu_string(data, pos)?;
        let replay_md5 = read_osu_string(data, pos)?;
        let count_300 = read_u16(data, pos)?;
        let count_100 = read_u16(data, pos)?;
        let count_50 = read_u16(data, pos)?;
        let count_geki = read_u16(data, pos)?;
        let count_katu = read_u16(data, pos)?;
        let count_miss = read_u16(data, pos)?;
        let total_score = read_i32(data, pos)?;
        let max_combo = read_u16(data, pos)?;
        let full_combo = read_u8(data, pos)? != 0;
        let mods = read_u32(data, pos)?;
        let lifebar_raw = read_osu_string(data, pos)?;
        let timestamp_ticks = read_i64(data, pos)?;

        Ok(Replay {
            mode,
            osu_version,
            beatmap_md5,
            player_name,
            replay_md5,
            count_300,
            count_100,
            count_50,
            count_geki,
            count_katu,
            count_miss,
            total_score,
            max_combo,
            full_combo,
            mods,
            lifebar_raw,
            timestamp_ticks,
            frames: Vec::new(),
            score_id: 0,
            score_info_json: None,
        })
    }

    /// Port of rplpa `WriteReplay`, extended (beyond rplpa) to emit the
    /// lazer ScoreInfo block when present, mirroring our parser.
    pub fn write(&self) -> Result<Vec<u8>, ParseError> {
        let mut buf = Vec::with_capacity(1024);
        buf.push(self.mode);
        buf.extend_from_slice(&self.osu_version.to_le_bytes());
        write_osu_string(&mut buf, &self.beatmap_md5);
        write_osu_string(&mut buf, &self.player_name);
        write_osu_string(&mut buf, &self.replay_md5);
        buf.extend_from_slice(&self.count_300.to_le_bytes());
        buf.extend_from_slice(&self.count_100.to_le_bytes());
        buf.extend_from_slice(&self.count_50.to_le_bytes());
        buf.extend_from_slice(&self.count_geki.to_le_bytes());
        buf.extend_from_slice(&self.count_katu.to_le_bytes());
        buf.extend_from_slice(&self.count_miss.to_le_bytes());
        buf.extend_from_slice(&self.total_score.to_le_bytes());
        buf.extend_from_slice(&self.max_combo.to_le_bytes());
        buf.push(u8::from(self.full_combo));
        buf.extend_from_slice(&self.mods.to_le_bytes());
        write_osu_string(&mut buf, &self.lifebar_raw);
        buf.extend_from_slice(&self.timestamp_ticks.to_le_bytes());

        if self.frames.is_empty() {
            buf.extend_from_slice(&0i32.to_le_bytes());
        } else {
            let blob = lzma_compress(serialize_frames(&self.frames).as_bytes())?;
            buf.extend_from_slice(&(blob.len() as i32).to_le_bytes());
            buf.extend_from_slice(&blob);
        }

        buf.extend_from_slice(&(self.score_id as u64).to_le_bytes());

        if let Some(info) = &self.score_info_json {
            let blob = lzma_compress(info.as_bytes())?;
            buf.extend_from_slice(&(blob.len() as i32).to_le_bytes());
            buf.extend_from_slice(&blob);
        }

        Ok(buf)
    }

    /// The trailing mania marker frame (`-12345|0|0|<seed>`), if present.
    pub fn mania_rng_seed(&self) -> Option<i32> {
        self.frames
            .last()
            .filter(|f| f.delta_ms == -12345)
            .map(|f| f.buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn osu_string_empty_and_uleb_round_trip() {
        let mut buf = Vec::new();
        write_osu_string(&mut buf, "");
        assert_eq!(buf, vec![0x00]);
        assert_eq!(read_osu_string(&buf, &mut 0).unwrap(), "");

        buf.clear();
        write_osu_string(&mut buf, "hi");
        assert_eq!(buf, vec![0x0b, 0x02, b'h', b'i']);
        assert_eq!(read_osu_string(&buf, &mut 0).unwrap(), "hi");

        // ULEB128 multi-byte value (300 = 0xAC 0x02).
        buf.clear();
        write_uleb128(&mut buf, 300);
        assert_eq!(buf, vec![0xac, 0x02]);
        assert_eq!(read_uleb128(&buf, &mut 0).unwrap(), 300);
    }

    #[test]
    fn frames_round_trip_through_text() {
        let frames = vec![
            Frame {
                delta_ms: 0,
                x: 256.0,
                y: -500.0,
                buttons: 0,
            },
            Frame {
                delta_ms: -40,
                x: 0.0,
                y: 11.06719,
                buttons: 0,
            },
            Frame {
                delta_ms: -12345,
                x: 0.0,
                y: 0.0,
                buttons: 697_848,
            },
        ];
        let parsed = parse_frames(&lzma_compress(serialize_frames(&frames).as_bytes()).unwrap());
        match parsed {
            Ok(got) => assert_eq!(got, frames),
            Err(e) => panic!("{e}"),
        }
    }

    fn blank(mods: u32, score_info_json: Option<&str>) -> Replay {
        Replay {
            mode: 3,
            osu_version: 20_250_101,
            beatmap_md5: String::new(),
            player_name: String::new(),
            replay_md5: String::new(),
            count_300: 0,
            count_100: 0,
            count_50: 0,
            count_geki: 0,
            count_katu: 0,
            count_miss: 0,
            total_score: 0,
            max_combo: 0,
            full_combo: false,
            mods,
            lifebar_raw: String::new(),
            timestamp_ticks: 0,
            frames: Vec::new(),
            score_id: 0,
            score_info_json: score_info_json.map(str::to_string),
        }
    }

    #[test]
    fn v2_polls_keep_repeated_masks_separate_from_key_edges() {
        use crate::judge::{decode_osr_key_events, decode_stable_frames};
        let mut replay = blank(1 << 29, None);
        // A recorded idle sample precedes a press in the file but follows
        // it on the clock. It must never inject a release at 1004.
        replay.frames = [(1000, 0), (4, 0), (-1, 2), (3, 2), (-12345, 0)].into_iter()
            .map(|(delta_ms, mask)| Frame { delta_ms, x: mask as f32, y: 0.0, buttons: 0 })
            .collect();
        assert_eq!(decode_osr_key_events(&replay), [(1000, 0), (1003, 2)]);
        assert_eq!(decode_stable_frames(&replay), [(1000, 0), (1004, 0), (1003, 2), (1006, 2)]);
        replay.mods = 0;
        assert_eq!(decode_stable_frames(&replay).len(), 4);
        replay.mods = 1 << 29;
        replay.score_info_json = Some("{}".into());
        assert!(decode_stable_frames(&replay).is_empty());
    }

    #[test]
    fn column_order_follows_mirror_and_random() {
        use crate::mods::bits::{MIRROR, RANDOM};
        let order = |mods: u32, json: Option<&str>| blank(mods, json).column_order(4);
        assert_eq!(order(0, None).unwrap(), [0, 1, 2, 3]);
        assert_eq!(order(MIRROR, None).unwrap(), [3, 2, 1, 0]);
        // Stable: the seed rides in the trailing marker frame.
        let mut stable = blank(RANDOM, None);
        assert!(stable.column_order(4).is_err(), "no seed frame");
        stable.frames.push(Frame { delta_ms: -12345, x: 0.0, y: 0.0, buttons: 2799575 });
        assert_eq!(stable.column_order(4).unwrap(), [2, 0, 1, 3]);
        stable.mods |= MIRROR;
        assert!(stable.column_order(4).is_err(), "unknown order of the two mods");
        // Lazer: score info replaces the mask; mods apply in list order.
        // Seed 7 sends columns 0..4 to 3, 0, 2, 1.
        let rd = r#"{"acronym":"RD","settings":{"seed":7}}"#;
        let json = |mods: &str| format!(r#"{{"mods":[{mods}]}}"#);
        assert_eq!(order(RANDOM, Some(&json(rd))).unwrap(), [3, 0, 2, 1]);
        assert_eq!(order(0, Some(&json(&format!(r#"{rd},{{"acronym":"MR"}}"#)))).unwrap(), [0, 3, 1, 2]);
        assert_eq!(order(0, Some(&json(&format!(r#"{{"acronym":"MR"}},{rd}"#)))).unwrap(), [1, 2, 0, 3]);
        assert_eq!(order(MIRROR, Some(&json(""))).unwrap(), [0, 1, 2, 3]);
        // A stable score exported by lazer keeps RD but not its seed.
        assert!(order(RANDOM, Some(r#"{"mods":[{"acronym":"RD"},{"acronym":"CL"}]}"#)).is_err());
        assert_eq!(order(MIRROR, Some("not json")).unwrap(), [3, 2, 1, 0]);
        // The mask has Random but the score info lost its mod list: lazer's
        // marker frame is no stable seed.
        for info in ["{}", "not json", r#"{"mods":[]}"#, r#"{"mods":null}"#] {
            let mut lazer = blank(RANDOM, Some(info));
            lazer.frames.push(Frame { delta_ms: -12345, x: 0.0, y: 0.0, buttons: 0 });
            assert!(lazer.column_order(4).is_err(), "{info}");
        }
        // Presses are a 16-bit mask.
        assert_eq!(blank(0, None).column_order(16).unwrap().len(), 16);
        for keys in [17, 1_000_000, usize::MAX] {
            assert!(blank(0, None).column_order(keys).is_err());
        }
    }

    #[test]
    fn native_score_mode_follows_replay_origin() {
        let mut replay = blank(1 << 6, None); // DT alone stays classic
        assert_eq!(replay.native_score_mode(), "v1");
        replay.mods |= 1 << 29;
        assert_eq!(replay.native_score_mode(), "v2");
        replay.score_info_json = Some("{}".to_string());
        assert_eq!(replay.native_score_mode(), "lazer");
    }

    #[test]
    fn lazer_multiplier_requires_mania_score_info_and_replaces_the_mask() {
        let multiplier = |json| blank(crate::mods::bits::HALF_TIME, json).lazer_score_multiplier();
        assert_eq!(multiplier(None), None);
        for bad in ["not json", "{}", r#"{"mods":[{}]}"#, r#"{"mods":[{"acronym":"NF"},{"acronym":"NF"}]}"#] {
            assert_eq!(multiplier(Some(bad)), None);
        }
        let mut other = blank(0, Some(r#"{"mods":[]}"#));
        other.mode = 0;
        assert_eq!(other.lazer_score_multiplier(), None);
        assert_eq!(multiplier(Some(r#"{"mods":[]}"#)), Some(1.0));
        let mods = r#"{"mods":[{"acronym":"EZ"},{"acronym":"NF"},{"acronym":"CS"},{"acronym":"DT"}]}"#;
        assert_eq!(multiplier(Some(mods)), Some(0.225));
    }

    #[test]
    fn lazer_slow_mods_use_the_speed_decile_before_rounding_the_score() {
        let dc = blank(0, Some(r#"{"mods":[{"acronym":"DC"}]}"#));
        let factor = dc.lazer_score_multiplier().unwrap();
        assert_eq!((834_178.0 * factor).round_ties_even(), 250_253.0);
        assert_eq!((929_085.0 * factor).round_ties_even(), 278_725.0);
        for (speed, expected) in [(0.8, 0.4), (0.85, 0.4), (0.9, 0.5), (0.95, 0.5)] {
            let info = format!(r#"{{"mods":[{{"acronym":"HT","settings":{{"speed_change":{speed}}}}}]}}"#);
            assert_eq!(blank(0, Some(&info)).lazer_score_multiplier(), Some(expected));
        }
    }

    #[test]
    fn lazer_classic_and_key_mods_use_different_version_cutoffs() {
        let mut classic = blank(0, Some(r#"{"mods":[{"acronym":"CL"}]}"#));
        classic.osu_version = 30_000_016;
        assert_eq!(classic.lazer_score_multiplier(), Some(0.96));
        classic.osu_version += 1;
        assert_eq!(classic.lazer_score_multiplier(), Some(1.0));

        let mut key = blank(0, Some(r#"{"mods":[{"acronym":"10K"}]}"#));
        key.timestamp_ticks = 638_883_935_999_999_999;
        assert_eq!(key.lazer_score_multiplier(), Some(1.0));
        key.timestamp_ticks += 1;
        assert_eq!(key.lazer_score_multiplier(), Some(0.9));
        for (version, expected) in [("2025.717.0", 1.0), ("2025.718.0-lazer", 0.9)] {
            let info = format!(r#"{{"client_version":"{version}","mods":[{{"acronym":"4K"}}]}}"#);
            assert_eq!(blank(0, Some(&info)).lazer_score_multiplier(), Some(expected));
        }
    }

    #[test]
    fn display_mods_prefers_lazer_score_info() {
        use crate::mods::bits::{DOUBLE_TIME, HIDDEN, KEY_COOP, NIGHTCORE};
        let shown = |mods, json| blank(mods, json).display_mods();
        // No score info: the mask (NC swallows DT); co-op reads as Dual Stages.
        assert_eq!(shown(DOUBLE_TIME | NIGHTCORE | HIDDEN, None), ["HD", "NC"]);
        assert_eq!(shown(KEY_COOP, None), ["DS"]);
        // Score info replaces the mask, even when the mask has no rate bit.
        assert_eq!(shown(0, Some(r#"{"mods":[{"acronym":"DC","settings":{"speed_change":0.6}}]}"#)), ["DC"]);
        assert_eq!(shown(HIDDEN, Some(r#"{"mods":[{"acronym":"CL"},{"acronym":"CO"},{"acronym":"DT"}]}"#)), ["CL", "CO", "DT"]);
        assert!(shown(HIDDEN, Some(r#"{"mods":[]}"#)).is_empty());
        // Unusable score info falls back to the mask.
        assert_eq!(shown(HIDDEN, Some(r#"{"id":1}"#)), ["HD"]);
        assert_eq!(shown(HIDDEN, Some("not json")), ["HD"]);
    }

    #[test]
    fn rate_mod_reads_lazer_settings_over_the_mask() {
        use crate::mods::bits::{DOUBLE_TIME, EASY, HALF_TIME, HARD_ROCK, NIGHTCORE};
        let rate = |mods, json| blank(mods, json).rate_mod();
        let m = |acronym, speed, adjust_pitch| Some(RateMod { acronym, speed, adjust_pitch });
        // Stable masks: NC over DT, defaults only.
        assert_eq!(rate(DOUBLE_TIME | HARD_ROCK, None), m("DT", 1.5, false));
        assert_eq!(rate(DOUBLE_TIME | NIGHTCORE, None), m("NC", 1.5, false));
        assert_eq!(rate(HALF_TIME | EASY, None), m("HT", 0.75, false));
        assert_eq!(rate(EASY, None), None);
        // Lazer score info replaces the mask; omitted settings are defaults.
        let dt = r#"{"mods":[{"acronym":"DT","settings":{"speed_change":1.2,"adjust_pitch":true}},{"acronym":"IN"}]}"#;
        assert_eq!(rate(DOUBLE_TIME, Some(dt)), m("DT", 1.2, true));
        assert_eq!(rate(DOUBLE_TIME, Some(r#"{"mods":[{"acronym":"DT","settings":{"adjust_pitch":true}}]}"#)), m("DT", 1.5, true));
        assert_eq!(rate(HALF_TIME, Some(r#"{"mods":[{"acronym":"HT","settings":{"speed_change":0.91}}]}"#)), m("HT", 0.91, false));
        assert_eq!(rate(0, Some(r#"{"mods":[{"acronym":"DC","settings":{"speed_change":0.6}}]}"#)), m("DC", 0.6, false));
        assert_eq!(rate(DOUBLE_TIME, Some(r#"{"mods":[{"acronym":"MR"}]}"#)), None);
        // `SpeedChange` keeps to its bindable's range.
        assert_eq!(rate(0, Some(r#"{"mods":[{"acronym":"NC","settings":{"speed_change":3}}]}"#)), m("NC", 2.0, false));
        assert_eq!(blank(0, Some(dt)).rate(), 1.2);
        assert!(!blank(0, Some(dt)).rate_mod().unwrap().default_speed());
        assert!(blank(HALF_TIME, None).rate_mod().unwrap().default_speed());
    }
}
