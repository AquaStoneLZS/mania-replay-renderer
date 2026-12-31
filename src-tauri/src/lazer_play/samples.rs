//! Gameplay samples: the hit samples a mania chart gives its
//! objects, which of them a key press plays, and Nightcore's beat.
//!
//! Ported from lazer (MIT, tag `2026.1117.0-lazer`):
//! - `osu.Game/Rulesets/Objects/Legacy/ConvertHitObjectParser.cs`
//!   (`readCustomSampleBanks`, `convertSoundType`, `LegacyHitSampleInfo`,
//!   `FileHitSampleInfo`);
//! - `osu.Game/Beatmaps/Formats/LegacyBeatmapDecoder.cs` (`handleTimingPoint`,
//!   `addControlPoint`/`flushPendingPoints`, `applySamples`, the
//!   `[General]` sample defaults) and `LegacyDecoder.cs`
//!   (`LegacySampleControlPoint.ApplyTo`);
//! - `osu.Game/Audio/HitSampleInfo.cs` (`LookupNames`);
//! - `osu.Game.Rulesets.Mania/Beatmaps/Patterns/Legacy/PassThroughPatternGenerator.cs`
//!   and `osu.Game.Rulesets.Mania/Objects/HoldNote.cs` (a hold's head plays
//!   the object's samples, its tail none);
//! - `osu.Game/Rulesets/UI/GameplaySampleTriggerSource.cs` with
//!   `osu.Game.Rulesets.Mania/UI/Column.cs` and `Objects/Drawables/DrawableNote.cs`
//!   (a press that judges nothing plays the column's most valid object);
//! - `osu.Game/Rulesets/Objects/Drawables/DrawableHitObject.cs`
//!   (`CalculateSamplePlaybackBalance`) with `DrawableManiaHitObject.cs`;
//! - `osu.Game/Skinning/SkinnableSound.cs` (`MinimumSampleVolume`);
//! - `osu.Game/Rulesets/Mods/ModNightcore.cs` (`NightcoreBeatContainer`) and
//!   `osu.Game/Graphics/Containers/BeatSyncedContainer.cs`.

use serde::{Deserialize, Serialize};

use super::timing::ControlPoints;
use crate::osu::{Beatmap, ObjectKind};

/// `LegacyBeatmapDecoder.CONTROL_POINT_LENIENCY`.
const CONTROL_POINT_LENIENCY: f64 = 5.0;
/// `DrawableHitObject.MINIMUM_SAMPLE_VOLUME`.
const MINIMUM_SAMPLE_VOLUME: i32 = 5;

/// What a hit sample looks up (the volume aside).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SampleKey {
    /// `hitnormal`, `hitwhistle`, `hitfinish` or `hitclap`.
    pub name: String,
    pub bank: String,
    /// `CustomSampleBank`: a lookup suffix from 2, beatmap samples from 1.
    pub custom_bank: i32,
    /// `IsLayered`: the hitnormal added under additions alone.
    pub layered: bool,
    /// `FileHitSampleInfo.Filename`.
    pub filename: Option<String>,
}

impl SampleKey {
    /// `HitSampleInfo.Suffix`.
    pub fn suffix(&self) -> Option<String> {
        (self.custom_bank >= 2).then(|| self.custom_bank.to_string())
    }

    /// `HitSampleInfo.UseBeatmapSamples`.
    pub fn use_beatmap_samples(&self) -> bool {
        self.custom_bank >= 1
    }

