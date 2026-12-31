//! Embedded sample events and the storyboard timing lazer depends on, decoded without
//! drawing anything (decision D7: storyboards are not rendered): the earliest
//! event (play may start before zero for it), the latest (results wait
//! for it, behind the outro skip button), whether the storyboard must stay
//! present when fully dimmed, and whether it replaces the background
//! (which then dims to black).
//!
//! lazer 源码: osu.Game/Beatmaps/Formats/LegacyStoryboardDecoder.cs,
//! osu.Game/Storyboards/{Storyboard,StoryboardSprite,StoryboardVideo,
//! StoryboardSample,IStoryboardElement}.cs, osu.Game/Storyboards/Commands/
//! {StoryboardCommandGroup,StoryboardLoopingGroup}.cs,
//! osu.Game/Screens/Play/DimmableStoryboard.cs and
//! osu.Game/Beatmaps/WorkingBeatmapCache.cs.

use serde::{Deserialize, Serialize};

use super::beatmap::{
    clean_filename, is_video, lines, parse_coordinate, parse_double, parse_enum, parse_float, parse_int, Section,
    EVENT_TYPES,
};

/// What the gameplay screen reads from the storyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoryboardTimes {
    /// `Storyboard.EarliestEventTime` (videos excluded).
    pub earliest_event: Option<f64>,
    /// `Storyboard.LatestEventTime` (videos excluded).
    pub latest_event: Option<f64>,
    /// `DimmableStoryboard.storyboardMustAlwaysBePresent`: an Overlay
    /// layer element or a sample anywhere.
    pub always_present: bool,
    /// `Storyboard.ReplacesBackground && Storyboard.HasDrawable`, as
    /// `Player` binds `StoryboardReplacesBackground`.
    pub replaces_background: bool,
}

/// One alpha command: (start, end, start value, end value).
type Alpha = (f64, f64, f32, f32);

#[derive(Default)]
struct Group {
    start: f64,
    end: f64,
    has_commands: bool,
    alpha: Vec<Alpha>,
}

impl Group {
    fn new() -> Self {
        Group { start: f64::MAX, end: f64::MIN, ..Group::default() }
    }

    fn add(&mut self, start: f64, end: f64) {
        self.has_commands = true;
        self.start = self.start.min(start);
        self.end = self.end.max(end);
    }
}

enum Kind {
    Sprite { commands: Group, loops: Vec<(f64, Group)> },
    Video { offset: f64 },
    Sample { time: f64, volume: u8 },
}

struct Element {
    layer: String,
    path: String,
    kind: Kind,
}

impl Element {
    fn is_video(&self) -> bool {
        matches!(self.kind, Kind::Video { .. })
    }

    /// `IStoryboardElement.IsDrawable`.
    fn is_drawable(&self) -> bool {
        match &self.kind {
            Kind::Sprite { commands, loops } => commands.has_commands || loops.iter().any(|(_, l)| l.has_commands),
            Kind::Video { .. } | Kind::Sample { .. } => true,
        }
    }

    /// `StartTime`: for sprites, the first time an alpha command makes it
    /// visible when the first alpha starts at 0, else the earliest command.
    fn start_time(&self) -> f64 {
        let (commands, loops) = match &self.kind {
            Kind::Sprite { commands, loops } => (commands, loops),
            Kind::Video { offset } => return *offset,
            Kind::Sample { time, .. } => return *time,
        };
        let visible = |c: &Alpha| c.2 > 0.0 || c.3 > 0.0;
        let mut alphas: Vec<Alpha> = Vec::new();
        let mut take = |list: &[Alpha]| {
            for c in list {
                alphas.push(*c);
                if visible(c) {
                    break;
                }
            }
        };
        take(&commands.alpha);
        for (_, l) in loops {
            take(&l.alpha);
        }
        // `MinBy` keeps the first of equal keys.
        let min_by = |items: &mut dyn Iterator<Item = Alpha>| {
            items.fold(None, |best: Option<Alpha>, c| match best {
                Some(b) if b.0 <= c.0 => Some(b),
                _ => Some(c),
            })
        };
        if let Some(first) = min_by(&mut alphas.iter().copied()) {
            let real = min_by(&mut alphas.iter().copied().filter(visible));
            if let (true, Some(real)) = (first.2 == 0.0, real) {
                return real.0;
            }
        }
        loops.iter().fold(commands.start, |t, (_, l)| t.min(l.start))
    }

