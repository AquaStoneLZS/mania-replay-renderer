use std::collections::HashMap;

use super::{AspectRatio, RenderMode, RenderSession, SceneFrame};

const CHART: &str = include_str!("../../tests/fixtures/Cardboard Box - He He He (DannyPX) [SPEEEDDD!!!].osu");

fn replay_session() -> RenderSession {
    replay_session_with_images(HashMap::new())
}

fn replay_session_with_images(images: HashMap<String, Vec<u8>>) -> RenderSession {
    let replay = include_bytes!(
        "../../tests/fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr"
    );
    RenderSession::from_replay(replay, CHART, images, "").unwrap()
}

#[test]
fn auto_and_replay_share_chart_defaults_but_keep_their_own_input() {
    let replay = replay_session();
    let auto = RenderSession::from_auto(CHART, HashMap::new(), 1.25, "").unwrap();
    assert_eq!(auto.first_hit_ms(), replay.first_hit_ms());
    assert_eq!(auto.last_hit_ms(), replay.last_hit_ms());
    assert_eq!(auto.key_count(), replay.key_count());
    assert_eq!(auto.aspect, replay.aspect);
    assert_eq!(auto.render_mode, replay.render_mode);
    assert_eq!(auto.score.mode, replay.score.mode);
    assert_eq!(auto.columns, (0..auto.key_count()).collect::<Vec<_>>());
    assert_eq!(auto.key_events, crate::judge::auto_key_events(&auto.notes));
    assert!(replay.key_events != auto.key_events);
    assert_eq!(auto.rate(), 1.25);
    assert_eq!(auto.stable_scroll_setting, 28.0);
    assert!(auto.rate_mod.is_none() && auto.mod_icons.is_empty());
    assert!(auto.full_combo && !auto.mods.silver_grades());
}