    /// `LookupNames`, preferred first.
    pub fn lookup_names(&self) -> Vec<String> {
        let mut names = Vec::new();
        if let Some(file) = &self.filename {
            names.push(file.clone());
            let start = file.rfind(['/', '\\']).map_or(0, |i| i + 1);
            names.push(match file[start..].rfind('.') {
                Some(i) => file[..start + i].to_string(),
                None => file.clone(),
            });
        }
        if let Some(suffix) = self.suffix() {
            names.push(format!("Gameplay/{}-{}{suffix}", self.bank, self.name));
        }
        names.push(format!("Gameplay/{}-{}", self.bank, self.name));
        names.push(format!("Gameplay/{}", self.name));
        names
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HitSample {
    pub key: SampleKey,
    /// 0–100 once the sample point applied.
    pub volume: i32,
}

impl HitSample {
    /// `SkinnableSound`: the sample's volume, at least 5 %.
    pub fn gain(&self) -> f64 {
        f64::from(self.volume.max(MINIMUM_SAMPLE_VOLUME)) / 100.0
    }
}

/// One mania object and the samples a hit on it plays.
#[derive(Clone, Debug, PartialEq)]
pub struct ObjectSamples {
    pub column: usize,
    pub start: f64,
    /// The hold's end; the start for a note.
    pub end: f64,
    pub hold: bool,
    /// The note's samples, or the hold head's (the object's own).
    pub samples: Vec<HitSample>,
}

/// `LegacySampleBank`'s name; `none` stands for the inherited bank.
fn bank_name(value: i32) -> Option<&'static str> {
    match value {
        0 => Some("none"),
        1 => Some("normal"),
        2 => Some("soft"),
        3 => Some("drum"),
        _ => None,
    }
}

/// `Parsing.ParseInt`; a value lazer rejects reads as 0 here.
fn parse_int(value: &str) -> i32 {
    value.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map_or(0, |v| v as i32)
}

/// `LegacySampleControlPoint`.
#[derive(Clone, Debug, PartialEq)]
struct SamplePoint {
    time: f64,
    bank: String,
    volume: i32,
    custom_bank: i32,
}

/// The `[General]` defaults and the sample points of `[TimingPoints]`.
/// Lines sharing a time keep the last inherited line's point, else the
/// first uninherited line's.
fn sample_points(chart_text: &str, stable: bool) -> Vec<SamplePoint> {
    let (mut default_bank, mut default_volume) = (0, 100);
    let mut section = "";
    let mut points: Vec<SamplePoint> = Vec::new();
    // (time, the group's point, whether it came from an inherited line)
    let mut pending: Option<(f64, SamplePoint, bool)> = None;
    for line in chart_text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = if line == "[General]" { "general" } else if line == "[TimingPoints]" { "timing" } else { "" };
            continue;
        }
        match section {
            "general" => {
                let Some((key, value)) = line.split_once(':') else { continue };
                match key.trim() {
                    // `Enum.Parse<LegacySampleBank>`.
                    "SampleSet" => {
                        default_bank = match value.trim() {
                            "None" => 0, "Normal" => 1, "Soft" => 2, "Drum" => 3,
                            v => v.parse().unwrap_or(default_bank),
                        }
                    }
                    "SampleVolume" => default_volume = parse_int(value),
                    _ => {}
                }
            }
            "timing" => {
                let split: Vec<&str> = line.split(',').collect();
                let Ok(time) = split[0].trim().parse::<f64>() else { continue };
                let mut bank = if split.len() >= 4 { parse_int(split[3]) } else { default_bank };
                // osu 官方 wiki: Client/File_formats/osu_(file_format)#timing-points.
                // Explicit zero selects the beatmap default in stable.
                if stable && bank == 0 {
                    bank = default_bank;
                }
                let custom_bank = if split.len() >= 5 { parse_int(split[4]) } else { 0 };
                let volume = if split.len() >= 6 { parse_int(split[5]) } else { default_volume };
                let timing_change = split.len() < 7 || split[6].starts_with('1');
                // `LegacySampleBank.ToString()`: an undefined value keeps its number.
                let bank = match bank_name(bank) {
                    Some("none") => "normal".to_string(),
                    Some(name) => name.to_string(),
                    None => bank.to_string(),
                };
                // `SampleVolumeBindable` (0–100).
                let point = SamplePoint { time, bank, volume: volume.clamp(0, 100), custom_bank };
                match &mut pending {
                    Some((t, current, inherited)) if *t == time => {
                        // An inherited line replaces; the first uninherited one stays.
                        if !timing_change {
                            *current = point;
                            *inherited = true;
                        }
                    }
                    _ => {
                        if let Some((_, p, _)) = pending.take() {
                            points.push(p);
                        }
                        pending = Some((time, point, !timing_change));
                    }
                }
            }
            _ => {}
        }
    }
    if let Some((_, p, _)) = pending {
        points.push(p);
    }
    if stable && points.is_empty() {
        points.push(SamplePoint {
            time: 0.0, bank: bank_name(default_bank).filter(|s| *s != "none").unwrap_or("normal").into(),
            volume: default_volume.clamp(0, 100), custom_bank: 0,
        });
    }
    points
}

