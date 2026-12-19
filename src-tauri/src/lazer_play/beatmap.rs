//! The parts of lazer's `.osu` decoding that the gameplay overlays read:
//! breaks, the background file, `AudioLeadIn` and `LetterboxInBreaks`
//! (lazer 源码: osu.Game/Beatmaps/Formats/LegacyDecoder.cs,
//! osu.Game/Beatmaps/Formats/LegacyBeatmapDecoder.cs,
//! osu.Game/Beatmaps/Formats/Parsing.cs).
//!
//! Lazer moves every time of a format v4 or older chart 24 ms later
//! (`EARLY_VERSION_TIMING_OFFSET`, objects and timing points included).
//! The project's chart timeline does not apply that shift, so breaks stay
//! in file time and keep their place relative to the notes.

/// `LegacyDecoder.Section`, plus the undefined values a numeric header
/// such as `[42]` parses into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    General,
    Editor,
    Metadata,
    Difficulty,
    Events,
    TimingPoints,
    Colours,
    HitObjects,
    Variables,
    Fonts,
    CatchTheBeat,
    Mania,
    Undefined,
}

const SECTIONS: [(&str, Section); 12] = [
    ("General", Section::General),
    ("Editor", Section::Editor),
    ("Metadata", Section::Metadata),
    ("Difficulty", Section::Difficulty),
    ("Events", Section::Events),
    ("TimingPoints", Section::TimingPoints),
    ("Colours", Section::Colours),
    ("HitObjects", Section::HitObjects),
    ("Variables", Section::Variables),
    ("Fonts", Section::Fonts),
    ("CatchTheBeat", Section::CatchTheBeat),
    ("Mania", Section::Mania),
];

/// `Enum.TryParse`: a case-sensitive member name or any integer, white
/// space around it ignored. `None` when neither.
pub(crate) fn parse_enum(value: &str, names: &[&str]) -> Option<i64> {
    let value = value.trim();
    if let Some(i) = names.iter().position(|name| *name == value) {
        return Some(i as i64);
    }
    value.parse::<i64>().ok()
}

fn parse_section(name: &str) -> Section {
    let names: Vec<&str> = SECTIONS.iter().map(|(n, _)| *n).collect();
    match parse_enum(name, &names) {
        Some(i) => SECTIONS.get(i as usize).map_or(Section::Undefined, |(_, s)| *s),
        // A failed `TryParse` leaves its out value at the default member.
        None => Section::General,
    }
}

/// The lines `LegacyDecoder.ParseStreamInto` hands to `ParseLine`, each with
/// the section it belongs to: blank and `//` lines skipped, comments
/// stripped outside `[Metadata]`, trailing white space trimmed, headers
/// consumed. A stream starts in `[General]`.
pub(crate) fn lines(text: &str) -> impl Iterator<Item = (Section, &str)> {
    let mut section = Section::General;
    text.lines().filter_map(move |line| {
        if line.trim().is_empty() || line.trim_start().starts_with("//") {
            return None;
        }
        let line = match line.find("//") {
            Some(i) if i > 0 && section != Section::Metadata => &line[..i],
            _ => line,
        };
        let line = line.trim_end();
        if line.starts_with('[') && line.ends_with(']') && line.len() >= 2 {
            section = parse_section(&line[1..line.len() - 1]);
            return None;
        }
        Some((section, line))
    })
}

/// `Parsing.MAX_PARSE_VALUE`.
const MAX_PARSE_VALUE: f64 = i32::MAX as f64;

/// `Parsing.ParseDouble`: invariant-culture number within ±int.MaxValue,
/// NaN rejected.
pub(crate) fn parse_double(value: &str) -> Option<f64> {
    let v: f64 = value.trim().parse().ok()?;
    (v.abs() <= MAX_PARSE_VALUE).then_some(v)
}

