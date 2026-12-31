//! Lazer source: osu.Game/Screens/Play/HUD/{DrawableGameplayLeaderboard,
//! DrawableGameplayLeaderboardScore}.cs and
//! osu.Game/Screens/Play/Leaderboards/{GameplayLeaderboardScore,
//! SoloGameplayLeaderboardProvider}.cs.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    framework::{easing::{Easing, value_at}, text::TextStyle, transforms::Track},
    gpu::{SpriteBlend, quad::{Affine, Container, Quad, Shape}},
    lazer_play::{assets::{Assets, Font, FontUsage, draw_text, measure}, stage::{Canvas, clip_quad, colour}},
};

use super::{HudEvent, HudViewport, Placement, legacy::Frame};

const SHEAR: f32 = 0.2;
const HEIGHT: f32 = 38.0;
const ROW_STEP: f32 = HEIGHT + 2.5;
const EXTENSION: f32 = 20.0;
const LEFT_WIDTH: f32 = HEIGHT * 1.5;
const X_OFFSET: f32 = HEIGHT * SHEAR + 10.0;
const DEFAULT_SIZE: [f32; 2] = [260.0 + X_OFFSET, 300.0];
const MIN_WIDTH: f32 = X_OFFSET + LEFT_WIDTH + EXTENSION + HEIGHT / 2.0 + 5.0;
const UPDATE_MS: f64 = 1000.0 / 60.0;
const SCROLL_DECAY: f64 = 0.01;
const LAYOUT_DURATION: f64 = 450.0;
const PANEL_DURATION: f64 = 500.0;
/// `DrawableGameplayLeaderboardScore.text_transition_duration`.
const TEXT_DURATION: f64 = 200.0;
/// The right layer's width when collapsed (`avatar_size / 2`).
const COLLAPSED_WIDTH: f32 = HEIGHT / 2.0;

/// Lazer source: GameplayLeaderboardScore.cs, including Highest combo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Score {
    pub username: String,
    pub total: i64,
    pub accuracy: f64,
    pub combo: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Leaderboard {
    /// Only the tracked replay row. Auto and older scenes use the session name.
    #[serde(default)]
    pub display_name: Option<String>,
    pub scores: Vec<Score>,
    pub guest_avatar: Option<usize>,
}

#[derive(Clone, Copy)]
struct Movement {
    time: f64,
    from: f32,
    target: f32,
}

impl Movement {
    fn stationary(target: f32) -> Self {
        Self { time: f64::NEG_INFINITY, from: target, target }
    }

    fn at(self, time: f64, duration: f64, easing: Easing) -> f32 {
        if self.from == self.target {
            self.target
        } else {
            value_at(time, f64::from(self.from), f64::from(self.target), self.time, self.time + duration, easing) as f32
        }
    }

    fn move_to(&mut self, time: f64, target: f32, duration: f64, easing: Easing) {
        if self.target != target {
            *self = Self { time, from: self.at(time, duration, easing), target };
        }
    }
}

fn values_at(events: &[HudEvent], time: f64) -> (i64, f64, i64) {
    events.get(events.partition_point(|e| f64::from(e.time) <= time).wrapping_sub(1))
        .map_or((0, 1.0, 0), |e| score_values(&e.values))
}

fn score_values(values: &crate::hub::HubSnapshot) -> (i64, f64, i64) {
    (values.score.round_ties_even() as i64, values.acc, i64::from(values.max_combo))
}

fn rank(scores: &[Score], score: i64) -> usize {
    // Existing scores win ties (the tracked row has a long.MaxValue tiebreaker).
    scores.partition_point(|row| row.total >= score)
}

