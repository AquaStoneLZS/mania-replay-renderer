//! The lazer render mode's gameplay screen (decision D14), shared
//! by the WASM preview and the native export. The native side resolves the
//! skin chain and the user's lazer settings into a [`spec::SceneSpec`].

pub mod argon;
pub mod assets;
pub mod background;
pub mod beatmap;
pub mod break_overlay;
pub mod failing_layer;
pub mod default;
pub mod difficulty;
pub mod hud;
pub mod judgement;
pub mod legacy;
pub mod scene;
pub mod select;
pub mod settings;
pub mod replay_overlay;
pub mod samples;
pub mod skip;
pub mod skip_overlay;
pub mod spec;
pub mod stage;
pub mod storyboard;
pub mod strings;
pub mod timing;
pub mod visual_mods;

pub use scene::{HoldState, Judged, LazerPlay};

/// `FontAwesome.Solid.AngleDown` (the Argon note's icon).
pub const ANGLE_DOWN: char = '\u{f107}';
pub use settings::Settings;
pub use spec::SceneSpec;

/// The text the overlays draw in lazer's fonts, for the native side to
/// ship the glyph stores it falls back to: the skip button's label, the
/// break overlay's title, lines, values and countdown.
pub fn overlay_texts(spec: &SceneSpec) -> Vec<(assets::FontUsage, String)> {
    use assets::FontUsage;
    let bold = FontUsage::torus("Bold");
    // `OsuFont.GetFont(size: 17)`: Torus has no Medium, so Regular.
    let regular = FontUsage::torus("Regular");
    let values = strings::RANKS.iter().map(|&r| spec.text(r)).fold(String::from("0123456789.%-"), |s, r| s + r);
    let mut texts = vec![
        (bold, "SKIP".into()),
        (bold, spec.text(strings::CURRENT_PROGRESS).to_uppercase()),
        (regular, spec.text(strings::ACCURACY).into()),
        (regular, spec.text(strings::GRADE).into()),
        (bold, values),
        // `OsuFont.Numeric`.
        (FontUsage { family: "Venera", weight: "Bold" }, "0123456789".into()),
    ];
    // Gameplay can have a leaderboard without a song select scene.
    if let Some(name) = spec.leaderboard.as_ref().and_then(|board| board.display_name.as_deref()) {
        texts.push((FontUsage::torus("SemiBold"), format!("{name}…?")));
    }
    texts
}