    /// `GetEndTime`: a sprite's latest command end, its loops' first pass
    /// included (`StoryboardSprite.EndTime`); a sample's start.
    fn end_time(&self) -> f64 {
        match &self.kind {
            Kind::Sprite { commands, loops } => loops.iter().fold(commands.end, |t, (_, l)| t.max(l.end)),
            Kind::Video { offset } => *offset,
            Kind::Sample { time, .. } => *time,
        }
    }
}

/// `StoryboardCommandGroup` keeps each list in a `SortedList` (start, end).
fn sort_alpha(group: &mut Group) {
    group.alpha.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
}

#[derive(Clone, Copy)]
enum Target {
    Commands,
    Loop,
    Trigger,
}

/// `LegacyStoryboardDecoder`; one instance reads the `.osu` and then the
/// `.osb`, so variables and the current sprite carry over.
#[derive(Default)]
struct Decoder {
    samples_only: bool,
    elements: Vec<Element>,
    sprite: Option<usize>,
    target: Option<TargetSlot>,
    variables: Vec<(String, String)>,
}

#[derive(Clone, Copy)]
struct TargetSlot(usize, Target);

impl Decoder {
    fn parse_stream(&mut self, text: &str) {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for (section, line) in lines(text) {
            match section {
                Section::Events => self.event(line),
                Section::Variables => {
                    // `SplitKeyVal(line, '=', false)`: untrimmed.
                    let (key, value) = line.split_once('=').unwrap_or((line, ""));
                    match self.variables.iter_mut().find(|(k, _)| k == key) {
                        Some(slot) => slot.1 = value.to_string(),
                        None => self.variables.push((key.to_string(), value.to_string())),
                    }
                }
                _ => {}
            }
        }
    }

    /// `handleEvents`; a line that throws keeps the state set before the
    /// throw (each `?` below is such a throw).
    fn event(&mut self, line: &str) {
        if self.samples_only && line.starts_with([' ', '_']) {
            return;
        }
        let mut line = line.to_string();
        if line.contains('$') {
            for (key, value) in &self.variables {
                line = line.replace(key.as_str(), value);
            }
        }
        let depth = line.chars().take_while(|&c| c == ' ' || c == '_').count();
        if depth == 0 {
            self.sprite = None;
            let _ = self.element(&line);
        } else if !self.samples_only {
            let split: Vec<&str> = line[depth..].split(',').collect();
            if depth < 2 {
                self.target = self.sprite.map(|i| TargetSlot(i, Target::Commands));
            }
            let _ = self.command(&split);
        }
    }

    fn element(&mut self, line: &str) -> Option<()> {
        let kind = parse_enum(line.split(',').next()?, &EVENT_TYPES)?;
        if self.samples_only && kind != 5 {
            return None;
        }
        // Leave a sample's quoted path intact even when it contains commas.
        let split: Vec<_> = line.splitn(if kind == 5 { 4 } else { usize::MAX }, ',').collect();
        let field = |i: usize| split.get(i).copied();
        let layer = |value: &str| -> Option<String> {
            const LAYERS: [&str; 6] = ["Background", "Fail", "Pass", "Foreground", "Overlay", "Video"];
            // `Enum.Parse<LegacyStoryLayer>(value).ToString()`.
            let v = parse_enum(value, &LAYERS)?;
            Some(LAYERS.get(v as usize).map_or_else(|| v.to_string(), |s| s.to_string()))
        };
        let origin = |value: &str| -> Option<()> {
            const ORIGINS: [&str; 10] = [
                "TopLeft", "Centre", "CentreLeft", "TopRight", "BottomCentre", "TopCentre", "Custom", "CentreRight",
                "BottomLeft", "BottomRight",
            ];
            parse_enum(value, &ORIGINS).map(|_| ())
        };
        match kind {
            1 => {
                let offset = f64::from(parse_int(field(1)?)?);
                let path = clean_filename(field(2)?);
                if is_video(&path) {
                    self.push(Element { layer: "Video".into(), path, kind: Kind::Video { offset } });
                }
            }
            4 | 6 => {
                let layer = layer(field(1)?)?;
                origin(field(2)?)?;
                let path = clean_filename(field(3)?);
                parse_coordinate(field(4)?)?;
                parse_coordinate(field(5)?)?;
                if kind == 6 {
                    parse_int(field(6)?)?;
                    parse_double(field(7)?)?;
                    if let Some(loop_type) = field(8) {
                        parse_enum(loop_type, &["LoopForever", "LoopOnce"])?;
                    }
                }
                let kind = Kind::Sprite { commands: Group::new(), loops: Vec::new() };
                self.push(Element { layer, path, kind });
            }
            5 => {
                let time = parse_double(field(1)?)?;
                let layer = layer(field(2)?)?;
                let (path, volume) = sample_file(field(3)?)?;
                let path = if self.samples_only { path.to_string() } else { clean_filename(path) };
                self.elements.push(Element { layer, path, kind: Kind::Sample { time, volume } });
            }
            _ => {}
        }
        Some(())
    }

