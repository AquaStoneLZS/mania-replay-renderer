//! 结算场景 draw-list 冒烟测试：无皮肤纹理的最小 GpuSkin 上，
//! 断言场景列表的基本不变量——非空、动画时间单调性（行 stagger 使精灵数
//! 随 t_rel 增长）、score 快转确定性（同输入同序列）。

use osr_reply_loader::gpu::results_draw::{build_results_draw_list, c, HpCurve, ResultsScene};
use osr_reply_loader::gpu::GpuSkin;
use osr_reply_loader::skin::ElementKind;

/// 空探针皮肤：全部元素 missing（走降级路径），布局为 4K 默认。
fn empty_skin() -> GpuSkin {
    let skin = osr_reply_loader::skin::load_with(&|_| None, 4);
    GpuSkin::build(&skin, &|_| None)
}

/// 带 FontScore 数字贴图的皮肤：判定计数在 stagger 中真实产出精灵
/// （全空皮肤下 stagger 元素全走降级跳过，断言不到增长）。
/// 探针必须精确匹配——帧序列枚举（score-0-1、-2…）遇贪婪前缀会无限
/// 命中，24GB 分配直接打爆测试进程。
fn skin_with_digits() -> GpuSkin {
    let pm = tiny_skia::Pixmap::new(8, 16).unwrap();
    let png = pm.encode_png().unwrap();
    let probe = |name: &str| {
        if name == "skin.ini" {
            return Some(b"[General]\nVersion: latest\n[Fonts]\nScoreOverlap: 3\n".to_vec());
        }
        // 按去扩展名词干精确匹配（装载器探的是 "score-0.png" 等候选；
        // 帧序列枚举 "score-0-1.png" 的词干 ≠ "score-0"，不会贪婪命中）。
        let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
        let hit = matches!(
            stem,
            "score-0" | "score-1" | "score-2" | "score-3" | "score-4"
                | "score-5" | "score-6" | "score-7" | "score-8" | "score-9"
        );
        hit.then(|| png.clone())
    };
    let skin = osr_reply_loader::skin::load_with(&probe, 4);
    GpuSkin::build(&skin, &probe)
}

fn scene<'a>(gpu_skin: &'a GpuSkin) -> ResultsScene<'a> {
    ResultsScene {
        gpu_skin,
        score: 872_307,
        acc: 96.37,
        max_combo: 3290,
        counts: [4587, 3788, 774, 63, 13, 25],
        grade: 1, // S
        silver: false,
        full_combo: false,
        watching_replay: true,
        hp_curve: None,
        title_text_names: ["__none0", "__none1", "__none2"],
        mod_icons: &[],
    }
}

fn build_at(gpu_skin: &GpuSkin, t_rel: f32) -> Vec<osr_reply_loader::gpu::Sprite> {
    let mut list = Vec::new();
    let bg = gpu_skin.meta_dynamic("__bg__").map(|m| (m, m.w, m.h));
    build_results_draw_list(
        &mut list,
        &scene(gpu_skin),
        1920.0,
        1080.0,
        bg,
        t_rel,
    );
    list
}

#[test]
fn results_list_is_never_empty_and_grows_with_stagger() {
    let mut gpu_skin = skin_with_digits();
    // 一块 4×2 BG 动态纹理（cover 铺满画布）。
    let pm = tiny_skia::Pixmap::new(4, 2).unwrap();
    gpu_skin.add_dynamic("__bg__", pm);

    let t0 = build_at(&gpu_skin, 0.0);
    let mid = build_at(&gpu_skin, c::T0_MS + 3.0 * c::ROW_STAGGER_MS + 1.0);
    let end = build_at(&gpu_skin, c::SEGMENT_MS);

    // 非空（黑闪帧恒有不透明黑 quad）。
    assert!(!t0.is_empty(), "t=0 list empty");
    // 行 stagger：中段已入场 4 行（order3 入场 1537 ≤ mid 1538；各带判定
    // 计数数字）< 末段全部 6 行。
    assert!(mid.len() > t0.len(), "stagger should add sprites by mid");
    assert!(end.len() > mid.len(), "full entrance has more sprites than mid");
}