/// `SamplePointAt`: the point in effect, else the first one.
fn sample_point_at(points: &[SamplePoint], time: f64) -> Option<&SamplePoint> {
    let i = points.partition_point(|p| p.time <= time);
    if i == 0 { points.first() } else { points.get(i - 1) }
}

/// `SampleBankInfo` read from an object's `set:set:index:volume:file`.
#[derive(Default)]
struct BankInfo {
    filename: Option<String>,
    normal: Option<String>,
    additions: Option<String>,
    volume: i32,
    custom_bank: i32,
}

fn read_custom_sample_banks(raw: &str, info: &mut BankInfo) {
    if raw.is_empty() {
        return;
    }
    let split: Vec<&str> = raw.split(':').collect();
    let bank = |i: usize| {
        let value = split.get(i).map_or(0, |v| parse_int(v));
        // `Enum.IsDefined`, else Normal.
        bank_name(value).unwrap_or("normal")
    };
    let normal = Some(bank(0)).filter(|b| *b != "none");
    let additions = Some(bank(1)).filter(|b| *b != "none");
    info.normal = normal.map(str::to_string);
    info.additions = additions.or(normal).map(str::to_string);
    if let Some(v) = split.get(2) {
        info.custom_bank = parse_int(v);
    }
    if let Some(v) = split.get(3) {
        info.volume = parse_int(v).max(0);
    }
    info.filename = split.get(4).map(|v| v.to_string());
}

/// `convertSoundType`, then `LegacySampleControlPoint.ApplyTo`.
fn object_samples(hit_sound: i32, info: &BankInfo, point: Option<&SamplePoint>, stable: bool) -> Vec<HitSample> {
    // (name, bank, layered)
    let mut raw: Vec<(String, Option<String>, bool)> = Vec::new();
    let file = info.filename.as_ref().filter(|f| !f.is_empty());
    // osu 官方 wiki: Client/File_formats/osu_(file_format)#hitsounds.
    // Mania does not imply hitnormal under additions. A named keysound
    // replaces all additions in stable, while lazer retains them.
    if file.is_none() {
        let layered = hit_sound != 0 && hit_sound & 1 == 0;
        if !stable || !layered {
            raw.push(("hitnormal".into(), info.normal.clone(), layered));
        }
    }
    for (bit, name) in [(4, "hitfinish"), (2, "hitwhistle"), (8, "hitclap")] {
        if hit_sound & bit != 0 && (!stable || file.is_none()) {
            raw.push((name.into(), info.additions.clone(), false));
        }
    }
    let apply_volume = |volume: i32| if volume > 0 { volume } else { point.map_or(100, |p| p.volume) };
    let mut samples = Vec::new();
    if let Some(file) = file {
        // `FileHitSampleInfo` keeps its file, bank and custom bank 1.
        samples.push(HitSample {
            key: SampleKey { name: "hitnormal".into(), bank: "normal".into(), custom_bank: 1, layered: false, filename: Some(file.clone()) },
            volume: apply_volume(info.volume),
        });
    }
    samples.extend(raw.into_iter().map(|(name, bank, layered)| {
        let specified = bank.as_ref().is_some_and(|b| !b.is_empty());
        let (bank, custom_bank) = match point {
            // `SampleControlPoint.DEFAULT` sets the volume only.
            None => (bank.unwrap_or_else(|| "normal".into()), info.custom_bank),
            Some(p) => (
                if specified { bank.unwrap_or_default() } else { p.bank.clone() },
                if info.custom_bank > 0 { info.custom_bank } else { p.custom_bank },
            ),
        };
        HitSample { key: SampleKey { name, bank, custom_bank, layered, filename: None }, volume: apply_volume(info.volume) }
    }));
    samples
}