    fn push(&mut self, element: Element) {
        self.elements.push(element);
        self.sprite = Some(self.elements.len() - 1);
    }

    fn command(&mut self, split: &[&str]) -> Option<()> {
        let field = |i: usize| split.get(i).copied();
        match split[0] {
            "T" => {
                field(1)?;
                if let Some(v) = field(2) {
                    parse_double(v)?;
                }
                if let Some(v) = field(3) {
                    parse_double(v)?;
                }
                if let Some(v) = field(4) {
                    parse_int(v)?;
                }
                self.target = self.sprite.map(|i| TargetSlot(i, Target::Trigger));
            }
            "L" => {
                let start = parse_double(field(1)?)?;
                parse_int(field(2)?)?;
                self.target = None;
                let i = self.sprite?;
                let Kind::Sprite { loops, .. } = &mut self.elements[i].kind else { return None };
                loops.push((start, Group::new()));
                self.target = Some(TargetSlot(i, Target::Loop));
            }
            kind => {
                field(3)?;
                let end_field = if field(3)?.is_empty() { field(2)? } else { field(3)? };
                parse_int(field(1)?)?;
                let start = parse_double(field(2)?)?;
                let end = parse_double(end_field)?;
                let floats = |from: usize, needed: usize| -> Option<Vec<f32>> {
                    (from..from + needed).map(|i| parse_float(field(i)?)).collect()
                };
                let optional = |i: usize| -> Option<Option<f32>> {
                    field(i).map(parse_float).map_or(Some(None), |v| v.map(Some))
                };
                let mut alpha = None;
                // Each type parses its values before adding the command.
                let adds = match kind {
                    "F" => {
                        let s = floats(4, 1)?[0];
                        alpha = Some((s, optional(5)?.unwrap_or(s)));
                        1
                    }
                    "S" | "R" | "MX" | "MY" => {
                        floats(4, 1)?;
                        optional(5)?;
                        1
                    }
                    "V" | "M" => {
                        floats(4, 2)?;
                        optional(6)?;
                        optional(7)?;
                        if kind == "M" { 2 } else { 1 }
                    }
                    "C" => {
                        floats(4, 3)?;
                        for i in 7..10 {
                            optional(i)?;
                        }
                        1
                    }
                    "P" => match field(4)? {
                        "A" | "H" | "V" => 1,
                        _ => 0,
                    },
                    _ => return None,
                };
                let Some(TargetSlot(i, target)) = self.target else { return Some(()) };
                let Kind::Sprite { commands, loops } = &mut self.elements[i].kind else { return Some(()) };
                let group = match target {
                    Target::Commands => commands,
                    Target::Loop => match loops.last_mut() {
                        Some((loop_start, group)) => {
                            // Looping commands are offset by the loop's start.
                            let (s, e) = (*loop_start + start, *loop_start + end);
                            for _ in 0..adds {
                                group.add(s, e);
                            }
                            if let Some((from, to)) = alpha {
                                group.alpha.push((s, e, from, to));
                                sort_alpha(group);
                            }
                            return Some(());
                        }
                        None => return Some(()),
                    },
                    Target::Trigger => return Some(()),
                };
                for _ in 0..adds {
                    group.add(start, end);
                }
                if let Some((from, to)) = alpha {
                    group.alpha.push((start, end, from, to));
                    sort_alpha(group);
                }
            }
        }
        Some(())
    }
}