#[test]
fn score_spin_is_deterministic_per_frame() {
    let gpu_skin = skin_with_digits();
    // 滚动中段（1200ms：500ms/位，前 2 位已落定〔第 3 位 1500 才落〕、
    // 后 5 位 60ms 快转桶激活）——同一 t_rel 两次构建完全一致（桶哈希纯
    // 函数，预览=导出同帧同画面）。
    let a = build_at(&gpu_skin, 1200.0);
    let b = build_at(&gpu_skin, 1200.0);
    assert!(a.len() > 10, "mid-roll frame should carry score + counters");
    assert_eq!(a.len(), b.len());
    for (sa, sb) in a.iter().zip(b.iter()) {
        assert_eq!(sa.tex, sb.tex);
        assert_eq!(sa.dst, sb.dst);
        assert_eq!(sa.tint, sb.tint);
    }
}

#[test]
fn results_list_without_any_texture_still_builds() {
    let gpu_skin = empty_skin();
    // t=0 黑闪帧有不透明黑 quad 兜底（gpuDraw 空列表守卫的前提，同时
    // 保证品红清屏不可见）；全元素缺席时场景仍可构建——全部走降级路径。
    let list = build_at(&gpu_skin, 0.0);
    assert!(!list.is_empty());
}

#[test]
fn judgement_count_enters_with_final_value_and_score_overlap() {
    let gpu_skin = skin_with_digits();
    let start = c::T0_MS + c::COUNT_DELAY_MS;
    let k = 1080.0 / 768.0;
    let count_glyphs = |time| {
        build_at(&gpu_skin, time).into_iter()
            .filter(|s| (s.dst[1] - (256.0 - 25.6) * k).abs() < 0.1)
            .collect::<Vec<_>>()
    };
    assert!(count_glyphs(start).is_empty());
    let glyphs = count_glyphs(start + 1.0);
    let expected = [3, 7, 8, 8].map(|digit| gpu_skin.meta(&ElementKind::ScoreDigit { digit }).unwrap().slot);
    assert_eq!(glyphs.iter().map(|s| s.tex).collect::<Vec<_>>(), expected);
    assert!((glyphs[1].dst[0] - glyphs[0].dst[0] - (8.0 - 3.0) * c::COUNT_SCALE * k).abs() < 0.1);
}

#[test]
fn hp_curve_reveals_only_the_visible_length_of_a_steep_segment() {
    let gpu_skin = empty_skin();
    let curve = HpCurve::new(&[(100.0, 1.0), (110.0, 0.0), (1100.0, 0.0)]);
    let mut data = scene(&gpu_skin);
    data.hp_curve = Some(&curve);
    let mut sprites = Vec::new();
    build_results_draw_list(
        &mut sprites, &data, 1024.0, 768.0, None, c::ANIMATION_START_MS + 1000.0,
    );
    let red: Vec<_> = sprites.iter().filter(|s| s.tint == [1.0, 0.0, 0.0, 1.0]).collect();
    assert_eq!(red.len(), 1);
    assert!(red[0].angle > 1.5);
    assert!((100.0..120.0).contains(&red[0].dst[2]));
}