/// Lazer source: SoloGameplayLeaderboardProvider.cs, LoadComplete and sort.
/// The provider is a direct child of ReplayPlayer, outside the gameplay
/// clock. Its repeating scheduler uses real ms. The HUD's animations use
/// gameplay ms. Time zero here is the start of the rendered gameplay.
fn rank_history(scores: &[Score], events: &[HudEvent], start: f64, now: f64, rate: f32) -> Vec<(f64, usize)> {
    let (score, _, _) = values_at(events, start);
    let mut result = vec![(start, rank(scores, score))];
    let interval = 1000.0 * f64::from(rate);
    let count = ((now - start) / interval).floor().max(0.0) as usize;
    for index in 1..=count {
        let time = start + index as f64 * interval;
        let (score, _, _) = values_at(events, time);
        let next = rank(scores, score);
        if result.last().is_some_and(|(_, previous)| *previous != next) {
            result.push((time, next));
        }
    }
    result
}

fn row_index(row: usize, tracked: usize, insertion: usize) -> usize {
    if row == tracked { insertion } else { row + usize::from(row >= insertion) }
}

fn row_animation(history: &[(f64, usize)], row: usize, tracked: usize) -> (usize, Movement, Movement) {
    let initial = row_index(row, tracked, history[0].1);
    let extended = |index| if row == tracked || index == 0 { EXTENSION } else { 0.0 };
    let mut position = Movement::stationary(initial as f32 * ROW_STEP);
    let mut extension = Movement::stationary(extended(initial));
    let mut index = initial;
    for &(time, insertion) in &history[1..] {
        index = row_index(row, tracked, insertion);
        position.move_to(time, index as f32 * ROW_STEP, LAYOUT_DURATION, Easing::OutQuint);
        extension.move_to(time, extended(index), PANEL_DURATION, Easing::OutElastic);
    }
    (index, position, extension)
}

#[derive(Clone, Copy, Default)]
struct Scroll {
    current: f64,
    previous: f64,
    target: f64,
}

/// Lazer source: osu.Framework/Graphics/Containers/ScrollContainer.cs,
/// updatePosition. ScrollTo uses the previously updated tracked row
/// position. A fixed 60 Hz real clock reproduces the update recurrence
/// for arbitrary seeks, independently of the renderer's frame rate.
fn scroll(history: &[(f64, usize)], count: usize, height: f32, frame: Frame<'_>) -> Scroll {
    let extent = f64::from((count as f32 * ROW_STEP - 2.5 - height).max(0.0));
    if extent == 0.0 {
        return Scroll::default();
    }
    let step = UPDATE_MS * f64::from(frame.rate);
    let steps = ((frame.now - frame.play_start) / step).floor().max(0.0) as usize;
    let target_of = |y| (f64::from(y) + f64::from(HEIGHT - height) / 2.0).clamp(0.0, extent);
    let mut move_y = Movement::stationary(history[0].1 as f32 * ROW_STEP);
    let mut scroll = Scroll { target: target_of(move_y.target), ..Scroll::default() };
    let mut first = 1;
    let mut next_event = history[1..].iter().peekable();
    while first <= steps {
        let next_step = next_event.peek().map_or(steps + 1, |(time, _)| {
            ((time - frame.play_start) / step).round() as usize
        });
        let last = steps.min(next_step);
        // While the track animates, its target changes on every update.
        // A stationary target can advance all remaining steps at once.
        let mut tick = first;
        while tick <= last && move_y.from != move_y.target {
            let time = frame.play_start + (tick - 1) as f64 * step;
            if time >= move_y.time + LAYOUT_DURATION {
                break;
            }
            let target = target_of(move_y.at(time, LAYOUT_DURATION, Easing::OutQuint));
            scroll.advance(target, step, 1);
            tick += 1;
        }
        if tick <= last {
            scroll.advance(target_of(move_y.target), step, last - tick + 1);
        }
        if let Some(&(time, rank)) = next_event.next() {
            move_y.move_to(time, rank as f32 * ROW_STEP, LAYOUT_DURATION, Easing::OutQuint);
        }
        first = last + 1;
    }
    scroll
}

impl Scroll {
    fn advance(&mut self, target: f64, step: f64, count: usize) {
        let at = |count| {
            let remaining = (self.current - target) * (-SCROLL_DECAY * step * count as f64).exp();
            if remaining.abs() < 1e-7 { target } else { target + remaining }
        };
        self.previous = at(count - 1);
        self.current = at(count);
        self.target = target;
    }
}

