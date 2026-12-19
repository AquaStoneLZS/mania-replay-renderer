//! The `skin.ini` lazer writes when an import corrects a skin's name (lazer
//! `osu.Game/Skinning/LegacySkinEncoder.cs`, called from `SkinImporter`'s
//! `UpdateSkinIniMetadata`): only the listed keys survive, values go
//! through lazer's float scaling and back, and every line ends in CRLF.
//!
//! Floats print as .NET's shortest round-trip form; .NET's exponent form
//! (below 1e-5 or very large) is not reproduced.

use super::config::{Colour, ManiaConfig, OrderedMap, SkinConfig, STABLE_MAGIC_SCALE_FACTOR};

const GENERAL_KEYS: [&str; 17] = [
    "SliderBallFlip", "CursorRotate", "CursorExpand", "CursorCentre", "SliderBallFrames",
    "HitCircleOverlayAboveNumber", "HitCircleOverlayAboveNumer", "SpinnerFrequencyModulate",
    "LayeredHitSounds", "SpinnerFadePlayfield", "SpinnerNoBlink", "AllowSliderBallTint",
    "AnimationFramerate", "CursorTrailRotate", "CustomComboBurstSounds", "ComboBurstRandom", "SliderStyle",
];
const FONT_KEYS: [&str; 6] = ["HitCirclePrefix", "HitCircleOverlap", "ScorePrefix", "ComboPrefix", "ScoreOverlap", "ComboOverlap"];
const CATCH_COLOURS: [&str; 3] = ["HyperDash", "HyperDashAfterImage", "HyperDashFruit"];
const MAX_COMBO_COLOURS: usize = 8;

/// `float.ToString(CultureInfo.InvariantCulture)`.
fn float(v: f32) -> String {
    if v.is_nan() {
        "NaN".into()
    } else if v.is_infinite() {
        if v > 0.0 { "∞".into() } else { "-∞".into() }
    } else {
        format!("{v}")
    }
}

fn join(values: impl Iterator<Item = f32>) -> String {
    values.map(float).collect::<Vec<_>>().join(",")
}

fn repeat(value: i32, n: usize) -> String {
    vec![value.to_string(); n].join(",")
}

/// `Color4` from bytes stores `b / 255f`; the encoder writes
/// `(int)(component * 255)`.
fn component(b: u8) -> i32 {
    (f32::from(b) / 255.0 * 255.0) as i32
}

fn colour(c: &Colour, alpha: bool) -> String {
    let [r, g, b, a] = c.map(component);
    if alpha { format!("{r},{g},{b},{a}") } else { format!("{r},{g},{b}") }
}

struct Writer(String);

impl Writer {
    fn line(&mut self, text: &str) {
        self.0.push_str(text);
        self.0.push_str("\r\n");
    }

    fn section(&mut self, name: &str) {
        self.line(&format!("[{name}]"));
    }

    /// `writeValue`: skipped when absent or equal to the default.
    fn value(&mut self, key: &str, value: Option<&str>, default: Option<&str>) {
        if let Some(value) = value.filter(|v| default != Some(*v)) {
            self.line(&format!("{key}: {value}"));
        }
    }

    fn generic(&mut self, map: &OrderedMap<String>, key: &str) {
        self.value(key, map.get(key).map(String::as_str), None);
    }
}

/// The encoded file (without the UTF-8 BOM lazer's writer adds). Mania
/// sections are written for legacy skins only.
pub fn encode(config: &SkinConfig, is_legacy: bool) -> String {
    let mut w = Writer(String::new());
    w.section("General");
    w.value("Name", Some(&config.name), None);
    w.value("Author", Some(&config.creator), None);
    for key in GENERAL_KEYS {
        w.generic(&config.settings, key);
    }
    let version = if config.is_latest_version { "latest" } else { config.version_text.as_str() };
    w.value("Version", Some(version), None);

    w.line("");
    w.section("Colours");
    for i in 0..MAX_COMBO_COLOURS {
        let c = config.custom_combo_colours.get(i).map(|c| colour(c, false));
        w.value(&format!("Combo{}", i + 1), c.as_deref(), None);
    }
    for (key, c) in config.custom_colours.iter() {
        w.value(key, Some(&colour(c, false)), None);
    }

    w.line("");
    w.section("Fonts");
    for key in FONT_KEYS {
        w.generic(&config.settings, key);
    }

    w.line("");
    w.section("CatchTheBeat");
    for key in CATCH_COLOURS {
        w.value(key, config.custom_colours.get(key).map(|c| colour(c, true)).as_deref(), None);
    }

    if is_legacy {
        for mania in &config.mania {
            encode_mania(&mut w, mania);
        }
    }
    w.0
}

