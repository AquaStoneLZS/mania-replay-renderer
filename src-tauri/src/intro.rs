//! Deterministic song-selection actions and audition timing.

use crate::gpu::songselect_draw::c;

pub const ACTION_END_MS: f32 = c::CONFIRM_MS - 350.0;
pub const MAX_ACTIONS: usize = 256;

pub(crate) fn play_start(first_hit_ms: f32, audio_lead_in_ms: u32) -> f32 {
    (first_hit_ms - 1800.0).min(-(audio_lead_in_ms as f32))
}

/// The same stable opening determines both the skin payload and the play clock.
pub(crate) struct Opening {
    pub start: f32,
    pub countdown: Option<Countdown>,
    pub recorded: Option<(f64, Option<(f64, f64)>)>,
    target: Option<f64>,
}

impl Opening {
    pub fn new(
        chart: &crate::osu::Beatmap,
        resources: &crate::beatmap_resources::BeatmapResources,
        first_hit_ms: f32,
        hit_position: f64,
        replay: Option<&crate::osr::Replay>,
    ) -> Self {
        let start = play_start(first_hit_ms, resources.audio_lead_in_ms);
        let countdown = Countdown::new(chart, resources);
        let target = skip_target(chart, countdown, f64::from(start), hit_position);
        Self { start, countdown, target, recorded: replay.and_then(recorded_skip) }
    }

    pub fn skip(&self, mode: SkipMode, rate: f64) -> Option<Skip> {
        Skip::new(self.target, self.recorded, mode, f64::from(self.start), rate)
    }

    /// A button can be visible without a click. Only the click depends on mode and rate.
    pub fn needs(&self, kind: &crate::skin::ElementKind) -> bool {
        match kind {
            crate::skin::ElementKind::PlaySkip => self.skip(SkipMode::Follow, 1.0).is_some(),
            crate::skin::ElementKind::Countdown(_) => self.countdown.is_some(),
            _ => true,
        }
    }
}

/// Intro skip, all chart ms (stable 实机行为). The skip button shows
/// from the start of play until `target_ms`; a click cuts playback from
/// `click` straight to `land`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skip {
    pub target_ms: f64,
    pub jump: Option<(f64, f64)>,
}

/// How the intro skip is chosen: the player's own click recorded in the
/// replay, a click this many video ms after play starts, or no click.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SkipMode {
    Follow,
    At(f64),
    Off,
}

impl SkipMode {
    /// `follow` / `off` / `at` (with `at_ms` video ms after play starts).
    pub fn parse(mode: &str, at_ms: f64) -> Result<Self, String> {
        match mode {
            "follow" => Ok(Self::Follow),
            "off" => Ok(Self::Off),
            "at" if at_ms.is_finite() => Ok(Self::At(at_ms.max(0.0))),
            _ => Err(format!("skip mode must be follow|off|at, got {mode}")),
        }
    }
}

/// Skip button fade-in after play starts / fade-out once past the target,
/// and the black flash after a skip, in video ms.
const SKIP_FADE_IN_MS: f64 = 400.0;
const SKIP_FADE_OUT_MS: f64 = 200.0;
const SKIP_FLASH_MS: f64 = 80.0 / 4.0 * 1000.0 / 60.0;
const SKIP_FLASH_ALPHA: f32 = 0.8;
/// The button's resting alpha (153/255).
const SKIP_ALPHA: f32 = 0.6;

/// stable's skip target and whether the intro is long enough to offer it.
/// Countdown maps land 6 beats before "go"; others land 8 beats (beat under
/// 500 ms) or 4 beats before the first object, with the beat of the last red
/// line before play starts (else the first timing point; no beat → 2 s).
/// The button shows only when `target + lead-in > 1200 + pre-empt`, where
/// lead-in = −play start and pre-empt = max(HitPosition, longest LN) + 200.
pub(crate) fn skip_target(
    chart: &crate::osu::Beatmap,
    countdown: Option<Countdown>,
    play_start_ms: f64,
    hit_position: f64,
) -> Option<f64> {
    let (target, skippable) = skip_target_parts(chart, countdown, play_start_ms, hit_position)?;
    skippable.then_some(target)
}

/// Skip target and whether it is offered, for a chart on its own (the
/// replay-check parity report: stable writes its target into each replay).
pub fn chart_skip_target(chart: &crate::osu::Beatmap, chart_text: &str, hit_position: f64) -> Option<(f64, bool)> {
    let resources = crate::beatmap_resources::collect(
        chart_text,
        &crate::beatmap_resources::SetFiles::Folder(std::path::PathBuf::new()),
    );
    let first = chart.hit_objects.first()?.time_ms as f32;
    let start = play_start(first, resources.audio_lead_in_ms);
    skip_target_parts(chart, Countdown::new(chart, &resources), f64::from(start), hit_position)
}

