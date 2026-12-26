//! Gameplay HUD layout shared by the WASM preview and native export.
//! Lazer source: osu.Game/Screens/Play/HUDOverlay.cs and
//! osu.Game/Skinning/{SkinnableContainer,SerialisedDrawableInfo}.cs.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::stage::Canvas;
use crate::{
    framework::{easing::Easing, transforms::Track},
    gpu::{SpriteBlend, quad::{Affine, Container}},
    hub::HubSnapshot,
    judge::GameplayEvent,
};

pub mod defaults;
pub(crate) mod argon;
mod argon_health;
pub(crate) mod bar_error;
mod error_meter;
mod flow;
pub mod health;
mod judgement;
pub mod leaderboard;
pub mod legacy;
pub(crate) mod performance;
pub(crate) mod triangles;

const TOP_LEFT: u32 = 9;
/// `HUDOverlay.FADE_DURATION` (with `FADE_EASING`, OutQuint).
pub const FADE_DURATION: f64 = 300.0;
/// `Anchor.TopRight` (`y0 | x2`).
const TOP_RIGHT: u32 = 1 | 32;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HudLayout {
    pub global: HudLayer,
    pub mania: HudLayer,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unsupported: Vec<String>,
}

/// Values available when a replay judgement is applied. Lazer source:
/// osu.Game/Screens/Play/HUD/{GameplayScoreCounter,HitErrorMeters/HitErrorMeter}.cs.
#[derive(Clone, Debug)]
pub struct HudEvent {
    pub time: f32,
    pub values: HubSnapshot,
    pub accuracy_bounds: [f64; 2],
    pub judgement: GameplayEvent,
    pub pp: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum HudLayer {
    Default(HudSkin),
    Custom(Vec<HudDrawable>),
}

impl Default for HudLayer {
    fn default() -> Self {
        Self::Default(HudSkin::Triangles)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HudSkin {
    Legacy,
    Triangles,
    Argon,
}

/// Lazer source: osu.Game/Skinning/SerialisedDrawableInfo.cs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HudDrawable {
    pub kind: String,
    pub placement: Placement,
    pub settings: Option<Map<String, Value>>,
    pub children: Vec<HudDrawable>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub position: [f32; 2],
    pub rotation: f32,
    pub scale: [f32; 2],
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub anchor: u32,
    pub origin: u32,
    pub uses_fixed_anchor: bool,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            position: [0.0; 2],
            rotation: 0.0,
            scale: [1.0; 2],
            width: None,
            height: None,
            anchor: TOP_LEFT,
            origin: TOP_LEFT,
            uses_fixed_anchor: false,
        }
    }
}

/// Lazer source (framework): osu.Framework/Graphics/Drawable.cs,
/// RelativeAnchorPosition and RelativeOriginPosition.
fn anchor_fraction(anchor: u32) -> [f32; 2] {
    let fraction = |centred, far| {
        if anchor & centred != 0 { 0.5 } else if anchor & far != 0 { 1.0 } else { 0.0 }
    };
    [fraction(16, 32), fraction(2, 4)]
}

fn points(transform: Affine, [width, height]: [f32; 2]) -> [(f32, f32); 4] {
    [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)].map(|(x, y)| transform.apply(x, y))
}

impl Placement {
    /// Lazer source: osu.Game/Skinning/SerialisableDrawableExtensions.cs,
    /// ApplySerialisedInfo ignores zero or absent width and height and
    /// preserves the intrinsic size of auto-sized axes.
    pub fn size(self, intrinsic: [f32; 2], auto: [bool; 2]) -> [f32; 2] {
        let read = |dimension: Option<f32>, axis: usize| {
            dimension.filter(|&value| value != 0.0 && !auto[axis]).unwrap_or(intrinsic[axis])
        };
        [read(self.width, 0), read(self.height, 1)]
    }