#[test]
fn selection_reports_an_empty_prefix_without_seeking_the_processor() {
    for mut session in [replay_session(), RenderSession::from_auto(CHART, HashMap::new(), 1.25, "").unwrap()] {
        assert_eq!(session.render_state()["score"], 0);
        session.set_songselect(r#"{"scores":[{"player":"A","score":1,"combo":1,"acc":100,"grade":0}]}"#).unwrap();
        for mode in ["v1", "v2", "lazer"] {
            session.set_score_mode(mode).unwrap();
            session.frame_prepare(session.play_start_ms());
            let initial = session.render_state();
            assert_eq!(initial["board_index"], 1);
            assert_eq!(initial["score"], 0);
            for frame in [SceneFrame::Play(15_000.0), SceneFrame::Results(400.0)] {
                session.prepare_gpu(frame);
                assert!(session.render_state()["score"].as_u64().unwrap() > 0);
                let at = session.score.last_now_rel;
                session.prepare_gpu(SceneFrame::Select(-1650.0));
                assert_eq!(session.render_state(), initial);
                assert_eq!(session.score.last_now_rel, at);
            }
            session.prepare_gpu(SceneFrame::Play(15_000.0));
            assert!(session.render_state()["combo"].as_u64().unwrap() > 0);
        }
    }
}

#[test]
fn rank_history_rebuilds_after_a_seek_or_score_mode_change() {
    let mut session = replay_session();
    session.set_songselect(r#"{"scores":[{"player":"A","score":1,"combo":1,"acc":100,"grade":0}]}"#).unwrap();
    for mode in ["v1", "v2", "lazer", "v1"] {
        session.set_score_mode(mode).unwrap();
        session.prepare_gpu(SceneFrame::Play(15_000.0));
        let forward = session.render_state();
        assert_eq!(forward["board_index"], 0);
        assert_eq!(forward["board_changes"].as_array().unwrap().len(), 1);
        session.prepare_gpu(SceneFrame::Play(session.first_hit_ms() - 1_000.0));
        let before = session.render_state();
        assert_eq!(before["board_index"], 1);
        assert!(before["board_changes"].as_array().unwrap().is_empty());
        session.prepare_gpu(SceneFrame::Play(15_000.0));
        assert_eq!(session.render_state(), forward);
    }
}

#[test]
fn changing_aspect_replaces_the_cpu_canvas_and_matches_the_gpu_viewport() {
    use crate::lazer_play::{SceneSpec, spec::StageSpec};

    let mut session = replay_session();
    session.set_stage_layout(false, 0.0);
    session.set_lazer_scene(SceneSpec::new(StageSpec::unskinned(4), Default::default())).unwrap();
    for mode in [RenderMode::Stable, RenderMode::Lazer] {
        session.set_render_mode(mode);
        for aspect in [AspectRatio::Wide16x9, AspectRatio::Standard4x3, AspectRatio::Wide16x10, AspectRatio::Wide16x9] {
            session.set_aspect_ratio(aspect);
            session.frame_prepare(15_000.0);
            let frame = session.cpu_frame().unwrap();
            assert_eq!((frame.width(), frame.height()), (aspect.width(), 1080));
            let state = session.render_state();
            let quads = session.lazer.quads.clone();
            session.prepare_gpu(SceneFrame::Play(15_000.0));
            assert_eq!(session.render_state(), state);
            let gpu = session.gpu_frame().unwrap();
            assert_eq!((gpu.static_layer.1, gpu.static_layer.2), (aspect.width(), 1080));
            assert_eq!(gpu.sprites[0].dst, [0.0, 0.0, aspect.width() as f32, 1080.0]);
            if mode == RenderMode::Lazer {
                assert_eq!(gpu.quads, quads);
                assert!(!gpu.quads.is_empty());
            }
        }
    }
}

#[test]
fn preview_height_changes_cpu_and_gpu_pixels_without_resizing_the_scene() {
    use crate::lazer_play::{SceneSpec, spec::StageSpec};

    for (aspect, width, height) in [
        (AspectRatio::Wide16x10, 864, 540),
        (AspectRatio::Wide16x9, 1280, 720),
        (AspectRatio::Standard4x3, 1920, 1440),
        (AspectRatio::Standard4x3, 2880, 2160),
    ] {
        let scale = height as f32 / 1080.0;
        let mut session = {
            let _guard = crate::gpu::RenderScaleGuard::set(scale);
            replay_session()
        };
        assert_eq!(crate::gpu::render_scale(), 1.0);
        session.set_aspect_ratio(aspect);
        session.set_lazer_scene(SceneSpec::new(StageSpec::unskinned(4), Default::default())).unwrap();
        for mode in [RenderMode::Stable, RenderMode::Lazer] {
            session.set_render_mode(mode);
            session.frame_prepare(15_000.0);
            let frame = session.cpu_frame().unwrap();
            assert_eq!((frame.width(), frame.height()), (width, height));
            let state = session.render_state();
            session.prepare_gpu(SceneFrame::Play(15_000.0));
            assert_eq!(session.render_state(), state);
            let gpu = session.gpu_frame().unwrap();
            assert_eq!((gpu.static_layer.1, gpu.static_layer.2), (width, height));
            assert_eq!(gpu.sprites[0].dst, [0.0, 0.0, aspect.width() as f32, 1080.0]);
        }
    }
}

#[test]
fn scaled_lazer_tiles_and_blur_use_the_physical_frame() {
    use crate::lazer_play::{SceneSpec, spec::{Piece, StageSpec, TextureRef}};

    let scale = 2.0 / 3.0;
    let _guard = crate::gpu::RenderScaleGuard::set(scale);
    let mut session = replay_session();
    session.set_render_mode(RenderMode::Lazer);
    let mut stage = StageSpec::unskinned(4);
    stage.pieces.column_background = Piece::Argon;
    for column in &mut stage.columns {
        column.width = 200.0;
    }
    let mut scene = SceneSpec::new(stage, Default::default());
    scene.settings.blur_level = 0.4;
    scene.textures.push(TextureRef { file: "bg".into(), scale: 1.0 });
    scene.files.insert("bg".into(), tiny_skia::Pixmap::new(4, 4).unwrap().encode_png().unwrap());
    scene.background = Some(0);
    session.set_lazer_scene(scene).unwrap();
    let now = 15_000.0;
    session.prepare_gpu(SceneFrame::Play(now));
    let gpu = session.gpu_frame().unwrap();
    let blur = gpu.blur_layers[0].at_render_scale(scale);
    let quads: Vec<_> = gpu.quads.iter().map(|q| q.at_render_scale(scale)).collect();
    session.frame_prepare(now);
    assert_eq!(session.lazer.blur_layers[0].size(), blur.size());
    assert_eq!(session.lazer.blur_layers[0].sigma, blur.sigma);
    assert_eq!(session.lazer.quads, quads);
    let expected = session.cpu_frame().unwrap().data().to_vec();
    let rects = session.frame_prepare_lazer(now, 4);
    assert!(!rects.is_empty());
    for rect in rects.chunks_exact(4) {
        assert!(rect[0] + rect[2] <= 1280 && rect[1] + rect[3] <= 720);
    }
    for i in 0..=rects.len() / 4 {
        session.draw_lazer_tile(i);
    }
    assert!(session.finish_lazer_frame());
    assert!(session.cpu_frame().unwrap().data() == expected);
}

#[test]
fn cpu_light_bands_preserve_replay_pixels_and_judgements() {
    let session = || replay_session_with_images(HashMap::from([
        ("lightingN@2x.png".into(), include_bytes!("../../assets/default-skin/lightingN@2x.png").to_vec()),
        ("lightingL-0@2x.png".into(), include_bytes!("../../assets/default-skin/lightingL-0@2x.png").to_vec()),
    ]));
    let mut reference = session();
    let mut split = session();
    for (now, count) in [(15_000.0, 1), (15_510.0, 2), (14_900.0, 4)] {
        reference.frame_prepare(now);
        let expected = reference.cpu_frame().unwrap().data();
        let commands = split.frame_prepare_split(now);
        assert!(!commands.is_empty(), "expected active lights at {now} ms");
        assert_eq!(commands.len() % 8, 0);
        assert!(split.cpu_frame().unwrap().data() != expected);
        let height = split.cpu_frame().unwrap().height() as usize;
        assert!(split.cpu_light_band(height, usize::MAX).is_empty());
        let visible = split.cpu_light_band(0, height);
        assert_eq!(visible.len(), commands.len() / 8 * 10);
        for (band, full) in visible.chunks_exact(10).zip(commands.chunks_exact(8)) {
            assert_eq!(&band[..8], full);
            assert!(0.0 <= band[8] && band[8] < band[9] && band[9] <= band[2]);
        }
        for band in (0..count).rev() {
            split.blend_cpu_rows(height * band / count, height * (band + 1) / count);
        }
        assert!(split.cpu_frame().unwrap().data() == expected, "{count} bands at {now} ms");
        assert_eq!(split.render_state(), reference.render_state());
    }

    // Abandon a partially completed frame. A synchronous rewind must start clean.
    reference.frame_prepare(15_510.0);
    assert!(!split.frame_prepare_split(15_510.0).is_empty());
    split.blend_cpu_rows(900, 960);
    reference.frame_prepare(15_000.0);
    split.frame_prepare(15_000.0);
    split.blend_cpu_rows(0, usize::MAX);
    assert!(split.cpu_frame().unwrap().data() == reference.cpu_frame().unwrap().data());
    assert_eq!(split.render_state(), reference.render_state());

    for now in [split.play_start_ms - 1.0, split.duration_ms] {
        reference.frame_prepare(now);
        assert!(split.frame_prepare_split(now).is_empty());
        assert!(split.cpu_frame().unwrap().data() == reference.cpu_frame().unwrap().data());
        assert_eq!(split.render_state(), reference.render_state());
    }

    // Deferred additive lights must not escape the fullscreen cover.
    let fl = crate::mods::ReplayMods(crate::mods::bits::FLASHLIGHT);
    split.cover_clock = super::visual_cover::CoverClock::new(CHART, fl, split.rate);
    reference.frame_prepare(15_000.0);
    assert!(split.frame_prepare_split(15_000.0).is_empty());
    assert!(split.cpu_frame().unwrap().data() != reference.cpu_frame().unwrap().data());
    assert_eq!(split.render_state(), reference.render_state());
}

#[test]
fn stable_cover_follows_the_judgement_prefix_across_seeks_and_rule_changes() {
    let mut session = replay_session();
    let hd = crate::mods::ReplayMods(crate::mods::bits::HIDDEN);
    session.cover_clock = super::visual_cover::CoverClock::new(CHART, hd, session.rate);
    for mode in ["v1", "v2", "v1"] {
        session.set_score_mode(mode).unwrap();
        let at = session.advance(15_000.0).masks;
        assert!(at.height > 160.0);
        session.advance(session.last_hit_ms);
        assert_eq!(session.advance(session.first_hit_ms - 500.0).masks.height, 160.0);
        session.advance(14_500.0);
        assert_eq!(session.advance(15_000.0).masks, at);
        session.prepare_gpu(SceneFrame::Play(15_000.0));
        let has_mask = |s: &RenderSession| s.gpu_draw_list.iter().any(|sp| sp.uv[3] == crate::gpu::MASK_MARK);
        assert!(has_mask(&session));
        session.prepare_gpu(SceneFrame::Results(3_000.0));
        assert!(!has_mask(&session));
    }
}

#[test]
fn cpu_preview_reuses_canvas_and_matches_fresh_frames() {
    let mut preview = replay_session();
    let mut reference = replay_session();
    assert!(preview.cpu_frame().is_none());
    let mut storage = None;
    for now in [15_000.0, 15_125.0, 12_000.0] {
        preview.frame_prepare(now);
        let actual = preview.cpu_frame().unwrap();
        let params = reference.advance(now);
        let expected = reference.renderer.render(
            &reference.notes,
            &reference.visible.hidden,
            &reference.visible.held,
            &reference.visible.reheld,
            &reference.visible.dropped,
            &reference.visible.missed,
            &params,
        );
        assert_eq!((actual.width(), actual.height()), (params.canvas_w, params.canvas_h));
        assert!(actual.data() == expected.data(), "CPU pixel mismatch at {now} ms");
        let ptr = actual.data().as_ptr();
        assert_eq!(ptr, *storage.get_or_insert(ptr));
    }
}

#[test]
fn background_override_follows_lazer_scene_and_loader() {
    use crate::lazer_play::{SceneSpec, select::{SelectSpec, loader::{Group, LoaderSpec, Setting}}, spec::StageSpec};

    let scene = |dim| {
        let mut spec = SceneSpec::new(StageSpec::unskinned(4), Default::default());
        spec.settings.dim_level = dim;
        spec.settings.blur_level = 0.4;
        let slider = |value| Setting { slider: true, value, ..Default::default() };
        let group = Group { items: vec![slider(dim as f32), slider(0.4)], ..Default::default() };
        spec.select = Some(SelectSpec {
            loader: Some(LoaderSpec { groups: vec![group], ..Default::default() }),
            ..Default::default()
        });
        spec
    };
    let check = |s: &RenderSession, dim: f64, changed| {
        let spec = s.lazer.scene.as_ref().unwrap().spec();
        assert_eq!(spec.settings.dim_level, dim);
        assert_eq!(spec.settings.blur_level, 0.4);
        assert!(spec.settings.lighten_during_breaks);
        let items = &spec.select.as_ref().unwrap().loader.as_ref().unwrap().groups[0].items;
        assert_eq!((items[0].value, items[0].changed), (dim as f32, changed));
        assert_eq!((items[1].value, items[1].changed), (0.4, false));
    };
    let mut s = replay_session();
    assert_eq!(s.advance(0.0).bg_brightness, crate::render::DEFAULT_BG_BRIGHTNESS);
    s.set_lazer_scene(scene(0.35)).unwrap();
    check(&s, 0.35, false);
    s.set_render_mode(RenderMode::Lazer);
    s.set_bg_brightness(0.3);
    check(&s, 0.7, false);
    s.set_bg_brightness(0.123456789);
    check(&s, 1.0 - 0.123456789, true);
    s.set_lazer_scene(scene(0.6)).unwrap();
    check(&s, 1.0 - 0.123456789, true);
    for (brightness, dim) in [(-0.2, 1.0), (0.0, 1.0), (1.0, 0.0), (1.2, 0.0)] {
        s.set_bg_brightness(brightness);
        check(&s, dim, true);
    }
    let mut early = replay_session();
    early.set_bg_brightness(0.25);
    assert_eq!(early.advance(0.0).bg_brightness, 0.25);
    early.set_lazer_scene(scene(0.1)).unwrap();
    check(&early, 0.75, true);
}

#[test]
fn lazer_brightness_changes_only_the_background_at_fixed_time() {
    use crate::lazer_play::{SceneSpec, spec::{StageSpec, TextureRef}};

    let mut s = replay_session();
    let mut spec = SceneSpec::new(StageSpec::unskinned(4), Default::default());
    spec.settings.lighten_during_breaks = false;
    spec.textures.push(TextureRef { file: "bg".into(), scale: 1.0 });
    spec.files.insert("bg".into(), tiny_skia::Pixmap::new(4, 4).unwrap().encode_png().unwrap());
    spec.background = Some(0);
    s.set_render_mode(RenderMode::Lazer);
    s.set_lazer_scene(spec).unwrap();
    s.set_bg_brightness(0.0);
    s.prepare_gpu(SceneFrame::Play(15_000.0));
    let state = s.render_state();
    let version = s.gpu_frame().unwrap().static_layer.3;
    let revision = s.gpu_skin.lazer.revision;
    let before = s.lazer.quads.clone();
    assert_eq!(before[0].colours[0], [0.0, 0.0, 0.0, 1.0]);
    s.set_bg_brightness(1.0);
    s.prepare_gpu(SceneFrame::Play(15_000.0));
    assert_eq!(s.lazer.quads[0].colours[0], [1.0; 4]);
    assert_eq!(&s.lazer.quads[1..], &before[1..]);
    assert_eq!(s.render_state(), state);
    assert_eq!(s.gpu_frame().unwrap().static_layer.3, version);
    assert_eq!(s.gpu_skin.lazer.revision, revision);
    s.set_render_mode(RenderMode::Stable);
    s.prepare_gpu(SceneFrame::Play(15_000.0));
    assert_ne!(s.gpu_frame().unwrap().static_layer.3, version);
}

#[test]
fn lazer_lane_overrides_replace_only_the_fill_and_survive_skin_changes() {
    use crate::lazer_play::{
        SceneSpec,
        spec::{Piece, StageSpec, TextureRef},
    };
    use crate::render::{LaneColourMode, LaneColours};

    let mut s = replay_session();
    let mut palette = LaneColours {
        mode: LaneColourMode::Individual,
        uniform: [33, 77, 99, 128],
        individual: [(4, vec![Some([0; 4]), Some([33, 77, 99, 128]), None, None])].into(),
    };
    let now = 1_000.0;
    s.set_render_mode(RenderMode::Lazer);
    s.set_bg_brightness(1.0);
    for piece in [Piece::Default, Piece::Argon] {
        let mut stage = StageSpec::unskinned(4);
        stage.pieces.stage_background = piece;
        stage.pieces.column_background = piece;
        for col in &mut stage.columns {
            col.accent = [120, 72, 48, 255];
        }
        let mut spec = SceneSpec::new(stage, Default::default());
        let mut bg = tiny_skia::Pixmap::new(4, 4).unwrap();
        bg.fill(tiny_skia::Color::from_rgba8(150, 100, 50, 255));
        spec.textures.push(TextureRef { file: "bg".into(), scale: 1.0 });
        spec.files.insert("bg".into(), bg.encode_png().unwrap());
        spec.background = Some(0);
        s.set_lane_colours(&palette);
        s.set_lazer_scene(spec).unwrap();
        let skin = if piece == Piece::Argon { [30, 18, 12, 204] } else { [20, 12, 8, 255] };
        assert_eq!(s.skin_lane_colours(true), skin.repeat(4));
        s.frame_prepare(now);
        let sample = |s: &RenderSession, x| s.cpu_frame().unwrap().pixel(x, 200).unwrap();
        let clear = sample(&s, 787);
        assert_eq!(clear, sample(&s, 600));
        let half = sample(&s, 902);
        let untouched = sample(&s, 1018);
        let edited = s.lazer.quads.clone();
        s.prepare_gpu(SceneFrame::Play(now));
        assert_eq!(s.gpu_frame().unwrap().quads, edited);
        assert!(edited.iter().any(|q| q.colours[0] == crate::lazer_play::stage::colour(palette.uniform)
            && q.mask.is_some() == (piece == Piece::Argon)));
        palette.mode = LaneColourMode::Skin;
        s.set_lane_colours(&palette);
        s.frame_prepare(now);
        assert_ne!(sample(&s, 787), clear);
        assert_ne!(sample(&s, 902), half);
        assert_eq!(sample(&s, 1018), untouched);
        let foreground = |s: &RenderSession| {
            s.lazer.quads.iter().copied().filter(|q| q.xform.d.abs() < 1080.0).collect::<Vec<_>>()
        };
        s.frame_prepare(15_000.0);
        let control = foreground(&s);
        palette.mode = LaneColourMode::Uniform;
        s.set_lane_colours(&palette);
        s.frame_prepare(now);
        assert_eq!(sample(&s, 787), half);
        assert_eq!(sample(&s, 1018), half);
        s.frame_prepare(15_000.0);
        assert_eq!(foreground(&s), control);
        palette.mode = LaneColourMode::Individual;
    }
}

#[test]
fn lazer_tiles_preserve_gameplay_hud_and_discard_abandoned_frames() {
    use crate::lazer_play::{SceneSpec, spec::{Piece, StageSpec}};

    let mut stage = StageSpec::unskinned(4);
    stage.pieces.column_background = Piece::Argon;
    // Exercise four-way workload while keeping the two-way strip within 2 MiB.
    for col in &mut stage.columns {
        col.width = 120.0;
        col.accent = [0, 90, 255, 255];
    }
    let scene = SceneSpec::new(stage, Default::default());
    let mut s = replay_session();
    s.set_render_mode(RenderMode::Lazer);
    s.set_lazer_scene(scene.clone()).unwrap();
    let now = 15_000.0;
    s.frame_prepare(now);
    let expected = s.cpu_frame().unwrap().data().to_vec();
    let state = s.render_state();
    for limit in [2, 4] {
        let rects = s.frame_prepare_lazer(now, limit);
        let count = rects.len() / 4;
        assert_eq!(count, limit - 1, "limit={limit}, rects={rects:?}");
        let packet = s.lazer_tile(0);
        assert!(!packet.is_empty());
        let rgba = crate::render::lazer_cpu::render_lazer_tile(packet);
        let [x, y, w, h] = rects.first_chunk::<4>().unwrap().map(|v| v as usize);
        assert_eq!(rgba.len(), w * h * 4);
        for i in (1..=count).rev() {
            s.draw_lazer_tile(i);
            s.draw_lazer_tile(i); // Late local retries cannot blend twice.
        }
        let pm = s.renderer.cpu_frame_mut().unwrap();
        let stride = pm.width() as usize;
        for (i, row) in rgba.chunks_exact(w * 4).enumerate() {
            let start = ((y + i) * stride + x) * 4;
            pm.data_mut()[start..start + row.len()].copy_from_slice(row);
        }
        assert!(s.finish_lazer_frame());
        assert!(!s.finish_lazer_frame());
        assert!(s.cpu_frame().unwrap().data() == expected, "limit={limit}");
        assert_eq!(s.render_state(), state);
    }

    assert!(!s.frame_prepare_lazer(now, 4).is_empty());
    s.prepare_gpu(SceneFrame::Play(now));
    assert!(s.lazer_tile(0).is_empty());
    assert!(!s.finish_lazer_frame());
    assert!(!s.frame_prepare_lazer(now, 4).is_empty());
    s.set_lane_colours(&crate::render::LaneColours {
        mode: crate::render::LaneColourMode::Uniform,
        uniform: [40, 60, 100, 128],
        individual: Default::default(),
    });
    assert!(!s.finish_lazer_frame());
    assert!(!s.frame_prepare_lazer(now, 4).is_empty());
    s.set_lazer_scene(scene).unwrap();
    assert!(!s.finish_lazer_frame());
    assert!(!s.frame_prepare_lazer(now, 4).is_empty());
    s.set_render_mode(RenderMode::Stable);
    assert!(!s.finish_lazer_frame());
    assert!(s.frame_prepare_lazer(now, 4).is_empty());
}

#[test]
fn leaving_lazer_retires_scene_pixels_and_preserves_scoring_on_reentry() {
    use crate::{content_cache::{key, marker, preview}, lazer_play::{SceneSpec, spec::{StageSpec, TextureRef}}};
    use std::sync::Arc;

    let mut s = replay_session();
    s.set_score_mode("v2").unwrap();
    let png = |width| tiny_skia::Pixmap::new(width, 1).unwrap().encode_png().unwrap();
    let shared = Arc::new(tiny_skia::Pixmap::new(21, 1).unwrap());
    let stable = key(&png(21));
    preview::store_pixmap(stable.clone(), shared.clone());
    let scene = |width| {
        let mut scene = SceneSpec::new(StageSpec::unskinned(4), Default::default());
        for (file, bytes) in [("stable", marker(&stable)), ("only", png(width))] {
            scene.textures.push(TextureRef { file: file.into(), scale: 1.0 });
            scene.files.insert(file.into(), bytes);
        }
        scene
    };
    s.set_render_mode(RenderMode::Lazer);
    s.set_lazer_scene(scene(22)).unwrap();
    let old = Arc::downgrade(&s.gpu_skin.lazer.active[&key(&png(22))].1);
    s.set_lazer_scene(scene(23)).unwrap();
    let live = Arc::downgrade(&s.gpu_skin.lazer.active[&key(&png(23))].1);
    assert!(old.upgrade().is_some());
    assert!(Arc::ptr_eq(&shared, &s.gpu_skin.lazer.active[&stable].1));
    let mut slots: Vec<_> = s.gpu_skin.lazer.active.values().map(|v| v.0).collect();
    slots.sort_unstable();
    let now = SceneFrame::Play(15_000.0);
    s.prepare_gpu(now);
    let state = s.render_state();
    let quads = s.lazer.quads.clone();
    for _ in 0..3 {
        s.set_render_mode(RenderMode::Stable);
        s.release_lazer_preview();
        assert!(s.lazer.scene.is_none() && s.lazer.quads.is_empty() && s.lazer.blur_layers.is_empty());
        assert!(s.gpu_skin.lazer.active.is_empty());
        assert!(old.upgrade().is_none() && live.upgrade().is_none());
        assert!(preview::held_keys().iter().all(|k| !k.starts_with("lazer:")));
        assert!(Arc::ptr_eq(&preview::pixmap(&stable).unwrap(), &shared));
        s.prepare_gpu(SceneFrame::Play(15_000.0));
        assert!(s.gpu_frame().unwrap().quads.is_empty());
        s.set_render_mode(RenderMode::Lazer);
        s.set_lazer_scene(scene(23)).unwrap();
        let mut reused: Vec<_> = s.gpu_skin.lazer.active.values().map(|v| v.0).collect();
        reused.sort_unstable();
        assert_eq!(slots, reused);
        s.prepare_gpu(SceneFrame::Play(15_000.0));
        assert_eq!(s.score.mode, crate::hub::ScoreMode::V2);
        assert_eq!(s.render_state(), state);
        assert_eq!(s.lazer.quads, quads);
    }
}

#[test]
fn lazer_cpu_tracks_skin_changes_and_reuses_the_canvas_across_modes() {
    use crate::lazer_play::{SceneSpec, spec::StageSpec};

    let scene = |accent| {
        let mut stage = StageSpec::unskinned(4);
        for column in &mut stage.columns {
            column.accent = accent;
        }
        SceneSpec::new(stage, Default::default())
    };
    let now = 15_000.0;
    let mut s = replay_session_with_images(HashMap::from([
        ("lightingN@2x.png".into(), include_bytes!("../../assets/default-skin/lightingN@2x.png").to_vec()),
        ("lightingL-0@2x.png".into(), include_bytes!("../../assets/default-skin/lightingL-0@2x.png").to_vec()),
    ]));
    s.set_render_mode(RenderMode::Lazer);
    s.set_lazer_scene(scene([255, 0, 0, 255])).unwrap();
    s.frame_prepare(now);
    assert!(s.renderer.cached_static_layer().is_none());
    let storage = s.cpu_frame().unwrap().data().as_ptr();
    let red = s.cpu_frame().unwrap().data().to_vec();
    let red_quads = s.lazer.quads.clone();
    let state = s.render_state();
    s.prepare_gpu(SceneFrame::Play(now));
    assert_eq!(s.gpu_frame().unwrap().quads, red_quads);
    let version = s.gpu_frame().unwrap().static_layer.3;

    s.set_lazer_scene(scene([0, 0, 255, 255])).unwrap();
    assert!(s.frame_prepare_split(now).is_empty());
    let blue = s.cpu_frame().unwrap().data().to_vec();
    assert!(blue != red);
    assert_ne!(s.lazer.quads, red_quads);
    assert_eq!(s.render_state(), state);
    let blue_quads = s.lazer.quads.clone();
    s.prepare_gpu(SceneFrame::Play(now));
    assert_eq!(s.gpu_frame().unwrap().quads, blue_quads);
    assert_eq!(s.gpu_frame().unwrap().static_layer.3, version);
    s.frame_prepare(now + 1000.0);
    s.frame_prepare(now);
    assert!(s.cpu_frame().unwrap().data() == blue);

    s.set_render_mode(RenderMode::Stable);
    s.frame_prepare(now);
    let stable = s.cpu_frame().unwrap().data().to_vec();
    assert!(stable != blue);
    assert!(!s.frame_prepare_split(now).is_empty());
    s.set_render_mode(RenderMode::Lazer);
    assert!(s.frame_prepare_split(now).is_empty());
    s.blend_cpu_rows(0, usize::MAX);
    assert!(s.cpu_frame().unwrap().data() == blue);
    s.set_render_mode(RenderMode::Stable);
    s.frame_prepare(now);
    assert!(s.cpu_frame().unwrap().data() == stable);
    assert_eq!(s.cpu_frame().unwrap().data().as_ptr(), storage);
}

#[test]
fn lazer_cpu_background_invalidates_the_shared_static_layer() {
    use crate::lazer_play::{SceneSpec, spec::{StageSpec, TextureRef}};

    let mut s = replay_session();
    let now = 15_000.0;
    s.set_bg_brightness(1.0);
    s.frame_prepare(now);
    let stable = s.cpu_frame().unwrap().data().to_vec();
    let version = s.renderer.cached_static_layer().unwrap().3;
    let mut spec = SceneSpec::new(StageSpec::unskinned(4), Default::default());
    spec.settings.lighten_during_breaks = false;
    spec.textures.push(TextureRef { file: "bg".into(), scale: 1.0 });
    let mut image = tiny_skia::Pixmap::new(4, 4).unwrap();
    image.fill(tiny_skia::Color::WHITE);
    spec.files.insert("bg".into(), image.encode_png().unwrap());
    spec.background = Some(0);
    s.set_render_mode(RenderMode::Lazer);
    s.set_lazer_scene(spec).unwrap();
    s.frame_prepare(now);
    assert!(s.renderer.cached_static_layer().is_none());
    let bright = s.cpu_frame().unwrap().data().to_vec();
    s.frame_prepare(now);
    assert!(s.cpu_frame().unwrap().data() == bright);
    s.set_bg_brightness(0.0);
    s.frame_prepare(now);
    assert!(s.cpu_frame().unwrap().data() != bright);

    // Return to the original stable cache key after overwriting its pixels.
    s.set_bg_brightness(1.0);
    s.set_render_mode(RenderMode::Stable);
    s.frame_prepare(now);
    assert!(s.cpu_frame().unwrap().data() == stable);
    let rebuilt = s.renderer.cached_static_layer().unwrap().3;
    assert_eq!(rebuilt, version.wrapping_add(1));
    s.prepare_gpu(SceneFrame::Play(now));
    assert_eq!(s.gpu_frame().unwrap().static_layer.3, rebuilt);
}

#[test]
fn lazer_cpu_waits_for_the_scene_and_freezes_at_lazer_boundaries() {
    use crate::lazer_play::{SceneSpec, select::SelectSpec, spec::StageSpec};

    let mut s = replay_session();
    s.frame_prepare(15_000.0);
    s.set_render_mode(RenderMode::Lazer);
    s.frame_prepare(15_000.0);
    assert!(s.cpu_frame().unwrap().data().chunks_exact(4).all(|p| p == [0, 0, 0, 255]));
    let scene = || SceneSpec::new(StageSpec::unskinned(4), Default::default());
    let check = |s: &mut RenderSession, boundary: f32, offset: f32| {
        let now = boundary + offset;
        assert!(s.frame_prepare_split(now).is_empty());
        assert_eq!(s.lazer.hud_events.len(), s.score.consumed);
        let state = s.render_state();
        let quads = s.lazer.quads.clone();
        s.prepare_gpu(SceneFrame::Play(boundary));
        assert_eq!(s.gpu_frame().unwrap().quads, quads);
        assert_eq!(s.render_state(), state);
    };
    s.set_lazer_scene(scene()).unwrap();
    let start = s.play_start_ms;
    check(&mut s, start, -1000.0);
    let mut with_results = scene();
    with_results.select = Some(SelectSpec { results: Some(Default::default()), ..Default::default() });
    s.set_lazer_scene(with_results).unwrap();
    let end = s.lazer_results_push().unwrap();
    let prefix = s.score.consumed;
    s.lazer_final();
    assert_eq!(s.score.consumed, prefix);
    check(&mut s, end, 1000.0);
}

#[test]
fn lazer_results_seek_only_uploads_the_judged_rank_once() {
    use crate::lazer_play::{SceneSpec, select::{SelectSpec, results::{ResultsLayout, ResultsSpec}}, spec::{StageSpec, TextureRef}};
    for layout in [ResultsLayout::Argon, ResultsLayout::Legacy] {
        let mut s = replay_session();
        s.set_render_mode(RenderMode::Lazer);
        let mut spec = SceneSpec::new(StageSpec::unskinned(4), Default::default());
        let mut results = ResultsSpec { layout, ..Default::default() };
        results.legacy = (layout == ResultsLayout::Legacy).then(Default::default);
        for i in 0..8 {
            let file = format!("rank-{i}");
            let png = tiny_skia::Pixmap::new(i as u32 + 1, 1).unwrap().encode_png().unwrap();
            spec.files.insert(file.clone(), png);
            spec.textures.push(TextureRef { file, scale: 1.0 });
            results.ranks[i] = Some(i);
            results.deferred_ranks[i] = true;
        }
        spec.select = Some(SelectSpec { results: Some(results), rate: f64::from(s.rate), ..Default::default() });
        s.set_lazer_scene(spec).unwrap();
        s.ui_audio();
        assert!(s.gpu_skin.lazer.active.is_empty());
        let rev = s.gpu_skin.lazer.revision;
        for _ in 0..2 {
            s.prepare_gpu(SceneFrame::Results(4600.0));
            let rank = s.lazer_final().rank;
            assert_eq!(s.gpu_skin.lazer.active.len(), 1);
            assert_eq!(s.gpu_skin.lazer.active.values().next().unwrap().1.width(), rank as u32 + 1);
            assert_eq!(s.gpu_skin.lazer.revision, rev + 1);
            s.prepare_gpu(SceneFrame::Play(15000.0));
        }
    }
}

#[test]
fn lazer_results_fade_restores_the_player_hud_after_ui_audio() {
    use crate::lazer_play::{SceneSpec, select::{SelectSpec, results::{ResultsLayout, ResultsSpec}}, spec::StageSpec};

    let session = |mode: &str, layout| {
        let mut s = replay_session();
        s.set_score_mode(mode).unwrap();
        s.set_render_mode(RenderMode::Lazer);
        let mut scene = SceneSpec::new(StageSpec::unskinned(4), Default::default());
        let legacy = (layout == ResultsLayout::Legacy).then(Default::default);
        let results = ResultsSpec { layout, legacy, ..Default::default() };
        scene.select = Some(SelectSpec { results: Some(results), rate: f64::from(s.rate), ..Default::default() });
        s.set_lazer_scene(scene).unwrap();
        s
    };
    for (mode, layout) in [("v1", ResultsLayout::Original), ("v2", ResultsLayout::Argon), ("lazer", ResultsLayout::Legacy)] {
        let mut forward = session(mode, layout);
        forward.prepare_gpu(SceneFrame::Play(forward.duration_ms()));
        let expected = forward.lazer.hud_events.last().unwrap().values.clone();
        assert!(expected.score > 0.0);
        for partial in [false, true] {
            let mut seek = session(mode, layout);
            if partial {
                seek.prepare_gpu(SceneFrame::Play(15_000.0));
                assert!(!seek.lazer.hud_events.is_empty());
            }
            let before = seek.render_state();
            let prefix = (seek.score.last_now_rel, seek.score.consumed, seek.lazer.hud_events.len());
            for _ in 0..2 {
                seek.ui_audio();
                seek.gameplay_audio();
                seek.lazer_final();
                assert_eq!((seek.score.last_now_rel, seek.score.consumed, seek.lazer.hud_events.len()), prefix);
                assert_eq!(seek.render_state(), before);
            }
            let mut storage = None;
            for real in [if partial { 200.0 } else { 0.0 }, 220.0, 240.0, 0.0] {
                let ms = real * seek.rate;
                forward.prepare_gpu(SceneFrame::Results(ms));
                seek.prepare_gpu(SceneFrame::Results(ms));
                assert_eq!(seek.lazer.hud_events.len(), seek.score.consumed, "{mode} at {real}");
                assert_eq!(seek.lazer.hud_events.last().unwrap().values, expected);
                assert_eq!(seek.lazer.quads, forward.lazer.quads);
                assert_eq!(seek.lazer.blur_layers, forward.lazer.blur_layers);
                let events = seek.processor.as_ref().unwrap().events.as_ptr();
                assert_eq!(*storage.get_or_insert(events), events, "rebuilt {mode} at {real}");
            }
        }
    }
}

#[test]
fn lazer_play_preserves_hud_history_across_cpu_and_gpu_frames() {
    use crate::lazer_play::{SceneSpec, spec::StageSpec};

    let session = |mode| {
        let mut s = replay_session();
        s.set_score_mode(mode).unwrap();
        s.set_render_mode(RenderMode::Lazer);
        s.set_lazer_scene(SceneSpec::new(StageSpec::unskinned(4), Default::default())).unwrap();
        s
    };
    for mode in ["v1", "v2", "lazer"] {
        let mut gpu = session(mode);
        let mut switched = session(mode);
        switched.prepare_gpu(SceneFrame::Play(15_000.0));
        assert!(switched.score.consumed > 0);
        let storage = switched.processor.as_ref().unwrap().events.as_ptr();
        switched.frame_prepare(15_000.0);
        switched.prepare_gpu(SceneFrame::Play(15_000.0));
        assert_eq!(switched.processor.as_ref().unwrap().events.as_ptr(), storage);

        // Resume at the CPU time, then after a CPU rewind and a forward step.
        for (cpu, resume) in [(45_000.0, 45_000.0), (20_000.0, 25_000.0)] {
            switched.frame_prepare(cpu);
            assert_eq!(switched.lazer.hud_events.len(), switched.score.consumed);
            gpu.prepare_gpu(SceneFrame::Play(cpu));
            assert_eq!(switched.render_state(), gpu.render_state());
            assert_eq!(switched.lazer.quads, gpu.lazer.quads);
            assert_eq!(switched.lazer.blur_layers, gpu.lazer.blur_layers);
            gpu.prepare_gpu(SceneFrame::Play(resume));
            switched.prepare_gpu(SceneFrame::Play(resume));
            assert_eq!(switched.lazer.hud_events.len(), gpu.lazer.hud_events.len(), "{mode}");
            for (actual, expected) in switched.lazer.hud_events.iter().zip(&gpu.lazer.hud_events) {
                assert_eq!(actual.time, expected.time);
                assert_eq!(actual.values, expected.values);
                assert_eq!(actual.accuracy_bounds, expected.accuracy_bounds);
                assert_eq!(actual.pp, expected.pp);
                assert_eq!(format!("{:?}", actual.judgement), format!("{:?}", expected.judgement));
            }
            assert_eq!(switched.render_state(), gpu.render_state());
            assert_eq!(switched.lazer.quads, gpu.lazer.quads);
        }
    }
}

#[test]
fn pressed_mask_uses_the_judged_prefix_even_across_a_backwards_poll() {
    use crate::lazer_play::{SceneSpec, spec::StageSpec};
    let chart = "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n\
                 [HitObjects]\n64,192,1000,1,0,0:0:0:0:\n192,192,3000,1,0,0:0:0:0:";
    let edges = vec![(-10, 1), (1000, 2), (1090, 4), (1090, 8), (1110, 2)];
    let mut polls = edges.clone();
    // This unchanged frame gates both following edges in stable.
    polls.insert(2, (1100, 2));
    for rate in [0.75, 1.0, 1.25, 1.5] {
        let mut s = RenderSession::from_auto(chart, HashMap::new(), rate, "").unwrap();
        s.stable_frames.clone_from(&polls);
        s.key_events.clone_from(&edges);
        s.processor = None;
        s.set_lazer_scene(SceneSpec::new(StageSpec::unskinned(4), Default::default())).unwrap();
        for mode in ["v1", "v2", "lazer", "v1"] {
            s.set_score_mode(mode).unwrap();
            let last_edge = if mode == "lazer" { 1090.0 } else { 1100.0 };
            for (time, mask) in [
                (-10.5, 0), (-10.0, 1), (999.5, 1), (1000.0, 2), (last_edge - 0.5, 2),
                (last_edge, 8), (1110.0, 2), (4000.0, 2), (last_edge - 0.5, 2), (last_edge, 8),
            ] {
                assert_eq!(s.advance(time).pressed, mask, "{mode} {rate}x @ {time}");
                let scene = s.lazer.scene.as_ref().unwrap();
                for k in 0..4 {
                    let down = scene.column_presses(k, f64::from(time)).last().is_some_and(|&(_, down)| down);
                    assert_eq!(down, mask & (1 << k) != 0, "{mode} {rate}x @ {time} column {k}");
                }
            }
            assert_eq!(s.stable_frames, polls);
            assert_eq!(s.key_events, edges);
        }
    }
}

#[test]
fn key_only_animation_follows_the_selected_rules_without_reordering_the_input() {
    use crate::judge::WindowSet;
    use super::lazer::animation_frames;

    let edges = [(900, 1), (1100, 2), (1000, 4), (1000, 8)];
    let ordered = [(900, 1), (1000, 4), (1000, 8), (1100, 2)];
    for set in [WindowSet::V1, WindowSet::Lazer] {
        assert_eq!(animation_frames(set, &[], &edges).as_ref(), edges);
    }
    assert_eq!(animation_frames(WindowSet::ScoreV2, &[], &edges).as_ref(), ordered);
    assert_eq!(animation_frames(WindowSet::ScoreV2, &edges, &ordered).as_ref(), edges);
}

#[test]
fn v2_rewinds_reuse_storage_and_match_forward_playback() {
    let session = || {
        let chart = "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n\
                     [HitObjects]\n64,192,1000,128,0,2000:0:0:0:\n192,192,1100,1,0,0:0:0:0:\n\
                     320,192,1200,1,0,0:0:0:0:\n448,192,2150,1,0,0:0:0:0:";
        let mut s = RenderSession::from_auto(chart, HashMap::new(), 1.0, "").unwrap();
        // Drop and regrab the hold around a missed tap in another column.
        s.key_events = vec![
            (1000, 1), (1102, 3), (1150, 1), (1300, 0), (1400, 1), (2000, 0), (2150, 8),
        ];
        s.set_score_mode("v2").unwrap();
        s
    };
    let mut forward = session();
    let mut seek = session();
    for [target, resume] in [
        [998.0, 1000.0], [1150.0, 1300.0], [1303.0, 1400.0], [1998.0, 2000.0], [2148.0, 2200.0],
    ] {
        seek.advance(2150.0);
        let storage = seek.processor.as_ref().unwrap().events.as_ptr();
        for now in [target, resume] {
            let expected = forward.advance(now);
            let actual = seek.advance(now);
            let events = &seek.processor.as_ref().unwrap().events;
            assert_eq!(events.as_ptr(), storage);
            assert_eq!(format!("{events:?}"), format!("{:?}", forward.processor.as_ref().unwrap().events));
            assert_eq!(actual.hub, expected.hub);
            assert_eq!(seek.score.hub.curve, forward.score.hub.curve);
            assert_eq!(actual.pressed, expected.pressed);
            assert_eq!(actual.hit_elapsed_ms, expected.hit_elapsed_ms);
            assert_eq!(actual.light_fx.since_hold_start_ms, expected.light_fx.since_hold_start_ms);
            assert_eq!(actual.light_fx.since_hold_release_ms, expected.light_fx.since_hold_release_ms);
            assert_eq!(actual.light_fx.since_key_release_ms, expected.light_fx.since_key_release_ms);
            assert_eq!(seek.visible.hidden, forward.visible.hidden);
            assert_eq!(seek.visible.held, forward.visible.held);
            assert_eq!(seek.visible.reheld, forward.visible.reheld);
            assert_eq!(seek.visible.dropped, forward.visible.dropped);
            assert_eq!(seek.visible.missed, forward.visible.missed);
        }
    }
}

mod skin_loading_tests {
    use super::{RenderSession, SceneFrame};
    use crate::session::builder::GradeImage;
    use crate::skin::ElementKind::*;

    #[test]
    fn session_shares_skin_frames_and_background_but_rotates_the_gpu_scorebar() {
        use std::sync::Arc;
        let (_, chart) = crate::intro::tests::chart(9602, 1);
        let mut pm = tiny_skia::Pixmap::new(2, 1).unwrap();
        pm.data_mut().copy_from_slice(&[1, 2, 3, 255, 4, 5, 6, 255]);
        let png = pm.encode_png().unwrap();
        let images = ["mania-stage-left", "play-skip-0", "play-skip-1", "__bg__", "scorebar-bg"]
            .into_iter().map(|name| (format!("{name}.png"), png.clone())).collect();
        let s = RenderSession::from_auto(&chart, images, 1.0, "").unwrap();
        let skin = &s.gpu_skin;
        let uploaded = |slot| &skin.uploads().iter().find(|(id, _)| *id == slot).unwrap().1;
        let shared = [
            uploaded(skin.meta(&StageLeft).unwrap().slot),
            uploaded(skin.meta_anim(&PlaySkip, 0.0).unwrap().slot),
            uploaded(skin.meta_dynamic("__bg__").unwrap().slot),
        ];
        let owners = shared.map(Arc::strong_count);
        drop(s.renderer);
        for (image, before) in shared.into_iter().zip(owners) {
            assert_eq!(Arc::strong_count(image) + 1, before);
            assert_eq!(image.data(), pm.data());
        }
        let rotated = uploaded(skin.meta(&ScorebarBg).unwrap().slot);
        assert_eq!((rotated.width(), rotated.height()), (1, 2));
        assert_eq!(rotated.data(), [4, 5, 6, 255, 1, 2, 3, 255]);
    }

    fn session(first: i32, countdown: i32) -> RenderSession {
        let (_, chart) = crate::intro::tests::chart(first, countdown);
        let png = tiny_skia::Pixmap::new(8, 8).unwrap().encode_png().unwrap();
        let images = [
            "play-skip-0", "play-skip-1", "ready", "go-0", "go-1",
            "ranking-ss@2x", "ranking-xh", "ranking-s", "ranking-x-small", "ranking-d",
        ].into_iter().map(|stem| (format!("{stem}.png"), png.clone())).collect();
        RenderSession::from_auto(&chart, images, 1.0, "").unwrap()
    }

    #[test]
    fn opening_textures_follow_the_actual_timeline() {
        for (first, count, button, cues) in [
            (1000, 1, false, false), (9602, 0, true, false), (9602, 1, true, true),
        ] {
            let mut s = session(first, count);
            s.set_skip_mode(crate::intro::SkipMode::Off);
            assert_eq!(s.skip().is_some(), button);
            assert!(s.skip().and_then(|skip| skip.jump).is_none());
            for (kind, expected) in [(PlaySkip, button), (Countdown(0), cues), (Countdown(4), cues)] {
                assert_eq!(s.gpu_skin.meta_anim(&kind, 0.0).is_some_and(|m| m.decoded), expected);
            }
        }
    }

    #[test]
    fn lazer_skin_switches_leave_late_stable_uploads_and_the_last_valid_scene_intact() {
        use crate::lazer_play::{SceneSpec, spec::{StageSpec, TextureRef}};

        let mut s = session(1000, 0);
        let keys = s.notes.keys;
        let scene = |width| {
            let mut spec = SceneSpec::new(StageSpec::unskinned(keys), Default::default());
            spec.textures.push(TextureRef { file: "note".into(), scale: 1.0 });
            spec.files.insert("note".into(), tiny_skia::Pixmap::new(width, 1).unwrap().encode_png().unwrap());
            spec
        };
        let before = s.gpu_skin.uploads().len();
        s.set_lazer_scene(scene(2)).unwrap();
        let revision = s.gpu_skin.lazer.revision;
        let mut invalid = scene(3);
        invalid.stage.columns.clear();
        assert!(s.set_lazer_scene(invalid).is_err());
        assert_eq!(s.gpu_skin.lazer.revision, revision);
        assert_eq!(s.gpu_skin.lazer.active.values().next().unwrap().1.width(), 2);
        assert_eq!(s.gpu_skin.uploads().len(), before);

        let kind = RankingGradeSmall { grade: 0 };
        let original = s.gpu_skin.meta(&kind).unwrap().slot;
        let pm = tiny_skia::Pixmap::new(3, 1).unwrap();
        let updated = s.gpu_skin.replace_texture(&kind, None, pm, false).unwrap();
        assert_eq!(updated.slot, original);
        let dynamic = s.gpu_skin.add_dynamic("caption", tiny_skia::Pixmap::new(5, 1).unwrap());
        for width in 4..8 {
            s.set_lazer_scene(scene(width)).unwrap();
            assert_eq!(s.gpu_skin.uploads().len(), before + 2);
            assert_eq!(s.gpu_skin.uploads()[before].0, original);
            assert_eq!(s.gpu_skin.uploads()[before + 1].0, dynamic.slot);
            let (slot, pm) = s.gpu_skin.lazer.active.values().next().unwrap();
            assert!(![original, dynamic.slot].contains(slot));
            assert_eq!(pm.width(), width);
        }
    }

    #[test]
    fn pending_grade_keeps_cached_pixels_until_the_results_seek() {
        use crate::content_cache::{marker, preview};
        use std::sync::Arc;

        let pm = Arc::new(tiny_skia::Pixmap::new(2, 3).unwrap());
        preview::store_pixmap("grade".into(), pm.clone());
        let image = GradeImage::new(marker("grade"));
        for _ in 0..2 {
            preview::begin_session();
            preview::commit_session();
        }
        assert!(preview::pixmap("grade").is_none());
        assert!(Arc::ptr_eq(&pm, &image.decode().unwrap()));
    }

    #[test]
    fn broken_grade_is_reported_once_only_if_selected() {
        let mut s = session(1000, 0);
        let normal = RankingGrade { grade: 0, silver: false };
        let unused = RankingGrade { grade: 1, silver: false };
        for kind in [&normal, &unused] {
            s.pending_grades.get_mut(kind).unwrap().1 = GradeImage::new(b"broken".to_vec());
        }
        s.prepare_gpu(SceneFrame::Play(1000.0));
        assert!(s.failed_grade.is_none());
        let before = s.gpu_skin.uploads().len();
        s.prepare_gpu(SceneFrame::Results(4600.0));
        assert_eq!(s.failed_grade.take().as_deref(), Some("ranking-ss@2x.png"));
        let meta = s.gpu_skin.meta(&normal).unwrap();
        assert!(!meta.decoded);
        assert!(!s.gpu_draw_list.iter().any(|sprite| sprite.tex == meta.slot));
        s.prepare_gpu(SceneFrame::Results(4700.0));
        assert!(s.failed_grade.is_none());
        assert_eq!(s.gpu_skin.uploads().len(), before);
        assert!(s.pending_grades.contains_key(&unused));
    }

    #[test]
    fn silver_mods_do_not_hide_a_lower_results_grade() {
        let mut s = session(1000, 0);
        s.mods = crate::mods::ReplayMods(crate::mods::bits::HIDDEN);
        s.key_events.clear();
        s.processor = None;
        s.prepare_gpu(SceneFrame::Results(4600.0));
        assert_eq!(crate::hub::rank_of(s.score.hub.snapshot().acc), "D");
        let meta = s.gpu_skin.meta(&RankingGrade { grade: 5, silver: false }).unwrap();
        assert!(meta.decoded && s.gpu_draw_list.iter().any(|sprite| sprite.tex == meta.slot));
    }

    #[test]
    fn static_side_panel_can_share_an_animated_note_frame() {
        let (_, chart) = crate::intro::tests::chart(1000, 0);
        let mut pm = tiny_skia::Pixmap::new(12, 12).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(255, 0, 255, 255));
        let png = pm.encode_png().unwrap();
        let draw = |side: &str| {
            let ini = format!("[Mania]\nKeys: 4\nNoteImage0: note\nStageLeft: {side}\n");
            let images = [
                ("skin.ini".into(), ini.into_bytes()), ("note-0.png".into(), png.clone()),
                ("note-1.png".into(), png.clone()), ("panel.png".into(), png.clone()),
            ].into_iter().collect();
            let mut s = RenderSession::from_auto(&chart, images, 1.0, "").unwrap();
            s.set_stage_layout(false, 0.0);
            s.prepare_gpu(SceneFrame::Play(1000.0));
            assert!(s.gpu_skin.meta_anim(&Note { column: 0 }, 0.0).unwrap().decoded);
            s.gpu_frame().unwrap().static_layer.0.to_vec()
        };
        let control = draw("panel");
        assert!(control.chunks_exact(4).any(|pixel| pixel == [255, 0, 255, 255]));
        assert!(draw("note-0") == control);
    }

    #[test]
    fn direct_results_seek_loads_each_grade_once_and_keeps_small_badges() {
        let mut s = session(1000, 0);
        let normal = RankingGrade { grade: 0, silver: false };
        let silver = RankingGrade { grade: 0, silver: true };
        assert!(s.gpu_skin.meta(&RankingGradeSmall { grade: 0 }).unwrap().decoded);
        let before = s.gpu_skin.uploads().len();
        use crate::mods::bits::{FADE_IN, FLASHLIGHT, HIDDEN};
        for (bits, kind, extra) in [
            (0, &normal, 1), (FADE_IN, &silver, 2), (HIDDEN, &silver, 2),
            (FLASHLIGHT, &silver, 2), (0, &normal, 2),
        ] {
            s.mods = crate::mods::ReplayMods(bits);
            s.prepare_gpu(SceneFrame::Results(4600.0));
            let meta = s.gpu_skin.meta(kind).unwrap();
            assert!(meta.decoded);
            assert_eq!(meta.is2x, bits == 0);
            assert!(s.gpu_draw_list.iter().any(|sprite| sprite.tex == meta.slot));
            assert_eq!(s.gpu_skin.uploads().len(), before + extra);
            s.prepare_gpu(SceneFrame::Play(0.0));
        }
        assert!(!s.gpu_skin.meta(&RankingGrade { grade: 1, silver: false }).is_some_and(|m| m.decoded));
    }
}

#[test]
fn history_matches_the_live_prefix_without_seeking_or_rebuilding_it() {
    let mut s = replay_session();
    for mode in ["v1", "v2", "lazer", "v1"] {
        s.set_score_mode(mode).unwrap();
        let final_score = s.final_score();
        assert_eq!(s.current_score().score, 0.0);
        let history = s.judgement_events().as_ptr();
        let mut previous = f32::NEG_INFINITY;
        let mut count = 0;
        for time in [-500.0, 15000.0, 15000.0, 43000.0, s.duration_ms()] {
            let expected = s.score_at(time);
            count += s.events_between(previous, time).len();
            previous = time;
            s.prepare_gpu(SceneFrame::Play(time));
            assert_eq!(s.current_score(), expected, "{mode} at {time}");
            assert_eq!(count, s.score.consumed);
            assert!(s.events_between(time, time - 1.0).is_empty());
        }
        assert_eq!(final_score, s.current_score());
        assert_eq!(count, s.judgement_events().len());
        let before = s.render_state();
        let cursor = s.processor.as_ref().unwrap().events.as_ptr();
        let _ = s.score_at(5000.0);
        assert!(s.object_event_at(0, f32::NEG_INFINITY).is_none());
        assert!(s.object_event_at(usize::MAX, f32::INFINITY).is_none());
        for (i, ev) in s.judgement_events().iter().enumerate().rev().take(24) {
            let Some(row) = ev.object_row else { continue };
            let id = s.notes.object_id(row, ev.column);
            let found = s.object_event_at(id, f32::INFINITY).unwrap();
            assert_eq!(id, s.notes.object_id(found.object_row.unwrap(), found.column));
            assert!(s.judgement_events()[i..].iter().any(|e| std::ptr::eq(e, found)));
        }
        assert_eq!(s.render_state(), before);
        s.set_score_mode(mode).unwrap();
        s.set_songselect("{}").unwrap();
        s.set_scroll_setting(Some(31.0)).unwrap();
        s.set_bg_brightness(0.4);
        s.set_stage_layout(false, 0.0);
        s.prepare_gpu(SceneFrame::Play(s.duration_ms()));
        assert_eq!(history, s.judgement_events().as_ptr());
        assert_eq!(cursor, s.processor.as_ref().unwrap().events.as_ptr());
        assert_eq!(s.current_score(), final_score);
        s.prepare_gpu(SceneFrame::Select(-1000.0));
        assert_eq!(s.current_score().score, 0.0);
        assert_eq!(s.final_score(), final_score);
    }
}

#[test]
fn history_observes_backwards_polls_and_strict_lazer_expiry() {
    let chart = "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n\
                 [HitObjects]\n64,192,1000,1,0,0:0:0:0:\n192,192,3000,1,0,0:0:0:0:";
    let mut s = RenderSession::from_auto(chart, HashMap::new(), 1.0, "").unwrap();
    s.key_events = vec![(1020, 0), (1000, 1), (1100, 0)];
    s.stable_frames = s.key_events.clone();
    for mode in ["v2", "v1", "lazer"] {
        s.set_score_mode(mode).unwrap();
        assert_eq!(s.score_at(1019.5).counts, [0; 6]);
        assert!(s.object_event_at(0, 1019.5).is_none());
        assert!(s.object_event_at(0, 1020.0).is_some());
        assert_eq!(s.events_between(1019.5, 1020.0).len(), 1);
        let deadline = s.judgement_events().last().unwrap().time + s.first_hit_ms();
        for t in [1019.5, 1020.0, deadline, deadline.next_up(), deadline] {
            s.prepare_gpu(SceneFrame::Play(t));
            assert_eq!(s.current_score(), s.score_at(t), "{mode} at {t}");
        }
        if mode == "lazer" {
            assert_eq!(s.events_between(deadline, deadline.next_up()).len(), 1);
        }
    }
}

#[test]
fn lazer_chart_is_reused_for_sample_queries_and_released_with_the_scene() {
    use crate::lazer_play::{SceneSpec, spec::StageSpec};
    let mut s = replay_session();
    assert!(s.lazer.chart.is_none());
    s.set_render_mode(RenderMode::Lazer);
    let scene = || SceneSpec::new(StageSpec::unskinned(4), Default::default());
    s.set_lazer_scene(scene()).unwrap();
    let allocation = s.lazer.chart.as_ref().unwrap().hit_objects.as_ptr();
    s.gameplay_audio();
    s.set_lazer_scene(scene()).unwrap();
    assert_eq!(s.lazer.chart.as_ref().unwrap().hit_objects.as_ptr(), allocation);
    s.release_lazer_preview();
    assert!(s.lazer.chart.is_none());
    assert!(s.gameplay_audio().cues.is_empty());
}

// Test-only skin element: an accuracy bar above the playfield. It reads
// the existing chart clock and emits one sprite into the normal GPU list.
fn accuracy_bar(session: &RenderSession, time: f32) -> Option<crate::gpu::Sprite> {
    let image = session.gpu_skin.meta_dynamic("accuracy-fill")?;
    let score = session.score_at(time);
    if score.counts.iter().sum::<u32>() == 0 {
        return None;
    }
    Some(crate::gpu::Sprite {
        tex: image.slot,
        dst: [48.0, 180.0, (256.0 * score.acc) as f32, 12.0],
        uv: [0.0, 0.0, 1.0, 1.0],
        tint: [1.0; 4],
        angle: 0.0,
        mode: crate::gpu::SpriteBlend::Normal,
    })
}

#[test]
#[ignore = "requires a native GPU adapter"]
fn read_only_skin_overlay_draws_in_the_existing_frame_and_can_be_removed() {
    let mut s = replay_session();
    let mut gpu = crate::gpu::offscreen::OffscreenRenderer::new().unwrap();
    let mut render = |session: &RenderSession| {
        gpu.submit(session.gpu_frame().unwrap()).unwrap();
        let mut rgba = Vec::new();
        assert!(gpu.write_oldest(&mut rgba).unwrap());
        rgba
    };
    assert!(accuracy_bar(&s, 15000.0).is_none());
    let mut fill = tiny_skia::Pixmap::new(4, 1).unwrap();
    fill.fill(tiny_skia::Color::from_rgba8(20, 180, 140, 255));
    s.gpu_skin.add_dynamic("accuracy-fill", fill);
    assert!(accuracy_bar(&s, s.play_start_ms()).is_none());
    for mode in ["v1", "v2", "lazer"] {
        s.set_score_mode(mode).unwrap();
        for t in [15000.0, 27000.0, 15000.0] {
            s.prepare_gpu(SceneFrame::Play(t));
            let before = s.render_state();
            let original = render(&s);
            let bar = accuracy_bar(&s, t).unwrap();
            assert_eq!(bar.dst[2], (s.current_score().acc * 256.0) as f32);
            s.gpu_draw_list.push(bar);
            let with_bar = render(&s);
            assert_ne!(original, with_bar);
            let i = (185 * 1920 + 55) * 4;
            assert_eq!(&with_bar[i..i + 4], &[20, 180, 140, 255]);
            s.gpu_draw_list.pop();
            assert_eq!(render(&s), original);
            assert_eq!(s.render_state(), before);
        }
    }
}
