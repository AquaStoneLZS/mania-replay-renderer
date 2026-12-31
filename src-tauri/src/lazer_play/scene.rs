//! The lazer mania gameplay stage for one frame.
//!
//! Object states follow lazer (MIT, tag `2026.1117.0-lazer`):
//! - `osu.Game.Rulesets.Mania/Objects/Drawables/DrawableManiaHitObject.cs`:
//!   a hit object vanishes when hit and fades out over 150 ms (Easing.In)
//!   when missed;
//! - `DrawableHoldNote.cs`: the body lies half under the head and the tail,
//!   the head stays at the hit position while held from the start time on
//!   (the hold is cut there), a drop after the start time freezes that
//!   cut; the hold vanishes or fades with its tail's judgement, and the
//!   tail also fades on its own;
//! - `DrawableHoldNoteHead.cs`: the head never changes state on its own;
//! - `DrawableBarLine.cs`: bar lines fade out over 150 ms from their time;
//! - `Stage.cs`, `Column.cs`, `ColumnHitObjectArea.cs`: draw order;
//!   `Column.cs` also puts the column background and the key area on the
//!   game-wide clock (`ApplyGameWideClock`): their animations run in real
//!   time, not at the playback rate.
//!
//! - `DrawableHitObject.cs`: animations of hit object pieces count from
//!   `StartTime - InitialLifetimeOffset` (10 s);
//! - `ColumnHitObjectArea.cs`: underlay (keys under notes), hit target,
//!   hit objects; `Column.cs`: the key area above, the background and the
//!   top level (explosions, hold lights) proxied out to the stage.
//!
//! Judgements themselves come from the session's judge (scoring follows
//! the replay; see `docs/dev/lazer-mode.md` §1).

use std::collections::{HashMap, HashSet};

use super::argon;
use super::assets::Assets;
use super::default;
use super::judgement::{LazerResult, EXPLOSION_DURATION};
use super::legacy;
use super::spec::{JudgementPiece, Piece, SceneSpec};
use super::stage::{colour, Canvas, Layout};
use super::timing::{
    bar_lines, closest_beat_divisor, divisor_colour, multiplier_points, time_range, BarLine, ControlPoints, SequentialScroll,
};
use crate::framework::easing::{value_at, Easing};
use crate::gpu::quad::Quad;
use crate::judge::{NoteCell, NoteData};
use crate::osu::Beatmap;

/// What the judge has decided about one hold note so far, chart ms.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HoldState {
    /// The first release after the start time while holding
    /// (`DroppedHoldAfter(StartTime)`).
    pub drop: Option<f64>,
    /// When the tail was judged, and whether it missed.
    pub settle: Option<(f64, bool)>,
    /// When the current holding began (the press or regrab), while held.
    pub holding_since: Option<f64>,
}

/// The judge's state for the rows being drawn.
pub struct Judged<'a> {
    /// Hit taps and heads.
    pub hidden: &'a HashSet<(usize, usize)>,
    pub held: &'a HashSet<(usize, usize)>,
    pub reheld: &'a HashSet<(usize, usize)>,
    /// Taps and heads past their late window unhit.
    pub missed: &'a HashSet<(usize, usize)>,
    /// The late window, chart ms.
    pub late_window: f64,
    /// Keyed by (head row, column).
    pub holds: &'a HashMap<(usize, usize), HoldState>,
    /// When each hold was held: (from, until; infinite while held), keyed
    /// as `holds`.
    pub intervals: &'a HashMap<(usize, usize), Vec<(f64, f64)>>,
    /// Every displayed result so far, by time.
    pub results: &'a [LazerResult],
    /// The judgement events so far (the combo the visual mods read).
    pub events: &'a [super::hud::HudEvent],
    /// When the score completed.
    pub completed: Option<f64>,
}

/// `DrawableHitObject.InitialLifetimeOffset`.
const ANIMATION_LEAD_MS: f64 = 10000.0;

/// A column's note, hold head and hold tail heights.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Heights {
    note: f32,
    head: f32,
    tail: f32,
}

/// `DrawableManiaHitObject` miss fade.
const MISS_FADE_MS: f64 = 150.0;

/// `HUDOverlay`: the hidden targets start hidden and fade to `ShowHud`
/// over 300 ms (OutQuint) when it loads and on every change, on the game
/// clock. Without a replay loaded, HideDuringGameplay shows the HUD only
/// while the local user is not playing (`updateVisibility`). `playing` is
/// that state at load and its flips at real ms.
fn hud_alpha(mode: &str, playing: (bool, &[(f64, bool)]), real: f64) -> f32 {
    let shown = |playing: bool| match mode {
        "Never" => 0.0,
        "HideDuringGameplay" if playing => 0.0,
        _ => 1.0,
    };
    let mut fade = crate::framework::transforms::Track::new(0.0f32);
    fade.push(0.0, super::hud::FADE_DURATION, shown(playing.0), Easing::OutQuint);
    for &(time, now) in playing.1 {
        fade.push(time, super::hud::FADE_DURATION, shown(now), Easing::OutQuint);
    }
    fade.value(real)
}

/// The alpha of an object judged at `time` (`None` = not yet).
fn judged_alpha(now: f64, judged: Option<(f64, bool)>) -> f32 {
    match judged {
        None => 1.0,
        Some((t, _)) if now < t => 1.0,
        Some((_, false)) => 0.0,
        Some((t, true)) => value_at(now, 1.0, 0.0, t, t + MISS_FADE_MS, Easing::In) as f32,
    }
}

