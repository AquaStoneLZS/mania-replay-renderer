//! A local, pre-rendered tosu v2 overlay. No DOM or wall clock in the frame loop.
use super::{GpuSkin, Sprite, SpriteBlend, score_meter};
use crate::render::FrameParams;
use serde::Deserialize;
use std::collections::HashMap;

// Only the top layer opts in. Paths are fixed, never supplied by a skin.
pub(crate) const LAYOUT: &str = "__tosu__/tosu-hud.json";
pub(crate) const ATLAS: &str = "__tosu__/tosu-hud.png";
pub(crate) const MAX_JSON: usize = 32 * 1024;
pub(crate) const MAX_PNG: usize = 16 * 1024 * 1024;
type Rect = [u16; 4];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Layout {
    version: u8,
    background: Rect,
    keys: Option<Keys>,
    numbers: Vec<Number>,
    meter: Option<Meter>,
    #[serde(default)]
    hide_combo: bool,
    #[serde(default)]
    hide_leaderboard: bool,
}

#[derive(Deserialize)]
struct Keys {
    at: [u16; 2],
    masks: [Rect; 16],
}

#[derive(Deserialize)]
struct Number {
    field: Field,
    at: [u16; 2],
    glyphs: [Rect; 11],
}

#[derive(Deserialize)]
enum Field {
    #[serde(rename = "play.accuracy")]
    Accuracy,
    #[serde(rename = "play.hits.geki")]
    Max,
    #[serde(rename = "play.hits.300")]
    Great,
    #[serde(rename = "play.hits.katu")]
    Good,
    #[serde(rename = "play.hits.100")]
    Ok,
    #[serde(rename = "play.hits.50")]
    Meh,
    #[serde(rename = "play.hits.0")]
    Miss,
}

impl Field {
    fn text(&self, hub: &crate::hub::HubSnapshot) -> String {
        let [max, great, good, ok, meh, miss] = hub.counts;
        match self {
            Self::Accuracy => return format!("{:.2}", 100.0 * hub.acc.clamp(0.0, 1.0)),
            Self::Max => max,
            Self::Great => great,
            Self::Good => good,
            Self::Ok => ok,
            Self::Meh => meh,
            Self::Miss => miss,
        }
        .to_string()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meter {
    centre: [u16; 2],
    size: [u16; 2],
    pixels_per_ms: f32,
    windows: [f32; 5],
    colours: [[u8; 3]; 6],
}

pub(crate) struct Hud {
    layout: Layout,
    slot: u32,
    size: [f32; 2],
    pub(crate) hide_combo: bool,
    pub(crate) hide_leaderboard: bool,
}

pub(crate) fn check_size(json: &[u8], png: &[u8]) -> Result<(), String> {
    if json.len() > MAX_JSON || png.len() > MAX_PNG {
        return Err("tosu HUD exceeds the file size limit".into());
    }
    let (w, h) =
        image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png)
            .into_dimensions()
            .map_err(|e| format!("tosu-hud.png: {e}"))?;
    if w > 4096 || h > 4096 {
        return Err("tosu HUD atlas exceeds 4096 pixels".into());
    }
    Ok(())
}

pub(crate) fn load(
    images: &HashMap<String, Vec<u8>>,
    skin: &mut GpuSkin,
) -> Result<Option<Hud>, String> {
    let Some(json) = images.get(LAYOUT) else {
        return Ok(None);
    };
    let png = images.get(ATLAS).ok_or("missing tosu-hud.png")?;
    check_size(json, png)?;
    let layout: Layout = serde_json::from_slice(json).map_err(|e| format!("tosu-hud.json: {e}"))?;
    let pm = tiny_skia::Pixmap::decode_png(png).map_err(|e| format!("tosu-hud.png: {e}"))?;
    let bad_rect = |&[x, y, w, h]: &Rect| {
        w == 0
            || h == 0
            || u32::from(x) + u32::from(w) > pm.width()
            || u32::from(y) + u32::from(h) > pm.height()
    };
    if layout.version != 1
        || layout.numbers.len() > 7
        || layout.background[2..] != [1920, 1080]
        || bad_rect(&layout.background)
        || layout
            .keys
            .as_ref()
            .is_some_and(|k| k.masks.iter().any(bad_rect))
        || layout.numbers.iter().any(|n| n.glyphs.iter().any(bad_rect))
        || layout.meter.as_ref().is_some_and(|m| {
            m.centre[0] > 1920
                || m.centre[1] > 1080
                || !(1..=1920).contains(&m.size[0])
                || !(1..=1080).contains(&m.size[1])
                || !(0.0..=50.0).contains(&m.pixels_per_ms)
                || !m.windows.is_sorted()
                || m.windows[0] < 0.0
                || m.windows[4] > 1000.0
        })
    {
        return Err("invalid tosu HUD layout or atlas bounds".into());
    }
    let size = [pm.width() as f32, pm.height() as f32];
    let slot = skin.add_dynamic("__tosu__", pm).slot;
    Ok(Some(Hud {
        slot,
        size,
        hide_combo: layout.hide_combo,
        hide_leaderboard: layout.hide_leaderboard,
        layout,
    }))
}

impl Hud {
    pub(crate) fn replaces_meter(&self) -> bool {
        self.layout.meter.is_some()
    }