/// `CollapseDuringGameplay` (default on), saved under its snake_case name
/// (lazer source: osu.Game/Skinning/SerialisedDrawableInfo.cs).
fn collapse_during_gameplay(settings: Option<&Map<String, Value>>) -> bool {
    settings.and_then(|s| s.get("collapse_during_gameplay")).and_then(Value::as_bool).unwrap_or(true)
}

/// Lazer source: DrawableGameplayLeaderboard.cs (updateState) and
/// DrawableGameplayLeaderboardScore.cs (onExpanded): the rows expand unless
/// CollapseDuringGameplay is on while the local user is playing. The right
/// layer resizes over 500 ms (OutQuint) and the score components fade in
/// over 500 ms or out over 200 ms (OutQuint), on the HUD's real clock
/// (`expanded` flips and `time` in real ms); the state at load applies at
/// once. Returns the right layer's width and the components' alpha at `time`.
fn collapse_state(expanded_width: f32, expanded: (bool, &[(f64, bool)]), time: f64) -> (f32, f32) {
    let width_of = |expanded| if expanded { expanded_width } else { COLLAPSED_WIDTH };
    let mut width = Track::new(width_of(expanded.0));
    let mut alpha = Track::new(if expanded.0 { 1.0f32 } else { 0.0 });
    for &(at, now) in expanded.1 {
        width.push(at, PANEL_DURATION, width_of(now), Easing::OutQuint);
        if now {
            alpha.push(at, PANEL_DURATION, 1.0, Easing::OutQuint);
        } else {
            alpha.push(at, TEXT_DURATION, 0.0, Easing::OutQuint);
        }
    }
    (width.value(time), alpha.value(time))
}

/// [`collapse_state`] with CollapseDuringGameplay on, for the play from
/// chart ms `span[0]` at chart ms `span[1]`: the local user's playing
/// flips (chart ms) mapped onto the real clock.
fn row_collapse(
    breaks: &crate::lazer_play::beatmap::BreakTracker, clock: &crate::lazer_play::skip_overlay::PlayClock,
    [play_start, now]: [f64; 2], completed: Option<f64>, expanded_width: f32,
) -> (f32, f32) {
    let (playing, flips) = breaks.playing_changes(play_start, now, completed);
    let flips: Vec<(f64, bool)> = flips.into_iter().map(|(time, playing)| (clock.real(time), !playing)).collect();
    collapse_state(expanded_width, (!playing, &flips), clock.real(now))
}