/// `Parsing.ParseFloat`, with its default limit (`(float)int.MaxValue`).
pub(crate) fn parse_float(value: &str) -> Option<f32> {
    let v: f32 = value.trim().parse().ok()?;
    (v.abs() <= MAX_PARSE_VALUE as f32).then_some(v)
}

/// `Parsing.ParseFloat(value, MAX_COORDINATE_VALUE)`.
pub(crate) fn parse_coordinate(value: &str) -> Option<f32> {
    let v: f32 = value.trim().parse().ok()?;
    (v.abs() <= 131_072.0).then_some(v)
}

/// `Parsing.ParseInt`.
pub(crate) fn parse_int(value: &str) -> Option<i32> {
    value.trim().parse().ok()
}

/// `LegacyDecoder.SplitKeyVal(line, ':')`, both sides trimmed.
pub(crate) fn split_key_value(line: &str, separator: char) -> (&str, &str) {
    match line.split_once(separator) {
        Some((key, value)) => (key.trim(), value.trim()),
        None => (line.trim(), ""),
    }
}

/// `LegacyDecoder.CleanFilename`: `\\` → `\`, quotes trimmed, then
/// `ToStandardisedPath` (`\` → `/`).
pub(crate) fn clean_filename(path: &str) -> String {
    path.replace("\\\\", "\\").trim_matches('"').replace('\\', "/")
}

/// `SupportedExtensions.VIDEO_EXTENSIONS`.
pub(crate) const VIDEO_EXTENSIONS: [&str; 7] = [".mp4", ".mov", ".avi", ".flv", ".mpg", ".wmv", ".m4v"];

/// `Path.GetExtension(path).ToLowerInvariant()` checked against the video
/// extensions.
pub(crate) fn is_video(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let ext = name.rfind('.').map_or("", |i| &name[i..]);
    VIDEO_EXTENSIONS.contains(&ext.to_lowercase().as_str())
}

/// `LegacyEventType` member names, by value.
pub(crate) const EVENT_TYPES: [&str; 7] = ["Background", "Video", "Break", "Colour", "Sprite", "Sample", "Animation"];

/// lazer 源码: osu.Game/Beatmaps/Timing/BreakPeriod.cs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BreakPeriod {
    pub start: f64,
    pub end: f64,
}

/// `BreakPeriod.MIN_BREAK_DURATION`.
pub const MIN_BREAK_DURATION: f64 = 650.0;
/// `BreakOverlay.BREAK_FADE_DURATION`.
pub const BREAK_FADE_DURATION: f64 = MIN_BREAK_DURATION / 2.0;

impl BreakPeriod {
    pub fn duration(&self) -> f64 {
        self.end - self.start
    }

    /// `HasEffect`.
    pub fn has_effect(&self) -> bool {
        self.duration() >= MIN_BREAK_DURATION
    }
}

/// What the overlays read from a chart, decoded as lazer does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChartInfo {
    /// `Beatmap.Breaks`: a `SortedList` (by start, then end).
    pub breaks: Vec<BreakPeriod>,
    /// `BeatmapMetadata.BackgroundFile` (empty when unset).
    pub background: String,
    pub audio_lead_in: i32,
    pub letterbox_in_breaks: bool,
}