    /// Lazer source (framework): osu.Framework/Graphics/Drawable.cs and
    /// osu.Framework/Graphics/DrawInfo.cs, DrawInfo.ApplyTransform.
    pub fn transform(self, parent: [f32; 2], size: [f32; 2]) -> Affine {
        let [anchor_x, anchor_y] = anchor_fraction(self.anchor);
        let [origin_x, origin_y] = anchor_fraction(self.origin);
        let [sx, sy] = self.scale.map(|value| {
            if value == 0.0 { 1e-3 } else { value.signum() * value.abs().max(1e-3) }
        });
        let (sin, cos) = self.rotation.to_radians().sin_cos();
        let transform = Affine {
            a: cos * sx, b: sin * sx, c: -sin * sy, d: cos * sy,
            tx: self.position[0] + anchor_x * parent[0],
            ty: self.position[1] + anchor_y * parent[1],
        };
        transform.compose(&Affine::rect(-origin_x * size[0], -origin_y * size[1], 1.0, 1.0))
    }

    /// Lazer source: osu.Game/Overlays/SkinEditor/SkinSelectionHandler.cs,
    /// ApplyClosestAnchorOrigin. The editor changes the reference points
    /// and compensates the position so all four corners stay in place.
    pub fn closest_anchor_origin(self, parent: [f32; 2], size: [f32; 2]) -> Self {
        if self.uses_fixed_anchor {
            return self;
        }
        let transform = self.transform(parent, size);
        let pivot = anchor_fraction(self.origin);
        let absolute = transform.apply(pivot[0] * size[0], pivot[1] * size[1]);
        let nearest = |relative: f32, flags: [u32; 3]| {
            if relative >= 2.0 / 3.0 { flags[2] } else if relative >= 1.0 / 3.0 { flags[1] } else { flags[0] }
        };
        let anchor = nearest(absolute.0 / parent[0], [8, 16, 32]) | nearest(absolute.1 / parent[1], [1, 2, 4]);
        let fraction = anchor_fraction(anchor);
        let corners = points(transform, size);
        let mut bounds = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
        for (x, y) in corners {
            bounds = [bounds[0].min(x), bounds[1].min(y), bounds[2].max(x), bounds[3].max(y)];
        }
        let target = [
            bounds[0] + (bounds[2] - bounds[0]) * fraction[0],
            bounds[1] + (bounds[3] - bounds[1]) * fraction[1],
        ];
        let mut best = (f32::INFINITY, TOP_LEFT, absolute);
        for origin in [9, 17, 33, 10, 18, 34, 12, 20, 36] {
            let [x, y] = anchor_fraction(origin);
            let point = transform.apply(x * size[0], y * size[1]);
            let distance = (point.0 - target[0]).hypot(point.1 - target[1]);
            if distance < best.0 {
                best = (distance, origin, point);
            }
        }
        Self {
            anchor,
            origin: best.1,
            position: [best.2.0 - fraction[0] * parent[0], best.2.1 - fraction[1] * parent[1]],
            ..self
        }
    }

    /// Lazer source (framework): osu.Framework/Graphics/Drawable.cs,
    /// RequiredParentSizeToFit. Both sides are measured from the anchor
    /// and converted from their available fractions to full parent size.
    pub fn required_parent_size(self, parent: [f32; 2], size: [f32; 2]) -> [f32; 2] {
        let fraction = anchor_fraction(self.anchor);
        let pivot = [parent[0] * fraction[0], parent[1] * fraction[1]];
        let mut required = [0.0f32; 2];
        for (x, y) in points(self.transform(parent, size), size) {
            for (axis, edge) in [x, y].into_iter().enumerate() {
                let left = if fraction[axis] > 0.0 { (pivot[axis] - edge) / fraction[axis] } else { 0.0 };
                let right = if fraction[axis] < 1.0 { (edge - pivot[axis]) / (1.0 - fraction[axis]) } else { 0.0 };
                required[axis] = required[axis].max(left).max(right);
            }
        }
        required
    }
}

/// Lazer source: osu.Game/Graphics/Containers/ScalingContainer.cs and
/// osu.Game/OsuGame.cs, full-size HUD with default desktop scaling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudViewport {
    pub size: [f32; 2],
    pub to_screen: Affine,
}

impl HudViewport {
    pub fn new([width, height]: [f32; 2]) -> Self {
        let scale = (width / 1024.0).min(height / 768.0);
        Self {
            size: [width / scale, height / scale],
            to_screen: Affine::rect(0.0, 0.0, scale, scale),
        }
    }

    /// Map the requested output canvas onto the renderer's fixed GPU surface
    /// before the output image is resized.
    pub fn on_surface(canvas: [f32; 2], surface: [f32; 2]) -> Self {
        let mut viewport = Self::new(canvas);
        viewport.to_screen = Affine::rect(0.0, 0.0, surface[0] / canvas[0], surface[1] / canvas[1])
            .compose(&viewport.to_screen);
        viewport
    }
}

