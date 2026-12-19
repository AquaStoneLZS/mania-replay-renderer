//! lazer's song select (PLAN D14, L4.1): `SoloSongSelect` as the intro.
//!
//! Lazer source: osu.Game/Screens/Select/SongSelect.cs (layout),
//! osu.Game/OsuGame.cs (the toolbar offset over screens, the footer).

pub mod carousel;
pub mod chrome;
pub mod colours;
mod details;
pub mod marquee;
pub mod loader;
pub mod panels;
pub mod results;
pub mod sounds;
pub mod spec;
pub mod timeline;
pub mod wedges;

pub use spec::SelectSpec;

use super::assets::Assets;
use super::hud::HudViewport;
use super::stage::Canvas;
use carousel::{Carousel, Change, Geometry};

/// `Toolbar.HEIGHT`: screens sit below the toolbar.
pub const TOOLBAR_HEIGHT: f32 = 40.0;
/// `ScreenFooter.HEIGHT`.
pub const FOOTER_HEIGHT: f32 = 50.0;
/// `FilterControl.HEIGHT_FROM_SCREEN_TOP` (141 − its corner radius 10).
pub const FILTER_HEIGHT_FROM_SCREEN_TOP: f32 = 131.0;

/// The carousel's box in UI units: the grid's right column (`0.5` of the
/// width, 500–700 plus the widescreen bonus), padded below the filter
/// and above the footer.
pub fn carousel_geometry(size: [f32; 2]) -> Geometry {
    let [width, height] = size;
    let screen = height - TOOLBAR_HEIGHT;
    let bonus = (width / screen - 2.0).max(0.0);
    let column = (width * 0.5).clamp(500.0, 700.0 + bonus * 300.0);
    let top = FILTER_HEIGHT_FROM_SCREEN_TOP + 5.0;
    Geometry {
        x: width - column,
        y: TOOLBAR_HEIGHT + top,
        width: column,
        height: screen - FOOTER_HEIGHT - top - 5.0,
        bleed_top: top,
        bleed_bottom: FOOTER_HEIGHT + 5.0,
    }
}

/// `Panel.PulsatingBox.getFlashInterval`.
fn flash_interval(beats_per_bar: i32, depth_layer: i32) -> i64 {
    let smallest_prime_factor = |value: i32| (2..).take_while(|i| i <= &(value / i)).find(|i| value % i == 0).unwrap_or(value);
    let (mut beats, mut remaining) = (1i64, beats_per_bar);
    for _ in 0..depth_layer {
        let mut factor = smallest_prime_factor(remaining);
        if factor <= 1 {
            factor = 2;
        }
        beats *= i64::from(factor);
        if remaining % factor == 0 {
            remaining /= factor;
        }
    }
    beats
}

impl SelectSpec {
    /// Track time (chart ms) at scene time `t` (real ms since song select
    /// opened).
    fn track_time(&self, t: f64) -> f64 {
        self.preview_ms + t * self.rate
    }