impl ChartInfo {
    /// `LegacyBeatmapDecoder.handleGeneral` and `handleEvent`; a line that
    /// throws there leaves earlier values in place.
    pub fn parse(text: &str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut info = ChartInfo::default();
        for (section, line) in lines(text) {
            match section {
                Section::General => {
                    let (key, value) = split_key_value(line, ':');
                    match key {
                        "AudioLeadIn" => {
                            if let Some(v) = parse_int(value) {
                                info.audio_lead_in = v;
                            }
                        }
                        "LetterboxInBreaks" => {
                            if let Some(v) = parse_int(value) {
                                info.letterbox_in_breaks = v == 1;
                            }
                        }
                        _ => {}
                    }
                }
                Section::Events => info.event(line),
                _ => {}
            }
        }
        info.breaks.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.end.total_cmp(&b.end)));
        info
    }

    fn event(&mut self, line: &str) {
        let split: Vec<&str> = line.split(',').collect();
        match parse_enum(split[0], &EVENT_TYPES) {
            // Sprite: the first one stands in for a missing background.
            Some(4) => {
                if self.background.is_empty() {
                    if let Some(path) = split.get(3) {
                        self.background = clean_filename(path);
                    }
                }
            }
            // Video: an image under the video type is the background.
            Some(1) => {
                if let Some(path) = split.get(2) {
                    let filename = clean_filename(path);
                    if !is_video(&filename) {
                        self.background = filename;
                    }
                }
            }
            Some(0) => {
                if let Some(path) = split.get(2) {
                    self.background = clean_filename(path);
                }
            }
            Some(2) => {
                let (Some(start), Some(end)) = (split.get(1).and_then(|v| parse_double(v)), split.get(2)) else { return };
                let Some(end) = parse_double(end) else { return };
                self.breaks.push(BreakPeriod { start, end: start.max(end) });
            }
            _ => {}
        }
    }
}

/// lazer 源码: osu.Game/Screens/Play/BreakTracker.cs and
/// osu.Game/Utils/PeriodTracker.cs. Runs on the frame-stable (chart) clock.
#[derive(Clone, Debug, PartialEq)]
pub struct BreakTracker {
    /// `Period(start, end − BREAK_FADE_DURATION)` of each break with an
    /// effect, ordered by start.
    periods: Vec<(f64, f64)>,
    gameplay_start: f64,
}

impl BreakTracker {
    pub fn new(breaks: &[BreakPeriod], gameplay_start: f64) -> Self {
        let mut periods: Vec<(f64, f64)> = breaks
            .iter()
            .filter(|b| b.has_effect())
            .map(|b| (b.start, b.end - BREAK_FADE_DURATION))
            .collect();
        periods.sort_by(|a, b| a.0.total_cmp(&b.0));
        BreakTracker { periods, gameplay_start }
    }

    pub fn periods(&self) -> &[(f64, f64)] {
        &self.periods
    }

    /// `CurrentPeriod`. `PeriodTracker` walks from the previous frame's
    /// index; playing forward from the start, it reaches the first period
    /// that has not ended yet (the same answer for non-overlapping breaks).
    pub fn current(&self, time: f64) -> Option<(f64, f64)> {
        let mut i = 0;
        while i + 1 < self.periods.len() && time > self.periods[i].1 {
            i += 1;
        }
        let &(start, end) = self.periods.get(i)?;
        (time >= start && time <= end).then_some((start, end))
    }

    /// `IsBreakTime`: in a break, before gameplay starts, or once the
    /// score has completed (all judgements applied, at `completed`).
    pub fn is_break_time(&self, time: f64, completed: Option<f64>) -> bool {
        self.current(time).is_some() || time < self.gameplay_start || completed.is_some_and(|c| time >= c)
    }

    /// The chart times at which `IsBreakTime` flips, with its new value,
    /// up to `until` (`initial` is its value at the start of play).
    pub fn changes(&self, play_start: f64, until: f64, completed: Option<f64>) -> (bool, Vec<(f64, bool)>) {
        let mut times: Vec<f64> = vec![self.gameplay_start];
        for &(start, end) in &self.periods {
            times.push(start);
            // `IsInAny` is inclusive: the break ends just after `end`.
            times.push(next_up(end));
        }
        if let Some(c) = completed {
            times.push(c);
        }
        times.retain(|&t| t > play_start && t <= until);
        times.sort_by(f64::total_cmp);
        times.dedup();
        let initial = self.is_break_time(play_start, completed);
        let mut state = initial;
        let mut out = Vec::new();
        for t in times {
            let now = self.is_break_time(t, completed);
            if now != state {
                out.push((t, now));
                state = now;
            }
        }
        (initial, out)
    }