/// LegacyStoryboardDecoder.handleEvents defaults missing volume to 100,
/// then truncates it to an integer. Explicit zero is silent.
fn sample_file(raw: &str) -> Option<(&str, u8)> {
    let raw = raw.trim();
    let (path, rest) = if let Some(quoted) = raw.strip_prefix('"') {
        quoted.split_once('"')?
    } else {
        raw.split_at(raw.find(',').unwrap_or(raw.len()))
    };
    if path.trim().is_empty() || path.contains('"') {
        return None;
    }
    let volume = match rest.trim() {
        "" | "," => 100,
        rest => parse_float(rest.strip_prefix(',')?)?.clamp(0.0, 100.0) as u8,
    };
    Some((path, volume))
}

/// The chart's own samples, in file order. lazer 源码:
/// osu.Game/Storyboards/Storyboard.cs and Drawables/DrawableStoryboard.cs
/// select Fail below half health, Pass otherwise. Use the session's HP
/// history as the approximation in both styles.
pub(crate) fn embedded_samples(chart: &str, hp: impl Fn(f64) -> f64) -> impl Iterator<Item = (f64, String, f32)> {
    let mut decoder = Decoder { samples_only: true, ..Decoder::default() };
    decoder.parse_stream(chart);
    decoder.elements.into_iter().filter_map(move |e| {
        let Kind::Sample { time, volume } = e.kind else { return None };
        let enabled = match e.layer.as_str() {
            "Fail" => hp(time) < 0.5,
            "Pass" => hp(time) >= 0.5,
            _ => true,
        };
        enabled.then_some((time, e.path, f32::from(volume) / 100.0))
    })
}

/// `getMainStoryboardFilename`: `Artist - Title (Creator).osb` (the audio
/// file's stem when the artist is empty), invalid file name characters
/// removed (`GetValidFilename`).
pub fn main_storyboard_filename(artist: &str, title: &str, creator: &str, audio_file: &str) -> String {
    let base = if artist.is_empty() {
        let name = audio_file.rsplit(['/', '\\']).next().unwrap_or(audio_file);
        name.rfind('.').map_or(name, |i| &name[..i]).to_string()
    } else {
        format!("{artist} - {title}")
    };
    let creator = if creator.is_empty() { String::new() } else { format!(" ({creator})") };
    format!("{base}{creator}.osb")
        .chars()
        .filter(|&c| !matches!(c, '"' | '<' | '>' | '|' | '\0'..='\u{1f}' | ':' | '*' | '?' | '\\' | '/'))
        .collect()
}

