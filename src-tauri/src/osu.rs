//! `.osu` beatmap parsing (mania subset) — B4.
//!
//! Port of YAVSRG prelude `prelude/src/Formats/osu!/` (F#, MIT):
//! `Beatmap.fs` (section walker + time sort), `Headers.fs` (field
//! defaults), `HitObject.fs`, `TimingPoint.fs`. Verified against the three
//! real mania charts committed as `tests/fixtures/*.osu`.
//!
//! Minimum viable fields for judgement (BACKLOG B4): mode, key count,
//! overall difficulty, timing points, hit objects with column decoding and
//! hold end times. Samples/edge sounds are kept raw for the audio layer.
//!
//! Behaviour worth copying verbatim (prelude comments):
//! - objects and timing points are sorted by time after parse (the osu!
//!   client sorts too); stacked timing points keep file order (stable sort)
//! - missing Difficulty/General fields fall back to osu!'s defaults
//!   (Mode 0, HP/CS/OD/AR 5.0), not errors

use std::collections::HashMap;
use std::fmt;

#[derive(Debug)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "osu parse error: {}", self.0)
    }
}

impl std::error::Error for ParseError {}

fn err<T>(msg: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError(msg.into()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Beatmap {
    /// General:Mode, default 0 (osu!standard); mania is 3.
    pub mode: u32,
    pub audio_filename: String,
    pub title: String,
    pub title_unicode: String,
    pub artist: String,
    pub artist_unicode: String,
    pub creator: String,
    pub version: String,
    /// Difficulty fields, kept as floats (osu! allows decimals like HP 8.5).
    pub hp_drain: f32,
    pub circle_size: f32,
    pub overall_difficulty: f32,
    pub approach_rate: f32,
    /// Sorted by time (stable sort, prelude behaviour).
    pub timing_points: Vec<TimingPoint>,
    /// Sorted by time (stable sort, prelude behaviour).
    pub hit_objects: Vec<HitObject>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TimingPoint {
    /// Red line: `beat_length` is ms per beat (kept raw like prelude; only
    /// 0 is rewritten to +inf).
    Uninherited {
        time_ms: f64,
        beat_length: f64,
        meter: i32,
        sample_set: i32,
        sample_index: i32,
        volume: i32,
        effects: i32,
    },
    /// Green line: negative beat lengths decode to a scroll multiplier
    /// `-100 / v` clamped to 0.01..100; non-negative or NaN decodes to 1.0.
    Inherited {
        time_ms: f64,
        multiplier: f64,
        sample_set: i32,
        sample_index: i32,
        volume: i32,
        effects: i32,
    },
}

impl TimingPoint {
    pub fn time_ms(&self) -> f64 {
        match self {
            TimingPoint::Uninherited { time_ms, .. } => *time_ms,
            TimingPoint::Inherited { time_ms, .. } => *time_ms,
        }
    }
}

/// x raw value clamped to 0..=512; column = floor(x * key_count / 512).
#[derive(Debug, Clone, PartialEq)]
pub struct HitObject {
    pub x: i32,
    pub y: i32,
    pub time_ms: i32,
    /// Raw hit sound bits (1 normal, 2 whistle, 4 finish, 8 clap). Prelude
    /// masks this with &14; we keep the raw value for the audio layer.
    pub hit_sound: i32,
    pub kind: ObjectKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ObjectKind {
    Circle {
        /// Trailing `set:set:index:volume:file`, kept raw.
        hit_sample_raw: String,
    },
    Slider {
        /// Fields 5.. joined back with commas (curve, slides, length,
        /// edge sounds/sets, sample) — mania charts never use this; kept
        /// raw instead of modelling slider curves.
        body_raw: String,
    },
    Spinner {
        end_ms: i32,
        hit_sample_raw: String,
    },
    Hold {
        end_ms: i32,
        /// Trailing `set:set:index:volume:file` after the end time,
        /// kept raw.
        hit_sample_raw: String,
    },
}

/// f64 → i32 with prelude's lossy mapping for hold/spinner end times:
/// NaN and out-of-range collapse to i32::MIN, otherwise truncate.
fn truncate_to_i32_lossy(v: f64) -> i32 {
    if v.is_nan() || !(i32::MIN as f64..=i32::MAX as f64).contains(&v) {
        i32::MIN
    } else {
        v.trunc() as i32
    }
}

fn parse_f32_or(map: &HashMap<String, String>, key: &str, default: f32) -> f32 {
    map.get(key).and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn parse_u32_or(map: &HashMap<String, String>, key: &str, default: u32) -> u32 {
    map.get(key).and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn string_or(map: &HashMap<String, String>, key: &str, default: &str) -> String {
    map.get(key).cloned().unwrap_or_else(|| default.to_string())
}

/// Port of prelude `TimingPoint.FromString`.
fn parse_timing_point(line: &str) -> Result<TimingPoint, ParseError> {
    let values: Vec<&str> = line.split(',').collect();
    if values.len() == 3 {
        return err(format!(
            "timing point needs 2 values or 4+ (osu! rule), got 3: {line}"
        ));
    }
    let field = |i: usize| values.get(i).copied().unwrap_or("");

    let time: f64 = field(0)
        .parse()
        .map_err(|_| ParseError(format!("bad timing point time in {line:?}")))?;
    if !time.is_finite() {
        return err(format!("non-finite timing point time in {line:?}"));
    }
    let meter: i32 = field(2).parse().unwrap_or(4);
    let meter = if meter == 0 { 4 } else { meter };
    let sample_set: i32 = field(3).parse().unwrap_or(2);
    let sample_set = if sample_set == 0 { 2 } else { sample_set };
    let sample_index: i32 = field(4).parse().unwrap_or(0);
    let volume: i32 = field(5).parse().unwrap_or(100).clamp(1, 100);
    let effects: i32 = field(7).parse().unwrap_or(0);

    // Uninherited flag: field 6, default "1" (missing OR empty), prelude
    // tests a '1' prefix.
    let flag = field(6);
    let uninherited = flag.is_empty() || flag.starts_with('1');
    if uninherited {
        // Only 0 is rewritten (to +inf); negatives pass through untouched.
        // A 0/inf beat length (hand-edited "0 BPM stop" red line) is kept:
        // the scroll model floors that segment to zero speed (照单全收 —
        // rejecting the whole chart for it would be worse).
        let beat_length: f64 = field(1)
            .parse()
            .map_err(|_| ParseError(format!("bad beat length in {line:?}")))?;
        let beat_length = if beat_length == 0.0 { f64::INFINITY } else { beat_length };
        Ok(TimingPoint::Uninherited {
            time_ms: time,
            beat_length,
            meter,
            sample_set,
            sample_index,
            volume,
            effects,
        })
    } else {
        let v: f64 = field(1)
            .parse()
            .map_err(|_| ParseError(format!("bad inherited beat length in {line:?}")))?;
        if v.is_infinite() {
            return err(format!("infinite inherited beat length in {line:?}"));
        }
        let multiplier = if v.is_nan() || v >= 0.0 {
            1.0
        } else {
            // stable green-line SV domain: 0.01×–10× (osu discussions
            // #15638, peppy; matches lazer's ScrollSpeedBindable).
            (-100.0 / v).clamp(0.01, 10.0)
        };
        Ok(TimingPoint::Inherited {
            time_ms: time,
            multiplier,
            sample_set,
            sample_index,
            volume,
            effects,
        })
    }
}

/// Port of prelude `HitObject.FromString` (mania-relevant subset).
fn parse_hit_object(line: &str) -> Result<HitObject, ParseError> {
    if line.starts_with(' ') {
        return err(format!("hit object may not begin with a space: {line:?}"));
    }
    let values: Vec<&str> = line.split(',').collect();
    let field = |i: usize| -> Result<&str, ParseError> {
        values
            .get(i)
            .copied()
            .ok_or_else(|| ParseError(format!("missing field {i} in {line:?}")))
    };

    let parse_coord = |raw: &str| -> Result<i32, ParseError> {
        let v: f64 = raw
            .parse()
            .map_err(|_| ParseError(format!("bad coordinate {raw:?} in {line:?}")))?;
        if !v.is_finite() {
            return err(format!("non-finite coordinate in {line:?}"));
        }
        Ok(v.clamp(0.0, 512.0).trunc() as i32)
    };
    let x = parse_coord(field(0)?)?;
    let y = parse_coord(field(1)?)?;

    let time_raw: f64 = field(2)?
        .parse()
        .map_err(|_| ParseError(format!("bad time in {line:?}")))?;
    if !time_raw.is_finite() || time_raw < 0.0 {
        return err(format!("object time out of range in {line:?}"));
    }
    let time_ms = time_raw.trunc() as i32;

    let obj_type: i32 = field(3)?
        .parse()
        .map_err(|_| ParseError(format!("bad object type in {line:?}")))?;
    // Prelude masks &14 (strips the implicit normal bit); we keep raw.
    let hit_sound: i32 = field(4)?.parse().unwrap_or(0);

    let sample_at = |i: usize| -> Result<String, ParseError> {
        Ok(field(i).unwrap_or("0:0:0:0:").to_string())
    };

    let kind = if obj_type & 1 != 0 {
        ObjectKind::Circle {
            hit_sample_raw: sample_at(5)?,
        }
    } else if obj_type & 2 != 0 {
        ObjectKind::Slider {
            body_raw: values[5.min(values.len())..].join(","),
        }
    } else if obj_type & 8 != 0 {
        let end_ms = truncate_to_i32_lossy(
            field(5)?
                .parse()
                .map_err(|_| ParseError(format!("bad spinner end in {line:?}")))?,
        );
        ObjectKind::Spinner {
            end_ms,
            hit_sample_raw: sample_at(6)?,
        }
    } else if obj_type & 128 != 0 {
        // Field 5 is `endTime:hitSample` — split on ':' at most once,
        // trimmed (prelude Split(':', 2, TrimEntries)).
        let raw = field(5)?;
        let (end_raw, sample_raw) = match raw.split_once(':') {
            Some((e, s)) => (e.trim(), s.trim()),
            None => (raw.trim(), "0:0:0:0:"),
        };
        let end_ms = truncate_to_i32_lossy(
            end_raw
                .parse()
                .map_err(|_| ParseError(format!("bad hold end {end_raw:?} in {line:?}")))?,
        );
        let sample_raw = if sample_raw.is_empty() {
            "0:0:0:0:".to_string()
        } else {
            sample_raw.to_string()
        };
        ObjectKind::Hold {
            end_ms,
            hit_sample_raw: sample_raw,
        }
    } else {
        return err(format!("unrecognised object type {obj_type} in {line:?}"));
    };

    Ok(HitObject {
        x,
        y,
        time_ms,
        hit_sound,
        kind,
    })
}

impl Beatmap {
    /// Port of prelude `Beatmap.FromStream` (section walker). Header
    /// sections accumulate `key: value` lines; Events/Colours are skipped;
    /// `//` comments and blank lines are ignored. Lines are trimmed of
    /// trailing whitespace only (leading whitespace is significant — a hit
    /// object line starting with a space is an error, as in prelude).
    pub fn parse(text: &str) -> Result<Beatmap, ParseError> {
        // One combined map: the keys prelude looks up never collide across
        // the header sections it reads (verified against Headers.fs).
        let mut header: HashMap<String, String> = HashMap::new();
        let mut objects: Vec<HitObject> = Vec::new();
        let mut timing: Vec<TimingPoint> = Vec::new();

        // Nothing | Header | Objects | Timing
        let mut section = 0u8;
        for raw in text.lines() {
            let line = raw.trim_end();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            match line {
                "[General]" | "[Editor]" | "[Metadata]" | "[Difficulty]" => section = 1,
                "[Events]" | "[Colours]" | "[Storyboards]" => section = 0,
                "[TimingPoints]" => section = 2,
                "[HitObjects]" => section = 3,
                _ => match section {
                    1 => {
                        if let Some((k, v)) = line.split_once(':') {
                            header.insert(k.trim().to_string(), v.trim().to_string());
                        }
                    }
                    2 => timing.push(parse_timing_point(line)?),
                    3 => objects.push(parse_hit_object(line)?),
                    _ => {}
                },
            }
        }

        // osu! sorts by timestamp on load; prelude mirrors that with a
        // stable sort (stacked timing points keep file order — documented
        // as UB upstream).
        objects.sort_by_key(|o| o.time_ms);
        timing.sort_by(|a, b| a.time_ms().total_cmp(&b.time_ms()));

        Ok(Beatmap {
            mode: parse_u32_or(&header, "Mode", 0),
            audio_filename: string_or(&header, "AudioFilename", ""),
            title: string_or(&header, "Title", ""),
            title_unicode: string_or(&header, "TitleUnicode", ""),
            artist: string_or(&header, "Artist", ""),
            artist_unicode: string_or(&header, "ArtistUnicode", ""),
            creator: string_or(&header, "Creator", ""),
            version: string_or(&header, "Version", ""),
            hp_drain: parse_f32_or(&header, "HPDrainRate", 5.0),
            circle_size: parse_f32_or(&header, "CircleSize", 5.0),
            overall_difficulty: parse_f32_or(&header, "OverallDifficulty", 5.0),
            approach_rate: parse_f32_or(&header, "ApproachRate", 5.0),
            timing_points: timing,
            hit_objects: objects,
        })
    }

    /// Column a mania object falls into (`floor(x * keys / 512)`), clamped
    /// to `0..keys` so an object on the right edge (x = 512) lands in the
    /// last column — lazer source
    /// `osu.Game.Rulesets.Mania/Beatmaps/Patterns/Legacy/LegacyPatternGenerator.cs`
    /// (`GetColumn`: `Math.Clamp(..., 0, TotalColumns - 1)`).
    pub fn column_of(&self, obj: &HitObject) -> u16 {
        let col = (obj.x as f32 * self.circle_size / 512.0).floor().max(0.0) as u16;
        let last = (self.circle_size.round().max(1.0) as u16) - 1;
        col.min(last)
    }
}

/// Song-select BPM display triple `(min, max, most common)` over the red
/// lines; `end_ms` = the map's end (the last section's span needs it).
///
/// Pinned against stable's own display on "Dan ~ Rainstorm ~ Pack
/// [Dan~Rainstorm~Extra-IV Dan]": red lines 170.5 / 222 / 208 / 280 at
/// -0.3 / 97.5 / 194.0 / 307.4 s → spans 97.8 / 96.5 / 113.4 / 116.5 s →
/// stable shows "BPM: 171-280 (280)" (rounded): the "most common" is the
/// duration-weighted mode over the red lines (sections of equal BPM merged;
/// for four mutually different BPMs this degenerates to the longest span) —
/// NOT the first red line.  Display rounding goes through `f32::round`
/// (half away from zero): 170.5 → "171".
pub fn bpm_summary(chart: &Beatmap, end_ms: f64) -> Option<(f32, f32, f32)> {
    let reds: Vec<(f64, f32)> = chart
        .timing_points
        .iter()
        .filter_map(|tp| match tp {
            // `is_finite` 同步 ScrollModel 口径：parser 把 beat_length=0
            // 重写为 +inf（bpm 0）——此类红线不得进 min/max/众数。
            TimingPoint::Uninherited { time_ms, beat_length, .. }
                if beat_length.is_finite() && *beat_length > 0.0 =>
            {
                Some((*time_ms, (60_000.0 / beat_length) as f32))
            }
            _ => None,
        })
        .collect();
    if reds.is_empty() {
        return None;
    }
    let min = reds.iter().map(|(_, b)| *b).fold(f32::INFINITY, f32::min);
    let max = reds.iter().map(|(_, b)| *b).fold(f32::NEG_INFINITY, f32::max);
    // "most common" = 时长加权的众数（同 BPM 值合并——与 ScrollModel 的
    // primary 口径同族；Dan 包 4 条互不相同红线时退化为"最长段"）。
    let mut by_bpm: Vec<(f32, f64)> = Vec::new();
    for (i, (time, bpm)) in reds.iter().enumerate() {
        let next = reds.get(i + 1).map_or(end_ms, |(t, _)| *t);
        let span = (next - time).max(0.0);
        let key = (*bpm * 100.0).round() / 100.0;
        match by_bpm.iter_mut().find(|(b, _)| *b == key) {
            Some((_, acc)) => *acc += span,
            None => by_bpm.push((key, span)),
        }
    }
    let main = by_bpm
        .iter()
        .fold((reds[0].1, f64::NEG_INFINITY), |best, cur| {
            if cur.1 > best.1 {
                (cur.0, cur.1)
            } else {
                best
            }
        })
        .0;
    Some((min, max, main))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart_with_timing(points: &[(f64, f64)]) -> Beatmap {
        let mut text = String::from("osu file format v14\n\n[General]\nMode: 3\n\n[TimingPoints]\n");
        for (t, beat_length) in points {
            text.push_str(&format!("{t},{beat_length},4,2,0,100,1,0\n"));
        }
        text.push_str("\n[HitObjects]\n");
        Beatmap::parse(&text).expect("minimal chart parses")
    }

    /// Dan ~ Rainstorm ~ Pack [Dan~Rainstorm~Extra-IV Dan] 的四条红线
    /// （-0.3/97.5/194.0/307.4 s；170.5/222/208/280）→ stable 实机显示
    /// "BPM: 171-280 (280)"（主 = 时长加权众数：280 段 307.4→423.9 s）。
    #[test]
    fn bpm_summary_pins_stable_display() {
        let chart = chart_with_timing(&[
            (-0.3, 60_000.0 / 170.5),
            (97_500.0, 60_000.0 / 222.0),
            (194_000.0, 60_000.0 / 208.0),
            (307_400.0, 60_000.0 / 280.0),
        ]);
        let (min, max, main) = bpm_summary(&chart, 423_879.0).expect("red lines exist");
        assert_eq!(min.round(), 171.0, "170.5 rounds half-away-from-zero");
        assert_eq!(max.round(), 280.0);
        assert_eq!(main.round(), 280.0, "main = longest span (307.4-423.9s)");
    }

    #[test]
    fn bpm_summary_single_bpm_and_empty() {
        let chart = chart_with_timing(&[(0.0, 500.0)]);
        let (min, max, main) = bpm_summary(&chart, 60_000.0).expect("red line exists");
        assert_eq!((min, max, main), (120.0, 120.0, 120.0));
        let none = chart_with_timing(&[]);
        assert!(bpm_summary(&none, 60_000.0).is_none());
    }
}