    /// A `BeatSyncedContainer`'s beats firing in `(from, to]` (scene time):
    /// beats doubled until at least `min_length` long, on every such step
    /// of each red line, fired `early(step)` ms before it.
    pub(crate) fn beat_steps(&self, from: f64, to: f64, min_length: f64, early: impl Fn(f64) -> f64) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        if self.rate <= 0.0 {
            return out;
        }
        for (i, &(time, beat, _)) in self.timing.iter().enumerate() {
            if beat <= 0.0 || !beat.is_finite() {
                continue;
            }
            let (mut step, mut per) = (beat, 1i64);
            while step < min_length {
                step *= 2.0;
                per *= 2;
            }
            let lead = early(step);
            let end = self.timing.get(i + 1).map_or(f64::INFINITY, |p| p.0);
            let low = self.track_time(from) + lead;
            let mut k = (((low - time) / beat).floor() as i64).max(0);
            while out.len() < 4096 {
                let boundary = time + k as f64 * beat;
                if boundary >= end {
                    break;
                }
                let trigger = (boundary - lead - self.preview_ms) / self.rate;
                if trigger > to {
                    break;
                }
                if trigger > from && k % per == 0 {
                    out.push((trigger, step));
                }
                k += 1;
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }

    /// `PulsatingBox`'s box alpha: 1 until a flashed beat, then 0.8 within
    /// 40 ms (`Easing.Out`) and down to 0.4 over the beat (doubled up to
    /// 250 ms). Beats fire 40 ms early (`EarlyActivationMilliseconds`) and
    /// on the panel's first update.
    pub fn pulse(&self, depth_layer: i32, prepared: f64, t: f64) -> f32 {
        use crate::framework::easing::{value_at, Easing};
        if self.timing.is_empty() || self.rate <= 0.0 {
            return 1.0;
        }
        // Beat `index` of the red line in effect at track time `track`
        // (the first line also counts back before itself).
        let beat_at = |track: f64| {
            let point = self.timing.iter().rev().find(|p| p.0 <= track).unwrap_or(&self.timing[0]);
            (*point, ((track - point.0) / point.1).floor() as i64)
        };
        let qualifies = |point: (f64, f64, i32), index: i64| index.rem_euclid(flash_interval(point.2, depth_layer)) == 0;
        let (low, high) = (self.track_time(prepared) + 40.0, self.track_time(t) + 40.0);
        let mut events = Vec::new();
        let (point, index) = beat_at(low);
        if qualifies(point, index) {
            events.push((prepared, point.1));
        }
        // Each later beat boundary up to `t`, segment by segment.
        for (i, &point) in self.timing.iter().enumerate() {
            let end = self.timing.get(i + 1).map_or(f64::INFINITY, |next| next.0);
            let first = ((low - point.0) / point.1).floor() as i64 + 1;
            let first = if i == 0 { first } else { first.max(0) };
            let mut k = first;
            loop {
                let boundary = point.0 + k as f64 * point.1;
                if boundary > high || boundary >= end || events.len() >= 256 {
                    break;
                }
                if boundary > low && qualifies(point, k) {
                    events.push(((boundary - 40.0 - self.preview_ms) / self.rate, point.1));
                }
                k += 1;
            }
        }
        let mut value = 1.0f64;
        let mut last: Option<(f64, f64)> = None; // (event time, beat length)
        let at = |value: f64, (time, beat): (f64, f64), now: f64| {
            let mut length = beat;
            while length < 250.0 {
                length *= 2.0;
            }
            if now < time + 40.0 {
                value_at(now, value, 0.8, time, time + 40.0, Easing::Out)
            } else {
                value_at(now.min(time + 40.0 + length), 0.8, 0.4, time + 40.0, time + 40.0 + length, Easing::Out)
            }
        };
        for &event in &events {
            if let Some(previous) = last {
                value = at(value, previous, event.0);
            }
            last = Some(event);
        }
        match last {
            Some(event) => at(value, event, t) as f32,
            None => 1.0,
        }
    }
}

/// The text song select draws, for the native side to ship the glyphs.
pub fn texts(spec: &SelectSpec) -> Vec<(super::assets::FontUsage, String)> {
    use super::assets::FontUsage;
    let mut out = vec![
        // Star ratings and the spread's hidden count.
        (FontUsage::torus("Bold"), "0123456789.-".to_string()),
        (FontUsage::torus("Regular"), "+0123456789".to_string()),
        (FontUsage { family: "Venera", weight: "Bold" }, "SABCDF".to_string()),
    ];
    out.extend(wedges::texts(spec));
    out.extend(details::texts(spec));
    if let Some(chrome) = &spec.chrome {
        out.extend(chrome.texts());
    }
    if let Some(loader) = &spec.loader {
        out.extend(loader::texts(loader));
    }
    if let Some(results) = &spec.results {
        out.extend(results::texts(results));
    }
    for item in &spec.carousel.items {
        match item {
            spec::PanelSpec::Group(group) => {
                out.push((FontUsage::torus("SemiBold"), group.title.clone()));
                out.push((FontUsage::torus("Bold"), group.count.clone()));
            }
            spec::PanelSpec::Beatmap(panel) => {
                out.push((FontUsage { family: "Torus-Alternate", weight: "Bold" }, panel.title.clone()));
                let semibold = [&panel.artist, &panel.difficulty, &panel.author, &panel.key_count];
                out.extend(semibold.into_iter().map(|s| (FontUsage::torus("SemiBold"), s.clone())));
                out.push((FontUsage::torus("Bold"), panel.status_text.clone()));
            }
        }
    }
    out
}

/// Draws song select at scene time `t`, keeping its carousel simulation in
/// `cache` between frames.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    canvas: &mut Canvas<'_>, white: u32, viewport: HudViewport, spec: &SelectSpec, assets: &Assets,
    changes: &[Change], cache: &mut Option<Carousel>, t: f64, confirmed: f64, scene_alpha: f32,
) {
    let geometry = carousel_geometry(viewport.size);
    if !cache.as_ref().is_some_and(|c| c.reusable(&geometry, changes, t)) {
        *cache = Some(Carousel::new(&spec.carousel, geometry, changes.to_vec()));
    }
    let carousel = cache.as_mut().expect("carousel cache");
    carousel.advance(&spec.carousel, t);
    let carousel = &*carousel;
    let exit = (t >= confirmed).then_some(t - confirmed);
    let pulse = |depth: i32, prepared: f64, now: f64| spec.pulse(depth, prepared, now);
    let focus = exit.map_or(0.0, |elapsed| (300.0 * (1.0 - 0.5_f64.powf(elapsed / 100.0))) as f32);
    let ctx = panels::Ctx {
        assets, colours: colours::BLUE_SCHEME, to_screen: viewport.to_screen, white, ruleset_icon: spec.ruleset_icon,
        pulse: &pulse, focus, scene_alpha,
    };
    // The scroll's mask: the carousel's width over the bleeds.
    let clip_ui = [geometry.x, geometry.y - geometry.bleed_top, geometry.width, geometry.height + geometry.bleed_top + geometry.bleed_bottom];
    let (x0, y0) = viewport.to_screen.apply(clip_ui[0], clip_ui[1]);
    let (x1, y1) = viewport.to_screen.apply(clip_ui[0] + clip_ui[2], clip_ui[1] + clip_ui[3]);
    // Back to front: `DepthLayer + |selection − item| / DrawHeight`, expired
    // panels behind everything.
    let selected_y = carousel.selection_at(t).map(|s| s.item).unwrap_or(spec.carousel.selected);
    let (layout, _) = carousel::layout(&spec.carousel, &geometry, selected_y);
    let depth = |life: &carousel::PanelLife| {
        let item = &spec.carousel.items[life.item];
        let layer = if item.is_group() { -2.0 } else { 0.0 };
        let d = layer + (layout[selected_y] - layout[life.item]).abs() / geometry.height;
        if life.expired.is_some() { d + 1024.0 } else { d }
    };
    let mut order: Vec<&carousel::PanelLife> = carousel.lives.iter().collect();
    order.sort_by(|a, b| depth(b).total_cmp(&depth(a)));
    canvas.clipped([x0, y0, x1, y1], |canvas| {
        for life in order {
            panels::draw(canvas, &ctx, carousel, &spec.carousel, life, t);
        }
    });
    let selections = timeline::details(changes, confirmed);
    let active = selections.partition_point(|&(at, _)| at <= t);
    if let Some(&(shown, item)) = selections.get(active.saturating_sub(1)) {
        let find = |item| spec.details.iter().find(|d| d.item == item);
        if let Some(details) = find(item) {
            let previous = selections[..active.saturating_sub(1)].last()
                .and_then(|&(at, item)| find(item).map(|d| (at, d)));
            let start = previous.map_or(0.0, |(_, d)| d.stars);
            let stars = carousel::star_transform(start, details.stored_stars, details.stars, shown, t);
            let (slide, alpha) = exit.map_or((0.0, 1.0), |ms| wedges::pop_out(ms, -150.0));
            let left = HudViewport { to_screen: viewport.to_screen.compose(&crate::gpu::quad::Affine::rect(slide, 0.0, 1.0, 1.0)), ..viewport };
            canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
                let mut pen = wedges::Pen { canvas, assets, white };
                // Every display change resets the title and artist marquees.
                let history: Vec<(f64, &spec::BeatmapDetails)> = selections[..active].iter()
                    .filter_map(|&(at, item)| find(item).map(|d| (at, d)))
                    .collect();
                wedges::draw_title(&mut pen, spec, details, &history, left.to_screen, left.size, 0.0, t, stars);
                details::draw(&mut pen, spec, details, &history, left, t, shown, previous);
            });
        }
    }
    if let Some(chrome) = &spec.chrome {
        let mut pen = wedges::Pen { canvas, assets, white };
        chrome.draw(&mut pen, spec, viewport, geometry, t, exit, spec.loader.is_none());
    }
}