fn skip_target_parts(
    chart: &crate::osu::Beatmap,
    countdown: Option<Countdown>,
    play_start_ms: f64,
    hit_position: f64,
) -> Option<(f64, bool)> {
    use crate::osu::{ObjectKind, TimingPoint::Uninherited};
    let first = f64::from(chart.hit_objects.first()?.time_ms);
    let target = if let Some(countdown) = countdown {
        countdown.go - 6.0 * countdown.beat
    } else {
        let points = &chart.timing_points;
        let index = points.iter()
            .rposition(|p| matches!(p, Uninherited { time_ms, .. } if *time_ms < play_start_ms + 5.0))
            .unwrap_or(0);
        match points.get(index) {
            Some(Uninherited { beat_length, .. }) if *beat_length > 0.0 && beat_length.is_finite() => {
                let beats = if *beat_length < 500.0 { 8.0 } else { 4.0 };
                (first - beat_length * beats).trunc()
            }
            _ => first - 2000.0,
        }
    };
    let longest_hold = chart.hit_objects.iter()
        .filter_map(|o| match o.kind {
            ObjectKind::Hold { end_ms, .. } => Some(f64::from(end_ms - o.time_ms)),
            _ => None,
        })
        .fold(f64::MIN, f64::max);
    let pre_empt = (hit_position.max(0.0).trunc()).max(longest_hold) + 200.0;
    Some((target, target - play_start_ms > 1200.0 + pre_empt))
}

/// The player's own skip, read from the replay: stable writes frame 1 at
/// `target − 1` (−1 when there is no skip), then the real frames restart
/// near play start; a skip shows up as a forward jump that lands near the
/// target. Returns (target, click, land), click/land `None` when the
/// player let the intro play.
pub fn recorded_skip(replay: &crate::osr::Replay) -> Option<(f64, Option<(f64, f64)>)> {
    let frames = &replay.frames;
    let target = f64::from(frames.get(1)?.delta_ms) + 1.0;
    if frames.first()?.delta_ms != 0 || target <= 0.0 {
        return None;
    }
    let mut t = f64::from(frames[0].delta_ms + frames[1].delta_ms + frames.get(2)?.delta_ms);
    let mut jump = None;
    for f in frames.iter().skip(3).filter(|f| f.delta_ms != -12345) {
        let before = t;
        t += f64::from(f.delta_ms);
        if before >= target - 100.0 {
            break;
        }
        // stable lands within −80..+90 ms of the target; allow one frame.
        if f.delta_ms > 100 && t >= target - 100.0 && t <= target + 150.0 {
            jump = Some((before, t));
            break;
        }
    }
    Some((target, jump))
}

impl Skip {
    /// Where playback lands for this mode; `None` when the intro is not
    /// skippable.
    pub(crate) fn new(
        target: Option<f64>,
        recorded: Option<(f64, Option<(f64, f64)>)>,
        mode: SkipMode,
        play_start_ms: f64,
        rate: f64,
    ) -> Option<Self> {
        let recorded_jump = recorded.and_then(|(_, jump)| jump);
        let target_ms = target.or(recorded.filter(|(_, jump)| jump.is_some()).map(|(t, _)| t))?;
        let jump = match mode {
            SkipMode::Follow => recorded_jump,
            SkipMode::At(video_ms) => {
                let click = play_start_ms + video_ms.max(0.0) * rate;
                (click < target_ms).then_some((click, target_ms))
            }
            SkipMode::Off => None,
        };
        Some(Self { target_ms, jump })
    }

    /// Chart milliseconds with the cut collapsed. Both edges refer to
    /// the same instant, including when the click precedes chart zero.
    pub(crate) fn played_ms(jump: Option<(f64, f64)>, chart: f64) -> f64 {
        match jump {
            Some((click, land)) if chart >= land => click + (chart - land),
            Some((click, _)) if chart > click => click,
            _ => chart,
        }
    }

    /// Video ms since play started at `now` (the cut is not played).
    pub(crate) fn video_elapsed(this: Option<Self>, now: f64, play_start_ms: f64, rate: f64) -> f64 {
        (Self::played_ms(this.and_then(|s| s.jump), now) - play_start_ms) / rate
    }

