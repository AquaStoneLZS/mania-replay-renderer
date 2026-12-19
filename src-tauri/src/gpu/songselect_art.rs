//! Programmatic stand-ins for the song-select graphics stable draws from
//! its own client resources (not skinnable, embedded in osu!.exe and not
//! ours to extract): dropdown frames, the dropdown chevron, the ranked
//! status chevrons, the "No records set!" trophy, the carousel mode icon
//! and the default avatar. Shapes follow the 2026-11-20 stable screenshot
//! (stable 实机录像反推) at 1080p pixel size; the decision to approximate
//! them, and to swap in stable-identical art later, is recorded in
//! docs/dev/frontend-redesign-spec.md §8.3.

use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

fn paint(rgba: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]);
    p.anti_alias = true;
    p
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let k = r * 0.552_284_8; // cubic circle approximation
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn stroke(width: f32) -> Stroke {
    Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() }
}

/// Dropdown frame: `colour × 0.2` fill at α 180 with a `colour` border
/// (the leaderboard scope, group and sort dropdowns share the assembly).
pub fn dropdown(w: u32, h: u32, colour: [u8; 3], border: f32, radius: f32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let half = border / 2.0;
    let path = rounded_rect(half, half, w as f32 - border, h as f32 - border, radius)?;
    let fill = [colour[0] / 5, colour[1] / 5, colour[2] / 5, 180];
    pm.fill_path(&path, &paint(fill), FillRule::Winding, Transform::identity(), None);
    pm.stroke_path(&path, &paint([colour[0], colour[1], colour[2], 255]), &stroke(border), Transform::identity(), None);
    Some(pm)
}

/// White "v" chevron of the dropdowns.
pub fn chevron(w: u32, h: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let t = h as f32 * 0.28;
    let mut pb = PathBuilder::new();
    pb.move_to(t / 2.0 + 0.5, t / 2.0 + 0.5);
    pb.line_to(w as f32 / 2.0, h as f32 - t / 2.0 - 0.5);
    pb.line_to(w as f32 - t / 2.0 - 0.5, t / 2.0 + 0.5);
    pm.stroke_path(&pb.finish()?, &paint([255; 4]), &stroke(t), Transform::identity(), None);
    Some(pm)
}

/// Ranked status mark: two stacked upward chevrons.
pub fn ranked(w: u32, h: u32, colour: [u8; 3]) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let (wf, hf) = (w as f32, h as f32);
    let t = hf * 0.16;
    let mut pb = PathBuilder::new();
    for top in [t * 0.7, hf * 0.42] {
        pb.move_to(t, top + hf * 0.36);
        pb.line_to(wf / 2.0, top);
        pb.line_to(wf - t, top + hf * 0.36);
    }
    let rgba = [colour[0], colour[1], colour[2], 255];
    pm.stroke_path(&pb.finish()?, &paint(rgba), &stroke(t), Transform::identity(), None);
    Some(pm)
}

/// "No records set!" frame: translucent dark fill, white border.
pub fn norecords_box(w: u32, h: u32, border: f32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let half = border / 2.0;
    let path = rounded_rect(half, half, w as f32 - border, h as f32 - border, 0.5)?;
    pm.fill_path(&path, &paint([0, 0, 0, 150]), FillRule::Winding, Transform::identity(), None);
    pm.stroke_path(&path, &paint([255, 255, 255, 235]), &stroke(border), Transform::identity(), None);
    Some(pm)
}

/// White trophy: cup, two handles, stem and base.
pub fn trophy(w: u32, h: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let (wf, hf) = (w as f32, h as f32);
    let white = paint([255; 4]);
    let mut cup = PathBuilder::new();
    cup.move_to(wf * 0.24, 0.0);
    cup.line_to(wf * 0.76, 0.0);
    cup.cubic_to(wf * 0.76, hf * 0.45, wf * 0.62, hf * 0.58, wf * 0.5, hf * 0.58);
    cup.cubic_to(wf * 0.38, hf * 0.58, wf * 0.24, hf * 0.45, wf * 0.24, 0.0);
    cup.close();
    cup.push_rect(tiny_skia::Rect::from_xywh(wf * 0.44, hf * 0.56, wf * 0.12, hf * 0.22)?);
    cup.push_rect(tiny_skia::Rect::from_xywh(wf * 0.28, hf * 0.78, wf * 0.44, hf * 0.22)?);
    pm.fill_path(&cup.finish()?, &white, FillRule::Winding, Transform::identity(), None);
    let mut handles = PathBuilder::new();
    handles.move_to(wf * 0.25, hf * 0.08);
    handles.cubic_to(wf * 0.02, hf * 0.08, wf * 0.02, hf * 0.4, wf * 0.3, hf * 0.42);
    handles.move_to(wf * 0.75, hf * 0.08);
    handles.cubic_to(wf * 0.98, hf * 0.08, wf * 0.98, hf * 0.4, wf * 0.7, hf * 0.42);
    pm.stroke_path(&handles.finish()?, &white, &stroke(hf * 0.09), Transform::identity(), None);
    Some(pm)
}

