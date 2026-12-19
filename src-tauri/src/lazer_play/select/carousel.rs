//! lazer's song select carousel in motion: item layout for a
//! selection, the scroll, and the pooled panels coming and going.
//!
//! Lazer source: osu.Game/Graphics/Carousel/Carousel.cs (layout, display
//! range, panel spawning and expiry, `offsetX`), osu.Game/Screens/Select/
//! BeatmapCarousel.cs (spacing, pools), Panel.cs, PanelSetBackground.cs,
//! osu-framework ScrollContainer.cs (`ScrollTo`, exponential approach),
//! Interpolation.cs (`DampContinuously`), Graphics/Pooling (LIFO pools,
//! `PrepareForUse` on the first update).
//!
//! Panels spawn at the previous panel's interpolated position and pools
//! hand back recycled panels first, so the state depends on history: it
//! is simulated from the scene's start in steps of lazer's update thread
//! on the user's machine (`CarouselSpec::update_hz`), with the exponential
//! motions continued in closed form to the exact time asked for.

use super::spec::{CarouselSpec, PanelSpec};

/// `CarouselItem.DEFAULT_HEIGHT`.
pub const DEFAULT_HEIGHT: f32 = 45.0;
/// `BeatmapCarousel.SPACING`.
pub const SPACING: f32 = 3.0;
/// `BeatmapCarousel.DistanceOffscreenToPreload`.
const PRELOAD: f32 = 100.0;
/// osu-framework `ScrollContainer.DistanceDecayJump`.
const DISTANCE_DECAY_JUMP: f64 = 0.01;
/// `Carousel.Update`: `DampContinuously(…, 50, …)`.
const DRAW_Y_HALF_TIME: f64 = 50.0;
/// The logo spectrum's fixed decay step (chrome/logo.rs).
pub const STEP_MS: f64 = 1000.0 / 60.0;
/// Without a known rate: a 60 Hz display under osu-framework's default
/// `FrameSync.Limit2x` (Platform/GameHost.cs `updateFrameSyncMode`).
const DEFAULT_UPDATE_HZ: f64 = 240.0;
/// `PanelBeatmapStandalone.PrepareForUse`: the background is requested
/// 50 ms later.
const BACKGROUND_DELAY: f64 = 50.0;
/// `SongSelect.DIFFICULTY_CALCULATION_DEBOUNCE`.
const DIFFICULTY_DELAY: f64 = 150.0;

/// The carousel's box in UI units and its bleeds (`SongSelect`):
/// `BleedTop = FilterControl.HEIGHT_FROM_SCREEN_TOP + 5`,
/// `BleedBottom = ScreenFooter.HEIGHT + 5`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub bleed_top: f32,
    pub bleed_bottom: f32,
}

impl Geometry {
    /// `visibleHalfHeight`.
    pub fn half(&self) -> f32 {
        (self.height + self.bleed_top + self.bleed_bottom) / 2.0
    }
}

/// `BeatmapCarousel.GetSpacingBetweenPanels` with difficulties split out
/// (`BeatmapSetsGroupedTogether` false).
fn spacing(items: &[PanelSpec], top: usize, bottom: usize, selected: usize) -> f32 {
    if items[top].is_group() != items[bottom].is_group() {
        return SPACING * 2.0;
    }
    if top == selected || bottom == selected {
        return SPACING * 2.0;
    }
    -SPACING
}

/// `CarouselYPosition` of each window item for a selection
/// (`refreshAfterSelection`, starting at `visibleHalfHeight`), and the
/// layout height (`yPos + visibleHalfHeight`).
pub fn layout(spec: &CarouselSpec, geometry: &Geometry, selected: usize) -> (Vec<f32>, f32) {
    let mut y = geometry.half() + spec.before;
    let mut out = Vec::with_capacity(spec.items.len());
    for i in 0..spec.items.len() {
        if i > 0 {
            y += spacing(&spec.items, i - 1, i, selected);
        }
        out.push(y);
        y += spec.items[i].height();
    }
    (out, y + spec.after + geometry.half())
}