#[test]
fn results_use_legacy_panel_position_and_show_the_available_action() {
    let mut glyph = tiny_skia::Pixmap::new(8, 16).unwrap();
    glyph.data_mut().fill(255);
    let png = glyph.encode_png().unwrap();
    let probe = |name: &str| {
        if name == "skin.ini" {
            return Some(b"[General]\nVersion: 1.0\n".to_vec());
        }
        matches!(name, "ranking-panel.png" | "ranking-replay.png" | "ranking-retry.png")
            .then(|| png.clone())
    };
    let loaded = osr_reply_loader::skin::load_with(&probe, 4);
    let skin = GpuSkin::build(&loaded, &probe);
    let panel = skin.meta(&ElementKind::RankingPanel).unwrap().slot;
    let replay = skin.meta(&ElementKind::RankingReplay).unwrap().slot;
    let retry = skin.meta(&ElementKind::RankingRetry).unwrap().slot;
    let mut data = scene(&skin);
    let mut out = Vec::new();
    for (watching_replay, visible, hidden) in [(true, replay, retry), (false, retry, replay)] {
        data.watching_replay = watching_replay;
        build_results_draw_list(&mut out, &data, 1024.0, 768.0, None, c::SEGMENT_MS);
        assert_eq!(out.iter().find(|s| s.tex == panel).unwrap().dst[1], 73.6);
        assert_eq!(out.iter().find(|s| s.tex == visible).unwrap().dst, [1016.0, 568.0, 8.0, 16.0]);
        assert!(out.iter().all(|s| s.tex != hidden));
    }
}

#[test]
fn back_button_is_menu_back_at_natural_size_in_the_bottom_left_corner() {
    let mut pm = tiny_skia::Pixmap::new(450, 200).unwrap();
    pm.data_mut().fill(255);
    let png = pm.encode_png().unwrap();
    // pause-back belongs to the pause menu and must not show up here.
    let probe = |name: &str| {
        matches!(name, "menu-back-0@2x.png" | "menu-back-1@2x.png" | "pause-back@2x.png").then(|| png.clone())
    };
    let loaded = osr_reply_loader::skin::load_with(&probe, 4);
    let skin = GpuSkin::build(&loaded, &probe);
    let list = build_at(&skin, c::SEGMENT_MS);
    let k = 1080.0 / 768.0;
    let slots = [0.0, 500.0].map(|t| skin.meta_anim(&ElementKind::MenuBack, t).unwrap().slot);
    assert_ne!(slots[0], slots[1]);
    let backs: Vec<_> = list.iter().filter(|s| slots.contains(&s.tex)).collect();
    assert_eq!(backs.len(), 1);
    assert_eq!(backs[0].tex, skin.meta_anim(&ElementKind::MenuBack, c::SEGMENT_MS).unwrap().slot);
    let want = [0.0, (768.0 - 100.0) * k, 225.0 * k, 100.0 * k];
    assert!(backs[0].dst.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.01), "{:?}", backs[0].dst);
}

#[test]
fn deferred_replace_texture_updates_meta_and_keeps_slot() {
    let mut gpu_skin = skin_with_digits();
    // 分批加载热替换：解码图原位换入——槽位不变、decoded/paints_any
    // 翻真、尺寸随新图；@2x 标记按名传入。
    let mut pm = tiny_skia::Pixmap::new(64, 32).unwrap();
    pm.data_mut().fill(255); // 不透明白（全透明图的 paints_any=false 是正确行为）
    let before = gpu_skin
        .meta(&ElementKind::ScoreDigit { digit: 5 })
        .cloned()
        .expect("resolved digit has a slot");
    let meta = gpu_skin
        .replace_texture(&ElementKind::ScoreDigit { digit: 5 }, None, pm.clone(), false)
        .expect("resolved static kind should replace");
    assert_eq!(meta.slot, before.slot, "slot must be preserved");
    assert_eq!((meta.w, meta.h), (64, 32));
    assert!(meta.decoded && meta.paints_any);
    assert!(!meta.is2x);
    // 守卫：解析未命中的种类（无槽位）拒绝替换——返回 None 保持降级块。
    assert!(
        gpu_skin
            .replace_texture(&ElementKind::RankingPanel, None, pm, false)
            .is_none(),
        "unresolved kind must be rejected"
    );
}