impl Leaderboard {
    /// Lazer source: DrawableGameplayLeaderboard.cs, updateState and Update.
    /// A local play sets PlayingState to Playing outside breaks, so rows
    /// collapse during gameplay when CollapseDuringGameplay is enabled.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &self, canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement,
        assets: &Assets, frame: Frame<'_>, visible: bool, settings: Option<&Map<String, Value>>,
    ) {
        if !visible {
            return;
        }
        let [width, height] = placement.size(DEFAULT_SIZE, [false; 2]);
        let size = [width.max(MIN_WIDTH), height.max(HEIGHT)];
        let projection = viewport.to_screen.compose(&placement.closest_anchor_origin(viewport.size, size).transform(viewport.size, size));
        let tracked = self.scores.len();
        let history = rank_history(&self.scores, frame.events, frame.play_start, frame.now, frame.rate);
        let scroll = scroll(&history, tracked + 1, size[1], frame);
        let step = UPDATE_MS * f64::from(frame.rate);
        let elapsed = ((frame.now - frame.play_start) / step).floor() * step;
        let chart_time = frame.play_start + elapsed;
        let flow_alpha = Easing::OutQuint.apply((elapsed / 100.0).clamp(0.0, 1.0)) as f32;
        let avatar = self.guest_avatar.and_then(|index| assets.get(index));
        let (total, accuracy, combo) = frame.snapshot.map_or_else(|| values_at(frame.events, frame.now), score_values);
        let expanded_width = (size[0] - LEFT_WIDTH - EXTENSION - HEIGHT / 2.0).max(0.0);
        let (right, components) = if collapse_during_gameplay(settings) {
            row_collapse(frame.breaks, &frame.clock, [frame.play_start, frame.now], frame.completed, expanded_width)
        } else {
            (expanded_width, 1.0)
        };
        let name = self.display_name.as_deref().unwrap_or(frame.player);
        let active = Score { username: String::new(), total, accuracy, combo };
        for (i, data) in self.scores.iter().chain(std::iter::once(&active)).enumerate() {
            let (index, position, extension) = row_animation(&history, i, tracked);
            let y = position.at(chart_time, LAYOUT_DURATION, Easing::OutQuint);
            let top = y - scroll.current as f32;
            if top >= size[1] || top + HEIGHT <= 0.0 {
                continue;
            }
            let extended = extension.at(chart_time, PANEL_DURATION, Easing::OutElastic);
            let fade = row_fade(y, size[1], tracked + 1, scroll);
            let row_start = canvas.out.len();
            draw_row(canvas, assets, avatar, data, index, (i == tracked).then_some(name), [right, components], top, extended, elapsed);
            let mut end = row_start;
            for k in row_start..canvas.out.len() {
                let mut quad = canvas.out[k];
                for (corner, colour) in quad.colours.iter_mut().enumerate() {
                    let local_y = quad.xform.ty - top + if corner % 2 == 1 { quad.xform.d } else { 0.0 };
                    let alpha = fade[0] + (fade[1] - fade[0]) * local_y / HEIGHT;
                    colour[3] *= alpha.clamp(0.0, 1.0) * flow_alpha;
                }
                if let Some(quad) = clip_row(quad, size[1]) {
                    let mut projected = quad.reproject(projection);
                    if let (Some(original), Some(mask)) = (quad.mask, &mut projected.mask) {
                        // Container.DrawNode computes blend range after
                        // mapping the mask into screen space.
                        let (before_x, before_y) = original.to_mask.scale();
                        let (after_x, after_y) = mask.to_mask.scale();
                        mask.blend_range *= (after_x + after_y) / (before_x + before_y);
                    }
                    canvas.out[end] = projected;
                    end += 1;
                }
            }
            canvas.out.truncate(end);
        }
    }
}

fn row_fade(y: f32, height: f32, count: usize, scroll: Scroll) -> [f32; 2] {
    let extent = (count as f32 * ROW_STEP - 2.5 - height).max(0.0);
    if extent == 0.0 {
        return [1.0; 2];
    }
    let top = scroll.previous as f32;
    let fade_top = top + if scroll.target <= 1e-3 { 0.0 } else { HEIGHT };
    let fade_bottom = top + height - if scroll.target >= f64::from(extent) - 1e-3 { 0.0 } else { HEIGHT };
    if y + HEIGHT >= fade_bottom {
        [y, y + HEIGHT].map(|edge| (1.0 - (edge - fade_bottom) / HEIGHT).min(1.0))
    } else {
        [y, y + HEIGHT].map(|edge| (1.0 - (fade_top - edge) / HEIGHT).min(1.0))
    }
}

/// Cut in board space before applying the layout transform. Rows shear X
/// by Y, so cropping Y also moves the start of the slanted X edge.
fn clip_row(quad: Quad, height: f32) -> Option<Quad> {
    let Affine { tx, ty, c, d, .. } = quad.xform;
    let mut straight = quad;
    straight.xform.c = 0.0;
    let mut clipped = clip_quad(&straight, [f32::NEG_INFINITY, 0.0, f32::INFINITY, height])?;
    clipped.xform.tx = tx + c * ((clipped.xform.ty - ty) / d);
    clipped.xform.c = c * (clipped.xform.d / d);
    Some(clipped)
}