impl StoryboardTimes {
    /// Decodes the chart's own events, then the set's main `.osb`.
    /// `background` is the chart's `BackgroundFile`.
    pub fn decode(chart: &str, osb: Option<&str>, background: &str) -> Self {
        let mut decoder = Decoder::default();
        decoder.parse_stream(chart);
        if let Some(osb) = osb {
            decoder.parse_stream(osb);
        }
        let elements = &decoder.elements;
        let earliest_event = elements
            .iter()
            .filter(|e| !e.is_video())
            .map(Element::start_time)
            .fold(None, |best: Option<f64>, t| Some(best.map_or(t, |b| b.min(t))));
        // `MaxBy` keeps the first of equal keys; only the value is read.
        let latest_event = elements
            .iter()
            .filter(|e| !e.is_video())
            .map(Element::end_time)
            .fold(None, |best: Option<f64>, t| Some(best.map_or(t, |b| b.max(t))));
        let always_present = elements.iter().any(|e| e.layer == "Overlay" || matches!(e.kind, Kind::Sample { .. }));
        let has_drawable = elements.iter().any(Element::is_drawable);
        // `OrdinalIgnoreCase` against the lower-cased background path.
        let background = background.to_lowercase().to_uppercase();
        let replaces = !background.is_empty()
            && elements.iter().any(|e| e.layer == "Background" && e.path.to_uppercase() == background);
        StoryboardTimes { earliest_event, latest_event, always_present, replaces_background: replaces && has_drawable }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_accept_quoted_commas_and_filter_only_the_inactive_layer() {
        let chart = r#"[Events]
Sample,-100,Background,"a,b.ogg",42.8
5,0,1,fail.wav
Sample,0,Pass,pass.wav
5,1,Fail,fail.wav
Sample,1,2,pass.wav
5,2,3,plain.wav,0
Sample,3,Overlay,"loud.mp3",120
Sample,4,0,"",80
Sample,5,0,"bad.wav,60
Sample,6,0,"bad.wav"extra,50
Sample,7,0,"bad.wav",NaN
Sample,NaN,0,bad.wav
Sample,9,0,missing.wav,invalid
// Sample,10,0,comment.wav
[HitObjects]
Sample,11,0,other.wav
"#;
        let events = embedded_samples(chart, |t| if t == 0.0 { 0.5 } else { 0.49 }).collect::<Vec<_>>();
        assert_eq!(events, [
            (-100.0, "a,b.ogg".into(), 0.42),
            (0.0, "pass.wav".into(), 1.0),
            (1.0, "fail.wav".into(), 1.0),
            (2.0, "plain.wav".into(), 0.0),
            (3.0, "loud.mp3".into(), 1.0),
        ]);
    }

    #[test]
    fn sprite_start_skips_leading_invisible_alpha() {
        let osb = "[Events]\nSprite,Foreground,Centre,\"a.png\",320,240\n F,0,-8000,-7000,0,0\n F,0,-3000,-2000,0,1\n M,0,-9000,-9000,0,0\n";
        let sb = StoryboardTimes::decode("", Some(osb), "bg.jpg");
        assert_eq!(sb.earliest_event, Some(-3000.0));
        assert!(!sb.replaces_background);
    }

    #[test]
    fn loops_offset_commands_and_samples_count() {
        let osb = "[Variables]\n$t=-4000\n[Events]\nSprite,Background,Centre,\"BG.jpg\",320,240\n L,$t,2\n  F,0,500,1000,1\n5,-6000,0,\"hit.wav\"\nVideo,-9000,\"v.mp4\"\n";
        let sb = StoryboardTimes::decode("", Some(osb), "bg.jpg");
        assert_eq!(sb.earliest_event, Some(-6000.0));
        assert!(sb.replaces_background);
        // The loop's end counts its first pass only (−3500..−3000).
        assert_eq!(sb.latest_event, Some(-3000.0));
        assert!(sb.always_present);
    }

    #[test]
    fn latest_event_takes_the_last_command_end() {
        let osb = "[Events]
Sprite,Foreground,Centre,\"a.png\",320,240
 F,0,1000,5000,1
 L,2000,3
  M,0,0,4000,0,0,1,1
Sprite,Overlay,Centre,\"b.png\",320,240
";
        let sb = StoryboardTimes::decode("", Some(osb), "bg.jpg");
        assert_eq!(sb.latest_event, Some(6000.0));
        assert!(sb.always_present);
        let plain = StoryboardTimes::decode("", Some("[Events]
Sprite,Foreground,Centre,\"a.png\",320,240
 F,0,1000,5000,1
"), "bg.jpg");
        assert_eq!(plain.latest_event, Some(5000.0));
        assert!(!plain.always_present);
    }

    #[test]
    fn trigger_commands_do_not_make_a_sprite_drawable() {
        let osb = "[Events]\nSprite,Background,Centre,\"bg.jpg\",320,240\n T,HitSound\n  F,0,0,100,1\n";
        let sb = StoryboardTimes::decode("", Some(osb), "bg.jpg");
        assert_eq!(sb.earliest_event, Some(f64::MAX));
        assert!(!sb.replaces_background);
    }

    #[test]
    fn storyboard_filename_drops_invalid_characters() {
        assert_eq!(main_storyboard_filename("A", "B: C?", "me", "x.mp3"), "A - B C (me).osb");
        assert_eq!(main_storyboard_filename("", "T", "", "dir/song.ogg"), "song.osb");
    }
}