    pub(crate) fn draw(
        &self,
        out: &mut Vec<Sprite>,
        p: &FrameParams,
        history: &score_meter::History,
        now: f32,
        rate: f32,
    ) {
        let Some(hub) = &p.hub else { return };
        let width = p.canvas_w as f32;
        let scale = (width / 1920.0).min(p.canvas_h as f32 / 1080.0);
        let dst = |x: f32, y: f32, w: f32, h: f32| {
            [
                (width - 1920.0 * scale) / 2.0 + x * scale,
                (p.canvas_h as f32 - 1080.0 * scale) / 2.0 + y * scale,
                w * scale,
                h * scale,
            ]
        };
        let [aw, ah] = self.size;
        let mut sprite = |rect: Rect, x: f32, y: f32| {
            let [u, v, w, h] = rect.map(f32::from);
            out.push(Sprite {
                tex: self.slot,
                dst: dst(x, y, w, h),
                uv: [u / aw, v / ah, (u + w) / aw, (v + h) / ah],
                tint: [1.0; 4],
                mode: SpriteBlend::Normal,
                angle: 0.0,
            });
        };
        sprite(self.layout.background, 0.0, 0.0);
        if let Some(keys) = &self.layout.keys {
            let [x, y] = keys.at.map(f32::from);
            sprite(keys.masks[usize::from(p.pressed & 15)], x, y);
        }
        for n in &self.layout.numbers {
            let text = n.field.text(hub);
            let glyphs = text
                .bytes()
                .map(|b| n.glyphs[if b == b'.' { 10 } else { (b - b'0') as usize }]);
            let length: f32 = glyphs.clone().map(|r| f32::from(r[2])).sum();
            let [anchor, y] = n.at.map(f32::from);
            let mut x = anchor
                - if matches!(n.field, Field::Accuracy) {
                    length * 0.5
                } else {
                    length
                };
            for rect in glyphs {
                sprite(rect, x, y);
                x += f32::from(rect[2]);
            }
        }
        if let Some(m) = &self.layout.meter {
            let [cx, cy] = m.centre.map(f32::from);
            let [w, h] = m.size.map(f32::from);
            for (age, delta) in history.recent_errors(now, rate) {
                let colour = m.colours[m.windows.partition_point(|&bound| bound < delta.abs())];
                let x = cx + (delta * m.pixels_per_ms).clamp(-cx, 1920.0 - cx);
                let alpha = ((1000.0 - age) / 250.0).clamp(0.0, 1.0);
                score_meter::rect(
                    out,
                    dst(x - w / 2.0, cy - h / 2.0, w, h),
                    colour,
                    alpha,
                    SpriteBlend::Normal,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tosu_v2_numbers_use_mania_order_and_percent() {
        let snapshot = crate::hub::HubSnapshot {
            counts: [10, 21, 32, 43, 54, 65],
            acc: 0.98237,
            ..Default::default()
        };
        for (key, text) in [
            ("play.accuracy", "98.24"),
            ("play.hits.geki", "10"),
            ("play.hits.300", "21"),
            ("play.hits.katu", "32"),
            ("play.hits.100", "43"),
            ("play.hits.50", "54"),
            ("play.hits.0", "65"),
        ] {
            let field: Field = serde_json::from_value(serde_json::json!(key)).unwrap();
            assert_eq!(field.text(&snapshot), text);
        }
    }

    #[test]
    fn tosu_rejects_invalid_or_oversized_inputs_before_upload() {
        let png = tiny_skia::Pixmap::new(1, 4097)
            .unwrap()
            .encode_png()
            .unwrap();
        assert!(check_size(b"{}", &png).is_err());
        let png = tiny_skia::Pixmap::new(1, 1).unwrap().encode_png().unwrap();
        assert!(check_size(&vec![0; MAX_JSON + 1], &png).is_err());
        assert!(check_size(b"{}", b"not a PNG").is_err());
        let layout = br#"{"version":1,"background":[0,0,1920,1080],"numbers":[]}"#;
        let probe = |_: &str| None;
        let mut skin = GpuSkin::build(&crate::skin::load_stack(&probe, 4), &probe);
        let mut images = HashMap::from([(LAYOUT.into(), layout.to_vec())]);
        assert!(load(&images, &mut skin).is_err());
        images.insert(ATLAS.into(), png);
        assert!(load(&images, &mut skin).is_err());
    }
}