/// `Carousel.offsetX`: the carousel's curve.
pub fn offset_x(dist: f32, half_height: f32) -> f32 {
    const CIRCLE_RADIUS: f32 = 3.0;
    let discriminant = (CIRCLE_RADIUS * CIRCLE_RADIUS - dist * dist).max(0.0);
    (CIRCLE_RADIUS - discriminant.sqrt()) * half_height
}

/// A change of selection at `time`: the item now selected (the clicked
/// panel also flashes, `Panel.Activated`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    pub time: f64,
    pub selected: usize,
    pub activated: bool,
}

/// One panel's life: what lazer's pooled drawable did while it showed an
/// item.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelLife {
    pub item: usize,
    /// `PrepareForUse` (the first update after the panel was added).
    pub prepared: f64,
    /// A recycled panel fades in from zero; a fresh one is already opaque.
    pub recycled: bool,
    /// The star rating this panel instance showed before (its display
    /// animates from it, `StarRatingDisplay`).
    pub previous_stars: f64,
    /// When it left the display range, and its `X` then.
    pub expired: Option<(f64, f32)>,
    /// The panel's background loads (`PanelSetBackground`), and whether it
    /// fades in (on screen then).
    pub background: Option<(f64, bool)>,
    /// `DrawYPosition` and the time it was last stepped to.
    draw_y: f32,
    draw_y_time: f64,
    /// `timeSinceUnpool` once the background was requested.
    since_unpool: Option<f64>,
    instance: usize,
}

/// Selection states a panel saw, by time (`Selected`, `KeyboardSelected`,
/// `Expanded` all follow the selection here).
#[derive(Clone, Debug, PartialEq)]
pub struct Selection {
    pub time: f64,
    pub item: usize,
    pub activated: bool,
}

/// The simulated carousel up to the last step.
#[derive(Clone, Debug)]
pub struct Carousel {
    pub geometry: Geometry,
    pub lives: Vec<PanelLife>,
    pub selections: Vec<Selection>,
    /// Scroll `Current` / `Target` at `time`.
    scroll: f64,
    target: f64,
    time: f64,
    layout: Vec<f32>,
    /// Pool instances' last shown stars; the two pools' free stacks hold
    /// (instance, return time).
    instances: Vec<f64>,
    /// Pool instances' `Y` from the last `ApplyCurrentToContent`, relative
    /// to the scroll's top; a panel taken from the pool is still there.
    applied_y: Vec<f32>,
    free: [Vec<(usize, f64)>; 2],
    changes: Vec<Change>,
    next: usize,
    step: u64,
}

fn pool(item: &PanelSpec) -> usize {
    usize::from(!item.is_group())
}

/// One update of lazer's update thread.
fn step_ms(spec: &CarouselSpec) -> f64 {
    1000.0 / if spec.update_hz > 0.0 { spec.update_hz } else { DEFAULT_UPDATE_HZ }
}

fn damp(current: f64, target: f64, elapsed: f64, half_time: f64) -> f64 {
    target + (current - target) * 0.5f64.powf(elapsed / half_time)
}

impl Carousel {
    /// A carousel under `changes` (sorted, the first at time 0), before its
    /// first step.
    pub fn new(spec: &CarouselSpec, geometry: Geometry, changes: Vec<Change>) -> Carousel {
        let first = changes.first().map_or(spec.selected, |c| c.selected);
        let (layout, _) = layout(spec, &geometry, first);
        let mut carousel = Carousel {
            geometry,
            lives: Vec::new(),
            selections: Vec::new(),
            scroll: 0.0,
            target: 0.0,
            time: 0.0,
            layout,
            instances: Vec::new(),
            applied_y: Vec::new(),
            free: [Vec::new(), Vec::new()],
            changes,
            next: 0,
            step: 0,
        };
        // The first filter presents with `ScrollToSelection(immediate)`.
        carousel.scroll = carousel.scroll_target(spec, first);
        carousel.target = carousel.scroll;
        carousel
    }

    pub fn simulate(spec: &CarouselSpec, geometry: Geometry, changes: &[Change], until: f64) -> Carousel {
        let mut carousel = Carousel::new(spec, geometry, changes.to_vec());
        carousel.advance(spec, until);
        carousel
    }

    /// Whether this simulation can continue to `until` (else start over).
    pub fn reusable(&self, geometry: &Geometry, changes: &[Change], until: f64) -> bool {
        self.geometry == *geometry && self.changes == changes && self.time <= until
    }