pub struct LazerPlay {
    spec: SceneSpec,
    assets: Assets,
    layout: Layout,
    surface: [f32; 2],
    points: Vec<super::timing::MultiplierPoint>,
    scroll: SequentialScroll,
    bars: Vec<BarLine>,
    /// Per column: (time, pressed) transitions, chart ms.
    presses: Vec<Vec<(f64, bool)>>,
    heights: Vec<Heights>,
    control: ControlPoints,
    /// The playback rate (chart ms per real ms).
    rate: f64,
    pub(crate) health_rules: super::hud::health::HealthRules,
    hud_data: super::hud::triangles::PlayData,
    timing: super::skip::PlayTiming,
    breaks: super::beatmap::BreakTracker,
    /// The chart's `LetterboxInBreaks`.
    letterbox: bool,
}

impl LazerPlay {
    pub fn new(
        spec: SceneSpec, assets: Assets, chart: &Beatmap, chart_text: &str, rate: f64,
        key_events: &[(i64, u16)], drain: f64,
    ) -> Self {
        let surface = crate::render::AspectRatio::default().canvas();
        let layout = Layout::new(&spec.stage, surface.into(), spec.settings.scroll_up);
        let points = multiplier_points(chart, chart_text);
        let range = time_range(spec.settings.scroll_speed, rate, spec.stage.hit_position);
        let keys = spec.stage.columns.len();
        let heights = layout
            .columns
            .iter()
            .enumerate()
            .map(|(k, &(_, w))| {
                let pieces = &spec.stage.pieces;
                let legacy = spec.legacy.as_ref();
                let height = |piece: Piece, anim: Option<&super::spec::Anim>| match piece {
                    Piece::Legacy => {
                        let tex = anim.and_then(|a| assets.get(a.first()));
                        legacy::note_height(tex, w, legacy.and_then(|l| l.note_height_width))
                    }
                    Piece::Empty => 0.0,
                    Piece::Argon => argon::NOTE_HEIGHT,
                    Piece::Default => default::NOTE_HEIGHT,
                };
                let column = legacy.map(|l| &l.columns[k]);
                Heights {
                    note: height(pieces.note, column.and_then(|c| c.note.as_ref())),
                    head: height(pieces.hold_note_head, column.and_then(|c| c.head.as_ref())),
                    tail: height(pieces.hold_note_tail, column.and_then(|c| c.tail.as_ref())),
                }
            })
            .collect();
        let chart_info = super::beatmap::ChartInfo::parse(chart_text);
        let first_object = chart.hit_objects.first().map_or(0.0, |o| f64::from(o.time_ms));
        let timing = super::skip::PlayTiming::new(first_object, chart_info.audio_lead_in, spec.storyboard.earliest_event);
        let breaks = super::beatmap::BreakTracker::new(&chart_info.breaks, timing.gameplay_start);
        let mut scene = LazerPlay {
            rate,
            health_rules: super::hud::health::HealthRules::new(chart, &chart_info.breaks, drain),
            hud_data: super::hud::triangles::PlayData::new(chart, breaks.clone()),
            timing,
            breaks,
            letterbox: chart_info.letterbox_in_breaks,
            heights,
            control: ControlPoints::from_chart(chart),
            scroll: SequentialScroll::new(points.clone(), range),
            points,
            bars: bar_lines(chart),
            spec,
            assets,
            layout,
            surface,
            presses: vec![Vec::new(); keys],
        };
        scene.set_key_frames(key_events);
        scene
    }

    /// A poll becomes visible only when all preceding polls are due.
    /// Compute this time before splitting by column, even for unchanged
    /// masks, so each column supports binary search without reordering.
    pub(crate) fn set_key_frames(&mut self, frames: &[(i64, u16)]) {
        self.presses.iter_mut().for_each(Vec::clear);
        let mut visible_at = i64::MIN;
        let mut previous = 0;
        for &(time, mask) in frames {
            visible_at = visible_at.max(time);
            if mask == previous {
                continue;
            }
            for (k, column) in self.presses.iter_mut().enumerate() {
                if (previous ^ mask) & (1 << k) != 0 {
                    column.push((visible_at as f64, mask & (1 << k) != 0));
                }
            }
            previous = mask;
        }
    }

    pub(crate) fn set_surface(&mut self, surface: [f32; 2]) {
        if self.surface != surface {
            self.surface = surface;
            self.layout = Layout::new(&self.spec.stage, surface.into(), self.spec.settings.scroll_up);
        }
    }

    pub(crate) fn set_bg_brightness(&mut self, brightness: f64) {
        let dim = 1.0 - brightness;
        self.spec.settings.dim_level = dim;
        // lazer/select/loader.rs resolves the dim slider first in Visual Settings.
        let slider = self.spec.select.as_mut()
            .and_then(|select| select.loader.as_mut())
            .and_then(|loader| loader.groups.first_mut())
            .and_then(|group| group.items.first_mut())
            .filter(|item| item.slider);
        if let Some(slider) = slider {
            slider.value = dim as f32;
            slider.changed = (dim - 0.7).abs() >= 1e-6;
        }
    }

    /// Applies the session's scroll override, or falls back to the user's lazer setting.
    pub fn set_scroll_setting(&mut self, setting: Option<f64>, rate: f32) {
        let speed = setting.unwrap_or(self.spec.settings.scroll_speed);
        let range = time_range(speed, f64::from(rate), self.spec.stage.hit_position);
        if range != self.scroll.time_range() {
            self.scroll = SequentialScroll::new(self.points.clone(), range);
        }
    }