/// The samples of each note and hold of a mania chart, in chart order.
/// Sliders and spinners (never in mania-native charts) are left out.
/// `columns`: the played column of each chart column (`Replay::column_order`).
pub fn chart_samples(chart: &Beatmap, chart_text: &str, columns: &[usize]) -> Vec<ObjectSamples> {
    chart_samples_for(chart, chart_text, columns, false)
}

pub(crate) fn chart_samples_for(
    chart: &Beatmap, chart_text: &str, columns: &[usize], stable: bool,
) -> Vec<ObjectSamples> {
    let points = sample_points(chart_text, stable);
    chart.hit_objects.iter().filter_map(|obj| {
        let column = *columns.get(usize::from(chart.column_of(obj)))?;
        let start = f64::from(obj.time_ms);
        let mut info = BankInfo::default();
        let (end, hold) = match &obj.kind {
            ObjectKind::Circle { hit_sample_raw } => {
                read_custom_sample_banks(hit_sample_raw, &mut info);
                (start, false)
            }
            ObjectKind::Hold { end_ms, hit_sample_raw } => {
                read_custom_sample_banks(hit_sample_raw, &mut info);
                (f64::from(*end_ms).max(start), true)
            }
            _ => return None,
        };
        // `applySamples`: the point at the object's end.
        let point = sample_point_at(&points, end + CONTROL_POINT_LENIENCY);
        Some(ObjectSamples { column, start, end, hold, samples: object_samples(obj.hit_sound, &info, point, stable) })
    }).collect()
}

/// Every distinct sample key the objects use, sorted.
pub fn sample_keys(objects: &[ObjectSamples]) -> Vec<SampleKey> {
    let mut keys: Vec<SampleKey> = objects.iter().flat_map(|o| o.samples.iter().map(|s| s.key.clone())).collect();
    keys.sort();
    keys.dedup();
    keys
}

/// `CalculateSamplePlaybackBalance` at mania's `Column / TotalColumns`.
pub fn column_balance(column: usize, columns: usize, positional_level: f64) -> f64 {
    // Single-precision product, then `Math.Round(value, 2)` (to even).
    let position = column as f32 / columns.max(1) as f32;
    let value = f64::from(positional_level as f32 * 2.0 * (position - 0.5));
    (value * 100.0).round_ties_even() / 100.0
}

/// How the judge settled one object, for picking what presses play.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Settled {
    /// When a press hit it (a note, or a hold's head).
    pub hit_at: Option<f64>,
    /// When all its judgements were in (`AllJudged`).
    pub judged_at: Option<f64>,
}

/// One sample to play.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    /// Chart ms.
    pub time: f64,
    /// Index into the sound table.
    pub sound: usize,
    /// Linear gain before the channel balance.
    pub volume: f64,
    /// −1 (left) to 1 (right).
    pub balance: f64,
}