    /// Steps on to the last step at or before `until`.
    pub fn advance(&mut self, spec: &CarouselSpec, until: f64) {
        let step = step_ms(spec);
        loop {
            let t = self.step as f64 * step;
            if t > until {
                break;
            }
            let elapsed = if self.step == 0 { 0.0 } else { step };
            let mut changed = None;
            while self.next < self.changes.len() && self.changes[self.next].time <= t {
                changed = Some(self.changes[self.next]);
                self.next += 1;
            }
            self.update(spec, t, elapsed, changed, self.step == 0);
            // Panels gone for good (faded out and moved off) are dropped.
            self.lives.retain(|l| l.expired.is_none_or(|(at, _)| t < at + 200.0));
            self.step += 1;
        }
    }

    pub fn selected(&self) -> usize {
        self.selections.last().map_or(0, |s| s.item)
    }

    /// The item centre `ScrollToSelection` aims at.
    fn scroll_target(&self, spec: &CarouselSpec, item: usize) -> f64 {
        let centre = self.layout[item] + spec.items[item].height() / 2.0;
        f64::from(centre - self.geometry.half() + self.geometry.bleed_top)
    }

    fn update(&mut self, spec: &CarouselSpec, t: f64, elapsed: f64, change: Option<Change>, first: bool) {
        // `Carousel.Update`: bounds from last frame's scroll.
        let mut pending = None;
        if let Some(change) = change {
            let (layout, _) = layout(spec, &self.geometry, change.selected);
            self.layout = layout;
            self.selections.push(Selection { time: t, item: change.selected, activated: change.activated });
            pending = Some(self.scroll_target(spec, change.selected));
        }
        let upper = self.scroll as f32 - self.geometry.bleed_top;
        let lower = self.scroll as f32 + self.geometry.height + self.geometry.bleed_bottom;
        let range = self.display_range(upper - PRELOAD, lower + PRELOAD);
        self.update_displayed(spec, t, range);
        for life in self.lives.iter_mut().filter(|l| l.expired.is_none()) {
            let target = f64::from(self.layout[life.item]);
            life.draw_y = damp(f64::from(life.draw_y), target, t - life.draw_y_time, DRAW_Y_HALF_TIME) as f32;
            life.draw_y_time = t;
        }
        self.update_backgrounds(spec, t, elapsed);
        // The scroll's own update, then `UpdateAfterChildren`'s `ScrollTo`.
        self.scroll = self.target + (self.scroll - self.target) * (-DISTANCE_DECAY_JUMP * elapsed).exp();
        if let Some(target) = pending {
            self.target = target;
            if first {
                self.scroll = target;
            }
        }
        // `ApplyCurrentToContent` places every panel in the scroll, expiring
        // ones included, at `DrawYPosition - Current`.
        for life in &self.lives {
            if life.expired.is_none_or(|(at, _)| t < at + 200.0) {
                self.applied_y[life.instance] = life.draw_y - self.scroll as f32;
            }
        }
        self.time = t;
    }

    /// `getDisplayRange`: items from just before the first at or below the
    /// top bound through the last above the bottom bound.
    fn display_range(&self, top: f32, bottom: f32) -> std::ops::RangeInclusive<usize> {
        let first = self.layout.partition_point(|&y| y < top).saturating_sub(1);
        let last = self.layout.partition_point(|&y| y <= bottom).saturating_sub(1);
        first..=last
    }

    fn panel_x_now(&self, life: &PanelLife, spec: &CarouselSpec) -> f32 {
        let centre = life.draw_y - self.scroll as f32 + spec.items[life.item].height() / 2.0;
        let dist = (1.0 - (centre + self.geometry.bleed_top) / self.geometry.half()).abs();
        offset_x(dist, self.geometry.half())
    }