    /// Draws song select at scene time `t`; false without one.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_select(
        &self, out: &mut Vec<Quad>, layers: &mut Vec<crate::gpu::quad::BlurLayer>, white: u32, canvas_size: [f32; 2],
        actions: &[crate::intro::Action], cache: &mut Option<super::select::carousel::Carousel>, t: f64, rate: f64,
    ) -> bool {
        use super::select::{self, timeline};
        use crate::gpu::SpriteBlend;
        let Some(select) = &self.spec.select else { return false };
        let confirmed = timeline::confirm(rate);
        let alpha = timeline::exit_alpha(t - confirmed);
        let loader = select.loader.as_ref();
        if alpha <= 0.0 && loader.is_none() {
            return true;
        }
        let viewport = super::hud::HudViewport::on_surface(canvas_size, self.surface);
        let mut canvas = Canvas::new(out, white);
        let background = self.spec.background.and_then(|i| self.assets.get(i));
        if let Some(tex) = background {
            super::background::draw_select(&mut canvas, layers, tex, viewport, self.surface[0] / canvas_size[0],
                &self.spec.settings, t, alpha, loader.map(|_| confirmed));
        } else {
            let alpha = if loader.is_some() { 1.0 } else { alpha };
            canvas.rect(viewport.to_screen, [0.0, 0.0, viewport.size[0], viewport.size[1]], [0.0, 0.0, 0.0, alpha], SpriteBlend::Normal);
        }
        if alpha > 0.0 {
            let changes = timeline::changes(&select.carousel, actions, rate);
            canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
                // SongSelect's left-side contrast over the beatmap backdrop.
                canvas.horizontal(viewport.to_screen, [0.0, select::TOOLBAR_HEIGHT, viewport.size[0] * 0.6, viewport.size[1] - select::TOOLBAR_HEIGHT],
                    [0.0, 0.0, 0.0, 0.3], [0.0; 4], SpriteBlend::Normal);
                select::draw(canvas, white, viewport, select, &self.assets, &changes, cache, t, confirmed, alpha);
            });
        }
        if let Some(loader) = loader.filter(|_| t >= confirmed) {
            select::loader::draw_screen(&mut canvas, white, viewport, select, loader, &self.assets, background, t - confirmed);
            select::loader::draw_globals(&mut canvas, white, viewport, select, loader, &self.assets, t);
        }
        true
    }

    /// Draws the results screen `r` real ms after the push; false
    /// without one. `clock` is the toolbar's (song select's) clock, `beat`
    /// the track's position on song select's clock.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_results(
        &self, out: &mut Vec<Quad>, layers: &mut Vec<crate::gpu::quad::BlurLayer>, white: u32, canvas_size: [f32; 2],
        fin: &super::select::results::Final, r: f64, clock: f64, beat: f64, player: Vec<Quad>,
    ) -> bool {
        use crate::gpu::SpriteBlend;
        let Some(select) = &self.spec.select else { return false };
        let Some(results) = &select.results else { return false };
        let viewport = super::hud::HudViewport::on_surface(canvas_size, self.surface);
        let pixel_ratio = self.surface[0] / canvas_size[0];
        let mut canvas = Canvas::new(out, white);
        match self.spec.background.and_then(|i| self.assets.get(i)) {
            Some(tex) => super::background::draw_results(&mut canvas, layers, tex, viewport, pixel_ratio, &self.spec.settings,
                self.spec.storyboard.replaces_background, r, select.carousel.update_hz, results.layout),
            None => canvas.rect(viewport.to_screen, [0.0, 0.0, viewport.size[0], viewport.size[1]], [0.0, 0.0, 0.0, 1.0], SpriteBlend::Normal),
        }
        // The suspended player, fading out under the results screen.
        canvas.out.extend(player);
        super::select::results::draw(&mut canvas, layers, white, viewport, pixel_ratio, select, results, fin, &self.assets, r, clock, beat);
        true
    }

    /// The PlayerLoader's exit over the first moments of gameplay (`real`
    /// ms in): its screen under the player, then the player's entrance
    /// (`entry`: the transform and alpha for the quads drawn after
    /// `under`), then the global chrome.
    pub fn draw_loader_exit(&self, out: &mut Vec<Quad>, white: u32, canvas_size: [f32; 2], real: f64, under: usize) {
        let Some(select) = &self.spec.select else { return };
        let Some(loader) = &select.loader else { return };
        if real >= super::select::loader::EXIT_WINDOW {
            return;
        }
        let viewport = super::hud::HudViewport::on_surface(canvas_size, self.surface);
        let push = loader.push();
        let l = push + real;
        if let Some((xform, alpha)) = super::select::loader::player_entry(viewport, push, real) {
            for q in &mut out[under..] {
                *q = q.reproject(xform);
                q.colours.iter_mut().for_each(|c| c[3] *= alpha);
                if let Some(mask) = &mut q.mask {
                    mask.border_colour[3] *= alpha;
                }
            }
        }
        let player: Vec<Quad> = out.drain(under..).collect();
        let background = self.spec.background.and_then(|i| self.assets.get(i));
        let mut canvas = Canvas::new(out, white);
        super::select::loader::draw_screen(&mut canvas, white, viewport, select, loader, &self.assets, background, l);
        canvas.out.extend(player);
        let confirmed = super::select::timeline::confirm(select.rate);
        super::select::loader::draw_globals(&mut canvas, white, viewport, select, loader, &self.assets, confirmed + l);
    }

    /// The background's hand-over from the PlayerLoader, if there was one.
    fn background_entry(&self) -> Option<super::background::Entry> {
        let select = self.spec.select.as_ref()?;
        select.loader.as_ref()?;
        Some(super::background::Entry { update_hz: select.carousel.update_hz })
    }

    pub fn spec(&self) -> &SceneSpec {
        &self.spec
    }

    pub(crate) fn assets_mut(&mut self) -> &mut Assets {
        &mut self.assets
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn classify_textures(&self, groups: &mut std::collections::HashMap<u32, &'static str>) {
        let [select, start, end] = self.spec.texture_boundaries;
        for (i, texture) in self.spec.textures.iter().enumerate() {
            let Some(tex) = self.assets.get(i) else { continue };
            let group = if texture.file.starts_with("font:") {
                "fonts"
            } else if self.spec.background == Some(i) {
                "background"
            } else if (start..end).contains(&i) {
                "lazerResults"
            } else if i >= select && self.spec.select.is_some() {
                "lazerSelect"
            } else {
                "lazerPlay"
            };
            groups.entry(tex.slot).or_insert(group);
        }
    }

    pub fn timing(&self) -> super::skip::PlayTiming {
        self.timing
    }

    /// The rows that can be on screen at `now`: from the start of anything
    /// still fading or held, to the top of the stage plus a tail's height.
    pub fn visible_rows(&self, notes: &NoteData, now: f64) -> (usize, usize) {
        let back = now - f64::from(notes.max_hold_ms) - 1000.0;
        let start = notes.rows.partition_point(|r| f64::from(r.time) < back);
        let length = self.layout.scroll_length().max(1.0);
        let ahead = self.scroll.relative_position(now) + f64::from((self.layout.height + 100.0) / length);
        let end = notes.rows.partition_point(|r| self.scroll.relative_position(f64::from(r.time)) <= ahead);
        (start, end.max(start))
    }

    /// A `DrawableNote`'s `Colour` (`updateSnapColour`): its snap's colour
    /// when timing-based note colouring is on, else white.
    fn snap_tint(&self, time: f64) -> [f32; 4] {
        if !self.spec.settings.timing_based_note_colouring {
            return [1.0; 4];
        }
        divisor_colour(closest_beat_divisor(&self.control, time))
    }

    /// The (time, pressed) transitions of a column up to `now`, newest last.
    pub(crate) fn column_presses(&self, column: usize, now: f64) -> &[(f64, bool)] {
        let list = &self.presses[column];
        &list[..list.partition_point(|&(t, _)| t <= now)]
    }

    /// A column's recent key transitions and `now` on the game-wide clock
    /// (real ms: chart ms ÷ rate), for the pieces `Column` puts on it. The
    /// replays only look at the latest few transitions.
    fn game_clock_presses(&self, column: usize, now: f64) -> (Vec<(f64, bool)>, f64) {
        const RECENT: usize = 64;
        let presses = self.column_presses(column, now);
        let tail = &presses[presses.len().saturating_sub(RECENT)..];
        (tail.iter().map(|&(t, down)| (t / self.rate, down)).collect(), now / self.rate)
    }

    pub(crate) fn skin_lane_colour(&self, k: usize) -> [f32; 4] {
        let accent = self.spec.stage.columns[k].accent;
        match (self.spec.stage.pieces.column_background, &self.spec.legacy) {
            (Piece::Legacy, Some(stage)) => legacy::doubled_alpha(stage.columns[k].background_colour),
            (Piece::Argon, _) => argon::column_fill(accent),
            (Piece::Empty, _) => [0.0; 4],
            _ => default::column_fill(accent),
        }
    }

    fn draw_backgrounds(&self, canvas: &mut Canvas<'_>, now: f64, draw_fill: bool, overrides: &[Option<[u8; 4]>]) {
        let l = &self.layout;
        let pieces = &self.spec.stage.pieces;
        match (pieces.stage_background, &self.spec.legacy) {
            (Piece::Empty | Piece::Argon, _) => {}
            (Piece::Legacy, Some(stage)) => {
                legacy::stage_background(canvas, l, stage, &self.assets, draw_fill, overrides);
            }
            _ if draw_fill => default::stage_background(canvas, l, overrides),
            _ => {}
        }
        if pieces.column_background == Piece::Empty {
            return;
        }
        let to_screen = l.to_screen();
        for (k, &(x, w)) in l.columns.iter().enumerate() {
            let (presses, clock) = self.game_clock_presses(k, now);
            if let (Piece::Legacy, Some(stage)) = (pieces.column_background, &self.spec.legacy) {
                legacy::column_light(canvas, l, k, &stage.columns[k], &self.assets, &presses, clock);
                continue;
            }
            let accent = self.spec.stage.columns[k].accent;
            let flash = default::column_flash(&presses, clock);
            let fill = match (draw_fill, overrides.get(k)) {
                (false, _) => None,
                (true, Some(Some(rgba))) => Some(colour(*rgba)),
                _ => Some(self.skin_lane_colour(k)),
            };
            let rect = [x, 0.0, w, l.height];
            if pieces.column_background == Piece::Argon {
                argon::column_background(canvas, to_screen, rect, accent, flash, fill);
            } else {
                default::column_background(canvas, to_screen, rect, accent, flash, fill);
            }
        }
    }

    pub fn draw(
        &self, out: &mut Vec<Quad>, white: u32, notes: &NoteData, now: f64, judged: &Judged<'_>,
        overrides: &[Option<[u8; 4]>],
    ) {
        let l = &self.layout;
        let pieces = &self.spec.stage.pieces;
        let mut canvas = Canvas::new(out, white);
        let draw_fill = judged.completed.is_none_or(|completed| now < completed);
        self.draw_backgrounds(&mut canvas, now, draw_fill, overrides);
        if pieces.bar_line != Piece::Empty {
            // "Barlines mask": vertical masking over the inner height.
            let clip = l.screen_rect([l.width / 2.0 - 683.0, 0.0, 1366.0, l.height]);
            canvas.clipped(clip, |c| self.draw_bar_lines(c, now));
        }
        let rows = self.visible_rows(notes, now);
        let gameplay = super::visual_mods::Gameplay {
            events: judged.events,
            breaks: &self.breaks,
            completed: judged.completed,
            start: self.timing.start,
        };
        let covers: Vec<_> = self.spec.visual_mods.covers.iter().map(|c| c.state(&gameplay, self.spec.stage.hit_position, now)).collect();
        canvas.clipped(l.columns_clip(), |c| {
            for k in 0..l.columns.len() {
                self.draw_column(c, notes, now, judged, k, rows, &covers);
            }
        });
        if let (Piece::Legacy, Some(stage)) = (pieces.stage_foreground, &self.spec.legacy) {
            legacy::stage_foreground(&mut canvas, l, stage, &self.assets, now);
        }
        let shown = judged.results.partition_point(|r| r.time <= now);
        if let Some(result) = shown.checked_sub(1).map(|i| &judged.results[i]) {
            self.draw_judgement(&mut canvas, result, now - result.time);
        }
        // Each column's top level: the Argon key area (proxied there while
        // the column loads), its explosions, then the hold lights.
        let recent = &judged.results[judged.results.partition_point(|r| r.time <= now - EXPLOSION_DURATION)..shown];
        for k in 0..l.columns.len() {
            if pieces.key_area == Piece::Argon {
                let (presses, clock) = self.game_clock_presses(k, now);
                argon::key_area(&mut canvas, l, k, self.spec.stage.columns[k].accent, &presses, clock);
            }
            for result in recent.iter().filter(|r| r.column == k && r.is_hit()) {
                self.draw_explosion(&mut canvas, k, result, now - result.time);
            }
            self.draw_hold_lights(&mut canvas, notes, now, judged, k, rows);
        }
        // `ModFlashlight`: in `DrawableRuleset.Overlays`, over the playfield.
        if let Some(flashlight) = &self.spec.visual_mods.flashlight {
            flashlight.draw(&mut canvas, &gameplay, now, self.surface, l.scale);
        }
    }

    /// The beatmap background under the playfield; `video` maps chart ms
    /// to real ms since play started.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_background(
        &self, out: &mut Vec<Quad>, layers: &mut Vec<crate::gpu::quad::BlurLayer>, white: u32, canvas_size: [f32; 2],
        now: f64, completed: Option<f64>, clock: &super::skip_overlay::PlayClock,
    ) {
        let video = |chart: f64| clock.real(chart);
        let video: &dyn Fn(f64) -> f64 = &video;
        let mut canvas = Canvas::new(out, white);
        let viewport = super::hud::HudViewport::on_surface(canvas_size, self.surface);
        if let Some(tex) = self.spec.background.and_then(|i| self.assets.get(i)) {
            super::background::draw(
                &mut canvas, layers, tex, viewport, self.surface[0] / canvas_size[0], &self.spec.settings, &self.breaks,
                self.spec.storyboard.replaces_background, self.timing.start, now, completed, video,
                self.background_entry(),
            );
        }
        // `LetterboxOverlay` sits in the underlay, under the playfield.
        if self.letterbox {
            super::break_overlay::draw_letterbox(&mut canvas, viewport, &self.breaks, self.timing.start, now);
        }
    }

    /// `BreakOverlay`, over the HUD and under the skip overlays.
    pub(crate) fn draw_break(
        &self, out: &mut Vec<Quad>, layers: &mut Vec<crate::gpu::quad::BlurLayer>, white: u32, canvas_size: [f32; 2],
        now: f64, progress: &super::break_overlay::Progress,
    ) {
        let mut canvas = Canvas::new(out, white);
        let viewport = super::hud::HudViewport::on_surface(canvas_size, self.surface);
        super::break_overlay::draw(
            &mut canvas, layers, viewport, self.surface[0] / canvas_size[0], &self.spec, &self.assets, &self.breaks,
            self.timing.start, now, progress,
        );
    }

    /// `HUDOverlay`: the failing layer, then the HUD components faded by
    /// the visibility mode. Returns the bottom of the lowest top-right
    /// component (HUD units) and the hidden targets' alpha.
    pub(crate) fn draw_hud(
        &self, out: &mut Vec<Quad>, white: u32, canvas_size: [f32; 2], frame: super::hud::legacy::Frame<'_>,
    ) -> (Option<f32>, f32) {
        let mut canvas = Canvas::new(out, white);
        let viewport = super::hud::HudViewport::on_surface(canvas_size, self.surface);
        super::failing_layer::draw(&mut canvas, viewport, &self.spec.settings, frame);
        let mode = self.spec.settings.hud_visibility_mode.as_str();
        let (initial, changes) = if mode == "HideDuringGameplay" {
            self.breaks.playing_changes(frame.play_start, frame.now, frame.completed)
        } else {
            (false, Vec::new())
        };
        let changes: Vec<(f64, bool)> = changes.into_iter().map(|(time, playing)| (frame.clock.real(time), playing)).collect();
        let alpha = hud_alpha(mode, (initial, &changes), frame.clock.real(frame.now));
        let hud = &self.spec.hud;
        if alpha <= 0.0 {
            // Hidden targets still lay out (the top-right elements follow).
            let mut hidden = Vec::new();
            let mut scratch = Canvas::new(&mut hidden, white);
            return (hud.draw(&mut scratch, viewport, &self.spec, &self.assets, frame, &self.hud_data, &self.presses), 0.0);
        }
        let mut lowest = None;
        canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
            lowest = hud.draw(canvas, viewport, &self.spec, &self.assets, frame, &self.hud_data, &self.presses);
        });
        (lowest, alpha)
    }

    /// The play's breaks (`IsBreakTime`).
    pub(crate) fn breaks(&self) -> &super::beatmap::BreakTracker {
        &self.breaks
    }

    /// The HUD's mod display at real ms `real`; `lowest_top` from
    /// [`Self::draw_hud`].
    pub(crate) fn draw_replay(
        &self, out: &mut Vec<Quad>, white: u32, canvas_size: [f32; 2], real: f64, lowest_top: Option<f32>, hud_alpha: f32,
    ) {
        let Some(replay) = &self.spec.replay else { return };
        let mut canvas = Canvas::new(out, white);
        let viewport = super::hud::HudViewport::on_surface(canvas_size, self.surface);
        replay.draw(&mut canvas, viewport, &self.assets, lowest_top, hud_alpha, real);
    }

    /// The intro and outro skip overlays, over the HUD and break overlay
    /// (`Player.createOverlayComponents`); `completed` is when the score
    /// completed.
    pub(crate) fn draw_skip(
        &self, out: &mut Vec<Quad>, white: u32, canvas_size: [f32; 2], now: f64,
        clock: &super::skip_overlay::PlayClock, completed: Option<f64>,
    ) {
        use super::skip_overlay::SkipOverlay;
        let mut canvas = Canvas::new(out, white);
        let viewport = super::hud::HudViewport::on_surface(canvas_size, self.surface);
        let real = clock.real(now);
        let overlays = [
            SkipOverlay::intro(self.timing.start, self.timing.gameplay_start, clock),
            SkipOverlay::outro(&self.spec.storyboard, &self.spec.settings, self.timing.start, completed, clock),
        ];
        for overlay in overlays.into_iter().flatten() {
            overlay.draw(&mut canvas, viewport, &self.assets, clock, real);
        }
    }

    fn draw_judgement(&self, canvas: &mut Canvas<'_>, result: &LazerResult, since: f64) {
        let l = &self.layout;
        match (&self.spec.judgements[result.result], &self.spec.legacy) {
            (JudgementPiece::Default, _) => {
                if let Some(font) = &self.assets.venera_bold {
                    if since < default::judgement_lifetime(result.result) {
                        default::judgement(canvas, l, font, result, since);
                    }
                }
            }
            (JudgementPiece::Argon, _) => {
                if let Some(font) = &self.assets.torus_regular {
                    if since < argon::JUDGEMENT_LIFETIME {
                        argon::judgement(canvas, l, font, result, since);
                    }
                }
            }
            (JudgementPiece::Legacy(anim), Some(stage)) => {
                if since < legacy::JUDGEMENT_LIFETIME {
                    legacy::judgement(canvas, l, stage, anim, &self.assets, result, since);
                }
            }
            _ => {}
        }
    }

    fn draw_explosion(&self, canvas: &mut Canvas<'_>, k: usize, result: &LazerResult, since: f64) {
        let l = &self.layout;
        match (self.spec.stage.pieces.hit_explosion, &self.spec.legacy) {
            (Piece::Empty, _) => {}
            (Piece::Legacy, Some(stage)) => {
                let column = &stage.columns[k];
                if let Some(anim) = &column.explosion {
                    legacy::explosion(canvas, l, l.columns[k], anim, &self.assets, column.explosion_scale, since);
                }
            }
            (Piece::Argon, _) => argon::explosion(canvas, l, l.columns[k], self.spec.stage.columns[k].accent, since),
            _ => default::explosion(canvas, l, l.columns[k], self.spec.stage.columns[k].accent, result, since),
        }
    }

    /// `LegacyBodyPiece`'s `lightingL`, added to the column's top level
    /// while its hold is held.
    fn draw_hold_lights(&self, canvas: &mut Canvas<'_>, notes: &NoteData, now: f64, judged: &Judged<'_>, k: usize, (start, end): (usize, usize)) {
        let (Piece::Legacy, Some(stage)) = (self.spec.stage.pieces.hold_note_body, &self.spec.legacy) else { return };
        let column = &stage.columns[k];
        let Some(anim) = &column.hold_light else { return };
        for i in start..end {
            if notes.rows[i].cells[k] != NoteCell::HoldHead {
                continue;
            }
            let Some(intervals) = judged.intervals.get(&(i, k)) else { continue };
            let alpha = legacy::hold_light_alpha(intervals, now);
            let since = intervals.iter().rev().find(|iv| iv.0 <= now).map_or(now, |iv| iv.0);
            if alpha <= 0.0 {
                continue;
            }
            if let Some(tex) = self.assets.get(anim.frame(now - since)) {
                legacy::hold_light(canvas, &self.layout, self.layout.columns[k], tex, column.hold_light_scale, alpha);
            }
        }
    }

    fn draw_bar_lines(&self, canvas: &mut Canvas<'_>, now: f64) {
        let l = &self.layout;
        let length = l.scroll_length();
        let first = self.bars.partition_point(|b| b.time < now - MISS_FADE_MS);
        for bar in &self.bars[first..] {
            let position = self.scroll.position_at(bar.time, now, length);
            if position > l.height + 10.0 {
                break;
            }
            let alpha = if now < bar.time { 1.0 } else { value_at(now, 1.0, 0.0, bar.time, bar.time + MISS_FADE_MS, Easing::None) as f32 };
            match (self.spec.stage.pieces.bar_line, &self.spec.legacy) {
                (Piece::Legacy, Some(stage)) => legacy::bar_line(canvas, l.to_screen(), l.width, l.object_edge(position), stage, alpha),
                _ => default::bar_line(canvas, l.to_screen(), l.width, l.object_edge(position), bar.major, alpha),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_column(
        &self, canvas: &mut Canvas<'_>, notes: &NoteData, now: f64, judged: &Judged<'_>, k: usize, (start, end): (usize, usize),
        covers: &[super::visual_mods::CoverState],
    ) {
        let l = &self.layout;
        let pieces = &self.spec.stage.pieces;
        let (x, w) = l.columns[k];
        let accent = self.spec.stage.columns[k].accent;
        let to_screen = l.to_screen();
        let length = l.scroll_length();
        // Key areas run on the game-wide clock.
        let (presses, clock) = self.game_clock_presses(k, now);
        let presses = presses.as_slice();
        let legacy_column = self.spec.legacy.as_ref().map(|s| &s.columns[k]);
        let legacy_keys = (pieces.key_area == Piece::Legacy).then_some(legacy_column).flatten();
        let keys_under = legacy_keys.is_some_and(|c| c.keys_under_notes);
        if let (true, Some(c)) = (keys_under, legacy_keys) {
            legacy::key_area(canvas, l, k, c, &self.assets, presses, clock);
        }
        match pieces.hit_target {
            Piece::Empty | Piece::Legacy => {}
            Piece::Argon => argon::hit_target(canvas, to_screen, x, w, length),
            Piece::Default => default::hit_target(canvas, to_screen, x, w, length, accent),
        }
        let note_h = self.heights[k].note;
        let objects_from = canvas.out.len();
        // Later objects first: earlier ones draw on top.
        for i in (start..end).rev() {
            match notes.rows[i].cells[k] {
                NoteCell::Normal if pieces.note != Piece::Empty => {
                    if judged.hidden.contains(&(i, k)) {
                        continue;
                    }
                    let t = f64::from(notes.rows[i].time);
                    let miss = judged.missed.contains(&(i, k)).then_some((t + judged.late_window, true));
                    let alpha = judged_alpha(now, miss);
                    if alpha <= 0.0 {
                        continue;
                    }
                    let bottom = l.object_edge(self.scroll.position_at(t, now, length));
                    if bottom < -note_h || bottom - note_h > l.height {
                        continue;
                    }
                    canvas.tinted(self.snap_tint(t), |canvas| match (pieces.note, legacy_column) {
                        (Piece::Legacy, Some(c)) => {
                            let elapsed = now - (t - ANIMATION_LEAD_MS);
                            if let Some(tex) = c.note.as_ref().and_then(|a| self.assets.get(a.frame(elapsed))) {
                                legacy::note(canvas, to_screen, [x, bottom - note_h, w, note_h], tex, false, [1.0; 4], alpha);
                            }
                        }
                        (Piece::Argon, _) => {
                            let icon = self.assets.awesome_solid.as_ref();
                            argon::note(canvas, to_screen, [x, bottom - note_h, w], accent, icon, false, alpha);
                        }
                        _ => default::note(canvas, to_screen, [x, bottom - default::NOTE_HEIGHT, w], accent, alpha),
                    });
                }
                NoteCell::HoldHead => self.draw_hold(canvas, notes, now, judged, i, k),
                _ => {}
            }
        }
        if !covers.is_empty() {
            super::visual_mods::cover_objects(canvas.out, objects_from, covers, to_screen, [x, 0.0, w, length]);
        }
        match (pieces.key_area, legacy_keys) {
            // Argon's key area draws in the column's top level.
            (Piece::Empty | Piece::Argon, _) => {}
            (Piece::Legacy, Some(c)) => {
                if !keys_under {
                    legacy::key_area(canvas, l, k, c, &self.assets, presses, clock);
                }
            }
            _ => {
                let scale = default::key_scale(presses, clock);
                default::key_area(canvas, to_screen, [x, 0.0, w, l.height], accent, scale);
            }
        }
    }

    fn draw_hold(&self, canvas: &mut Canvas<'_>, notes: &NoteData, now: f64, judged: &Judged<'_>, head: usize, k: usize) {
        let l = &self.layout;
        let Ok(tail) = usize::try_from(notes.tail_row[head][k]) else { return };
        let (start, end) = (f64::from(notes.rows[head].time), f64::from(notes.rows[tail].time));
        let state = judged.holds.get(&(head, k)).copied().unwrap_or_default();
        let hold_alpha = judged_alpha(now, state.settle);
        if hold_alpha <= 0.0 {
            return;
        }
        let tail_alpha = hold_alpha * judged_alpha(now, state.settle);
        let length = l.scroll_length();
        let hold_length = self.scroll.length(start, end, length);
        let bottom = l.object_edge(self.scroll.position_at(start, now, length));
        let top = bottom - hold_length;
        let Heights { head: head_h, tail: tail_h, .. } = self.heights[k];
        if top - tail_h > l.height || bottom < -(head_h + tail_h) {
            return;
        }
        // `Head.IsHit`: a regrab after a missed head does not count.
        let head_hit = judged.hidden.contains(&(head, k));
        // The sizing container: shrinks to the hit position while held.
        let sizing = if now < start || hold_length <= 0.0 || !head_hit {
            1.0
        } else {
            let at = state.drop.filter(|&d| d <= now).unwrap_or(now);
            let past = -self.scroll.position_at(start, at, length);
            1.0 - past / hold_length
        };
        let sizing_bottom = top + sizing * hold_length;
        let (x, w) = l.columns[k];
        let accent = self.spec.stage.columns[k].accent;
        let to_screen = l.to_screen();
        let holding = judged.held.contains(&(head, k)) || judged.reheld.contains(&(head, k));
        let holding_since = state.holding_since.filter(|_| holding);
        // `maskedContents`: from the tail's top to half under the head.
        let mask = l.screen_rect([x, top - tail_h, w, sizing_bottom - head_h / 2.0 - (top - tail_h)]);
        let pieces = &self.spec.stage.pieces;
        let legacy = self.spec.legacy.as_ref().map(|s| (s, &s.columns[k]));
        // `DrawableHoldNote.MissingStartTime`: the head's miss, the first
        // break or the tail's miss, whichever came first.
        let head_missed = judged.missed.contains(&(head, k)).then_some(start + judged.late_window);
        let tail_missed = state.settle.filter(|s| s.1).map(|s| s.0);
        let missing = [head_missed, state.drop, tail_missed].into_iter().flatten().reduce(f64::min);
        let tint = legacy::missing_dim(now, missing);
        let elapsed = now - (start - ANIMATION_LEAD_MS);
        // `ArgonHoldNoteHittingLayer`, bound to `IsHolding`.
        let hitting = judged.intervals.get(&(head, k)).map_or(0.0, |iv| argon::hitting_alpha(iv, now));
        let legacy_tex = |anim: Option<&super::spec::Anim>, elapsed: f64| anim.and_then(|a| self.assets.get(a.frame(elapsed)));
        canvas.clipped(mask, |c| {
            let body = [x, top - tail_h / 2.0, w, hold_length - head_h / 2.0 + tail_h / 2.0];
            match (pieces.hold_note_body, legacy) {
                (Piece::Empty, _) => {}
                (Piece::Legacy, Some((stage, lc))) => {
                    // Plays only while held, from its first frame.
                    let frame = holding_since.map_or(0.0, |s| now - s);
                    if let Some(tex) = legacy_tex(lc.body.as_ref(), frame) {
                        legacy::body(c, to_screen, body, tex, stage.body_stretch, tint, hold_alpha);
                    }
                }
                (Piece::Argon, _) => argon::hold_body(c, to_screen, body, accent, hitting, hold_alpha),
                _ => default::hold_body(c, to_screen, body, accent, holding_since, now, hold_alpha),
            }
            c.tinted(self.snap_tint(end), |c| match (pieces.hold_note_tail, legacy) {
                (Piece::Empty, _) => {}
                (Piece::Legacy, Some((_, lc))) => {
                    if let Some(tex) = legacy_tex(lc.tail.as_ref(), now - (end - ANIMATION_LEAD_MS)) {
                        legacy::note(c, to_screen, [x, top - tail_h, w, tail_h], tex, true, tint, tail_alpha);
                    }
                }
                (Piece::Argon, _) => argon::hold_tail(c, to_screen, [x, top - tail_h, w], accent, hitting, tail_alpha),
                _ => default::note(c, to_screen, [x, top - tail_h, w], accent, tail_alpha),
            });
        });
        canvas.tinted(self.snap_tint(start), |canvas| match (pieces.hold_note_head, legacy) {
            (Piece::Empty, _) => {}
            (Piece::Legacy, Some((_, lc))) => {
                if let Some(tex) = legacy_tex(lc.head.as_ref(), elapsed) {
                    legacy::note(canvas, to_screen, [x, sizing_bottom - head_h, w, head_h], tex, false, tint, hold_alpha);
                }
            }
            (Piece::Argon, _) => argon::note(canvas, to_screen, [x, sizing_bottom - head_h, w], accent, None, true, hold_alpha),
            _ => default::note(canvas, to_screen, [x, sizing_bottom - head_h, w], accent, hold_alpha),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_fades_in_over_300_ms_unless_never_shown() {
        let idle = (false, &[][..]);
        assert_eq!(hud_alpha("Always", idle, 0.0), 0.0);
        assert_eq!(hud_alpha("HideDuringGameplay", idle, 300.0), 1.0);
        assert!((hud_alpha("Always", idle, 150.0) - Easing::OutQuint.apply(0.5) as f32).abs() < 1e-6);
        assert_eq!(hud_alpha("Never", idle, 5000.0), 0.0);
    }

    #[test]
    fn hide_during_gameplay_shows_the_hud_only_while_not_playing() {
        // Shown before gameplay starts, hidden from 2000 ms, shown again
        // for a break from 10 000 ms.
        let flips = [(2000.0, true), (10_000.0, false)];
        let playing = (false, &flips[..]);
        assert_eq!(hud_alpha("HideDuringGameplay", playing, 1000.0), 1.0);
        assert_eq!(hud_alpha("HideDuringGameplay", playing, 2300.0), 0.0);
        assert!((hud_alpha("HideDuringGameplay", playing, 10_150.0) - Easing::OutQuint.apply(0.5) as f32).abs() < 1e-6);
        assert_eq!(hud_alpha("Always", playing, 5000.0), 1.0);
        // Playing from the start: never faded in.
        assert_eq!(hud_alpha("HideDuringGameplay", (true, &[][..]), 5000.0), 0.0);
    }

    #[test]
    fn judged_objects_vanish_or_fade_in() {
        assert_eq!(judged_alpha(100.0, None), 1.0);
        assert_eq!(judged_alpha(100.0, Some((50.0, false))), 0.0);
        assert_eq!(judged_alpha(40.0, Some((50.0, true))), 1.0);
        // Easing.In: 1 − 0.5² at the midpoint.
        assert_eq!(judged_alpha(125.0, Some((50.0, true))), 0.75);
        assert_eq!(judged_alpha(200.0, Some((50.0, true))), 0.0);
    }
}