/// The samples hits and presses play: a press that hits an object plays
/// that object's samples (balanced by column); a press that judges
/// nothing plays `GameplaySampleTriggerSource`'s pick (centred). Misses
/// play nothing, nor does a native hold's tail.
/// `presses`: per column, the press times; `judged`: the press times
/// that produced a judgement (hit or miss) in that column.
pub fn hit_cues(
    objects: &[ObjectSamples], settled: &[Settled], presses: &[Vec<f64>], judged: &[Vec<f64>],
    miss_window: f64, positional_level: f64, mut sound_of: impl FnMut(&SampleKey) -> Option<usize>,
) -> Vec<Cue> {
    let columns = presses.len();
    let mut cues = Vec::new();
    let mut play = |time: f64, samples: &[HitSample], balance: f64| {
        for s in samples {
            if let Some(sound) = sound_of(&s.key) {
                cues.push(Cue { time, sound, volume: s.gain(), balance });
            }
        }
    };
    // In chart order, the first object not yet fully judged is the
    // first prefix whose latest settlement reaches the press. A long
    // hold can outlive a later tap. Presses themselves may run backwards.
    let mut by_column = vec![Vec::new(); columns];
    for (i, (o, s)) in objects.iter().zip(settled).enumerate() {
        if let Some(t) = s.hit_at {
            play(t, &o.samples, column_balance(o.column, columns, positional_level));
        }
        let Some(entries) = by_column.get_mut(o.column) else { continue };
        entries.push((i, s.judged_at.unwrap_or(f64::INFINITY)));
    }
    for (column, entries) in by_column.iter_mut().enumerate() {
        let Some(&(first, _)) = entries.first() else { continue };
        let last = entries.last().map(|&(i, _)| i);
        entries.sort_by(|a, b| objects[a.0].start.total_cmp(&objects[b.0].start));
        let mut latest = f64::NEG_INFINITY;
        for (_, end) in entries.iter_mut() {
            latest = latest.max(*end);
            *end = latest;
        }
        // Judgements can arrive out of order. Sort a private index only.
        let mut times = std::borrow::Cow::Borrowed(judged.get(column).map_or(&[][..], Vec::as_slice));
        if !times.is_sorted() {
            times.to_mut().sort_unstable_by(f64::total_cmp);
        }
        let mut most_valid: Option<usize> = None;
        for &t in &presses[column] {
            let next = times.partition_point(|&p| p - t <= -0.5);
            if times.get(next).is_some_and(|&p| (p - t).abs() < 0.5) {
                continue;
            }
            // `isAlreadyHit`: judged in an earlier frame.
            let done = |i: usize| settled[i].judged_at.is_some_and(|at| at < t);
            if most_valid.is_none_or(done) {
                let index = entries.partition_point(|&(_, latest)| latest < t);
                let candidate = entries.get(index).map(|&(i, _)| i);
                match candidate {
                    None => most_valid = last,
                    Some(c) if t >= objects[c].start - miss_window * 2.0 => most_valid = Some(c),
                    Some(_) => most_valid = most_valid.or(Some(first)),
                }
            }
            let Some(i) = most_valid else { continue };
            let o = &objects[i];
            // The earliest nested object still ahead: a hold's head, then
            // its (silent) tail; a judged or passed object plays its own.
            let samples: &[HitSample] = if !done(i) && o.hold && o.end > t && o.start <= t { &[] } else { &o.samples };
            play(t, samples, 0.0);
        }
    }
    cues.sort_by(|a, b| a.time.total_cmp(&b.time));
    cues
}

/// The sounds gameplay can play, resolved through the skin chain on the
/// native side.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundSpec {
    /// Sound files (keys into the scene's files), indexed below.
    pub files: Vec<String>,
    /// The sound each hit sample plays; a key left out plays nothing.
    pub hit: Vec<(SampleKey, usize)>,
    /// `Gameplay/nightcore-{hat,clap,kick,finish}`.
    pub nightcore: [Option<usize>; 4],
}

/// One sound to play, as the hosts mix it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioCue {
    /// Chart ms.
    pub time: f64,
    /// Index into the sound files.
    pub sound: usize,
    /// Left and right gain.
    pub gain: [f32; 2],
    /// Playback frequency (`SampleChannel.Frequency`).
    #[serde(default = "unit_rate")]
    pub rate: f32,
}

fn unit_rate() -> f32 {
    1.0
}

/// The gameplay samples of a session: the sound files and their cues.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GameplayAudio {
    pub sounds: Vec<String>,
    pub cues: Vec<AudioCue>,
}

/// Channel gains of a balanced stereo sample: the far side is turned
/// down linearly (BASS's `BASS_ATTRIB_PAN` on a stereo sample).
pub fn balance_gains(balance: f64) -> [f64; 2] {
    [(1.0 - balance).min(1.0), (1.0 + balance).min(1.0)]
}

/// `Gameplay/nightcore-*`, in the order of the spec's sound slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NightcoreSample {
    Hat = 0,
    Clap = 1,
    Kick = 2,
    Finish = 3,
}

pub const NIGHTCORE_NAMES: [&str; 4] =
    ["Gameplay/nightcore-hat", "Gameplay/nightcore-clap", "Gameplay/nightcore-kick", "Gameplay/nightcore-finish"];