#[test]
fn replacing_sessions_share_pixels_without_merging_deferred_slots() {
    use std::sync::Arc;

    let probe = |name: &str| matches!(name, "menu-back-0.png" | "menu-back-1.png").then(Vec::new);
    let skin = osr_reply_loader::skin::load_with(&probe, 4);
    let pixels = Arc::new(tiny_skia::Pixmap::new(32, 32).unwrap());
    let mut sessions = [GpuSkin::build(&skin, &probe), GpuSkin::build(&skin, &probe)];
    for gpu in &mut sessions {
        let mut slots = Vec::new();
        for frame in 0..2 {
            let meta = gpu.replace_texture(&ElementKind::MenuBack, Some(frame), Arc::clone(&pixels), false).unwrap();
            let (slot, upload) = gpu.uploads().last().unwrap();
            assert_eq!(*slot, meta.slot);
            assert!(Arc::ptr_eq(upload, &pixels));
            slots.push(*slot);
        }
        assert_ne!(slots[0], slots[1]);
    }
    drop(sessions);
    assert_eq!(Arc::strong_count(&pixels), 1);
}

#[test]
fn deferred_menu_back_replaces_each_animation_frame_in_its_slot() {
    let probe = |name: &str| matches!(name, "menu-back-0.png" | "menu-back-1@2x.png").then(Vec::new);
    let skin = osr_reply_loader::skin::load_with(&probe, 4);
    let mut gpu = GpuSkin::build(&skin, &probe);
    let kind = ElementKind::MenuBack;
    let first_slot = gpu.meta_anim(&kind, 0.0).unwrap().slot;
    let second_slot = gpu.meta_anim(&kind, 500.0).unwrap().slot;
    assert_ne!(first_slot, second_slot);

    let second = tiny_skia::Pixmap::new(64, 32).unwrap();
    assert_eq!(gpu.replace_texture(&kind, Some(1), second, true).unwrap().slot, second_slot);
    assert!(!gpu.meta_anim(&kind, 0.0).unwrap().decoded);
    let first = tiny_skia::Pixmap::new(32, 32).unwrap();
    assert_eq!(gpu.replace_texture(&kind, Some(0), first, false).unwrap().slot, first_slot);

    let first = gpu.meta_anim(&kind, 0.0).unwrap();
    let second = gpu.meta_anim(&kind, 500.0).unwrap();
    assert!(first.decoded && !first.is2x);
    assert!(second.decoded && second.is2x);
    assert_eq!((first.w, second.w), (32, 64));
}

#[test]
fn score_block_is_seven_equal_slots_at_spec_anchor() {
    let gpu_skin = skin_with_digits();
    // 滚动落定：末位数字 500ms/位×7=3500ms 内落定，5000ms 处全为终值数字。
    let list = build_at(&gpu_skin, 5000.0);
    // stable 结算面板坐标（768 基准）：Score Centre (352,150.4)
    // ×frameH/768 → y 中心 211.5px @1080p；数字贴图 8×16 nat ×1.3。
    // 判定/combo/acc 计数的中心 y 都在别处（239.4+ / 537 x768），不会混入。
    let k = 1080.0 / 768.0;
    let cy_target = c::SCORE_POS.1 * k;
    let mut cxs: Vec<f32> = list
        .iter()
        .filter(|s| {
            let cy = s.dst[1] + s.dst[3] / 2.0;
            (cy - cy_target).abs() < 1.0
        })
        .map(|s| s.dst[0] + s.dst[2] / 2.0)
        .collect();
    assert_eq!(cxs.len(), 7, "score block should draw exactly 7 digits");
    cxs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // The widescreen font adds two scaled pixels between equal-width slots.
    let pitch = (8.0 * c::SCORE_SCALE + c::SCORE_GAP) * k;
    for w in cxs.windows(2) {
        assert!(
            (w[1] - w[0] - pitch).abs() < 0.5,
            "slot pitch {} != {pitch}",
            w[1] - w[0]
        );
    }
    // 整块以 (352,·) 为中心：首末槽中心对称。
    let mid = (cxs[0] + cxs[6]) / 2.0;
    assert!(
        (mid - c::SCORE_POS.0 * k).abs() < 1.0,
        "block centre {mid} != {}",
        c::SCORE_POS.0 * k
    );
}