/// Carousel mode icon: three white piano keys with two black keys on top.
pub fn piano(w: u32, h: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    let (wf, hf) = (w as f32, h as f32);
    let gap = (wf * 0.06).max(1.0);
    let key = (wf - 2.0 * gap) / 3.0;
    let mut white = PathBuilder::new();
    for i in 0..3 {
        white.push_rect(tiny_skia::Rect::from_xywh(i as f32 * (key + gap), hf * 0.12, key, hf * 0.88)?);
    }
    pm.fill_path(&white.finish()?, &paint([255; 4]), FillRule::Winding, Transform::identity(), None);
    // Black keys: clear notches straddling the two gaps (upper 60 %).
    let mut black = PathBuilder::new();
    for i in 1..3 {
        let cx = i as f32 * (key + gap) - gap / 2.0;
        black.push_rect(tiny_skia::Rect::from_xywh(cx - key * 0.28, hf * 0.12, key * 0.56, hf * 0.5)?);
    }
    let mut clear = Paint::default();
    clear.blend_mode = tiny_skia::BlendMode::Clear;
    pm.fill_path(&black.finish()?, &clear, FillRule::Winding, Transform::identity(), None);
    // Thin top bar joining the keys (the stable icon's frame).
    let mut bar = PathBuilder::new();
    bar.push_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, wf, (hf * 0.08).max(1.0))?);
    pm.fill_path(&bar.finish()?, &paint([255; 4]), FillRule::Winding, Transform::identity(), None);
    Some(pm)
}

/// Default avatar: a plain dark-grey square.
pub fn avatar(w: u32, h: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(w, h)?;
    pm.fill(tiny_skia::Color::from_rgba8(60, 60, 64, 255));
    Some(pm)
}

/// Leaderboard "new score" mark: a white ring with an upward arrow inside,
/// `margin` px of room on every side for the text-style drop shadow (two
/// black α100 copies at (∓`shadow`, +`shadow`) px). Proportions relative to
/// the outer radius R (stable 取证 2026-12-03, the client's built-in icon
/// glyph): inner radius 0.708 R; arrow head base 0.917 R wide at the centre
/// line, apex 0.5 R above it; shaft 0.333 R wide, down to 0.5 R below.
pub fn new_score_arrow(size: u32, margin: f32, shadow: f32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(size, size)?;
    let c = size as f32 / 2.0;
    let r = c - margin;
    let mut ring = PathBuilder::new();
    ring.push_circle(c, c, r);
    ring.push_circle(c, c, r * 0.708);
    let ring = ring.finish()?;
    let mut arrow = PathBuilder::new();
    arrow.move_to(c - r * 0.458, c);
    arrow.line_to(c, c - r * 0.5);
    arrow.line_to(c + r * 0.458, c);
    arrow.close();
    arrow.push_rect(tiny_skia::Rect::from_xywh(c - r * 0.1667, c - 0.5, r * 0.3333, r * 0.5 + 0.5)?);
    let arrow = arrow.finish()?;
    let shadow_paint = paint([0, 0, 0, 100]);
    for dx in [-shadow, shadow] {
        let at = Transform::from_translate(dx, shadow);
        pm.fill_path(&ring, &shadow_paint, FillRule::EvenOdd, at, None);
        pm.fill_path(&arrow, &shadow_paint, FillRule::Winding, at, None);
    }
    let white = paint([255; 4]);
    pm.fill_path(&ring, &white, FillRule::EvenOdd, Transform::identity(), None);
    pm.fill_path(&arrow, &white, FillRule::Winding, Transform::identity(), None);
    Some(pm)
}