/// `NightcoreBeatContainer` (half beats, 4-bar segments) on the gameplay
/// clock from `start` to `end`, with the skip's (click, land) seek. Beats
/// sound at their exact time (lazer plays them on the first frame past
/// it); the first update and a seek fire mid-beat, as lazer allows.
/// `play_hats`: `SliderTickRate` is a multiple of 2.
pub fn nightcore_cues(
    points: &ControlPoints, play_hats: bool, start: f64, end: f64, jump: Option<(f64, f64)>,
) -> Vec<(f64, NightcoreSample)> {
    const DIVISOR: f64 = 2.0;
    const MINIMUM_BEAT_LENGTH: f64 = 50.0;
    const BARS_PER_SEGMENT: i64 = 4;
    if points.timing.is_empty() {
        return Vec::new();
    }
    let timing_index = |t: f64| points.timing.partition_point(|p| p.time <= t).saturating_sub(1);
    let beat_length = |i: usize| {
        let mut length = points.timing.get(i).map_or(1000.0, |p| p.beat_length) / DIVISOR;
        while length < MINIMUM_BEAT_LENGTH {
            length *= 2.0;
        }
        length
    };
    // `BeatSyncedContainer.Update`'s index at `t` (C# truncation).
    let state = |t: f64| -> (usize, i64) {
        let i = timing_index(t);
        let p = points.timing[i];
        let mut index = ((t - p.time) / beat_length(i)) as i64 - i64::from(p.omit_first_bar_line);
        if t < p.time {
            index -= 1;
        }
        (i, index)
    };
    // Times at which the index can change: each segment's start and its
    // beat boundaries, plus the first update and the seek's landing.
    let mut times = vec![start];
    for (i, p) in points.timing.iter().enumerate() {
        let segment_end = points.timing.get(i + 1).map_or(end, |n| n.time).min(end);
        let length = beat_length(i);
        let first = if i == 0 { start } else { p.time };
        let mut m = ((first.max(start) - p.time) / length).ceil().max(0.0) as i64;
        if i > 0 && p.time >= start {
            times.push(p.time);
        }
        loop {
            let t = p.time + m as f64 * length;
            if t >= segment_end {
                break;
            }
            if t > start {
                times.push(t);
            }
            m += 1;
        }
    }
    if let Some((_, land)) = jump {
        times.push(land);
    }
    times.sort_by(f64::total_cmp);
    times.dedup();

    let mut cues = Vec::new();
    let mut last: Option<(usize, i64)> = None;
    let mut first_beat: Option<i64> = None;
    let mut last_played = -1;
    for t in times {
        if t >= end || jump.is_some_and(|(click, land)| t > click && t < land) {
            continue;
        }
        let (i, index) = state(t);
        if last == Some((i, index)) {
            continue;
        }
        last = Some((i, index));
        let point = points.timing[i];
        let segment = i64::from(point.numerator) * DIVISOR as i64 * BARS_PER_SEGMENT;
        if first_beat.is_none_or(|f| index < f) {
            first_beat = Some(if index < 0 { 0 } else { index / segment * segment });
        }
        if index < first_beat.unwrap_or(0) || index == last_played {
            continue;
        }
        last_played = index;
        let in_segment = index % segment;
        if in_segment == 0 && (index > 0 || !point.omit_first_bar_line) {
            cues.push((t, NightcoreSample::Finish));
        }
        let sample = match (point.numerator, in_segment % if point.numerator == 3 { 6 } else { 4 }) {
            (3, 0) | (4, 0) => Some(NightcoreSample::Kick),
            (3, 3) | (4, 2) => Some(NightcoreSample::Clap),
            (3 | 4, _) if play_hats => Some(NightcoreSample::Hat),
            _ => None,
        };
        cues.extend(sample.map(|s| (t, s)));
    }
    cues
}