    /// The skip button: `play-skip` in the bottom-right corner, alpha 0.6.
    pub(crate) fn draw_button(
        self,
        out: &mut Vec<crate::gpu::Sprite>,
        skin: &crate::gpu::GpuSkin,
        now: f64,
        play_start_ms: f64,
        rate: f64,
        canvas_width: f32,
    ) {
        use crate::gpu::{Sprite, SpriteBlend};
        let video = |chart: f64| Self::video_elapsed(Some(self), chart, play_start_ms, rate);
        let elapsed = video(now);
        let fade_out_from = match self.jump {
            Some((_, land)) => land.max(self.target_ms),
            None => self.target_ms,
        };
        let fade_in = (elapsed / SKIP_FADE_IN_MS).clamp(0.0, 1.0);
        let fade_out = if now < fade_out_from {
            1.0
        } else {
            1.0 - ((elapsed - video(fade_out_from)) / SKIP_FADE_OUT_MS).clamp(0.0, 1.0)
        };
        let alpha = SKIP_ALPHA * (fade_in * fade_out) as f32;
        let now_ms = now as f32;
        if let Some(meta) = skin.meta_anim(&crate::skin::ElementKind::PlaySkip, now_ms).filter(|m| m.decoded && alpha > 0.0) {
            let scale = 1080.0 / 768.0 / if meta.is2x { 2.0 } else { 1.0 };
            let (w, h) = (meta.w as f32 * scale, meta.h as f32 * scale);
            out.push(Sprite {
                tex: meta.slot, tint: [alpha; 4], dst: [canvas_width - w, 1080.0 - h, w, h],
                uv: [0.0, 0.0, 1.0, 1.0], angle: 0.0, mode: SpriteBlend::Normal,
            });
        }
    }

    /// After a click, the whole screen starts 80 % black and fades out.
    pub(crate) fn draw_flash(self, out: &mut Vec<crate::gpu::Sprite>, now: f64, play_start_ms: f64, rate: f64, canvas_width: f32) {
        use crate::gpu::{Sprite, SpriteBlend, SLOT_WHITE};
        if let Some((_, land)) = self.jump.filter(|&(_, land)| now >= land) {
            let video = |chart: f64| Self::video_elapsed(Some(self), chart, play_start_ms, rate);
            let since = video(now) - video(land);
            let flash = SKIP_FLASH_ALPHA * (1.0 - since / SKIP_FLASH_MS).clamp(0.0, 1.0) as f32;
            if flash > 0.0 {
                out.push(Sprite {
                    tex: SLOT_WHITE, tint: [0.0, 0.0, 0.0, flash], dst: [0.0, 0.0, canvas_width, 1080.0],
                    uv: [0.0, 0.0, 1.0, 1.0], angle: 0.0, mode: SpriteBlend::Normal,
                });
            }
        }
    }
}

pub(crate) fn play_reveal(elapsed_ms: f32) -> f32 {
    let decay = |ms: f32| (14.0_f32 / 15.0).powf(ms * 0.06);
    (1.0 - decay(elapsed_ms)) / (1.0 - decay(c::TRANSITION_MS))
}