    /// `Player.updateGameplayState` without a replay loaded: the local
    /// user is playing (`LocalUserPlaying`) whenever it is not break time,
    /// which also covers before gameplay starts and after completion.
    /// Its value at `play_start` and the chart times it flips up to
    /// `until`, as [`Self::changes`].
    pub fn playing_changes(&self, play_start: f64, until: f64, completed: Option<f64>) -> (bool, Vec<(f64, bool)>) {
        let (initial, changes) = self.changes(play_start, until, completed);
        (!initial, changes.into_iter().map(|(time, break_time)| (time, !break_time)).collect())
    }
}

/// The smallest double above `x` (finite inputs).
fn next_up(x: f64) -> f64 {
    if x.is_nan() || x == f64::INFINITY {
        return x;
    }
    if x == 0.0 {
        return f64::from_bits(1);
    }
    let bits = x.to_bits();
    f64::from_bits(if x > 0.0 { bits + 1 } else { bits - 1 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_follow_enum_try_parse() {
        let text = "osu file format v14\n[General]\nAudioLeadIn: 500 // note\n[events]\n2,0,9000\n[Events]\n  // skipped\n2,1000,500\nBreak,4000,6000\n[4]\n2,7000,8000\n";
        let info = ChartInfo::parse(text);
        assert_eq!(info.audio_lead_in, 500);
        // `[events]` fails TryParse and falls back to [General]; `[4]` is Events.
        assert_eq!(info.breaks, vec![
            BreakPeriod { start: 1000.0, end: 1000.0 },
            BreakPeriod { start: 4000.0, end: 6000.0 },
            BreakPeriod { start: 7000.0, end: 8000.0 },
        ]);
    }

    #[test]
    fn background_follows_the_decoder_order() {
        let info = ChartInfo::parse("[Events]\nSprite,Background,Centre,\"sb.png\",320,240\nVideo,0,\"bg.JPG\"\n");
        assert_eq!(info.background, "bg.JPG");
        let info = ChartInfo::parse("[Events]\n0,0,\"a\\\\b.jpg\",0,0\nSprite,Background,Centre,\"sb.png\",320,240\nVideo,0,\"v.avi\"\n");
        assert_eq!(info.background, "a/b.jpg");
    }

    #[test]
    fn short_breaks_have_no_effect_and_periods_end_early() {
        let breaks = [
            BreakPeriod { start: 1000.0, end: 1649.0 },
            BreakPeriod { start: 5000.0, end: 9000.0 },
        ];
        let tracker = BreakTracker::new(&breaks, 3000.0);
        assert_eq!(tracker.periods(), &[(5000.0, 8675.0)]);
        assert!(tracker.is_break_time(2999.0, None));
        assert!(!tracker.is_break_time(4999.0, None));
        assert!(tracker.is_break_time(8675.0, None));
        assert!(!tracker.is_break_time(8676.0, None));
        assert!(tracker.is_break_time(20_000.0, Some(20_000.0)));
        let (initial, changes) = tracker.changes(0.0, 30_000.0, Some(20_000.0));
        assert!(initial);
        assert_eq!(changes.iter().map(|&(_, b)| b).collect::<Vec<_>>(), [false, true, false, true]);
        assert_eq!(changes[0].0, 3000.0);
        assert_eq!(changes[1].0, 5000.0);
        // A local play: playing between gameplay start, the break and completion.
        let (playing, flips) = tracker.playing_changes(0.0, 30_000.0, Some(20_000.0));
        assert!(!playing);
        assert_eq!(flips.iter().map(|&(_, b)| b).collect::<Vec<_>>(), [true, false, true, false]);
        assert_eq!(flips[0].0, 3000.0);
        assert_eq!(flips[3].0, 20_000.0);
    }
}