/// `[Difficulty] SliderTickRate` (default 1, clamped 0.5–8) is a
/// multiple of 2 (`Precision.AlmostEquals(rate % 2, 0)`).
pub fn plays_hats(chart_text: &str) -> bool {
    let mut section = false;
    let mut rate = 1.0f64;
    for line in chart_text.lines() {
        let line = line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            section = line == "[Difficulty]";
            continue;
        }
        if let Some(("SliderTickRate", v)) = line.split_once(':').filter(|_| section).map(|(k, v)| (k.trim(), v)) {
            if let Ok(v) = v.trim().parse::<f64>() {
                rate = v;
            }
        }
    }
    (rate.clamp(0.5, 8.0) % 2.0).abs() <= 1e-7
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart(text: &str) -> Beatmap {
        Beatmap::parse(text).unwrap()
    }

    const HEAD: &str = "osu file format v14\n\n[General]\nMode: 3\nSampleSet: Soft\n\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\nSliderTickRate:2\n\n";

    #[test]
    fn samples_take_bank_volume_and_index_from_the_point_at_their_end() {
        let text = format!("{HEAD}[TimingPoints]\n0,500,4,1,0,60,1,0\n1000,-100,4,3,2,40,0,0\n1000,-100,4,2,0,30,0,0\n\n[HitObjects]\n\
            64,192,100,1,0,0:0:0:0:\n\
            192,192,900,128,2,1100:0:0:0:0:\n\
            320,192,1200,1,8,2:0:0:70:\n\
            448,192,1300,1,4,0:0:0:0:kick.wav\n");
        let objects = chart_samples(&chart(&text), &text, &[0, 1, 2, 3]);
        fn key(s: &HitSample) -> (&str, &str, i32, bool, i32) {
            (s.key.name.as_str(), s.key.bank.as_str(), s.key.custom_bank, s.key.layered, s.volume)
        }
        // Before the green line: the red line's normal bank, volume 60.
        assert_eq!(objects[0].samples.iter().map(key).collect::<Vec<_>>(), [("hitnormal", "normal", 0, false, 60)]);
        // A hold looks at its end (1100): the last green line at 1000 wins.
        assert_eq!(objects[1].column, 1);
        assert_eq!(objects[1].samples.iter().map(key).collect::<Vec<_>>(),
            [("hitnormal", "soft", 0, true, 30), ("hitwhistle", "soft", 0, false, 30)]);
        // Its own soft bank and volume beat the point; additions inherit it.
        assert_eq!(objects[2].samples.iter().map(key).collect::<Vec<_>>(),
            [("hitnormal", "soft", 0, true, 70), ("hitclap", "soft", 0, false, 70)]);
        // A file sample replaces hitnormal; additions still follow.
        assert_eq!(objects[3].samples[0].key.filename.as_deref(), Some("kick.wav"));
        assert_eq!(objects[3].samples[0].key.custom_bank, 1);
        assert_eq!(objects[3].samples[1].key.name, "hitfinish");
        assert_eq!(objects[3].samples[0].key.lookup_names()[..3], ["kick.wav", "kick", "Gameplay/normal-hitnormal"]);
        let indexed = SampleKey { name: "hitnormal".into(), bank: "drum".into(), custom_bank: 3, layered: false, filename: None };
        assert_eq!(indexed.lookup_names(), ["Gameplay/drum-hitnormal3", "Gameplay/drum-hitnormal", "Gameplay/hitnormal"]);
        assert_eq!(HitSample { key: indexed, volume: 2 }.gain(), 0.05);
    }

    #[test]
    fn stable_inherits_the_beatmap_bank_while_lazer_preserves_explicit_zero() {
        for point in ["", "0,500,4,0,0,100,1,0"] {
            let text = format!("{HEAD}[TimingPoints]\n{point}\n[HitObjects]\n64,192,100,1,0\n");
            let chart = chart(&text);
            let bank = |stable| chart_samples_for(&chart, &text, &[0, 1, 2, 3], stable)[0].samples[0].key.bank.clone();
            assert_eq!(bank(true), "soft");
            assert_eq!(bank(false), "normal");
        }
    }

    #[test]
    fn without_points_the_default_bank_stays_and_volume_is_full() {
        let text = format!("{HEAD}[TimingPoints]\n\n[HitObjects]\n64,192,100,1,0\n");
        let objects = chart_samples(&chart(&text), &text, &[3, 2, 1, 0]);
        assert_eq!(objects[0].column, 3);
        assert_eq!((objects[0].samples[0].key.bank.as_str(), objects[0].samples[0].volume), ("normal", 100));
    }

    #[test]
    fn balance_follows_column_over_total_columns() {
        assert_eq!(column_balance(0, 4, 0.2), -0.2);
        assert_eq!(column_balance(1, 4, 0.2), -0.1);
        assert_eq!(column_balance(3, 4, 0.2), 0.1);
        assert_eq!(column_balance(3, 7, 0.0), 0.0);
    }

    fn object(column: usize, start: f64, end: f64, name: &str) -> ObjectSamples {
        ObjectSamples {
            column, start, end, hold: end > start,
            samples: vec![HitSample { key: SampleKey { name: name.into(), bank: "normal".into(), custom_bank: 0, layered: false, filename: None }, volume: 50 }],
        }
    }

    #[test]
    fn presses_play_the_hit_object_or_the_trigger_source_pick() {
        let objects = [object(0, 1000.0, 1000.0, "a"), object(0, 2000.0, 2600.0, "b"), object(0, 5000.0, 5000.0, "c")];
        let settled = [
            Settled { hit_at: Some(1005.0), judged_at: Some(1005.0) },
            Settled { hit_at: None, judged_at: Some(2800.0) },
            Settled { hit_at: None, judged_at: Some(5200.0) },
        ];
        let sounds = |k: &SampleKey| Some(k.name.as_bytes()[0] as usize);
        let presses = [vec![1005.0, 1500.0, 2300.0, 3000.0, 4900.0], vec![]];
        let judged = [vec![1005.0], vec![]];
        let cues = hit_cues(&objects, &settled, &presses, &judged, 100.0, 0.2, &sounds);
        let got: Vec<_> = cues.iter().map(|c| (c.time, c.sound as u8 as char, c.balance)).collect();
        // The hit plays balanced; 1500: "b" is not close yet, so the
        // previous pick (the judged "a") plays; 2300: inside the unjudged
        // hold (its tail is silent); 3000: "c" not close, "b" (judged) plays
        // its own; 4900: "c" is within twice the miss window.
        assert_eq!(got, [(1005.0, 'a', -0.2), (1500.0, 'a', 0.0), (3000.0, 'b', 0.0), (4900.0, 'c', 0.0)]);
        assert_eq!(cues[0].volume, 0.5);
    }

    #[test]
    fn press_index_handles_unsorted_judgements_and_overlapping_end_times() {
        let objects = [
            object(0, 1000.0, 1500.0, "a"),
            object(0, 1200.0, 1200.0, "b"),
            object(0, 1700.0, 1700.0, "c"),
        ];
        let settled = [1500.0, 1200.0, 1800.0].map(|t| Settled { hit_at: None, judged_at: Some(t) });
        let presses = [vec![1200.0, 1400.0, 1500.0, 1699.5, 1700.0, 1700.5, 2100.0]];
        let judged = [vec![1700.0, 1200.0]];
        let sounds = |k: &SampleKey| Some(k.name.as_bytes()[0] as usize);
        let cues = hit_cues(&objects, &settled, &presses, &judged, 100.0, 0.2, &sounds);
        let got: Vec<_> = cues.iter().map(|c| (c.time, c.sound as u8 as char)).collect();
        assert_eq!(got, [(1500.0, 'a'), (1699.5, 'c'), (1700.5, 'c'), (2100.0, 'c')]);
        assert_eq!(judged[0], [1700.0, 1200.0]);
    }

    #[test]
    fn nightcore_plays_kick_clap_and_hats_on_half_beats() {
        let text = format!("{HEAD}[TimingPoints]\n1000,500,4,1,0,100,1,0\n\n[HitObjects]\n64,192,1000,1,0\n");
        let points = ControlPoints::from_chart(&chart(&text));
        assert!(plays_hats(&text));
        let cues = nightcore_cues(&points, true, -2000.0, 2600.0, None);
        use NightcoreSample::*;
        assert_eq!(cues, [
            (1000.0, Finish), (1000.0, Kick), (1250.0, Hat), (1500.0, Clap), (1750.0, Hat),
            (2000.0, Kick), (2250.0, Hat), (2500.0, Clap),
        ]);
        // A seek lands mid-beat and fires that beat at once.
        let skipped = nightcore_cues(&points, false, -2000.0, 2600.0, Some((1100.0, 2100.0)));
        assert_eq!(skipped, [(1000.0, Finish), (1000.0, Kick), (2100.0, Kick), (2500.0, Clap)]);
    }
}