pub const COUNTDOWN_IMAGES: [&str; 5] = ["ready", "count3", "count2", "count1", "go"];
const COUNTDOWN_SOUNDS: [&str; 5] = ["readys", "count3s", "count2s", "count1s", "gos"];

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cue {
    pub sample: &'static str,
    pub time_ms: f64,
    pub fallback_count: bool,
    /// A lazer UI sample read from its resources (`Samples/…`), not a
    /// skin sound.
    pub lazer: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct Countdown {
    go: f64,
    beat: f64,
}

impl Countdown {
    pub(crate) fn new(chart: &crate::osu::Beatmap, resources: &crate::beatmap_resources::BeatmapResources) -> Option<Self> {
        use crate::osu::TimingPoint::{Inherited, Uninherited};
        if resources.countdown == 0 {
            return None;
        }
        let first = f64::from(chart.hit_objects.first()?.time_ms);
        let points = &chart.timing_points;
        let red = |at: f64| {
            points.iter().rposition(|p| matches!(p, Uninherited { time_ms, .. } if *time_ms <= at))
                .or_else(|| points.iter().position(|p| matches!(p, Uninherited { .. })))
        };
        let beat_at = |time: f64| {
            let index = red(time.trunc())?;
            let Uninherited { beat_length, .. } = points[index] else { return None };
            let green = points[index + 1..].iter().rev().find_map(|p| match p {
                Inherited { time_ms, multiplier, .. } if time_ms.trunc() <= time => Some(*multiplier),
                _ => None,
            });
            let beat = beat_length / green.unwrap_or(1.0);
            (beat.is_finite() && beat > 0.0).then_some(beat)
        };
        let origin = points[red(first)?].time_ms();
        let base = beat_at(first).or_else(|| beat_at(0.0))?;
        let beat = if base <= 333.0 { base * 2.0 } else { base };
        let beat = match resources.countdown {
            2 => beat * 2.0,
            3 => beat / 2.0,
            _ => beat,
        };
        if !origin.is_finite() || !beat.is_finite() || beat < 1.0 {
            return None;
        }
        let target = first - beat * f64::from(resources.countdown_offset);
        // Jump over whole four-beat groups, then resolve the last group.
        let start = origin - 5.0;
        let group = beat * 8.0;
        let mut edge = start + ((target - start) / group).floor() * group;
        let mut step = beat;
        while edge < target - step {
            edge += beat;
            let phase = ((edge - origin) as f32 as f64 / base) % 4.0;
            step = if phase > 1.5 && phase < 3.5 { beat / 2.0 } else { beat };
        }
        let go = edge - beat;
        (go - 4.0 * beat > 0.0).then_some(Self { go: go.trunc(), beat: beat.trunc() })
    }

    pub(crate) fn cues(self) -> impl Iterator<Item = Cue> {
        COUNTDOWN_SOUNDS.into_iter().zip([5.9, 3.0, 2.0, 1.0, 0.0]).enumerate().map(
            move |(index, (sample, beats))| Cue {
                sample,
                time_ms: (self.go - beats * self.beat).trunc(),
                fallback_count: index > 0,
                lazer: false,
            },
        )
    }

    pub(crate) fn draw(self, out: &mut Vec<crate::gpu::Sprite>, skin: &crate::gpu::GpuSkin, now: f32, canvas_width: f32) {
        use crate::gpu::{Sprite, SpriteBlend};
        use crate::skin::ElementKind::Countdown;
        let modern = skin.layout.skin_version > 1.0;
        let into = ((f64::from(now) - self.go) / self.beat) as f32;
        if !(-6.0..1.0).contains(&into) {
            return;
        }
        let start = |at: f32, span: f32| ((into - at) / span).clamp(0.0, 1.0);
        let unit = 1080.0 / 480.0;
        let get = |i: usize| skin.meta_anim(&Countdown(i), now)
            .filter(|meta| meta.decoded)
            .or_else(|| skin.meta_dynamic(COUNTDOWN_IMAGES[i]));
        let density = |m: &crate::gpu::GpuTextureMeta| if m.is2x { 2.0 } else { 1.0 };
        let one_width = get(3).map_or(0.0, |m| m.w as f32 / density(m)) * unit;
        for (index, (rise, peak, fade, end)) in [
            (-6.0, -5.0, -4.0, -3.0),
            (-3.2, -3.0, if modern { -2.2 } else { -0.2 }, if modern { -2.0 } else { 0.2 }),
            (-2.2, -2.0, if modern { -1.2 } else { -0.2 }, if modern { -1.0 } else { 0.2 }),
            (-1.2, -1.0, -0.2, if modern { 0.0 } else { 0.2 }),
            (if modern { -0.2 } else { -0.6 }, 0.0, 0.3, 1.0),
        ].into_iter().enumerate() {
            let alpha = start(rise, peak - rise) * (1.0 - start(fade, end - fade));
            let Some(meta) = get(index).filter(|_| alpha > 0.0) else { continue };
            let (mut scale, mut angle, mut anchor) = (1.0, 0.0, 0.5);
            let mut x = canvas_width / 2.0;
            match index {
                0 => {
                    scale += (if modern { 0.2 } else { 0.8 }) * start(-4.0, 1.0);
                    if !modern {
                        let appear = 1.0 - start(-6.0, 1.0);
                        scale += 2.0 * appear;
                        angle = -0.4 * appear;
                    }
                }
                4 => {
                    let p = start(-0.6, 0.8);
                    if modern {
                        scale += 0.4 * (1.0 - p);
                    } else {
                        scale -= 0.8 * (1.0 - p).powi(2);
                        angle = -4.0 * (1.0 - p).powi(2);
                    }
                }
                _ if modern => scale += 0.4 * (1.0 - start(rise, peak - rise)),
                1 => {
                    anchor = 1.0;
                    x -= one_width / 6.8;
                }
                2 => {
                    anchor = 0.0;
                    x += one_width / 6.8;
                }
                _ => {}
            }
            let pixel_scale = unit * scale / density(meta);
            let (w, h) = (meta.w as f32 * pixel_scale, meta.h as f32 * pixel_scale);
            out.push(Sprite {
                tex: meta.slot, tint: [alpha; 4], dst: [x - anchor * w, 540.0 - h / 2.0, w, h],
                uv: [0.0, 0.0, 1.0, 1.0], angle, mode: SpriteBlend::Normal,
            });
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    pub time_ms: f32,
    pub row: usize,
    pub expanded: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Selection {
    pub row: usize,
    pub expanded: bool,
    pub reveal: f32,
    pub scroll: f32,
}

impl Selection {
    pub fn new(row: usize) -> Self {
        Self { row, expanded: true, reveal: 1.0, scroll: scroll_for(row, true) }
    }

    pub fn at(time_ms: f32, target: usize, actions: &[Action]) -> Self {
        let mut state = Self::new(target);
        let mut last = 0.0;
        for action in actions.iter().copied().chain(std::iter::once(Action {
            time_ms: ACTION_END_MS,
            row: target,
            expanded: true,
        })) {
            if action.time_ms > time_ms {
                break;
            }
            state.advance(action.time_ms - last);
            state.row = action.row;
            state.expanded = action.expanded;
            last = action.time_ms;
        }
        state.advance(time_ms - last);
        state
    }

    fn advance(&mut self, ms: f32) {
        let decay = c::ENTER_Y_K.powf(ms.max(0.0) * 0.06);
        let scroll = scroll_for(self.row, self.expanded);
        let reveal = if self.expanded { 1.0 } else { 0.0 };
        self.scroll = scroll + (self.scroll - scroll) * decay;
        self.reveal = reveal + (self.reveal - reveal) * decay;
    }
}

/// Distance from the first row to the focused difficulty or collapsed group.
fn scroll_for(row: usize, expanded: bool) -> f32 {
    if expanded { row as f32 * c::PITCH_AFTER_DIFF } else { 0.0 }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Audition {
    pub source_ms: f64,
    pub end_ms: f64,
    pub fade_in_ms: f64,
    pub fade_out_at_ms: f64,
    pub rate: f64,
    pub lazer: bool,
    /// When lazer's PlayerLoader enters (elapsed ms): its filters apply
    /// from then.
    pub loader_ms: Option<f64>,
}

impl Audition {
    pub fn new(preview_time_ms: i32, song_ms: f64, intro_ms: f64) -> Self {
        let source_ms = if preview_time_ms >= 0 && f64::from(preview_time_ms) < song_ms {
            f64::from(preview_time_ms)
        } else {
            song_ms * 0.4
        };
        let end_ms = (song_ms - source_ms).clamp(0.0, intro_ms);
        let fade_in_ms = (1000.0_f64 * 50.0 / 60.0).min(end_ms / 2.0);
        let fade_out_at_ms = end_ms - 100.0_f64.min(end_ms / 2.0);
        Self { source_ms, end_ms, fade_in_ms, fade_out_at_ms, rate: 1.0, lazer: false, loader_ms: None }
    }

    /// Lazer source: osu.Game/Screens/Select/SongSelect.cs,
    /// onArrivingAtScreen and ensureTrackLooping.
    pub fn lazer(preview_time_ms: i32, song_ms: f64, intro_ms: f64, rate: f64) -> Self {
        let source_ms = lazer_preview_point(i64::from(preview_time_ms), song_ms);
        // An intro longer than song select holds the PlayerLoader.
        let confirm = crate::lazer_play::select::timeline::confirm(rate);
        let loader_ms = (intro_ms > confirm + 1.0).then_some(confirm);
        Self { source_ms, end_ms: intro_ms, fade_in_ms: 800.0, fade_out_at_ms: intro_ms, rate, lazer: true, loader_ms }
    }

    pub fn gain(&self, elapsed_ms: f64) -> f32 {
        if elapsed_ms >= self.end_ms || elapsed_ms <= 0.0 {
            return 0.0;
        }
        if self.lazer {
            return crate::lazer_play::select::timeline::progress(elapsed_ms, self.fade_in_ms, crate::framework::easing::Easing::OutQuint);
        }
        let fade_in = (elapsed_ms / self.fade_in_ms).min(1.0);
        let fade_out = ((self.end_ms - elapsed_ms) / (self.end_ms - self.fade_out_at_ms)).min(1.0);
        fade_in.min(fade_out) as f32
    }
}

/// Lazer source: osu.Game/Beatmaps/WorkingBeatmap.cs
/// PrepareTrackForPreview and osu.Game/Overlays/MusicController.cs.
pub(crate) fn lazer_preview_point(preview_time_ms: i64, song_ms: f64) -> f64 {
    let point = preview_time_ms as f64;
    (if point < 0.0 || point > song_ms { f64::from(0.4f32) * song_ms } else { point } - 30.0).clamp(0.0, song_ms)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn lazer_audition_seeks_before_preview_and_ducks_on_real_time() {
        let audition = Audition::lazer(-1, 20_000.0, 2800.0, 1.5);
        assert!((audition.source_ms - 7970.0).abs() < 0.001);
        assert_eq!(audition.rate, 1.5);
        assert_eq!(audition.gain(0.0), 0.0);
        assert_eq!(audition.gain(400.0), 0.96875);
        assert_eq!(audition.gain(800.0), 1.0);
        assert_eq!(audition.gain(2799.0), 1.0);
        assert_eq!(audition.gain(2800.0), 0.0);
    }

    pub(crate) fn chart(first_ms: i32, countdown: i32) -> (crate::osu::Beatmap, String) {
        let text = format!(
            "osu file format v14\n\n[General]\nAudioFilename: a.mp3\nCountdown: {countdown}\nMode: 3\n\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n\n\
             [TimingPoints]\n1202,300,4,2,1,80,1,0\n\n[HitObjects]\n448,192,{first_ms},1,0,0:0:0:0:\n"
        );
        (crate::osu::Beatmap::parse(&text).unwrap(), text)
    }

    #[test]
    fn skip_target_is_eight_beats_before_the_first_object_and_needs_a_long_intro() {
        // stable records 7201 (= target − 1) in its replays of this fixture.
        let (long, text) = chart(9602, 0);
        assert_eq!(chart_skip_target(&long, &text, 460.0), Some((7202.0, true)));
        let (short, text) = chart(4000, 0);
        assert_eq!(chart_skip_target(&short, &text, 460.0), Some((1600.0, false)));
        // With a countdown the target is 6 beats before "go".
        let (counted, text) = chart(9602, 1);
        let resources = crate::beatmap_resources::collect(
            &text,
            &crate::beatmap_resources::SetFiles::Folder(std::path::PathBuf::new()),
        );
        let go = Countdown::new(&counted, &resources).unwrap();
        assert_eq!(chart_skip_target(&counted, &text, 460.0).unwrap().0, go.go - 6.0 * go.beat);
    }

    #[test]
    fn skip_modes_pick_the_click_and_landing() {
        let recorded = Some((7202.0, Some((4421.0, 7260.0))));
        let follow = Skip::new(Some(7202.0), recorded, SkipMode::Follow, 0.0, 1.0).unwrap();
        assert_eq!(follow.jump, Some((4421.0, 7260.0)));
        let at = Skip::new(Some(7202.0), recorded, SkipMode::At(1000.0), 0.0, 1.5).unwrap();
        assert_eq!(at.jump, Some((1500.0, 7202.0)));
        let late = Skip::new(Some(7202.0), recorded, SkipMode::At(6000.0), 0.0, 1.5).unwrap();
        assert_eq!(late.jump, None);
        assert_eq!(Skip::new(Some(7202.0), recorded, SkipMode::Off, 0.0, 1.0).unwrap().jump, None);
        assert_eq!(Skip::new(None, Some((7202.0, None)), SkipMode::Follow, 0.0, 1.0), None);
        let recorded_only = Skip::new(None, recorded, SkipMode::Follow, 0.0, 1.0).unwrap();
        assert_eq!(recorded_only.target_ms, 7202.0);
        let opening = Opening { start: 0.0, countdown: None, target: None, recorded };
        assert!(opening.needs(&crate::skin::ElementKind::PlaySkip));
    }

    #[test]
    fn video_time_skips_the_cut() {
        let skip = Some(Skip { target_ms: 4000.0, jump: Some((1000.0, 4000.0)) });
        let elapsed = |now| Skip::video_elapsed(skip, now, 0.0, 1.5);
        assert!((elapsed(600.0) - 400.0).abs() < 1e-9);
        assert!((elapsed(2500.0) - elapsed(1000.0)).abs() < 1e-9);
        assert!((elapsed(5500.0) - 2500.0 / 1.5).abs() < 1e-9);
    }
}