/// Lazer source: DrawableGameplayLeaderboardScore.cs, load, updatePanelState,
/// onExpanded. ScoreAvatar uses DrawableAvatar.cs's offline guest resource.
/// `right` is the right layer's width and the score components' alpha.
#[allow(clippy::too_many_arguments)]
fn draw_row(
    canvas: &mut Canvas<'_>, assets: &Assets, avatar: Option<crate::lazer_play::assets::Tex>,
    data: &Score, index: usize, tracked: Option<&str>, [right, components]: [f32; 2], y: f32, extension: f32, elapsed: f64,
) {
    let left = LEFT_WIDTH + extension;
    let panel = Affine { c: -SHEAR, ..Affine::rect(X_OFFSET + EXTENSION - extension, y, 1.0, 1.0) };
    let base = colour(if index == 0 { [153, 235, 71, 255] } else if tracked.is_some() { [235, 194, 71, 255] } else { [46, 87, 107, 255] });
    let tinted = |a| [base[0], base[1], base[2], a];
    let mut background = Container::new([0.0, 0.0, left + right, HEIGHT], panel);
    background.corner_radius = 10.0;
    let mask = background.mask();
    let mut fill = |x, w, top, bottom| {
        if w > 0.0 {
            canvas.push(
                Quad::new(canvas.white, panel.compose(&Affine::rect(x, 0.0, w, HEIGHT)))
                    .gradient_vertical(tinted(top), tinted(bottom)).masked(mask),
            );
        }
    };
    fill(0.0, left, 0.2, 0.5);
    fill(left, right, 0.1, 0.3);
    background.border_thickness = 2.0;
    canvas.push(Quad {
        shape: Shape::MaskBorder,
        ..Quad::new(canvas.white, panel.compose(&Affine::rect(0.0, 0.0, left + right, HEIGHT)))
            .gradient_vertical(tinted(0.2), base).masked(background.mask())
    });

    let semibold = assets.torus_semibold.as_ref();
    if let Some(font) = semibold {
        let rank = rank_text(index + 1);
        let centre = left - LEFT_WIDTH / 2.0 - (HEIGHT / 2.0 - HEIGHT * SHEAR / 2.0) / 2.0;
        let x = centre - measure(font, &rank, TextStyle { size: 14.0, ..Default::default() })[0] / 2.0;
        row_text(canvas, font, panel, [x, (HEIGHT - 14.0) / 2.0], &rank, 14.0);
    }
    let text_left = left + HEIGHT / 2.0 + 4.0;
    let text_width = (right - HEIGHT / 2.0 - 24.0).max(0.0);
    // `scoreComponents`: faded with the collapse; `Update` hides the
    // username and score under 50 wide, accuracy and combo under 150.
    if right >= 50.0 && components > 0.0 {
        canvas.tinted([1.0, 1.0, 1.0, components], |canvas| {
            // Lazer source: osu.Game/Utils/FormatUtils.cs, FormatAccuracy.
            let accuracy = accuracy_text(data.accuracy);
            let combo = format!("{}x", data.combo);
            let mut label_space = [text_width; 2];
            if right >= 150.0 {
                if let Some(font) = semibold {
                    let style = TextStyle { size: 12.0, ..Default::default() };
                    for (i, (label, line_y)) in [(&accuracy, 7.0), (&combo, HEIGHT - 5.0 - 12.0)].into_iter().enumerate() {
                        label_space[i] -= measure(font, label, style)[0];
                        row_text(canvas, font, panel, [text_left + label_space[i], line_y], label, 12.0);
                    }
                }
            }
            let name = tracked.unwrap_or(&data.username);
            let style = TextStyle { size: 14.0, ..Default::default() };
            if tracked.is_some() && !assets.text.is_empty() && semibold.is_none_or(|f| name.chars().any(|ch| f.font.glyph(ch).is_none())) {
                // Only the active replay row requests the fallback font pages.
                let usage = FontUsage::torus("SemiBold");
                let name = truncate(name, label_space[0], |s| assets.layout_text(usage, s, style).bounds[0]);
                let at = panel.compose(&Affine { c: SHEAR, ..Affine::rect(text_left, 5.0, 1.0, 1.0) });
                let shadow = at.compose(&Affine::rect(0.0, 0.06 * style.size, 1.0, 1.0));
                assets.draw_lazer_text(canvas, usage, shadow, &name, style, [0.0, 0.0, 0.0, 0.2], SpriteBlend::Normal);
                assets.draw_lazer_text(canvas, usage, at, &name, style, [1.0; 4], SpriteBlend::Normal);
            } else if let Some(font) = semibold {
                let name = truncate(name, label_space[0], |s| measure(font, s, style)[0]);
                row_text(canvas, font, panel, [text_left, 5.0], &name, 14.0);
            }
            if let Some(font) = &assets.torus_regular {
                let digits = grouped(data.total);
                let total = truncate(&digits, label_space[1], |s| measure(font, s, TextStyle { size: 16.0, ..Default::default() })[0]);
                row_text(canvas, font, panel, [text_left, HEIGHT - 5.0 - 16.0], &total, 16.0);
            }
        });
    }

    let dim = HEIGHT - 2.6;
    let avatar_x = left - dim / 2.0;
    let avatar_box = panel.compose(&Affine::rect(avatar_x, 1.3, 1.0, 1.0));
    let mut avatar_mask = Container::new([0.0, 0.0, dim, dim], avatar_box);
    avatar_mask.corner_radius = 10.0;
    let t = (elapsed / 300.0).clamp(0.0, 1.0);
    let placeholder = (1.0 - Easing::InQuint.apply(t)) as f32;
    canvas.masked_rect(&avatar_mask, [0.0, 0.0, dim, dim], [0.1, 0.1, 0.1, placeholder], SpriteBlend::Normal);
    if let Some(avatar) = avatar {
        let scale = (dim / avatar.width).min(dim / avatar.height) * 1.1;
        let image = [avatar.width * scale, avatar.height * scale];
        let alpha = Easing::OutQuint.apply(t) as f32;
        let centre = avatar_box.compose(&Affine { c: SHEAR, ..Affine::rect(dim / 2.0, dim / 2.0, 1.0, 1.0) });
        canvas.push(
            Quad::new(avatar.slot, centre.compose(&Affine::rect(-image[0] / 2.0, -image[1] / 2.0, image[0], image[1])))
                .colour([1.0, 1.0, 1.0, alpha]).masked(avatar_mask.mask()),
        );
    }
}