fn encode_mania(w: &mut Writer, m: &ManiaConfig) {
    let undo = |v: f32| v / STABLE_MAGIC_SCALE_FACTOR;
    let keys = m.keys;
    let flag = |b: bool| if b { "1" } else { "0" };
    w.line("");
    w.section("Mania");
    w.value("Keys", Some(&keys.to_string()), None);
    w.value("ColumnWidth", Some(&join(m.column_width.iter().map(|&v| undo(v)))), Some(&repeat(30, keys)));
    w.value("ColumnLineWidth", Some(&join(m.column_line_width.iter().copied())), Some(&repeat(2, keys + 1)));
    w.value("ColumnSpacing", Some(&join(m.column_spacing.iter().map(|&v| undo(v)))), Some(&repeat(0, keys.saturating_sub(1))));
    w.value("LightingNWidth", Some(&join(m.explosion_width.iter().map(|&v| undo(v)))), Some(&repeat(0, keys)));
    w.value("LightingLWidth", Some(&join(m.hold_note_light_width.iter().map(|&v| undo(v)))), Some(&repeat(0, keys)));
    w.value("SpecialStyle", m.special_style.map(|s| s.to_string()).as_deref(), None);
    w.value("ColumnStart", Some(&float(m.column_start)), Some("136"));
    w.value("ColumnRight", Some(&float(m.column_right)), Some("19"));
    w.value("JudgementLine", Some(flag(m.show_judgement_line)), None);
    w.value("BarlineHeight", Some(&float(m.barline_height)), Some("1.2"));
    w.value("HitPosition", Some(&float(480.0 - m.hit_position / STABLE_MAGIC_SCALE_FACTOR)), Some("402"));
    w.value("LightPosition", Some(&float(480.0 - m.light_position / STABLE_MAGIC_SCALE_FACTOR)), Some("413"));
    w.value("ComboPosition", Some(&float(undo(m.combo_position))), Some("111"));
    w.value("ScorePosition", Some(&float(undo(m.score_position))), Some("300"));
    w.value("UpsideDown", Some(flag(m.upside_down)), Some("0"));
    w.value("LightFramePerSecond", Some(&m.light_frame_per_second.to_string()), Some("60"));
    w.value("SeparateScore", Some(flag(m.separate_score)), Some("1"));
    w.value("KeysUnderNotes", Some(flag(m.keys_under_notes)), Some("0"));
    w.value("SplitStages", Some(flag(m.split_stages)), Some("0"));
    w.value("StageSeparation", Some(&float(m.stage_separation)), Some("40"));
    w.value("WidthForNoteHeightScale", Some(&float(undo(m.width_for_note_height_scale))), Some("0"));
    w.value("ComboBurstStyle", m.combo_burst_style.map(|s| s.to_string()).as_deref(), None);
    for (key, _) in m.image_lookups.iter() {
        w.generic(&m.image_lookups, key);
    }
    for (key, c) in m.custom_colours.iter() {
        w.value(key, Some(&colour(c, true)), None);
    }
    for (key, _) in m.flip_settings.iter() {
        w.generic(&m.flip_settings, key);
    }
    w.value("NoteBodyStyle", m.note_body_style.map(|s| s.to_string()).as_deref(), None);
    // `NoteBodyStyle{i}` comes from per-column styles the decoder never sets.
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(text: &str) -> SkinConfig {
        let mut config = SkinConfig::template();
        config.decode_into(text);
        config
    }

    #[test]
    fn writes_the_listed_keys_in_lazer_order() {
        let mut c = decode("[General]\nName: A\nAuthor: B\nVersion: 2.50\nUnknownKey: 1\nCursorRotate: 0\n[Colours]\nCombo2: 1,2,3\nCombo1: 9,9,9\nSliderBorder: 255,255,255\n[Fonts]\nComboPrefix: c\n[Mania]\nKeys: 4\nColumnWidth: 30,37,30,30\nHitPosition: 400\nNoteImage0: n0\nColour1: 1,2,3,4\n");
        c.name = "A [a]".into();
        let text = encode(&c, true);
        let expected = "[General]\r\nName: A [a]\r\nAuthor: B\r\nCursorRotate: 0\r\nVersion: 2.50\r\n\r\n[Colours]\r\nCombo1: 1,2,3\r\nCombo2: 9,9,9\r\nSliderBorder: 255,255,255\r\n\r\n[Fonts]\r\nComboPrefix: c\r\n\r\n[CatchTheBeat]\r\n\r\n[Mania]\r\nKeys: 4\r\nColumnWidth: 30,37,30,30\r\nJudgementLine: 1\r\nHitPosition: 400\r\nNoteImage0: n0\r\nColour1: 1,2,3,4\r\n";
        assert_eq!(text, expected);
        // Re-decoding gives back the same mania configuration.
        assert_eq!(decode(&text).mania, c.mania);
        assert!(!encode(&c, false).contains("[Mania]"));
    }

    #[test]
    fn colours_survive_the_float_round_trip() {
        assert!((0..=255u8).all(|b| component(b) == i32::from(b)));
    }
}