    fn update_displayed(&mut self, spec: &CarouselSpec, t: f64, range: std::ops::RangeInclusive<usize>) {
        let mut shown: Vec<usize> = Vec::new();
        for index in 0..self.lives.len() {
            if self.lives[index].expired.is_some() {
                continue;
            }
            let item = self.lives[index].item;
            if range.contains(&item) {
                shown.push(item);
            } else {
                let x = self.panel_x_now(&self.lives[index], spec);
                self.lives[index].expired = Some((t, x));
                let instance = self.lives[index].instance;
                self.instances[instance] = displayed_stars(&self.lives[index], spec, t);
                // Returned once `Expire`'s 200 ms `MoveToX` ends.
                self.free[pool(&spec.items[item])].push((instance, t + 200.0));
            }
        }
        let mut added = Vec::new();
        for item in range {
            if shown.contains(&item) {
                continue;
            }
            let kind = pool(&spec.items[item]);
            // LIFO: the latest returned panel first, if it is back. Pooled
            // and newly made panels alike start opaque.
            let back = self.free[kind].iter().rposition(|&(_, at)| at <= t);
            let (instance, recycled) = match back {
                Some(position) => (self.free[kind].remove(position).0, true),
                None => {
                    // `DrawablePool` made it up front, never placed: Y = 0.
                    self.instances.push(0.0);
                    self.applied_y.push(0.0);
                    (self.instances.len() - 1, false)
                }
            };
            self.lives.push(PanelLife {
                item,
                prepared: t,
                recycled,
                previous_stars: self.instances[instance],
                expired: None,
                background: None,
                draw_y: self.layout[item],
                draw_y_time: t,
                since_unpool: None,
                instance,
            });
            added.push(self.lives.len() - 1);
        }
        if added.is_empty() {
            return;
        }
        // New panels spawn at the previous on-screen panel's interpolated
        // position (not the first or the last). On screen means the drawn
        // quad meets the scroll's own box (no bleeds); a panel just taken
        // from the pool is still drawn where it last was (Carousel.cs
        // `updateDisplayedRange`, Carousel.ScrollContainer.cs).
        let scroll = self.scroll as f32;
        let mut ordered: Vec<usize> = (0..self.lives.len())
            .filter(|&i| self.lives[i].expired.is_none())
            .filter(|&i| {
                let l = &self.lives[i];
                let top = if added.contains(&i) { self.applied_y[l.instance] } else { l.draw_y - scroll };
                top < self.geometry.height && top + spec.items[l.item].height() > 0.0
            })
            .collect();
        ordered.sort_by(|&a, &b| self.layout[self.lives[a].item].total_cmp(&self.layout[self.lives[b].item]));
        for k in 1..ordered.len().saturating_sub(1) {
            if added.contains(&ordered[k]) {
                self.lives[ordered[k]].draw_y = self.lives[ordered[k - 1]].draw_y;
            }
        }
    }

    fn update_backgrounds(&mut self, spec: &CarouselSpec, t: f64, elapsed: f64) {
        let carousel_centre = self.geometry.height / 2.0;
        for i in 0..self.lives.len() {
            let life = &self.lives[i];
            if life.expired.is_some() || life.background.is_some() {
                continue;
            }
            let PanelSpec::Beatmap(panel) = &spec.items[life.item] else { continue };
            if panel.background.is_none() || t < life.prepared + BACKGROUND_DELAY {
                continue;
            }
            let centre = life.draw_y - self.scroll as f32 + spec.items[life.item].height() / 2.0;
            let wait = f64::from((carousel_centre - centre).abs() / self.geometry.height * 100.0);
            let since = match life.since_unpool {
                // `Scheduler.AddDelayed` runs on the update at or after the
                // delay; the first `loadContentIfRequired` then counts it.
                None => elapsed,
                Some(s) => s + elapsed,
            };
            if since <= wait {
                self.lives[i].since_unpool = Some(since);
                continue;
            }
            let top = centre - spec.items[life.item].height() / 2.0;
            let on_screen = top < self.geometry.height && top + spec.items[life.item].height() > 0.0;
            self.lives[i].background = Some((t, on_screen));
        }
    }

    /// The scroll position at `t` (at or after the last step).
    pub fn scroll_at(&self, t: f64) -> f32 {
        (self.target + (self.scroll - self.target) * (-DISTANCE_DECAY_JUMP * (t - self.time).max(0.0)).exp()) as f32
    }