/// Lazer source: OsuSpriteText.cs and osu-framework
/// osu.Framework/Graphics/Sprites/SpriteText.cs (shadow).
fn row_text(canvas: &mut Canvas<'_>, font: &Font, panel: Affine, [x, y]: [f32; 2], text: &str, size: f32) {
    let position = panel.compose(&Affine { c: SHEAR, ..Affine::rect(x, y, 1.0, 1.0) });
    let style = TextStyle { size, ..Default::default() };
    let shadow = position.compose(&Affine::rect(0.0, 0.06 * size, 1.0, 1.0));
    draw_text(canvas, font, shadow, text, style, [0.0, 0.0, 0.0, 0.2], SpriteBlend::Normal);
    draw_text(canvas, font, position, text, style, [1.0; 4], SpriteBlend::Normal);
}

/// Lazer source: osu.Framework/Text/TruncatingTextBuilder.cs.
fn truncate(text: &str, width: f32, measure_width: impl Fn(&str) -> f32) -> std::borrow::Cow<'_, str> {
    if measure_width(text) <= width {
        return text.into();
    }
    let mut candidate = String::from("…");
    if measure_width(&candidate) > width {
        return "".into();
    }
    for (index, ch) in text.char_indices() {
        candidate.pop();
        candidate.push(ch);
        candidate.push('…');
        if measure_width(&candidate) > width {
            candidate.truncate(index);
            candidate.push('…');
            break;
        }
    }
    candidate.into()
}

/// The standardised and Classic numbers are the same for mania
/// (osu.Game/Scoring/Legacy/ScoreInfoExtensions.cs).
pub(super) fn grouped(total: i64) -> String {
    let digits = total.to_string();
    let mut formatted = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && formatted != "-" && (digits.len() - i) % 3 == 0 {
            formatted.push(',');
        }
        formatted.push(ch);
    }
    formatted
}

pub(crate) fn accuracy_text(accuracy: f64) -> String {
    format!("{:.2}%", (accuracy * 10_000.0).floor() / 100.0)
}