/// A click may only select a difficulty from the replay's beatmap set.
#[cfg(target_arch = "wasm32")]
pub(crate) fn hit_difficulty(spec: &SelectSpec, size: [f32; 2], changes: &[Change], t: f64, x: f32, y: f32) -> Option<usize> {
    let geometry = carousel_geometry(size);
    if x < geometry.x || x >= size[0] || y < TOOLBAR_HEIGHT + FILTER_HEIGHT_FROM_SCREEN_TOP
        || y >= size[1] - FOOTER_HEIGHT {
        return None;
    }
    let carousel = Carousel::simulate(&spec.carousel, geometry, changes, t);
    let selected = carousel.selection_at(t).map_or(spec.carousel.selected, |s| s.item);
    carousel.lives.iter()
        .filter(|life| life.expired.is_none())
        .filter(|life| panels::hit(&carousel, &spec.carousel, life, t, x, y))
        .min_by_key(|life| (life.item != selected, life.item.abs_diff(selected)))
        .and_then(|life| spec.carousel.rows.iter().position(|&item| item == life.item))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carousel_takes_the_right_half_below_the_filter() {
        let g = carousel_geometry([1920.0 / (1080.0 / 768.0), 768.0]);
        assert!((g.x - 682.6667).abs() < 1e-3);
        assert_eq!((g.y, g.height, g.bleed_top, g.bleed_bottom), (176.0, 537.0, 136.0, 55.0));
        // The settled selection's centre is the screen's middle.
        assert_eq!(g.half(), (768.0 - TOOLBAR_HEIGHT) / 2.0);
    }

    #[test]
    fn flash_interval_doubles_per_depth_layer_in_four_four() {
        assert_eq!(flash_interval(4, 0), 1);
        assert_eq!(flash_interval(4, 2), 4);
        assert_eq!(flash_interval(3, 1), 3);
        assert_eq!(flash_interval(1, 1), 2);
    }

    #[test]
    fn pulse_flashes_on_beats_and_settles_at_four_tenths() {
        let spec = SelectSpec { timing: vec![(0.0, 500.0, 4)], rate: 1.0, preview_ms: 0.0, ..Default::default() };
        // The panel's first update lands on beat 0 (40 ms early counts).
        assert!((spec.pulse(0, 0.0, 40.0) - 0.8).abs() < 1e-6);
        assert!((spec.pulse(0, 0.0, 459.0) - 0.4).abs() < 0.05);
        // The next beat fires at 460 (40 early).
        assert!(spec.pulse(0, 0.0, 480.0) > 0.4);
    }
}