    /// A live panel's `DrawYPosition` at `t`.
    pub fn draw_y_at(&self, life: &PanelLife, t: f64) -> f32 {
        if life.expired.is_some() {
            return life.draw_y;
        }
        damp(f64::from(life.draw_y), f64::from(self.layout[life.item]), (t - life.draw_y_time).max(0.0), DRAW_Y_HALF_TIME) as f32
    }

    /// The panel's `X` (`GetPanelXOffset`) at `t`; an expired panel keeps
    /// its last and moves 100 to the right over 200 ms (`Easing.Out`).
    pub fn panel_x_at(&self, life: &PanelLife, spec: &CarouselSpec, t: f64) -> f32 {
        if let Some((at, x)) = life.expired {
            let p = crate::framework::easing::Easing::Out.apply(((t - at) / 200.0).clamp(0.0, 1.0));
            return x + 100.0 * p as f32;
        }
        let scroll = self.scroll_at(t);
        let centre = self.draw_y_at(life, t) - scroll + spec.items[life.item].height() / 2.0;
        let dist = (1.0 - (centre + self.geometry.bleed_top) / self.geometry.half()).abs();
        offset_x(dist, self.geometry.half())
    }

    /// The selection in effect at `t`, and when it began.
    pub fn selection_at(&self, t: f64) -> Option<&Selection> {
        self.selections.iter().rev().find(|s| s.time <= t)
    }
}

/// The `StarRatingDisplay` value a panel shows at `t`: from its instance's
/// previous value to the stored rating on prepare, then to the rating for
/// the current mods once the difficulty cache answers.
pub fn displayed_stars(life: &PanelLife, spec: &CarouselSpec, t: f64) -> f64 {
    let PanelSpec::Beatmap(panel) = &spec.items[life.item] else { return 0.0 };
    let end = life.expired.map_or(t, |(at, _)| t.min(at));
    star_transform(life.previous_stars, panel.stored_stars, panel.stars, life.prepared, end)
}

/// `TransformBindableTo(displayedStars, …, Math.Min(1000, 100 + 80·|Δ|),
/// Easing.OutQuint)` for each new value.
pub fn star_transform(from: f64, stored: f64, final_stars: f64, prepared: f64, t: f64) -> f64 {
    use crate::framework::easing::{value_at, Easing};
    let duration = |a: f64, b: f64| (100.0 + 80.0 * (b - a).abs()).min(1000.0);
    let at = |start: f64, a: f64, b: f64| {
        let d = duration(a, b);
        if t >= start + d { b } else { value_at(t, a, b, start, start + d, Easing::OutQuint) }
    };
    let arrival = prepared + DIFFICULTY_DELAY;
    if t < arrival || final_stars == stored {
        return at(prepared, from, stored);
    }
    // The new transform starts from the value shown when it arrives.
    let shown = {
        let d = duration(from, stored);
        if arrival >= prepared + d { stored } else { value_at(arrival, from, stored, prepared, prepared + d, Easing::OutQuint) }
    };
    at(arrival, shown, final_stars)
}

#[cfg(test)]
mod tests {
    use super::super::spec::{BeatmapPanel, GroupPanel};
    use super::*;

    fn spec(beatmaps: usize) -> CarouselSpec {
        let mut items = vec![PanelSpec::Group(GroupPanel { expanded: true, ..Default::default() })];
        items.extend((0..beatmaps).map(|i| PanelSpec::Beatmap(BeatmapPanel {
            stored_stars: 1.0 + i as f64 * 0.1, stars: 1.0 + i as f64 * 0.1, ..Default::default()
        })));
        CarouselSpec { items, selected: 5, ..Default::default() }
    }

    fn geometry() -> Geometry {
        Geometry { x: 0.0, y: 176.0, width: 682.7, height: 537.0, bleed_top: 136.0, bleed_bottom: 55.0 }
    }

    #[test]
    fn layout_spaces_the_selection_and_overlaps_the_rest() {
        let s = spec(8);
        let (y, total) = layout(&s, &geometry(), 5);
        let half = geometry().half();
        assert_eq!(y[0], half);
        // Group → beatmap: 6; beatmap → beatmap: −3; around the selection: 6.
        assert_eq!(y[1], half + 54.0 + 6.0);
        assert_eq!(y[2], y[1] + 72.0 - 3.0);
        assert_eq!(y[5], y[4] + 72.0 + 6.0);
        assert_eq!(y[6], y[5] + 72.0 + 6.0);
        assert_eq!(total, y[8] + 72.0 + half);
    }