/// Lazer source: osu.Game/Utils/FormatUtils.cs, FormatRank. Only the
/// positive integer range of ranks is needed from the metric formatter.
fn rank_text(rank: usize) -> String {
    let suffixes = ["", "k", "M", "G", "T", "P", "E"];
    let mut unit = 0;
    let mut number = rank as f64;
    while number >= 1000.0 && unit + 1 < suffixes.len() {
        number /= 1000.0;
        unit += 1;
    }
    let precision = if rank < 10_000 { 10.0 } else { 1.0 };
    number = (number * precision).round_ties_even() / precision;
    if number >= 1000.0 && unit + 1 < suffixes.len() {
        number /= 1000.0;
        unit += 1;
    }
    format!("#{number}{}", suffixes[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_boards_have_no_name_override_and_only_the_active_row_uses_the_fallback_font() {
        use crate::{framework::bmfont::BmFont, lazer_play::assets::Tex};
        let board: Leaderboard = serde_json::from_str(r#"{"scores":[],"guest_avatar":null}"#).unwrap();
        assert!(board.display_name.is_none());

        let mut bytes = b"BMF\x03\x04\x14\0\0\0".to_vec();
        let mut glyph = [0u8; 20];
        glyph[..4].copy_from_slice(&('名' as u32).to_le_bytes());
        glyph[8] = 80;
        glyph[10] = 90;
        glyph[16] = 100;
        bytes.extend(glyph);
        let mut assets = Assets::default();
        assets.text.push(("Noto-Regular".into(), Font {
            font: BmFont::parse(&bytes).unwrap(),
            pages: vec![Some(Tex { slot: 42, width: 100.0, height: 100.0 })],
        }));
        let score = Score { username: "Other".into(), ..Default::default() };
        for (tracked, count) in [(None, 0), (Some("名"), 2)] {
            let mut quads = Vec::new();
            draw_row(&mut Canvas::new(&mut quads, 0), &assets, None, &score, 1, tracked, [180.0, 1.0], 0.0, 0.0, 500.0);
            assert_eq!(quads.iter().filter(|q| q.tex == 42).count(), count);
        }
        assert_eq!(score.username, "Other");
    }

    #[test]
    fn tracked_score_only_passes_strictly_lower_scores() {
        let scores = [500, 400, 400, 200].map(|total| Score { total, ..Default::default() });
        assert_eq!(rank(&scores, 400), 3);
        assert_eq!(rank(&scores, 401), 1);
    }

    #[test]
    fn accuracy_keeps_the_grade_boundary() {
        assert_eq!(accuracy_text(0.8999999), "89.99%");
        assert_eq!(accuracy_text(0.9), "90.00%");
    }

    #[test]
    fn rank_uses_metric_groups_and_rounds_before_selecting_the_suffix() {
        assert_eq!(rank_text(999), "#999");
        assert_eq!(rank_text(1250), "#1.2k");
        assert_eq!(rank_text(10_500), "#10k");
        assert_eq!(rank_text(999_999), "#1M");
    }

    #[test]
    fn dt_rank_changes_at_one_second_of_real_time() {
        let scores = [Score { total: 100, ..Default::default() }];
        let events = [HudEvent {
            time: 2000.0,
            values: crate::hub::HubSnapshot { score: 101.0, acc: 0.99, ..Default::default() },
            accuracy_bounds: [0.0, 1.0],
            pp: None,
            judgement: crate::judge::GameplayEvent {
                time: 2000.0,
                column: 0,
                object_row: None,
                inner: crate::judge::EventInner::Hit { delta: 0.0, missed: false, note_time: 2000.0 },
            },
        }];
        // DT checks at chart times 1500 and 3000 ms. The hit crosses the
        // leaderboard score between those checks.
        assert_eq!(rank_history(&scores, &events, 0.0, 2999.0, 1.5), [(0.0, 1)]);
        assert_eq!(rank_history(&scores, &events, 0.0, 3000.0, 1.5), [(0.0, 1), (3000.0, 0)]);
        assert_eq!(values_at(&events, 2000.0), (101, 0.99, 0));
    }

    #[test]
    fn reordered_rows_interpolate_using_the_flow_easing() {
        let history = [(0.0, 3), (1000.0, 1)];
        let (rank, position, _) = row_animation(&history, 3, 3);
        assert_eq!(rank, 1);
        assert_eq!(position.at(1000.0, 450.0, Easing::OutQuint), 3.0 * ROW_STEP);
        // At half time OutQuint has 1/32 of its starting distance left.
        assert_eq!(position.at(1225.0, 450.0, Easing::OutQuint), ROW_STEP * (1.0 + 2.0 / 32.0));
    }

    #[test]
    fn scroll_interpolation_can_skip_ticks_with_a_constant_target() {
        let mut scroll = Scroll::default();
        scroll.advance(50.0, 25.0, 4);
        assert!((scroll.current - 50.0 * (1.0 - (-1.0_f64).exp())).abs() < 1e-10);
        assert!((scroll.previous - 50.0 * (1.0 - (-0.75_f64).exp())).abs() < 1e-10);
    }

    #[test]
    fn clipping_preserves_the_shear_and_uvs() {
        let quad = Quad::new(0, Affine { c: -8.0, ..Affine::rect(15.0, -20.0, 60.0, 40.0) });
        let clipped = clip_row(quad, 20.0).unwrap();
        assert_eq!(clipped.xform, Affine { c: -4.0, ..Affine::rect(11.0, 0.0, 60.0, 20.0) });
        assert_eq!(clipped.uv, [0.0, 0.5, 1.0, 1.0]);
    }

    #[test]
    fn rows_collapse_while_playing_and_expand_in_breaks() {
        // Expanded at load, collapsing at 2000, expanding again at 10 000.
        let flips = [(2000.0, false), (10_000.0, true)];
        let state = |time| collapse_state(200.0, (true, &flips[..]), time);
        assert_eq!(state(1000.0), (200.0, 1.0));
        let (width, alpha) = state(2100.0);
        assert!((width - (200.0 - 181.0 * Easing::OutQuint.apply(0.2) as f32)).abs() < 1e-3);
        assert!((alpha - (1.0 - Easing::OutQuint.apply(0.5) as f32)).abs() < 1e-6);
        assert_eq!(state(2500.0), (COLLAPSED_WIDTH, 0.0));
        assert_eq!(state(10_500.0), (200.0, 1.0));
        // Collapsed at load: no transition.
        assert_eq!(collapse_state(200.0, (false, &[][..]), 0.0), (COLLAPSED_WIDTH, 0.0));
    }

    #[test]
    fn collapse_runs_on_the_real_clock_under_rate_changes() {
        use crate::lazer_play::{beatmap::BreakTracker, skip_overlay::PlayClock};
        // Gameplay starts at chart 3000 ms, i.e. real 2000 ms at 1.5×.
        let breaks = BreakTracker::new(&[], 3000.0);
        let clock = PlayClock { start: 0.0, rate: 1.5, skip: None };
        let at = |real: f64| row_collapse(&breaks, &clock, [0.0, real * 1.5], None, 200.0);
        assert_eq!(at(1999.0), (200.0, 1.0));
        // 100 real ms in: half of the 200 ms fade, a fifth of the 500 ms resize.
        let (width, alpha) = at(2100.0);
        assert!((alpha - (1.0 - Easing::OutQuint.apply(0.5) as f32)).abs() < 1e-5);
        assert!((width - (200.0 - 181.0 * Easing::OutQuint.apply(0.2) as f32)).abs() < 1e-3);
        // Done after 500 real ms, not 500 chart ms.
        assert!(at(2400.0).0 > COLLAPSED_WIDTH);
        assert_eq!(at(2500.0), (COLLAPSED_WIDTH, 0.0));
    }

    #[test]
    fn collapse_setting_reads_the_saved_snake_case_key() {
        let layout: Value = serde_json::from_str(r#"{"collapse_during_gameplay":false}"#).unwrap();
        assert!(!collapse_during_gameplay(layout.as_object()));
        assert!(collapse_during_gameplay(None));
        let other: Value = serde_json::from_str(r#"{"use_relative_size":true}"#).unwrap();
        assert!(collapse_during_gameplay(other.as_object()));
    }
}