impl HudLayout {
    pub(crate) fn uses_pp(&self) -> bool {
        let is_pp = |kind: &str| matches!(kind, defaults::TRIANGLES_PP | defaults::ARGON_PP);
        [&self.global, &self.mania].into_iter().enumerate().any(|(index, layer)| match layer {
            HudLayer::Default(skin) => skin.default_components(index == 0).iter().any(|kind| is_pp(kind)),
            HudLayer::Custom(nodes) => nodes.iter().any(|node| is_pp(&node.kind)),
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn collect_unsupported(&mut self) {
        fn visit(drawables: &[HudDrawable], result: &mut std::collections::BTreeSet<String>) {
            for drawable in drawables {
                if !is_in_hud_scope(&drawable.kind) {
                    result.insert(drawable.kind.clone());
                }
                visit(&drawable.children, result);
            }
        }
        let mut unsupported = std::collections::BTreeSet::new();
        for layer in [&self.global, &self.mania] {
            if let HudLayer::Custom(drawables) = layer {
                visit(drawables, &mut unsupported);
            }
        }
        self.unsupported = unsupported.into_iter().collect();
    }

    /// Lazer source: osu.Game/Screens/Play/HUDOverlay.cs, global container
    /// followed by the ruleset container. Returns the bottom (HUD units)
    /// of the lowest top-right component, which `HUDOverlay.Update`
    /// places the top-right elements under.
    pub(crate) fn draw(
        &self,
        canvas: &mut Canvas<'_>,
        viewport: HudViewport,
        spec: &super::SceneSpec,
        assets: &super::assets::Assets,
        frame: legacy::Frame<'_>,
        data: &triangles::PlayData,
        presses: &[Vec<(f64, bool)>],
    ) -> Option<f32> {
        let classic = spec.settings.classic_score_display;
        let legacy = spec
            .legacy_hud
            .as_ref()
            .map(|skin| (skin, skin.numbers(assets, frame, classic)));
        let modern = spec
            .modern_hud
            .as_ref()
            .map(|skin| (skin, triangles::Numbers::new(frame, classic)));
        // A standalone Argon judgement display only needs the glyphs.
        let argon = spec
            .argon_hud
            .as_ref()
            .filter(|_| self.uses_argon())
            .map(|skin| (skin, argon::Numbers::new(frame, classic)));
        let hud = HudDraw {
            viewport,
            frame,
            spec,
            assets,
            data,
            presses,
            legacy,
            modern,
            argon,
        };
        let global = self.global.draw(canvas, &hud, true);
        let mania = self.mania.draw(canvas, &hud, false);
        global.into_iter().chain(mania).reduce(f32::max)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn has_custom(&self, kind: &str) -> bool {
        [&self.global, &self.mania].into_iter().any(|layer| {
            matches!(layer, HudLayer::Custom(nodes) if nodes.iter().any(|node| node.kind == kind))
        })
    }

    pub(crate) fn uses_argon(&self) -> bool {
        let uses = |layer: &HudLayer| match layer {
            HudLayer::Default(skin) => *skin == HudSkin::Argon,
            HudLayer::Custom(nodes) => nodes.iter().any(|node| {
                matches!(node.kind.as_str(), defaults::ARGON_WEDGE | defaults::ARGON_SCORE | defaults::ARGON_ACCURACY
                    | defaults::ARGON_HEALTH | defaults::ARGON_PROGRESS | defaults::ARGON_KEYS
                    | defaults::ARGON_PP | defaults::ARGON_COMBO | defaults::ARGON_GLOBAL_COMBO)
            }),
        };
        uses(&self.global) || uses(&self.mania)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn uses_modern(&self) -> bool {
        let uses = |layer: &HudLayer, global| match layer {
            HudLayer::Default(skin) => *skin == HudSkin::Triangles || skin.default_components(global).contains(&defaults::ERROR),
            HudLayer::Custom(nodes) => nodes.iter().any(|node| {
                [defaults::DEFAULT_SCORE, defaults::DEFAULT_ACCURACY, defaults::DEFAULT_COMBO, defaults::DEFAULT_HEALTH,
                 defaults::DEFAULT_PROGRESS, defaults::DEFAULT_KEYS, defaults::TRIANGLES_PP, defaults::ERROR].contains(&node.kind.as_str())
            }),
        };
        uses(&self.global, true) || uses(&self.mania, false)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn uses_leaderboard(&self) -> bool {
        let uses = |layer: &HudLayer, global| match layer {
            HudLayer::Default(skin) => skin.default_components(global).contains(&defaults::BOARD),
            HudLayer::Custom(nodes) => nodes.iter().any(|node| node.kind == defaults::BOARD),
        };
        uses(&self.global, true) || uses(&self.mania, false)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn uses_legacy(&self) -> bool {
        let uses = |layer: &HudLayer| match layer {
            HudLayer::Default(skin) => *skin == HudSkin::Legacy,
            HudLayer::Custom(nodes) => nodes.iter().any(|node| {
                HudSkin::Legacy.default_components(true).contains(&node.kind.as_str())
                    || HudSkin::Legacy.default_components(false).contains(&node.kind.as_str())
            }),
        };
        uses(&self.global) || uses(&self.mania)
    }
}

/// MainHUDComponents types from the tagged defaults and the installed
/// custom mania layouts. SpectatorList is hidden during local replay
/// playback (lazer source: osu.Game/Screens/Play/HUD/SpectatorList.cs).
#[cfg(not(target_arch = "wasm32"))]
fn is_in_hud_scope(kind: &str) -> bool {
    if matches!(kind, defaults::JUDGEMENT_COUNTER | defaults::ARGON_JUDGEMENT_COUNTER | defaults::FLOW_KEYS) {
        return true;
    }
    kind == defaults::ARGON_GLOBAL_COMBO || [HudSkin::Legacy, HudSkin::Triangles, HudSkin::Argon].into_iter().any(|skin| {
        skin.default_components(true).contains(&kind) || skin.default_components(false).contains(&kind)
    })
}

/// Shared frame inputs and measurements for both HUD layers.
struct HudDraw<'a> {
    viewport: HudViewport,
    frame: legacy::Frame<'a>,
    spec: &'a super::SceneSpec,
    assets: &'a super::assets::Assets,
    data: &'a triangles::PlayData,
    presses: &'a [Vec<(f64, bool)>],
    legacy: Option<(&'a legacy::LegacyHud, legacy::Numbers)>,
    modern: Option<(&'a triangles::ModernAssets, triangles::Numbers)>,
    argon: Option<(&'a argon::ArgonAssets, argon::Numbers)>,
}

impl HudLayer {
    fn draw(&self, canvas: &mut Canvas<'_>, hud: &HudDraw<'_>, global: bool) -> Option<f32> {
        match self {
            Self::Custom(drawables) => drawables
                .iter()
                .filter_map(|node| {
                    let settings = node.settings.as_ref()?;
                    hud.draw_component(canvas, &node.kind, node.placement, Some(settings))
                })
                .reduce(f32::max),
            Self::Default(skin) => {
                let measurements = hud.measurements(*skin);
                skin.default_components(global)
                    .iter()
                    .enumerate()
                    .filter_map(|(index, kind)| {
                        let placement = skin.default_placement(global, index, measurements)?;
                        hud.draw_component(canvas, kind, placement, None)
                    })
                    .reduce(f32::max)
            }
        }
    }
}

impl HudDraw<'_> {
    fn measurements(&self, skin: HudSkin) -> defaults::Measurements {
        match skin {
            HudSkin::Legacy => self
                .legacy
                .as_ref()
                .map(|(skin, numbers)| numbers.measurements(skin.combo_position)),
            HudSkin::Triangles => self
                .modern
                .as_ref()
                .zip(self.assets.venera_bold.as_ref())
                .map(|((_, numbers), font)| numbers.measurements(font)),
            HudSkin::Argon => self
                .argon
                .as_ref()
                .map(|(skin, numbers)| numbers.measurements(self.assets, skin)),
        }
        .unwrap_or_default()
    }

    fn draw_component(
        &self,
        canvas: &mut Canvas<'_>,
        kind: &str,
        placement: Placement,
        settings: Option<&Map<String, Value>>,
    ) -> Option<f32> {
        if kind == defaults::FLOW_KEYS {
            return flow::draw(
                canvas,
                self.viewport,
                placement,
                settings,
                self.assets.torus_bold.as_ref(),
                self.frame.now,
                self.frame.clock,
                self.presses,
            );
        }

        let from = canvas.out.len();
        // HealthDisplay fades out from load when NoFail hides the health bar.
        let health = matches!(
            kind,
            defaults::LEGACY_HEALTH | defaults::DEFAULT_HEALTH | defaults::ARGON_HEALTH
        );
        if health && self.frame.no_fail && !self.spec.settings.show_health_display_when_cant_fail {
            let mut fade = Track::new(1.0f32);
            fade.push(0.0, FADE_DURATION, 0.0, Easing::OutQuint);
            let alpha = fade.value(self.frame.clock.real(self.frame.now));
            canvas.tinted([1.0, 1.0, 1.0, alpha], |canvas| {
                self.draw_content(canvas, kind, placement, settings)
            });
        } else {
            self.draw_content(canvas, kind, placement, settings);
        }

        // HUDOverlay.Update measures the lowest top-right component in HUD units.
        if placement.anchor & TOP_RIGHT != TOP_RIGHT || kind == defaults::LEGACY_HEALTH {
            return None;
        }
        let to_hud = self.viewport.to_screen.inverse();
        canvas.out[from..]
            .iter()
            .flat_map(|q| [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(x, y)| q.xform.apply(x, y)))
            .map(|(x, y)| to_hud.apply(x, y).1)
            .reduce(f32::max)
    }

    fn draw_content(
        &self,
        canvas: &mut Canvas<'_>,
        kind: &str,
        placement: Placement,
        settings: Option<&Map<String, Value>>,
    ) {
        let (viewport, assets, frame) = (self.viewport, self.assets, self.frame);
        match kind {
            defaults::JUDGEMENT_COUNTER => {
                return judgement::draw(canvas, viewport, placement, assets, None, frame, settings);
            }
            defaults::ARGON_JUDGEMENT_COUNTER => {
                if let Some(skin) = &self.spec.argon_hud {
                    judgement::draw(canvas, viewport, placement, assets, Some(skin), frame, settings);
                }
                return;
            }
            defaults::BOX => {
                // Lazer source: osu.Game/Skinning/ArgonSkin.cs, MainHUDComponents.
                return match settings {
                    Some(settings) => draw_box(canvas, viewport, placement, settings),
                    None => draw_box_primitive(canvas, viewport, placement, [1.0; 4], 0.5),
                };
            }
            defaults::BOARD => {
                if let Some(board) = &self.spec.leaderboard {
                    board.draw(
                        canvas,
                        viewport,
                        placement,
                        assets,
                        frame,
                        self.spec.settings.gameplay_leaderboard,
                        settings,
                    );
                }
                return;
            }
            _ => {}
        }
        self.draw_legacy(canvas, kind, placement, settings);
        self.draw_triangles(canvas, kind, placement, settings);
        self.draw_argon(canvas, kind, placement, settings);
    }

    fn draw_legacy(
        &self,
        canvas: &mut Canvas<'_>,
        kind: &str,
        placement: Placement,
        settings: Option<&Map<String, Value>>,
    ) {
        let Some((skin, numbers)) = &self.legacy else { return };
        let (viewport, assets, frame) = (self.viewport, self.assets, self.frame);
        match kind {
            defaults::LEGACY_SCORE => numbers.draw_score(canvas, viewport, placement),
            defaults::LEGACY_ACCURACY => {
                let mode = legacy::accuracy_display(settings);
                numbers.draw_accuracy(canvas, viewport, placement, mode);
            }
            defaults::LEGACY_COMBO => numbers.draw_combo(
                canvas,
                viewport,
                placement,
                self.spec.settings.scroll_up,
                skin.combo_break_colour,
            ),
            defaults::LEGACY_PROGRESS => legacy::draw_progress(canvas, viewport, placement, frame),
            defaults::LEGACY_HEALTH => health::draw(canvas, viewport, placement, assets, skin, frame),
            defaults::LEGACY_ERROR => error_meter::draw(canvas, viewport, placement, frame),
            _ => {}
        }
    }

    fn draw_triangles(
        &self,
        canvas: &mut Canvas<'_>,
        kind: &str,
        placement: Placement,
        settings: Option<&Map<String, Value>>,
    ) {
        let Some((skin, numbers)) = &self.modern else { return };
        let (viewport, assets, frame) = (self.viewport, self.assets, self.frame);
        let font = assets.venera_bold.as_ref();
        match kind {
            defaults::DEFAULT_SCORE | defaults::DEFAULT_ACCURACY | defaults::DEFAULT_COMBO => {
                if let Some(font) = font {
                    numbers.draw(canvas, viewport, placement, font, kind, settings);
                }
            }
            defaults::DEFAULT_HEALTH => health::draw_default(canvas, viewport, placement, frame, settings),
            defaults::DEFAULT_PROGRESS => {
                triangles::draw_progress(canvas, viewport, placement, font, frame, self.data, settings)
            }
            defaults::DEFAULT_KEYS => triangles::draw_keys(
                canvas,
                viewport,
                placement,
                assets,
                skin,
                frame,
                self.data,
                self.presses,
            ),
            defaults::TRIANGLES_PP => {
                if let Some(font) = font {
                    triangles::draw_pp(canvas, viewport, placement, font, frame);
                }
            }
            defaults::ERROR => bar_error::draw(canvas, viewport, placement, assets, skin, frame, settings),
            _ => {}
        }
    }

    fn draw_argon(
        &self,
        canvas: &mut Canvas<'_>,
        kind: &str,
        placement: Placement,
        settings: Option<&Map<String, Value>>,
    ) {
        let Some((skin, numbers)) = &self.argon else { return };
        let (viewport, assets, frame) = (self.viewport, self.assets, self.frame);
        let font = assets.torus_bold.as_ref();
        match kind {
            defaults::ARGON_WEDGE => argon::draw_wedge(canvas, viewport, placement, settings),
            defaults::ARGON_HEALTH => argon_health::draw(canvas, viewport, placement, frame, settings),
            defaults::ARGON_PROGRESS => {
                argon::draw_progress(canvas, viewport, placement, font, frame, self.data, settings)
            }
            defaults::ARGON_KEYS => argon::draw_keys(canvas, viewport, placement, font, frame, self.data, self.presses),
            defaults::ARGON_SCORE
            | defaults::ARGON_ACCURACY
            | defaults::ARGON_PP
            | defaults::ARGON_COMBO
            | defaults::ARGON_GLOBAL_COMBO => {
                numbers.draw(canvas, viewport, placement, assets, skin, kind, settings);
            }
            _ => {}
        }
    }
}

/// Lazer source (framework): osu.Framework/Graphics/Colour4.cs, TryParseHex.
fn hex_colour(value: &Value) -> Option<[f32; 4]> {
    let hex = value.as_str()?;
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    let digits = match hex.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return None,
    };
    let mut colour = [1.0; 4];
    for (channel, index) in colour.iter_mut().zip((0..hex.len()).step_by(digits)) {
        let byte = u8::from_str_radix(hex.get(index..index + digits)?, 16).ok()?;
        *channel = f32::from(if digits == 1 { byte * 17 } else { byte }) / 255.0;
    }
    Some(colour)
}

/// Lazer source: osu.Game/Skinning/Components/BoxElement.cs. The radius
/// slider is a fraction of the shorter side of the masking container.
fn draw_box(canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement, settings: &Map<String, Value>) {
    if placement.anchor == 0 || placement.origin == 0 {
        return;
    }
    let colour = match settings.get("accent_colour") {
        Some(value) => match hex_colour(value) {
            Some(colour) => colour,
            None => return,
        },
        None => [1.0; 4],
    };
    let fraction = match settings.get("corner_radius") {
        Some(value) => match value.as_f64().or_else(|| value.as_str()?.parse().ok()) {
            Some(fraction) if fraction.is_finite() => (fraction.clamp(0.0, 0.5) * 100.0).round_ties_even() as f32 / 100.0,
            _ => return,
        },
        None => 0.25,
    };

    draw_box_primitive(canvas, viewport, placement, colour, fraction);
}

fn draw_box_primitive(canvas: &mut Canvas<'_>, viewport: HudViewport, placement: Placement, colour: [f32; 4], fraction: f32) {
    let [width, height] = placement.size([400.0, 80.0], [false, false]);
    if width <= 0.0 || height <= 0.0 {
        return;
    }
    let rect = [0.0, 0.0, width, height];
    let to_screen = viewport.to_screen.compose(&placement.transform(viewport.size, [width, height]));
    let mut mask = Container::new(rect, to_screen);
    mask.corner_radius = fraction * width.min(height);
    canvas.masked_rect(&mask, rect, colour, SpriteBlend::Normal);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewport_preserves_equal_scale_and_uses_extra_width() {
        let wide = HudViewport::new([1920.0, 1080.0]);
        assert!((wide.size[0] - 1365.3334).abs() < 0.001);
        assert_eq!(wide.size[1], 768.0);
        assert_eq!(wide.to_screen.scale(), (1080.0 / 768.0, 1080.0 / 768.0));
        let four_three = HudViewport::new([1440.0, 1080.0]);
        assert_eq!(four_three.size, [1024.0, 768.0]);
        assert_eq!(four_three.to_screen.scale(), wide.to_screen.scale());

        let resampled = HudViewport::on_surface([1440.0, 1080.0], [1920.0, 1080.0]);
        assert_eq!(resampled.size, four_three.size);
        let (x, y) = resampled.to_screen.apply(1024.0, 768.0);
        assert!((x * 0.75 - 1440.0).abs() < 0.001);
        assert_eq!(y, 1080.0);
    }

    #[test]
    fn custom_size_and_pivot() {
        let placement = Placement {
            position: [-10.0, -10.0],
            anchor: 36,
            origin: 36,
            width: Some(80.0),
            height: Some(0.0),
            ..Placement::default()
        };
        let size = placement.size([400.0, 40.0], [false, false]);
        assert_eq!(size, [80.0, 40.0]);
        assert_eq!(placement.size([400.0, 40.0], [true, false]), [400.0, 40.0]);
        let draw = placement.transform([1024.0, 768.0], size);
        assert_eq!(draw.apply(80.0, 40.0), (1014.0, 758.0));
        assert_eq!(draw.apply(0.0, 0.0), (934.0, 718.0));
    }

    #[test]
    fn nearest_anchor_changes_reference_without_moving_rotated_box() {
        let parent = [1024.0, 768.0];
        let size = [80.0, 40.0];
        let placement = Placement {
            position: [900.0, 730.0],
            rotation: 90.0,
            scale: [-1.0, 1.0],
            ..Placement::default()
        };
        let resolved = placement.closest_anchor_origin(parent, size);
        assert_eq!(resolved.anchor, 36);
        assert_eq!(resolved.origin, TOP_LEFT);
        assert_eq!(resolved.transform(parent, size), placement.transform(parent, size));

        let fixed = Placement { uses_fixed_anchor: true, ..placement };
        assert_eq!(fixed.closest_anchor_origin(parent, size), fixed);
    }

    #[test]
    fn parent_auto_size_preserves_center_anchor_and_expands_twice_the_offset() {
        let placement = Placement { origin: 18, anchor: 18, position: [10.0, -3.0], ..Placement::default() };
        // The 40x20 box spans [-10,+30] and [-13,+7] from its anchor.
        // A centred anchor must leave half of the parent extent on each side.
        assert_eq!(placement.required_parent_size([1024.0, 768.0], [40.0, 20.0]), [60.0, 26.0]);
    }

    #[test]
    fn box_layout_produces_a_masked_quad_at_the_serialised_anchor() {
        let mut quads = Vec::new();
        let mut canvas = Canvas::new(&mut quads, 1);
        let viewport = HudViewport::new([1024.0, 768.0]);
        let placement = Placement {
            anchor: 36,
            origin: 36,
            position: [-10.0, -12.0],
            width: Some(80.0),
            height: Some(40.0),
            ..Placement::default()
        };
        let settings = Map::from_iter([
            ("accent_colour".into(), Value::from("#a30f")),
            ("corner_radius".into(), Value::from(0.5)),
        ]);
        draw_box(&mut canvas, viewport, placement, &settings);
        assert_eq!(quads.len(), 1);
        assert_eq!(quads[0].xform.apply(0.0, 0.0), (934.0, 716.0));
        assert_eq!(quads[0].xform.apply(1.0, 1.0), (1014.0, 756.0));
        assert_eq!(quads[0].colours[0], [170.0 / 255.0, 51.0 / 255.0, 0.0, 1.0]);
        assert!((quads[0].mask.unwrap().corner_radius - 20.0).abs() < 0.001);
    }
}