    #[test]
    fn settled_selection_sits_at_the_screen_middle_on_the_curve_apex() {
        let s = spec(30);
        let changes = [Change { time: 0.0, selected: 10, activated: false }];
        // Panels first unfold from the one above (spawn rule); by 1 s the
        // selection has settled.
        let c = Carousel::simulate(&s, geometry(), &changes, 1000.0);
        let life = c.lives.iter().find(|l| l.item == 10).unwrap();
        let centre = c.draw_y_at(life, 1000.0) - c.scroll_at(1000.0) + 36.0;
        assert!((centre + 136.0 - geometry().half()).abs() < 1e-3);
        assert!(c.panel_x_at(life, &s, 1000.0).abs() < 1e-3);
        assert!(!life.recycled);
    }

    #[test]
    fn scroll_approaches_a_new_selection_exponentially() {
        let s = spec(40);
        let changes = [
            Change { time: 0.0, selected: 5, activated: false },
            Change { time: 100.0, selected: 30, activated: true },
        ];
        let c = Carousel::simulate(&s, geometry(), &changes, 2000.0);
        let (layout, _) = layout(&s, &geometry(), 30);
        let target = layout[30] + 36.0 - geometry().half() + 136.0;
        assert!((c.scroll_at(2000.0) - target).abs() < 0.1);
        // Panels that passed by were returned and reused; the gone ones
        // were dropped.
        assert!(c.lives.iter().any(|l| l.recycled));
        assert!(c.lives.iter().all(|l| l.expired.is_none()));
    }

    /// Distinct tops of the live panels inside the carousel's box.
    fn on_screen(c: &Carousel, t: f64) -> usize {
        let mut tops: Vec<i32> = c.lives.iter()
            .filter(|l| l.expired.is_none())
            .map(|l| (c.draw_y_at(l, t) - c.scroll_at(t)).round() as i32)
            .filter(|&top| top > 0 && top < geometry().height as i32 - 72)
            .collect();
        tops.sort_unstable();
        tops.dedup();
        tops.len()
    }

    fn there_and_back() -> [Change; 3] {
        [
            Change { time: 0.0, selected: 5, activated: false },
            Change { time: 100.0, selected: 80, activated: true },
            Change { time: 2000.0, selected: 5, activated: true },
        ]
    }

    #[test]
    fn recycled_panels_keep_their_place_on_a_long_scroll() {
        // At 60 Hz: a rate where broken recycling would stack the panels
        // out of view.
        let s = CarouselSpec { selected: 5, update_hz: 60.0, ..spec(90) };
        let t = 2100.0;
        let c = Carousel::simulate(&s, geometry(), &there_and_back(), t);
        // Panels taken back from the pool were last drawn far off screen,
        // so they appear at their own place instead of stacking up.
        assert!(on_screen(&c, t) >= 5);
    }

    #[test]
    fn a_fast_update_rate_keeps_a_fast_scroll_on_screen() {
        // At 60 Hz the display range trails the scroll by a whole step,
        // ~700 units at the start of a long scroll.
        let s = CarouselSpec { selected: 5, update_hz: 660.0, ..spec(90) };
        let t = 2050.0;
        let c = Carousel::simulate(&s, geometry(), &there_and_back(), t);
        assert!(on_screen(&c, t) >= 5);
        let slow = CarouselSpec { update_hz: 60.0, ..s };
        assert!(on_screen(&Carousel::simulate(&slow, geometry(), &there_and_back(), t), t) < 5);
    }

    #[test]
    fn stars_count_up_to_the_stored_rating_then_to_the_mod_rating() {
        // Fresh panel from 0 to 4.5: 100 + 80·4.5 = 460 ms.
        assert_eq!(star_transform(0.0, 4.5, 4.5, 0.0, 460.0), 4.5);
        let mid = star_transform(0.0, 4.5, 6.0, 0.0, 150.0);
        assert!(mid > 0.0 && mid < 4.5);
        assert_eq!(star_transform(0.0, 4.5, 6.0, 0.0, 2000.0), 6.0);
    }
}
