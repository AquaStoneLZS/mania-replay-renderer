//! Scene preparation and replay state shared by both hosts.

use std::collections::HashMap;

use crate::gpu::scoreboard_draw as board;
use crate::intro::{Opening, SkipMode};
use crate::judge::{
    decode_osr_key_events, note_data, EventInner, ManiaJudge, Processor, WindowMode,
};
use crate::osr::Replay;
use crate::osu::Beatmap;
use crate::render::{chart_scroll_speed_px_per_ms, scroll, AspectRatio, FrameParams, StageRenderer};
use crate::skin::{ElementKind, LoadedSkin};

pub enum SceneFrame {
    Select(f32),
    Play(f32),
    Results(f32),
}

/// Render mode (decision D14): which game's screens the scenes imitate.
/// Independent of the replay's origin; scoring still follows the replay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderMode {
    #[default]
    Stable,
    Lazer,
}

impl RenderMode {
    /// config.json `render_mode` / CLI `--render-mode` value.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "stable" => Ok(Self::Stable),
            "lazer" => Ok(Self::Lazer),
            other => Err(format!("unknown render mode: {other}")),
        }
    }
}

/// The lazer gameplay scene and what it keeps between frames.
struct LazerState {
    scene: Option<crate::lazer_play::LazerPlay>,
    chart_text: String,
    /// Hold note states from the judge's events, keyed (head row, column).
    holds: HashMap<(usize, usize), crate::lazer_play::HoldState>,
    /// When each hold was held, keyed as `holds`.
    intervals: HashMap<(usize, usize), Vec<(f64, f64)>>,
    /// The judgements the lazer stage displays, by time.
    results: Vec<crate::lazer_play::judgement::LazerResult>,
    hud_events: Vec<crate::lazer_play::hud::HudEvent>,
    pp_difficulty: Option<crate::lazer_play::difficulty::Difficulty>,
    pp_mods: crate::lazer_play::hud::performance::Mods,
    recorded_counts: Option<[u32; 6]>,
    hud_canvas: [f32; 2],
    /// The hold each column is on (head row), for drop/regrab events.
    current: Vec<Option<usize>>,
    /// Judge events already folded into `holds`.
    consumed: usize,
    quads: Vec<crate::gpu::quad::Quad>,
    blur_layers: Vec<crate::gpu::quad::BlurLayer>,
    #[cfg(any(target_arch = "wasm32", test))]
    stage: std::ops::Range<usize>,
    #[cfg(any(target_arch = "wasm32", test))]
    pending: Option<crate::render::lazer_cpu::tiles::Plan>,
    /// Whether the prepared GPU frame uses the lazer quad buffers.
    drawn: bool,
    /// A lazer replay (its own skip is not recorded).
    lazer_replay: bool,
    /// When the replay's last judgement lands (lazer
    /// `ScoreProcessor.HasCompleted`), chart ms.
    completed_at: Option<f64>,
    /// Song select's carousel simulation, kept between frames.
    select_cache: Option<crate::lazer_play::select::carousel::Carousel>,
    select_actions: Vec<crate::intro::Action>,
}

impl LazerState {
    fn new(chart_text: &str, replay: Option<&Replay>, rate: f32) -> Self {
        LazerState {
            scene: None,
            chart_text: chart_text.to_string(),
            holds: HashMap::new(),
            intervals: HashMap::new(),
            results: Vec::new(),
            hud_events: Vec::new(),
            pp_difficulty: None,
            pp_mods: crate::lazer_play::hud::performance::Mods::from_replay(replay, f64::from(rate)),
            recorded_counts: replay.and_then(Replay::lazer_counts),
            hud_canvas: AspectRatio::default().canvas(),
            current: Vec::new(),
            consumed: 0,
            quads: Vec::new(),
            blur_layers: Vec::new(),
            #[cfg(any(target_arch = "wasm32", test))]
            stage: 0..0,
            #[cfg(any(target_arch = "wasm32", test))]
            pending: None,
            drawn: false,
            lazer_replay: replay.is_some_and(|r| r.score_info_json.is_some()),
            completed_at: None,
            select_cache: None,
            select_actions: Vec::new(),
        }
    }

    fn cancel_tiles(&mut self) {
        #[cfg(any(target_arch = "wasm32", test))]
        {
            self.pending = None;
        }
    }

    fn reset_judgements(&mut self) {
        self.cancel_tiles();
        self.holds.clear();
        self.intervals.clear();
        self.results.clear();
        self.hud_events.clear();
        self.current.clear();
        self.consumed = 0;
    }
}

/// Ends a hold's open holding interval at `t`.
fn close_interval(intervals: &mut HashMap<(usize, usize), Vec<(f64, f64)>>, key: (usize, usize), t: f64) {
    if let Some(last) = intervals.get_mut(&key).and_then(|v| v.last_mut()) {
        if last.1.is_infinite() {
            last.1 = t;
        }
    }
}

/// The row at `time` in column `k` holding `cell`.
fn row_at(notes: &crate::judge::NoteData, time: f32, k: usize, cell: crate::judge::NoteCell) -> Option<usize> {
    let mut i = notes.rows.partition_point(|r| r.time < time);
    while i < notes.rows.len() && notes.rows[i].time == time {
        if notes.rows[i].cells.get(k) == Some(&cell) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Scene and judgement state shared by preview and export.
pub struct RenderSession {
    pub(crate) notes: crate::judge::NoteData,
    renderer: StageRenderer,
    key_events: Vec<(i64, u16)>,
    judge: ManiaJudge,
    rate: f32,
    /// The replay's rate mod (DT/NC/HT/DC and its settings).
    rate_mod: Option<crate::osr::RateMod>,
    stable_scroll_setting: f32,
    scroll_override: Option<f64>,
    scroll_px_per_ms: f32,
    scroll_playback_rate: f32,
    #[cfg(target_arch = "wasm32")]
    pub(crate) bpm: f32,
    now_offset_ms: f32,
    /// 游玩段 [play_start_ms, duration_ms)（歌曲轴 ms）：选曲段在其前、
    /// 结算段在其后（[`Self::fit_play_window`]）。
    play_start_ms: f32,
    duration_ms: f32,
    /// 末个 note 离开画面的时刻（游玩段尾 = 此刻 + 1s，受音频长度截短）。
    notes_end_ms: f32,
    #[cfg(target_arch = "wasm32")]
    pub(crate) keys: usize,
    aspect: AspectRatio,
    /// 轨道布局（UI 开关/滑块，setStageLayout）：true = 跟随皮肤
    /// ColumnStart（默认）；false = 居中 + `stage_pan_x`。
    stage_follow_skin: bool,
    /// 手动平移量（osu units，仅居中模式生效；setStageLayout 摄入
    /// clamp+NaN 归 0——静态层键的有限值契约）。
    stage_pan_x: f32,
    /// Without an override, stable uses its default and lazer reads the scene's DimLevel.
    bg_brightness: Option<f64>,
    render_mode: RenderMode,
    missing: Vec<String>,
    processor: Option<Processor>,
    /// Furthest time reached since the last judgement rebuild.
    last_now_rel: f32,
    /// hub 数据层（ScoreV1/combo/acc/HP）；预计算于载入、逐帧喂事件。
    hub: crate::hub::HubCalculator,
    /// 计分体系：V1 默认；切换重建判定层 + hub（换规则重判）。
    score_mode: crate::hub::ScoreMode,
    /// 回放 mod（Auto 会话为空）：计分倍率随计分体系重算时要用。
    mods: crate::mods::ReplayMods,
    /// The played column of each chart column (`Replay::column_order`).
    columns: Vec<usize>,
    hub_consumed: usize,
    hub_last_judgement: Option<(usize, f64)>,
    meter_mode: crate::gpu::score_meter::Mode,
    meter_size: f32,
    progress_bar: crate::hub::ProgressBar,
    meter_history: crate::gpu::score_meter::History,
    /// hub 预计算参数（seek 回拖重建 HubCalculator 用）。
    hub_params: crate::hub::HubParams,
    /// FC 徽记（结算场景）：replay = .osr 标志，auto = 恒 true。
    full_combo: bool,
    #[cfg(target_arch = "wasm32")]
    skin_texture_slots: SkinTextureSlots,
    pending_grades: PendingGrades,
    /// 等第银牌位（结算场景）：回放带 HD/FL → XH/SH；auto 恒 false。
    silver_grade: bool,
    /// mod 图标行（游玩右上 + 结算；Auto 为空）。
    mod_icons: Vec<crate::gpu::mod_icons::ModIconSlot>,
    watching_replay: bool,
    results_curve: Option<crate::gpu::results_draw::HpCurve>,
    /// 选曲场景：系统字体（BG/标题同源字节图）+ 前端注入的组数据。
    ss_font: Option<crate::text::SceneFont>,
    ss_data: Option<crate::gpu::songselect_draw::SsData>,
    /// Red lines (song ms, beat length) for the song-select beat pulse.
    red_lines: Vec<(f64, f64)>,
    /// Beat at the start of the song-select audition (set once the audio
    /// position is known; survives a later `set_songselect`).
    ss_pulse: Option<crate::gpu::songselect_draw::Pulse>,
    intro_actions: Vec<crate::intro::Action>,
    opening: Opening,
    skip: Option<crate::intro::Skip>,
    skip_mode: crate::intro::SkipMode,
    /// Live leaderboard rank changes (chart ms, list index) and current rank.
    board_changes: Vec<(f32, usize)>,
    board_index: usize,
    board_visible: bool,
    player_name: String,
    /// 选曲信息第 5 行的构造期值（keys/od/hp；SR 行等 payload 的 stars）。
    ss_ctx: Option<(usize, f32, f32)>,
    /// 进度盘 playable 边界（首物件/末物件收尾，歌曲轴 ms，载入期一次扫描）。
    first_hit_ms: f32,
    last_hit_ms: f32,
    /// Reused per-frame state sets (render_sets clears them) -- four fresh
    /// HashSets every frame showed up on high-object-count charts.
    sets_hidden: std::collections::HashSet<(usize, usize)>,
    sets_held: std::collections::HashSet<(usize, usize)>,
    sets_reheld: std::collections::HashSet<(usize, usize)>,
    sets_dropped: std::collections::HashSet<(usize, usize)>,
    sets_missed: std::collections::HashSet<(usize, usize)>,
    /// GPU path (decision D11): the skin's texture table for the draw-list
    /// builder (metadata + upload bytes).
    gpu_skin: crate::gpu::GpuSkin,
    /// GPU path: the current frame's sprite list (built by
    /// framePrepareGpu, drawn by gpuDraw).
    gpu_draw_list: Vec<crate::gpu::Sprite>,
    select_overlay: Vec<crate::gpu::Sprite>,
    /// The active render tier (0 static-only /
    /// 1 +white receptors / 2 +tap+receptor textures / 3 full). The JS
    /// host cycles it with G; the draw-list build filters by it.
    gpu_tier: u32,
    /// The lazer gameplay scene (decision D14).
    lazer: LazerState,
}


/// Padding after the last visible note, capped by the song's end.
const PLAY_EDGE_MS: f32 = 1_000.0;

fn session_skin(
    probe: crate::skin::elements::Probe,
    keys: usize,
    chart: &Beatmap,
    chart_text: &str,
    first_hit_ms: f32,
    replay: Option<&Replay>,
) -> (LoadedSkin, Opening) {
    let mut skin = crate::skin::load_stack(probe, keys);
    let resources = crate::beatmap_resources::collect(
        chart_text,
        &crate::beatmap_resources::SetFiles::Folder(std::path::PathBuf::new()),
    );
    let opening = Opening::new(chart, &resources, first_hit_ms, f64::from(skin.layout.hit_position), replay);
    // Resolution and the fallback report still cover the whole skin.
    skin.found.retain(|(kind, _)| opening.needs(kind));
    skin.anims.retain(|(kind, _)| opening.needs(kind));
    (skin, opening)
}

// Large results badges are static. Keep their resolved names and compressed
// bytes (or preview cache markers) out of both eager texture tables.
type PendingGrades = HashMap<ElementKind, (String, Vec<u8>)>;

fn defer_grades(skin: &mut LoadedSkin, probe: crate::skin::elements::Probe) -> PendingGrades {
    let mut grades = HashMap::new();
    skin.found.retain(|(kind, name)| {
        if !matches!(kind, ElementKind::RankingGrade { .. }) {
            return true;
        }
        // The results draw list only looks up static badges, never a sequence.
        if !skin.anims.iter().any(|(animated, _)| animated == kind) {
            let name = name.to_string_lossy().into_owned();
            if let Some(bytes) = probe(&name) {
                grades.insert(kind.clone(), (name, bytes));
            }
        }
        false
    });
    skin.anims.retain(|(kind, _)| !matches!(kind, ElementKind::RankingGrade { .. }));
    grades
}

#[cfg(target_arch = "wasm32")]
type SkinTextureSlots = HashMap<String, Vec<(crate::skin::ElementKind, Option<usize>)>>;

#[cfg(target_arch = "wasm32")]
fn skin_texture_slots(skin: &crate::skin::LoadedSkin) -> SkinTextureSlots {
    let frames: HashMap<_, _> = skin.anims.iter().map(|(kind, frames)| (kind, frames)).collect();
    let mut slots = SkinTextureSlots::new();
    for (kind, name) in &skin.found {
        let frame = frames
            .get(kind)
            .and_then(|frames| frames.iter().position(|p| p == name));
        slots
            .entry(name.to_string_lossy().into_owned())
            .or_default()
            .push((kind.clone(), frame));
    }
    slots
}

/// Elements the user's skins lack: filled from the built-in default
/// skin, or (truly missing everywhere) drawn as placeholders.
fn skin_report(skin: &crate::skin::LoadedSkin) -> Vec<String> {
    skin.from_base
        .iter()
        .map(|kind| format!("{kind:?}"))
        .chain(skin.missing.iter().map(|(kind, names)| {
            format!("{kind:?}: {}", names.first().cloned().unwrap_or_default())
        }))
        .collect()
}

fn playable_bounds(notes: &crate::judge::NoteData) -> (f32, f32) {
    let first = notes.rows.first().map(|r| r.time).unwrap_or(0.0);
    let mut last = first;
    for (ri, row) in notes.rows.iter().enumerate() {
        for (k, cell) in row.cells.iter().enumerate() {
            let t = if *cell == crate::judge::NoteCell::HoldHead {
                let tr = notes.tail_row[ri][k];
                if tr >= 0 {
                    notes.rows[tr as usize].time
                } else {
                    row.time
                }
            } else {
                row.time
            };
            last = last.max(t);
        }
    }
    (first, last)
}

impl RenderSession {
    pub fn from_replay(
        osr_bytes: &[u8],
        chart_text: &str,
        images: HashMap<String, Vec<u8>>,
        date_text: &str,
    ) -> Result<Self, String> {
        // 大小写不敏感兜底别名：native 按候选名发货，此处置小写键——
        // 大写/混合命名皮肤的整族 miss 由小写键兜住。
        let lower: HashMap<String, Vec<u8>> = images
            .iter()
            .map(|(k, v)| (k.to_lowercase(), v.clone()))
            .collect();
        let probe = |rel: &str| {
            images
                .get(rel)
                .cloned()
                .or_else(|| lower.get(&rel.to_lowercase()).cloned())
        };

        let replay =
            Replay::parse(osr_bytes).map_err(|e| format!("replay: {e}"))?;
        let chart_text = chart_text.strip_prefix('\u{feff}').unwrap_or(chart_text);
        let chart =
            Beatmap::parse(chart_text).map_err(|e| format!("chart: {e}"))?;
        let mods = crate::mods::ReplayMods(replay.mods);
        let mut notes = note_data(&chart).map_err(|e| format!("notes: {e}"))?;
        let keys = notes.keys;
        let columns = replay.column_order(keys)?;
        notes.reorder_columns(&columns);

        let (first_hit_ms, last_hit_ms) = playable_bounds(&notes);
        let (mut loaded, opening) = session_skin(&probe, keys, &chart, chart_text, first_hit_ms, Some(&replay));
        #[cfg(target_arch = "wasm32")]
        let skin_texture_slots = skin_texture_slots(&loaded);
        let pending_grades = defer_grades(&mut loaded, &probe);
        let missing = skin_report(&loaded);
        // CRITICAL: the renderer must read textures from the SAME byte map
        // — `StageRenderer::new` probes the filesystem, which does not
        // exist under wasm (every texture silently degraded to a fallback
        // colour block while `missing` stayed empty).
        let renderer = StageRenderer::with_probe(&loaded, &probe);

        let rate = replay.rate();
        let bpm = chart
            .timing_points
            .iter()
            .find_map(|tp| match tp {
                crate::osu::TimingPoint::Uninherited { beat_length, .. } => {
                    Some(60_000.0 / *beat_length as f32)
                }
                _ => None,
            })
            .unwrap_or(120.0);
        let marker = scroll::y_marker(&replay).unwrap_or(0.0);
        let scroll_setting = scroll::scroll_setting(marker, bpm, rate).unwrap_or(28.0);
        let scroll_px_per_ms = chart_scroll_speed_px_per_ms(scroll_setting, rate);

        let mut judge = ManiaJudge::create(chart.overall_difficulty, mods.window_mode())
            .map_err(|e| format!("judge: {e}"))?;
        judge.set_rate(rate); // 窗口整数化随会话 rate（判定/判档同源）
        let key_events = decode_osr_key_events(&replay);

        let now_offset_ms = first_hit_ms;

        // hub 预计算：全时间轴判定（确定性重放）→ 总对象数 + HP 乘数。
        let hub_mod_multiplier =
            crate::hub::mod_multiplier(mods.hub_mods(crate::hub::ScoreMode::V1));
        let hub_params = crate::hub::HubParams::precompute(
            &judge,
            &notes,
            rate,
            &key_events,
            mods.hp_drain(chart.hp_drain),
            hub_mod_multiplier,
        );
        let mut gpu_skin = crate::gpu::GpuSkin::build(&loaded, &probe);
        let (census_taps, census_holds) = note_census(&notes);
        // Song-select metadata ends at the last object, before the playfield tail.
        let bpm_text = bpm_display_text(&chart, last_hit_ms, bpm, rate);
        let ss_font = setup_scene_assets(
            &mut gpu_skin,
            &images,
            &chart.artist,
            &chart.title,
            &chart.version,
            &chart.creator,
            &replay.player_name,
            date_text,
            chart.overall_difficulty,
            chart.hp_drain,
            keys,
            census_taps,
            census_holds,
            last_hit_ms / rate,
            &bpm_text,
        );
        let mod_icons = crate::gpu::mod_icons::slots(mods, |bit| {
            gpu_skin.meta(&crate::skin::ElementKind::ModIcon(bit)).is_some()
        });
        if let Some(font) = &ss_font {
            crate::gpu::mod_icons::add_badges(&mut gpu_skin, font, &mod_icons);
        }
        let mut session = RenderSession {
            notes,
            renderer,
            key_events,
            judge,
            rate,
            rate_mod: replay.rate_mod(),
            stable_scroll_setting: scroll_setting,
            scroll_override: None,
            scroll_px_per_ms,
            scroll_playback_rate: rate,
            #[cfg(target_arch = "wasm32")]
            bpm,
            now_offset_ms,
            play_start_ms: opening.start,
            duration_ms: last_hit_ms,
            notes_end_ms: last_hit_ms,
            #[cfg(target_arch = "wasm32")]
            keys,
            aspect: AspectRatio::default(),
            stage_follow_skin: true,
            stage_pan_x: 0.0,
            bg_brightness: None,
            render_mode: RenderMode::Stable,
            missing,
            processor: None,
            hub: hub_params.calculator(),
            score_mode: crate::hub::ScoreMode::V1,
            mods,
            columns,
            hub_params,
            hub_consumed: 0,
            hub_last_judgement: None,
            meter_mode: Default::default(),
            meter_size: 1.0,
            progress_bar: Default::default(),
            meter_history: Default::default(),
            full_combo: replay.full_combo,
            // HD=1<<3、FI=1<<10（osu! mod 位掩码）——stable 银牌语义。
            silver_grade: mods.has(crate::mods::bits::HIDDEN | crate::mods::bits::FLASHLIGHT),
            mod_icons,
            #[cfg(target_arch = "wasm32")]
            skin_texture_slots,
            pending_grades,
            // 渲染成玩家游玩的画面：结算页右上角是重试按钮，不是回放按钮。
            watching_replay: false,
            results_curve: None,
            ss_font,
            ss_data: None,
            red_lines: red_lines(&chart),
            ss_pulse: None,
            intro_actions: Vec::new(),
            skip: opening.skip(SkipMode::Follow, f64::from(rate)),
            skip_mode: SkipMode::Follow,
            opening,
            board_changes: Vec::new(),
            board_index: 0,
            board_visible: true,
            player_name: replay.player_name.clone(),
            ss_ctx: Some((keys, chart.overall_difficulty, chart.hp_drain)),
            first_hit_ms,
            last_hit_ms,
            sets_hidden: std::collections::HashSet::new(),
            sets_held: std::collections::HashSet::new(),
            sets_reheld: std::collections::HashSet::new(),
            sets_dropped: std::collections::HashSet::new(),
            sets_missed: std::collections::HashSet::new(),
            last_now_rel: f32::MIN,
            gpu_skin,
            gpu_draw_list: Vec::new(),
            select_overlay: Vec::new(),
            gpu_tier: crate::gpu::GPU_TIER_FULL,
            lazer: LazerState::new(chart_text, Some(&replay), rate),
        };
        session.prepare_opening();
        session.fit_play_window();
        Ok(session)
    }

    /// Auto session: no replay — the synthetic autoplay stream (lazer
    /// ManiaAutoGenerator port, `judge::auto_key_events`) drives judgement;
    /// `rate` replaces the .osr mods lookup. The scroll marker is
    /// replay-embedded, so the default speed applies (the same fallback a
    /// marker-less replay gets). Mirrors `new` minus the replay branch.
    pub fn from_auto(
        chart_text: &str,
        images: HashMap<String, Vec<u8>>,
        rate: f32,
        date_text: &str,
    ) -> Result<Self, String> {
        let probe = |rel: &str| images.get(rel).cloned();

        let chart_text = chart_text.strip_prefix('\u{feff}').unwrap_or(chart_text);
        let chart =
            Beatmap::parse(chart_text).map_err(|e| format!("chart: {e}"))?;
        let notes = note_data(&chart).map_err(|e| format!("notes: {e}"))?;
        let keys = notes.keys;

        let (first_hit_ms, last_hit_ms) = playable_bounds(&notes);
        let (mut loaded, opening) = session_skin(&probe, keys, &chart, chart_text, first_hit_ms, None);
        #[cfg(target_arch = "wasm32")]
        let skin_texture_slots = skin_texture_slots(&loaded);
        let pending_grades = defer_grades(&mut loaded, &probe);
        let missing = skin_report(&loaded);
        let renderer = StageRenderer::with_probe(&loaded, &probe);

        let rate = if rate > 0.0 { rate } else { 1.0 };
        let bpm = chart
            .timing_points
            .iter()
            .find_map(|tp| match tp {
                crate::osu::TimingPoint::Uninherited { beat_length, .. } => {
                    Some(60_000.0 / *beat_length as f32)
                }
                _ => None,
            })
            .unwrap_or(120.0);
        let scroll_setting = 28.0;
        let scroll_px_per_ms = chart_scroll_speed_px_per_ms(scroll_setting, rate);

        let mut judge = ManiaJudge::create(chart.overall_difficulty, WindowMode::NoMod)
            .map_err(|e| format!("judge: {e}"))?;
        judge.set_rate(rate); // 窗口整数化随会话 rate（判定/判档同源）
        let key_events = crate::judge::auto_key_events(&notes);

        let now_offset_ms = first_hit_ms;

        // hub 预计算（auto）：无回放 mod，V1 取 NM 倍率。
        let hub_params = crate::hub::HubParams::precompute(
            &judge, &notes, rate, &key_events, chart.hp_drain as f64, 1.0,
        );
        let mut gpu_skin = crate::gpu::GpuSkin::build(&loaded, &probe);
        let (census_taps, census_holds) = note_census(&notes);
        let bpm_text = bpm_display_text(&chart, last_hit_ms, bpm, rate);
        let ss_font = setup_scene_assets(
            &mut gpu_skin,
            &images,
            &chart.artist,
            &chart.title,
            &chart.version,
            &chart.creator,
            "osu!", // stable autoplay 的玩家名
            date_text,
            chart.overall_difficulty,
            chart.hp_drain,
            keys,
            census_taps,
            census_holds,
            last_hit_ms / rate,
            &bpm_text,
        );
        let mut session = RenderSession {
            notes,
            renderer,
            key_events,
            judge,
            rate,
            rate_mod: None,
            stable_scroll_setting: scroll_setting,
            scroll_override: None,
            scroll_px_per_ms,
            scroll_playback_rate: rate,
            #[cfg(target_arch = "wasm32")]
            bpm,
            now_offset_ms,
            play_start_ms: opening.start,
            duration_ms: last_hit_ms,
            notes_end_ms: last_hit_ms,
            #[cfg(target_arch = "wasm32")]
            keys,
            aspect: AspectRatio::default(),
            stage_follow_skin: true,
            stage_pan_x: 0.0,
            bg_brightness: None,
            render_mode: RenderMode::Stable,
            missing,
            processor: None,
            hub: hub_params.calculator(),
            score_mode: crate::hub::ScoreMode::V1,
            mods: crate::mods::ReplayMods::default(),
            columns: (0..keys).collect(),
            hub_params,
            hub_consumed: 0,
            hub_last_judgement: None,
            meter_mode: Default::default(),
            meter_size: 1.0,
            progress_bar: Default::default(),
            meter_history: Default::default(),
            full_combo: true,
            silver_grade: false,
            mod_icons: Vec::new(),
            #[cfg(target_arch = "wasm32")]
            skin_texture_slots,
            pending_grades,
            watching_replay: false,
            results_curve: None,
            ss_font,
            ss_data: None,
            red_lines: red_lines(&chart),
            ss_pulse: None,
            intro_actions: Vec::new(),
            skip: opening.skip(SkipMode::Follow, f64::from(rate)),
            skip_mode: SkipMode::Follow,
            opening,
            board_changes: Vec::new(),
            board_index: 0,
            board_visible: true,
            player_name: "osu!".into(),
            ss_ctx: Some((keys, chart.overall_difficulty, chart.hp_drain)),
            first_hit_ms,
            last_hit_ms,
            sets_hidden: std::collections::HashSet::new(),
            sets_held: std::collections::HashSet::new(),
            sets_reheld: std::collections::HashSet::new(),
            sets_dropped: std::collections::HashSet::new(),
            sets_missed: std::collections::HashSet::new(),
            last_now_rel: f32::MIN,
            gpu_skin,
            gpu_draw_list: Vec::new(),
            select_overlay: Vec::new(),
            gpu_tier: crate::gpu::GPU_TIER_FULL,
            lazer: LazerState::new(chart_text, None, rate),
        };
        session.prepare_opening();
        session.fit_play_window();
        Ok(session)
    }

    /// Song-select audition start (song ms): the leaderboard rows pulse on
    /// the beat of the red line playing there. Scene time runs `rate`
    /// times faster than the audition audio, so the beat is scaled by it.
    pub fn set_audition_ms(&mut self, source_ms: f64) {
        self.ss_pulse = beat_at(&self.red_lines, source_ms).map(|(beat, phase)| {
            crate::gpu::songselect_draw::Pulse { beat_ms: (beat * f64::from(self.rate)) as f32, phase: phase as f32 }
        });
        if let Some(data) = self.ss_data.as_mut() {
            data.pulse = self.ss_pulse;
        }
    }

    /// 选曲场景数据注入：JS 在构造后调用；解析 payload 的
    /// songselect 字段、栅格化榜单/难度行文本进动态纹理表（selected
    /// 已由 payload 按 md5 标好）。缺字体 → 整个场景文本缺席（与皮肤
    /// 缺元素同降级）。
    pub fn set_songselect(&mut self, json: &str) -> Result<(), String> {
        let Ok(data) = serde_json::from_str::<crate::gpu::songselect_draw::SsData>(json) else {
            return Err("songselect: invalid scene payload".into());
        };
        // 偏离 stable：游玩内榜排除正在播放的回放
        // (song-select rows keep it).
        let play_board = board::without_current(&data.scores);
        use crate::gpu::songselect_draw::c;
        use crate::mods::bits::{EASY, HARD_ROCK};
        let colour = |raised: bool, lowered: bool| {
            if raised { Some(c::INFO_RAISED) } else { lowered.then_some(c::INFO_LOWERED) }
        };
        self.ss_data = Some(crate::gpu::songselect_draw::SsData {
            pulse: self.ss_pulse,
            play_board,
            rate_colour: colour(self.rate > 1.0, self.rate < 1.0),
            difficulty_colour: colour(self.mods.has(HARD_ROCK), self.mods.has(EASY)),
            ..data
        });
        // Rebuild rank history against the new local scores on the next frame.
        self.processor = None;
        self.last_now_rel = f32::NEG_INFINITY;
        let Some(font) = self.ss_font.as_ref() else { return Ok(()) };
        let data = self.ss_data.as_ref().unwrap();
        let gpu_skin = &mut self.gpu_skin;
        use crate::text::TextStyle;
        // 榜单行（stable 实机行为）：名字 16 号带投影；zh-CHS 分数行
        // "得分：…　(…x)" 12 号带投影；右侧 "mod 准确率 分差" 10 号带描边，
        // 在 100 宽框里逐词一行、右对齐；新成绩时间 10 号带描边。名次数字
        // 建出时透明（只在悬停时出现），不栅格化。
        use crate::gpu::songselect_draw::c as lb;
        let rows = data.scores.iter().take(lb::LB_ROWS);
        for (r, score) in rows.enumerate() {
            let diff = data.scores.get(r + 1)
                .map_or("-".to_string(), |next| format!("+{}", group_thousands(score.score - next.score)));
            let right = format!("{} {:.2}% {diff}", crate::mods::short_string(score.mods), score.acc);
            add_text(gpu_skin, font, &format!("__ss_lb{r}_name"), &score.player, &TextStyle::new(16.0).shadow());
            let line = format!("得分：{}\u{3000}({}x)", group_thousands(score.score), group_thousands(score.combo));
            add_text(gpu_skin, font, &format!("__ss_lb{r}_line"), &line, &TextStyle::new(12.0).shadow());
            add_text(gpu_skin, font, &format!("__ss_lb{r}_right"), &right,
                &TextStyle::new(10.0).outline().word_lines(100.0).far());
            if let Some(age) = &score.age {
                add_text(gpu_skin, font, &format!("__ss_lb{r}_age"), age, &TextStyle::new(10.0).outline());
            }
        }
        // 游玩内榜单：名字 14 号带投影，框宽超过 90 时逐字删去再补 "..."；
        // Tab 提示 12 号；缺 scoreentry 字形时用系统字补齐。
        if !data.play_board.is_empty() {
            use board::{c as bc, UNIT};
            let name_style = TextStyle::new(bc::NAME_SIZE).shadow();
            let names = data.play_board.iter().map(|s| s.player.as_str())
                .chain(std::iter::once(self.player_name.as_str()));
            for name in names {
                let key = board::name_texture(name);
                if gpu_skin.meta_dynamic(&key).is_some() {
                    continue;
                }
                let mut chars: Vec<char> = name.chars().collect();
                let mut cut = false;
                while chars.len() > 1 && font.stable_text(&chars.iter().collect::<String>(), &name_style, 1080.0, 1.0)
                    .is_some_and(|image| image.w as f32 / UNIT > bc::NAME_MAX_W)
                {
                    chars.pop();
                    cut = true;
                }
                let text = chars.iter().collect::<String>() + if cut { "..." } else { "" };
                add_text(gpu_skin, font, &key, &text, &name_style);
            }
            add_text(gpu_skin, font, "__sb_hint", bc::HINT_TEXT, &TextStyle::new(bc::HINT_SIZE).shadow());
            for i in 0..board::GLYPH_NAMES.len() {
                let skinned = gpu_skin.meta(&crate::skin::ElementKind::ScoreEntryGlyph(i)).is_some_and(|m| m.decoded);
                if !skinned {
                    let glyph = board::glyph_char(i).to_string();
                    let scale = gpu_skin.render_scale();
                    if let Some((w, h, rgba)) = font.rasterize(&glyph, bc::FALLBACK_GLYPH_PX, scale) {
                        gpu_skin.add_raster(&board::fallback_glyph(i), (w, h), rgba);
                    }
                }
            }
        }
        // 成绩范围下拉头："本地排行" 14 号带投影；空态框是客户端内置图，
        // 这里只是近似（英文文本）。
        add_text(gpu_skin, font, "__ss_lb_title", "本地排行", &TextStyle::new(14.0).shadow());
        add_scene_line(gpu_skin, font, "__ss_lb_empty", "No records set!", c::LB_EMPTY_TEXT.2, false);
        // Info line 5, size 8.
        if let Some((keys, od, hp)) = self.ss_ctx {
            let stars = data.diffs.iter().find(|d| d.selected).and_then(|d| d.stars);
            let text = info_stats_text(keys, self.mods.hp_drain(od), self.mods.hp_drain(hp), self.rate, stars);
            add_text(gpu_skin, font, "__ss_info4", &text, &c::INFO_STYLES[4]);
        }
        // 分组/排序下拉头（读玩家 osu! 设置）：13 号带投影。
        add_text(gpu_skin, font, "__ss_group", &data.group_label, &TextStyle::new(13.0).shadow());
        add_text(gpu_skin, font, "__ss_sort", &data.sort_label, &TextStyle::new(13.0).shadow());
        // carousel 行三行文字：标题 16 号、"Artist // Creator" 12 号、难度名
        // (nK) 12 号粗体，均无投影；选中态与行状态色由渲染侧 tint 处理。
        let mut row_texts = |name: String, title: &str, sub: String, version: Option<String>| {
            add_text(gpu_skin, font, &format!("{name}_title"), title, &TextStyle::new(16.0));
            add_text(gpu_skin, font, &format!("{name}_sub"), &sub, &TextStyle::new(12.0));
            if let Some(version) = version {
                add_text(gpu_skin, font, &format!("{name}_ver"), &version, &TextStyle::new(12.0).bold());
            }
        };
        for (i, d) in data.diffs.iter().enumerate() {
            row_texts(
                format!("__ss_car{i}"),
                &data.set_title,
                format!("{} // {}", data.set_artist, data.creator),
                Some(format!("{} ({}K)", d.version, d.keys)),
            );
        }
        for (prefix, panels) in [("__ss_up", &data.above), ("__ss_dn", &data.below)] {
            for (j, p) in panels.iter().enumerate() {
                row_texts(
                    format!("{prefix}{j}"),
                    &p.title,
                    format!("{} // {}", p.artist, p.creator),
                    p.version.as_ref().map(|v| format!("{v} ({}K)", p.keys)),
                );
            }
        }
        // 用户面板：名字 14 号带投影；"Performance:…pp Accuracy:…% Lv…"
        // 10 号带投影，在 150×33 框里逐词一行（皮肤贴图盖住的部分照画）。
        let profile = &data.profile;
        add_text(gpu_skin, font, "__ss_user_name", &profile.name, &TextStyle::new(14.0).shadow());
        let stats: Vec<String> = [
            profile.pp.map(|pp| format!("Performance:{}pp", group_digits(pp.round() as usize))),
            profile.accuracy.map(|acc| format!("Accuracy:{acc:.2}%")),
            profile.level.map(|level| format!("Lv{}", level.floor() as u64)),
        ].into_iter().flatten().collect();
        if !stats.is_empty() {
            add_text(gpu_skin, font, "__ss_user_stats", &stats.join(" "),
                &TextStyle::new(10.0).shadow().word_lines(150.0).box_height(33.0));
        }
        Ok(())
    }

    pub fn set_intro_actions(&mut self, actions: Vec<crate::intro::Action>) -> Result<(), String> {
        let lazer = self.lazer_select();
        let rows = lazer.map_or_else(|| self.ss_data.as_ref().map_or(0, |data| data.diffs.len()), |spec| spec.carousel.rows.len());
        let use_lazer = lazer.is_some();
        if actions.len() > crate::intro::MAX_ACTIONS
            || actions.iter().any(|action| {
                !action.time_ms.is_finite()
                    || !(0.0..crate::intro::ACTION_END_MS).contains(&action.time_ms)
                    || action.row >= rows
                    || (use_lazer && !action.expanded)
            })
            || actions.windows(2).any(|pair| pair[0].time_ms > pair[1].time_ms)
        {
            return Err("invalid selection actions".into());
        }
        if use_lazer {
            self.lazer.select_actions = actions;
        } else {
            self.intro_actions = actions;
        }
        Ok(())
    }

    fn lazer_select(&self) -> Option<&crate::lazer_play::select::SelectSpec> {
        (self.render_mode == RenderMode::Lazer).then_some(())?;
        self.lazer.scene.as_ref()?.spec().select.as_ref()
    }

    pub fn has_lazer_select(&self) -> bool {
        self.lazer_select().is_some()
    }

    /// The intro's length (chart ms before play start): song select, plus
    /// lazer's PlayerLoader (real ms, at the track's rate) after it.
    pub fn intro_ms(&self) -> f32 {
        let select = crate::gpu::songselect_draw::c::CONFIRM_MS;
        let loader = self.lazer_select().and_then(|spec| spec.loader.as_ref());
        select + loader.map_or(0.0, |loader| (loader.push() * f64::from(self.rate)) as f32)
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn edit_intro(&mut self, time: f32, command: &str, x: f32, y: f32) -> Option<String> {
        use crate::{gpu::songselect_draw as select, intro::{Action, Selection}};

        if !(0.0..crate::intro::ACTION_END_MS).contains(&time) { return None; }
        if self.has_lazer_select() {
            return self.edit_lazer_intro(time, command, x, y);
        }
        let data = self.ss_data.as_ref()?;
        let diffs = &data.diffs;
        if diffs.is_empty() { return None; }
        let target = diffs.iter().position(|diff| diff.selected).unwrap_or(0);
        let state = Selection::at(time, target, &self.intro_actions);
        let (row, expanded) = match command {
            "previous" => (state.row.saturating_sub(1), true),
            "next" => ((state.row + 1).min(diffs.len() - 1), true),
            "toggle" => (state.row, !state.expanded),
            "click" => match select::hit_row(x, y, time, state, data, &self.gpu_skin, self.aspect.width() as f32 / (1080.0 / 768.0))? {
                Some(row) => (row, true),
                None => (state.row, !state.expanded),
            },
            _ => return None,
        };
        if row == state.row && expanded == state.expanded { return None; }
        let end = self.intro_actions.partition_point(|action| action.time_ms < time);
        if end == crate::intro::MAX_ACTIONS { return None; }
        self.intro_actions.truncate(end);
        self.intro_actions.push(Action { time_ms: time, row, expanded });
        serde_json::to_string(&self.intro_actions).ok()
    }

    #[cfg(target_arch = "wasm32")]
    fn edit_lazer_intro(&mut self, time: f32, command: &str, x: f32, y: f32) -> Option<String> {
        use crate::lazer_play::select::{self, timeline};
        let spec = self.lazer_select()?;
        let rows = &spec.carousel.rows;
        let target = rows.iter().position(|&item| item == spec.carousel.selected)?;
        let actions = &self.lazer.select_actions;
        let end = actions.partition_point(|a| a.time_ms < time);
        if end == crate::intro::MAX_ACTIONS {
            return None;
        }
        let current = actions.iter().rev().find(|a| a.time_ms <= time).map_or(target, |a| a.row);
        let row = match command {
            "previous" => current.saturating_sub(1),
            "next" => (current + 1).min(rows.len() - 1),
            "click" => {
                let rate = f64::from(self.rate);
                let t = timeline::real(f64::from(time), rate);
                let changes = timeline::changes(&spec.carousel, actions, rate);
                let size = crate::lazer_play::hud::HudViewport::new(self.lazer.hud_canvas).size;
                select::hit_difficulty(spec, size, &changes, t, x, y)?
            }
            _ => return None,
        };
        if row == current {
            return None;
        }
        let actions = &mut self.lazer.select_actions;
        actions.truncate(end);
        actions.push(crate::intro::Action { time_ms: time, row, expanded: true });
        serde_json::to_string(actions).ok()
    }

    pub fn set_score_meter(&mut self, mode: crate::gpu::score_meter::Mode, size: f32) {
        self.meter_mode = mode;
        self.meter_size = if size.is_finite() { size.clamp(0.5, 5.0) } else { 1.0 };
    }

    pub fn set_progress_bar(&mut self, style: crate::hub::ProgressBar) {
        self.progress_bar = style;
    }

    /// Replace every slot that resolved to this file, including animation frames.
    #[cfg(target_arch = "wasm32")]
    pub fn load_skin_element(&mut self, name: &str, bytes: &[u8]) -> bool {
        let Some(slots) = self.skin_texture_slots.get(name) else {
            return false;
        };
        // A file can also serve another element. Only the badge waits for
        // the final score; ordinary slots still share one decoded image.
        let mut pixels = None;
        let is2x = name.to_lowercase().contains("@2x");
        let mut loaded = true;
        for (kind, frame) in slots {
            if matches!(kind, ElementKind::RankingGrade { .. }) {
                if let Some((_, pending)) = self.pending_grades.get_mut(kind) {
                    *pending = bytes.to_vec();
                }
                continue;
            }
            let Some(pm) = pixels.get_or_insert_with(|| crate::render::decode_pixmap_bytes(bytes)) else {
                return false;
            };
            loaded &= self.gpu_skin.replace_texture(kind, *frame, pm.clone(), is2x).is_some();
        }
        loaded
    }

    /// Shared per-frame prefix of both pipelines: judgement advance, the
    /// visible-row state sets, the pressed bitmask, and the frame params.
    fn advance(&mut self, now_ms: f32) -> FrameParams {
        self.advance_rows(now_ms, None)
    }

    /// [`Self::advance`] with the judge's render sets filled for `rows`
    /// instead of the stable stage's visible rows (the lazer stage scrolls
    /// differently).
    fn advance_rows(&mut self, now_ms: f32, rows: Option<(usize, usize)>) -> FrameParams {
        let now_rel = now_ms - self.now_offset_ms;
        let rewind_tolerance = if rows.is_some() { 0.0 } else { crate::hub::REWIND_TOLERANCE_MS };
        if self.processor.is_none() || now_rel < self.last_now_rel - rewind_tolerance {
            // A reset V2 processor replays its original frame schedule in the shared update below.
            if !self.processor.as_mut().is_some_and(Processor::reset_v2) {
                let mut proc = Processor::new(
                    self.judge.clone(),
                    self.notes.clone(),
                    self.rate,
                    &self.key_events,
                );
                proc.update(now_rel);
                self.processor = Some(proc);
            }
            // hub 随判定层一并归零重放（确定性前缀一致）——否则回拖窗口
            // 内 HUD 冻结在未来值。
            self.hub = self.hub_params.calculator();
            self.hub.set_mode(self.score_mode);
            self.hub_consumed = 0;
            self.hub_last_judgement = None;
            self.meter_history.clear();
            self.lazer.reset_judgements();
            self.board_changes.clear();
            self.board_index = self.ss_data.as_ref()
                .map_or(0, |d| board::live_index(&d.play_board, 0, &self.player_name));
            self.last_now_rel = now_rel;
        } else {
            // Consecutive small clock reversals must not add up to an
            // unbounded rewind past the already consumed judgements.
            self.last_now_rel = self.last_now_rel.max(now_rel);
        }
        let processor = self.processor.as_mut().unwrap();
        processor.update(now_rel);
        // Row-visit window shared with the renderer's loop (semantics:
        // sets are never queried outside it -- see judge::render_sets).
        // While the preview's rate slider is moving, the audio clock may
        // change before the session's judgement rate is rebuilt.
        let scroll_px_per_ms = self.scroll_px_per_ms * (self.rate / self.scroll_playback_rate);
        let hit = self.renderer.hit_position();
        let (start, end) = rows.unwrap_or_else(|| {
            (
                self.notes.first_visible_row(now_ms, scroll_px_per_ms, hit),
                self.notes.visible_end_row(now_ms, scroll_px_per_ms, self.renderer.horizon_units()),
            )
        });
        processor.render_sets(
            now_rel,
            start,
            end,
            &mut self.sets_hidden,
            &mut self.sets_held,
            &mut self.sets_reheld,
            &mut self.sets_dropped,
            &mut self.sets_missed,
        );
        // Binary search the last key event at/below now (events are
        // time-sorted); a linear walk would rescan the whole replay
        // history every frame.
        let idx = self
            .key_events
            .partition_point(|&(t, _)| (t as f32 - self.now_offset_ms) <= now_rel);
        let pressed = if idx > 0 { self.key_events[idx - 1].1 } else { 0 };
        // hub：喂判定层新增的事件 → ScoreV1/combo/acc/HP 状态推进。
        {
            let first = processor.first_note();
            for ev in &processor.events[self.hub_consumed..] {
                self.meter_history.push(ev, &self.judge, self.rate);
                match &ev.inner {
                    EventInner::Hit { .. } | EventInner::Release { .. } => {
                        if let Some(j) = self.judge.judgement_of_event(ev) {
                            self.hub_last_judgement = Some((j, ev.time as f64));
                        }
                    }
                    // LN 头命中同样弹判定显示（stable 观感；mania 图 LN 密度高）。
                    EventInner::Hold { delta, missed, .. } if !*missed => {
                        let j = self.judge.ms_to_judgement(*delta);
                        self.hub_last_judgement = Some((j, ev.time as f64));
                    }
                    _ => {}
                }
                if rows.is_some() && self.score_mode == crate::hub::ScoreMode::V1 {
                    // Legacy hold ticks increase the highest combo between judgements.
                    // Sample the last unjudged millisecond before applying the event,
                    // so the lazer leaderboard sees the same peak after a seek.
                    let relative = self.lazer.hud_events.last()
                        .map_or(f32::NEG_INFINITY, |last| last.time - self.now_offset_ms);
                    if ev.time > relative {
                        self.hub.sample_combo(ev.time - 1.0);
                    }
                }
                self.hub.apply(&self.judge, ev);
                if rows.is_some() {
                    let lazer = &mut self.lazer;
                    let values = self.hub.snapshot();
                    let pp = lazer.pp_difficulty.as_ref().and_then(|difficulty| {
                        self.judge.judgement_of_event(ev)?;
                        let end = crate::lazer_play::hud::performance::judgement_end(ev, first)?;
                        lazer.pp_mods.target(difficulty, end, values.counts)
                    });
                    let events = &mut lazer.hud_events;
                    let time = ev.time + self.now_offset_ms;
                    // The judgement queue defines update order for the bindables.
                    let time = events.last().map_or(time, |last| last.time.max(time));
                    events.push(crate::lazer_play::hud::HudEvent {
                        time,
                        values,
                        accuracy_bounds: self.hub.accuracy_bounds(),
                        judgement: ev.clone(),
                        pp,
                    });
                }
                if let Some(data) = self.ss_data.as_ref().filter(|d| !d.play_board.is_empty()) {
                    let live = self.hub.snapshot().score.round() as i64;
                    let index = board::live_index(&data.play_board, live, &self.player_name);
                    if index != self.board_index {
                        // Keep the animation causal if a late judgement carries an earlier timestamp.
                        let at = ev.time + self.now_offset_ms;
                        let at = self.board_changes.last().map_or(at, |&(previous, _)| at.max(previous));
                        match self.board_changes.last_mut() {
                            // A chord can pass several scores in a single update.
                            Some((time, rank)) if *time == at => *rank = index,
                            _ => self.board_changes.push((at, index)),
                        }
                        self.board_index = index;
                    }
                }
            }
            self.hub_consumed = processor.events.len();
        }
        // lightingN flash clock: per-column elapsed since the last real
        // hit, on the processor's chart-relative axis (f32::MAX = none).
        let hit_elapsed_ms = processor
            .hit_elapsed(now_rel)
            .into_iter()
            .map(|e| e.unwrap_or(f32::MAX))
            .collect();
        // Lighting fade clocks: hold start/release + key release edges.
        let (since_hold_start_ms, since_hold_release_ms, since_key_release_ms) =
            processor.light_fx_elapsed(now_rel);
        FrameParams {
            now_ms,
            scroll_px_per_ms,
            // Keep the preview size in sync with the GPU viewport and HTML canvas.
            canvas_w: self.aspect.width(),
            canvas_h: 1080,
            stage_centered: !self.stage_follow_skin,
            stage_pan_x: self.stage_pan_x,
            pressed,
            hit_elapsed_ms,
            light_fx: crate::render::LightFx {
                since_hold_start_ms,
                since_hold_release_ms,
                since_key_release_ms,
            },
            bg_brightness: self.bg_brightness.map_or(crate::render::DEFAULT_BG_BRIGHTNESS, |b| b as f32),
            hub: {
                // display 先于 snapshot：hold tick 的 max_combo 折入要被
                // 本帧快照看到。
                let disp = self.hub.display(now_rel);
                let mut snap = self.hub.snapshot();
                snap.judgement = self
                    .hub_last_judgement
                    .map(|(idx, t)| (idx, now_rel - t as f32));
                snap.display = Some(disp);
                snap.first_hit_ms = self.first_hit_ms;
                snap.last_hit_ms = self.last_hit_ms;
                snap.progress_bar = self.progress_bar;
                snap.mod_icons = self.mod_icons.clone();
                snap.gameplay_elapsed_ms = self.video_elapsed_ms(now_ms);
                Some(snap)
            },
        }
    }

    /// Render the CPU frame into the canvas owned by the stage renderer.
    #[cfg(any(target_arch = "wasm32", test))]
    pub fn frame_prepare(&mut self, now_ms: f32) {
        self.prepare_cpu(now_ms, false);
    }

    /// Only stable gameplay can defer additive lights. All other frames stay complete.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn frame_prepare_split(&mut self, now_ms: f32) -> Vec<f64> {
        let split = (self.play_start_ms..self.duration_ms).contains(&now_ms);
        self.prepare_cpu(now_ms, split);
        self.renderer.light_commands(None)
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn frame_prepare_lazer(&mut self, now_ms: f32, limit: usize) -> Vec<u32> {
        if self.render_mode != RenderMode::Lazer {
            self.frame_prepare(now_ms);
            return Vec::new();
        }
        let end = self.duration_ms();
        let gameplay = (self.play_start_ms..end).contains(&now_ms);
        self.lazer.cancel_tiles();
        self.gpu_draw_list.clear();
        self.lazer.drawn = false;
        let params = self.collect_lazer_play_frame(now_ms.clamp(self.play_start_ms, end), true);
        let lazer = &mut self.lazer;
        if gameplay && limit >= 2 {
            lazer.pending = crate::render::lazer_cpu::tiles::Plan::new(
                [params.canvas_w as usize, params.canvas_h as usize],
                &self.gpu_skin,
                &lazer.quads,
                &lazer.blur_layers,
                lazer.stage.clone(),
                limit,
            );
        }
        // Render either the complete frame, or just the background under
        // the stage. The pending plan borrows no frame pixels across JS calls.
        let prefix = lazer.pending.as_ref().map_or(lazer.quads.len(), |_| lazer.stage.start);
        self.renderer.render_lazer_cpu(
            &params,
            &self.gpu_skin,
            &lazer.quads[..prefix],
            &lazer.blur_layers,
        );
        lazer.pending.as_ref().map_or_else(Vec::new, |plan| plan.worker_rects())
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn lazer_tile(&self, index: usize) -> Vec<u8> {
        let (Some(plan), Some(frame)) = (&self.lazer.pending, self.renderer.cpu_frame()) else {
            return Vec::new();
        };
        plan.pack(index, frame, &self.gpu_skin, &self.lazer.quads)
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn draw_lazer_tile(&mut self, index: usize) {
        if let (Some(plan), Some(frame)) = (&mut self.lazer.pending, self.renderer.cpu_frame_mut()) {
            plan.draw(index, frame, &self.gpu_skin, &self.lazer.quads);
        }
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn finish_lazer_frame(&mut self) -> bool {
        let (Some(plan), Some(frame)) = (self.lazer.pending.take(), self.renderer.cpu_frame_mut()) else {
            return false;
        };
        plan.finish(frame, &self.gpu_skin, &self.lazer.quads);
        true
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn cpu_light_band(&self, start: usize, end: usize) -> Vec<f64> {
        self.renderer.light_commands(Some((start, end)))
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn blend_cpu_rows(&mut self, start: usize, end: usize) {
        self.renderer.blend_cpu_rows(start, end);
    }

    #[cfg(any(target_arch = "wasm32", test))]
    fn prepare_cpu(&mut self, now_ms: f32, split: bool) {
        // Freeze song select and results at the active mode's gameplay boundaries.
        if self.render_mode == RenderMode::Lazer {
            self.frame_prepare_lazer(now_ms, 1);
            return;
        }
        self.lazer.cancel_tiles();
        let params = self.advance(now_ms.clamp(self.play_start_ms, self.duration_ms));
        let RenderSession {
            notes,
            renderer,
            sets_hidden,
            sets_held,
            sets_reheld,
            sets_dropped,
            sets_missed,
            ..
        } = self;
        renderer.render_cpu(
            notes,
            sets_hidden,
            sets_held,
            sets_reheld,
            sets_dropped,
            sets_missed,
            &params,
            split,
        );
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn cpu_frame(&self) -> Option<&tiny_skia::Pixmap> {
        self.renderer.cpu_frame()
    }

    /// Per-frame COLLECT half of the GPU pipeline — judgement
    /// advance (shared with the CPU path) + draw-list generation. No CPU
    /// rastering happens here; JS times this call as the "collect" HUD
    /// segment, then calls [`Self::gpu_draw`] (the "gpu" segment).
    fn render_play_frame(&mut self, now_ms: f32) {
        let params = self.advance(now_ms);
        let tier = self.gpu_tier;
        let tail_fade_end = self.tail_fade_end_ms();
        let width = params.canvas_w as f32;
        {
            let RenderSession {
                notes,
                gpu_skin,
                sets_hidden,
                sets_held,
                sets_reheld,
                sets_dropped,
                sets_missed,
                gpu_draw_list,
                ..
            } = self;
            // 尾奏：命中后 200ms 正常（判定字自然停留）→ [200,500] 整帧
            // （含 HUD、含旧压暗）300ms 交叉淡出，揭示全亮谱面 BG（亮 BG
            // 打底 + 旧帧 alpha 淡出——底下不透明，品红安全）→ 呼吸拍至
            // 段尾（段尾 = 末 note 离开画面 +1s；偏离 stable 触发常数
            // "末物件+3000"，刻意选择）。
            let tail_fade_start = tail_fade_end - crate::gpu::results_draw::c::TAIL_FADE_MS;
            if now_ms > tail_fade_end {
                // 呼吸拍：hub 全隐，只留全亮谱面 BG。
                gpu_draw_list.clear();
                if let Some(meta) = gpu_skin.meta_dynamic("__bg__") {
                    if meta.decoded && meta.w > 0 && meta.h > 0 {
                        let (bw, bh) = (meta.w as f32, meta.h as f32);
                        let cover = (width / bw).max(1080.0 / bh);
                        gpu_draw_list.push(crate::gpu::Sprite {
                            tex: meta.slot,
                            tint: [1.0, 1.0, 1.0, 1.0],
                            dst: [(width - bw * cover) / 2.0, (1080.0 - bh * cover) / 2.0, bw * cover, bh * cover],
                            uv: [0.0, 0.0, 1.0, 1.0],
                            angle: 0.0,
                            mode: crate::gpu::SpriteBlend::Normal,
                        });
                    }
                }
                // 无 BG 兜底：不透明黑（品红清屏不可见；gpuDraw 非空守卫）。
                if gpu_draw_list.is_empty() {
                    gpu_draw_list.push(crate::gpu::Sprite {
                        tex: crate::gpu::SLOT_WHITE,
                        tint: [0.0, 0.0, 0.0, 1.0],
                        dst: [0.0, 0.0, self.aspect.width() as f32, 1080.0],
                        uv: [0.0, 0.0, 1.0, 1.0],
                        angle: 0.0,
                        mode: crate::gpu::SpriteBlend::Normal,
                    });
                }
            } else {
                crate::gpu::build_frame_draw_list(
                    gpu_draw_list,
                    gpu_skin,
                    notes,
                    sets_hidden,
                    sets_held,
                    sets_reheld,
                    sets_dropped,
                    sets_missed,
                    &params,
                    tier,
                );
                if tier == crate::gpu::GPU_TIER_FULL {
                    let arrow = gpu_skin
                        .meta(&crate::skin::ElementKind::EditorRateArrow)
                        .filter(|m| m.decoded)
                        .map(|m| {
                            let density = if m.is2x { 2.0 } else { 1.0 };
                            crate::gpu::score_meter::ArrowTexture {
                                slot: m.slot, w: m.w as f32 / density, h: m.h as f32 / density,
                            }
                        });
                    self.meter_history.draw(
                        gpu_draw_list, self.meter_mode, self.meter_size,
                        now_ms - self.now_offset_ms, &self.judge, arrow, width,
                    );
                }
                if now_ms > tail_fade_start {
                    // 交叉淡出：全亮 BG 打底（不透明），旧帧（静态层含旧
                    // BG/压暗/舞台）整体 alpha 淡出——底下不透明，四通道
                    // 同乘安全。
                    let f =
                        1.0 - (now_ms - tail_fade_start) / (tail_fade_end - tail_fade_start);
                    if let Some(meta) = gpu_skin.meta_dynamic("__bg__") {
                        if meta.decoded && meta.w > 0 && meta.h > 0 {
                            let (bw, bh) = (meta.w as f32, meta.h as f32);
                            let cover = (width / bw).max(1080.0 / bh);
                            gpu_draw_list.insert(
                                0,
                                crate::gpu::Sprite {
                                    tex: meta.slot,
                                    tint: [1.0, 1.0, 1.0, 1.0],
                                    dst: [
                                        (width - bw * cover) / 2.0,
                                        (1080.0 - bh * cover) / 2.0,
                                        bw * cover,
                                        bh * cover,
                                    ],
                                    uv: [0.0, 0.0, 1.0, 1.0],
                                    angle: 0.0,
                                    mode: crate::gpu::SpriteBlend::Normal,
                                },
                            );
                        }
                    }
                    for s in gpu_draw_list.iter_mut().skip(1) {
                        s.tint = [
                            f * s.tint[0],
                            f * s.tint[1],
                            f * s.tint[2],
                            f * s.tint[3],
                        ];
                    }
                }
            }
        }
        // The static layer is CPU-rastered once per canvas size and
        // uploaded as one texture — ensure it exists before gpuDraw reads
        // it (same cache the CPU blit uses). 场景帧不引用 SLOT_STATIC，
        // 但 gpuDraw 的 None 检查仍要求它存在。
        self.renderer.static_layer_rgba(&params);
    }

    /// 尾奏交叉淡出结束时刻：此后游玩场景只画全亮 BG（note 全部离场）。
    fn tail_fade_end_ms(&self) -> f32 {
        self.last_hit_ms
            + crate::gpu::results_draw::c::TAIL_HOLD_MS
            + crate::gpu::results_draw::c::TAIL_FADE_MS
    }

    /// 该时刻游玩画面里是否有 note 落在画布内——与游玩帧同一条判定推进
    /// 与 draw list（SV、LN 按住、击中消失、miss 下落都按实际画法算）。
    fn notes_on_screen(&mut self, now_ms: f32) -> bool {
        if now_ms > self.tail_fade_end_ms() {
            return false;
        }
        let mut params = self.advance(now_ms);
        params.hub = None; // HUD 不影响 note 可见性
        let RenderSession {
            notes,
            gpu_skin,
            sets_hidden,
            sets_held,
            sets_reheld,
            sets_dropped,
            sets_missed,
            gpu_draw_list,
            gpu_tier,
            ..
        } = self;
        crate::gpu::build_frame_draw_list(
            gpu_draw_list,
            gpu_skin,
            notes,
            sets_hidden,
            sets_held,
            sets_reheld,
            sets_dropped,
            sets_missed,
            &params,
            *gpu_tier,
        ) > 0
    }

    /// Probe the last visible note at 60 fps. The next backward seek
    /// resets the judgement state advanced during this probe.
    fn fit_play_window(&mut self) {
        const STEP_MS: f32 = 1000.0 / 60.0;
        let last = self.last_hit_ms;
        let fade_end = self.tail_fade_end_ms();
        // 末个 note 离场 = 最后一个可见帧之后的首个空帧（淡出结束必空）。
        let mut gone = last;
        let mut t = (last - PLAY_EDGE_MS).max(self.first_hit_ms);
        while t <= fade_end + STEP_MS {
            if self.notes_on_screen(t) {
                gone = t + STEP_MS;
            }
            t += STEP_MS;
        }
        self.notes_end_ms = gone;
        self.duration_ms = gone + PLAY_EDGE_MS;
    }

    /// 得知音频长度后截短段尾：末 note 离场后的外推不越过音频结尾，
    /// 但段尾不早于 note 离场（音频先于 note 结束时以静音补足）。返回
    /// 新的段尾（JS 刷新时间轴用）。
    pub fn set_song_ms(&mut self, song_ms: f32) -> f32 {
        if song_ms.is_finite() {
            self.duration_ms = (self.notes_end_ms + PLAY_EDGE_MS)
                .min(song_ms)
                .max(self.notes_end_ms);
        }
        self.duration_ms()
    }

    /// lazer's push to its results screen, when the session shows
    /// them: `Player.progressToResults` waits `RESULTS_DISPLAY_DELAY` after
    /// the score completes, then the score's preparation (started by that
    /// first run, done well within the 50 ms repeat) holds it one repeat.
    fn lazer_results_push(&self) -> Option<f32> {
        self.lazer_select()?.results.as_ref()?;
        let completed = self.lazer.completed_at?;
        let wait = crate::lazer_play::select::results::RESULTS_DISPLAY_DELAY + crate::lazer_play::select::results::PREPARE_REPEAT;
        Some((completed + wait * f64::from(self.rate)) as f32)
    }

    /// Whether the results segment is lazer's results screen.
    pub fn lazer_results(&self) -> bool {
        self.lazer_results_push().is_some()
    }

    /// The results segment's length (chart ms): stable's 6500, or 6500
    /// real ms of lazer's results screen.
    pub fn outro_ms(&self) -> f32 {
        let segment = crate::gpu::results_draw::c::SEGMENT_MS;
        if self.lazer_results() { segment * self.rate } else { segment }
    }

    fn build_select_layer(&self, list: &mut Vec<crate::gpu::Sprite>, t: f32) {
        let empty = crate::gpu::songselect_draw::SsData::default();
        let (bg, data) = match self.ss_data.as_ref() {
            Some(data) => (self.gpu_skin.meta_dynamic("__bg__").map(|m| (m, m.w, m.h)), data),
            None => (None, &empty),
        };
        let target = data.diffs.iter().position(|diff| diff.selected).unwrap_or(0);
        let selection = crate::intro::Selection::at(t, target, &self.intro_actions);
        crate::gpu::songselect_draw::build_interactive_draw_list(
            list,
            &self.gpu_skin,
            self.aspect.width() as f32,
            1080.0,
            bg,
            data,
            t,
            selection,
            &self.intro_actions,
        );
    }

    fn render_select_frame(&mut self, now_ms: f32) {
        let mut list = std::mem::take(&mut self.gpu_draw_list);
        self.build_select_layer(&mut list, now_ms + crate::gpu::songselect_draw::c::CONFIRM_MS);
        self.gpu_draw_list = list;
        self.select_static_layer();
    }

    fn select_static_layer(&mut self) {
        // 静态层仅为 gpuDraw 的存在性检查（场景帧不引用它），不做
        // advance（每帧重放判定前缀纯属浪费）——静态层键只看
        // canvas 尺寸/亮度/stage 布局（ensure_static_layer）。stage 参数
        // 必须与游玩帧一致：键是实现细节，参数失配会让每次进出场景段
        // 都白重建一轮静态层。
        let params = crate::render::FrameParams {
            now_ms: 0.0,
            scroll_px_per_ms: 0.0,
            canvas_w: self.aspect.width(),
            canvas_h: 1080,
            stage_centered: !self.stage_follow_skin,
            stage_pan_x: self.stage_pan_x,
            pressed: 0,
            hit_elapsed_ms: Vec::new(),
            light_fx: crate::render::LightFx::default(),
            bg_brightness: self.bg_brightness.map_or(crate::render::DEFAULT_BG_BRIGHTNESS, |b| b as f32),
            hub: None,
        };
        self.renderer.static_layer_rgba(&params);
    }

    fn blend_select_exit(&mut self, now_ms: f32) {
        use crate::gpu::songselect_draw::c;
        let elapsed = self.video_elapsed_ms(now_ms);
        if !(0.0..c::TRANSITION_MS).contains(&elapsed) {
            return;
        }
        let mut overlay = std::mem::take(&mut self.select_overlay);
        self.build_select_layer(&mut overlay, c::CONFIRM_MS + elapsed);
        let reveal = crate::intro::play_reveal(elapsed);
        for sprite in &mut self.gpu_draw_list {
            sprite.tint = sprite.tint.map(|channel| channel * reveal);
        }
        // Select's background and dim go under play. Its retiring UI goes over play.
        let [bg, dim, ui @ ..] = overlay.as_slice() else { unreachable!("select background") };
        self.gpu_draw_list.splice(..0, [bg.clone(), dim.clone()]);
        self.gpu_draw_list.extend_from_slice(ui);
        self.select_overlay = overlay;
    }

    fn prepare_opening(&mut self) {
        let Some(font) = self.ss_font.as_ref().filter(|_| self.opening.countdown.is_some()) else { return };
        for (index, (name, label)) in crate::intro::COUNTDOWN_IMAGES.into_iter()
            .zip(["Ready", "3", "2", "1", "Go"]).enumerate()
        {
            if self.gpu_skin.meta(&crate::skin::ElementKind::Countdown(index)).is_some_and(|m| m.decoded) {
                continue;
            }
            if let Some((w, h, pixels)) = font.rasterize(label, 54.0, self.gpu_skin.render_scale()) {
                self.gpu_skin.add_raster(name, (w, h), pixels);
            }
        }
    }

    pub fn opening_cues(&self, include_select: bool) -> Vec<crate::intro::Cue> {
        let start = f64::from(self.play_start_ms);
        // Entering play plays the select confirmation sample.
        let confirmation = crate::intro::Cue {
            sample: "menuhit", time_ms: start, fallback_count: false, lazer: false,
        };
        let jump = self.skip.and_then(|skip| skip.jump);
        // Clicking skip plays menuhit (lazer: the skip button's
        // `UI/submit-select`, SkipOverlay.cs); cues inside the cut are
        // never reached.
        let lazer = self.lazer_timing().is_some();
        let skip_click = jump.map(|(click, _)| crate::intro::Cue {
            sample: if lazer { crate::lazer_play::skip_overlay::CONFIRM_SAMPLE } else { "menuhit" },
            time_ms: click, fallback_count: false, lazer,
        });
        (include_select && !self.has_lazer_select()).then_some(confirmation).into_iter()
            .chain(self.opening.countdown.into_iter().flat_map(|countdown| countdown.cues()))
            .filter(|cue| cue.time_ms >= start)
            .filter(|cue| !jump.is_some_and(|(click, land)| cue.time_ms >= click && cue.time_ms < land))
            .chain(skip_click)
            .collect()
    }

    /// 前奏跳过模式（播放页）：跟随回放 / 游玩开始后第 N 成片毫秒点击 / 不跳。
    pub fn set_skip_mode(&mut self, mode: crate::intro::SkipMode) {
        self.skip_mode = mode;
        self.apply_play_timing();
    }

    /// lazer's play clock, once lazer mode has its scene.
    fn lazer_timing(&self) -> Option<crate::lazer_play::skip::PlayTiming> {
        (self.render_mode == RenderMode::Lazer).then_some(())?;
        self.lazer.scene.as_ref().map(|scene| scene.timing())
    }

    /// The play start and skip of the active render mode: lazer's clock
    /// start and skip rules (stable's recorded click for `Follow`), else
    /// stable's.
    fn apply_play_timing(&mut self) {
        let rate = f64::from(self.rate);
        match self.lazer_timing() {
            Some(timing) => {
                self.play_start_ms = timing.start as f32;
                let recorded = self.opening.recorded
                    .and_then(|(_, jump)| jump)
                    .map(|(click, _)| click)
                    .filter(|_| !self.lazer.lazer_replay);
                self.skip = timing.skip(self.skip_mode, recorded, rate);
            }
            None => {
                self.play_start_ms = self.opening.start;
                self.skip = self.opening.skip(self.skip_mode, rate);
            }
        }
    }

    pub fn skip(&self) -> Option<crate::intro::Skip> { self.skip }

    /// In-game leaderboard visibility (enabled by default).
    pub fn set_scoreboard(&mut self, visible: bool) {
        self.board_visible = visible;
    }

    fn draw_scoreboard(&mut self, now_ms: f32) {
        let Some(data) = self.ss_data.as_ref().filter(|d| self.board_visible && !d.play_board.is_empty()) else {
            return;
        };
        let snap = self.hub.snapshot();
        let changes: Vec<(f32, usize)> = self.board_changes.iter()
            .map(|&(time, index)| (self.video_elapsed_ms(time), index))
            .collect();
        let state = board::Board {
            locals: &data.play_board,
            player: &self.player_name,
            score: snap.score.round() as i64,
            combo: i64::from(snap.max_combo),
            changes: &changes,
            elapsed_ms: self.video_elapsed_ms(now_ms),
        };
        board::draw(&mut self.gpu_draw_list, &self.gpu_skin, &state);
    }

    /// 游玩开始后的成片毫秒（剪掉的前奏不计）。
    fn video_elapsed_ms(&self, now_ms: f32) -> f32 {
        crate::intro::Skip::video_elapsed(
            self.skip, f64::from(now_ms), f64::from(self.play_start_ms), f64::from(self.rate),
        ) as f32
    }


    /// 结算场景帧：终局判定推进 + 场景 draw list。
    fn render_results_frame(&mut self, t_rel: f32) {
        let params = self.advance(self.duration_ms); // 判定/hub 推到终局
        self.results_curve
            .get_or_insert_with(|| crate::gpu::results_draw::HpCurve::new(&self.hub.curve));
        {
            let RenderSession {
                gpu_skin,
                hub,
                watching_replay,
                results_curve,
                full_combo,
                silver_grade,
                mod_icons,
                gpu_draw_list,
                ..
            } = self;
            let snap = hub.snapshot();
            // rank_of 吃 0-1 小数（hub 语义）；round2 百分数只用于显示。
            let grade_idx = match crate::hub::rank_of(snap.acc) {
                "SS" => 0usize,
                "S" => 1,
                "A" => 2,
                "B" => 3,
                "C" => 4,
                _ => 5,
            };
            let kind = ElementKind::RankingGrade { grade: grade_idx, silver: *silver_grade };
            // A seek may precede the background batch. Leave an empty
            // placeholder pending until that batch supplies the real file.
            if self.pending_grades.get(&kind).is_some_and(|(_, bytes)| !bytes.is_empty()) {
                let (name, bytes) = self.pending_grades.remove(&kind).unwrap();
                gpu_skin.load_grade(kind, &name, &bytes);
            }
            let bg = gpu_skin.meta_dynamic("__bg__").map(|m| (m, m.w, m.h));
            let scene = crate::gpu::results_draw::ResultsScene {
                gpu_skin,
                score: snap.score.round() as i64,
                acc: hub.acc_percent_round2(), // 显示用百分数（stable 语义）
                max_combo: snap.max_combo.max(0) as u32,
                counts: snap.counts,
                grade: grade_idx,
                full_combo: *full_combo,
                silver: *silver_grade,
                watching_replay: *watching_replay,
                hp_curve: results_curve.as_ref(),
                title_text_names: ["__res_title0", "__res_title1", "__res_title2"],
                mod_icons,
            };
            crate::gpu::results_draw::build_results_draw_list(
                gpu_draw_list,
                &scene,
                self.aspect.width() as f32,
                1080.0,
                bg,
                t_rel,
            );
        }
        // 场景帧必然非空（BG/dim 恒在）；静态层仅为 gpuDraw 的存在性检查。
        self.renderer.static_layer_rgba(&params);
    }

    /// Switch the GPU draw-list tier (0..=3,
    /// clamped). Takes effect on the next framePrepareGpu; the JS host
    /// re-renders immediately after calling this.
    #[cfg(target_arch = "wasm32")]
    pub fn set_gpu_tier(&mut self, tier: u32) {
        self.gpu_tier = tier.min(crate::gpu::GPU_TIER_FULL);
    }

    /// 轨道布局（播放页开关+滑块）：`follow_skin` = 跟随 skin.ini
    /// ColumnStart（默认）；false = 居中 + `pan_x`（osu units，摄入
    /// clamp ±[`crate::render::STAGE_PAN_LIMIT`] + NaN 归 0——静态层键
    /// 的有限值契约）。下一帧生效（静态层键变化触发重建；JS 侧调用后
    /// 立即重绘）。
    pub fn set_stage_layout(&mut self, follow_skin: bool, pan_x: f32) {
        self.stage_follow_skin = follow_skin;
        self.stage_pan_x = if pan_x.is_finite() {
            pan_x.clamp(
                -crate::render::STAGE_PAN_LIMIT,
                crate::render::STAGE_PAN_LIMIT,
            )
        } else {
            0.0
        };
    }

    pub fn set_lane_colours(&mut self, colours: &crate::render::LaneColours) {
        self.lazer.cancel_tiles();
        self.renderer.set_lane_colours(colours);
    }

    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn skin_lane_colours(&self, lazer: bool) -> Vec<u8> {
        if !lazer {
            return (0..self.notes.keys).flat_map(|k| self.renderer.skin_lane_colour(k)).collect();
        }
        let Some(scene) = &self.lazer.scene else { return Vec::new() };
        (0..self.notes.keys).flat_map(|k| scene.skin_lane_colour(k).map(|v| (v * 255.0).round() as u8)).collect()
    }

    pub fn set_bg_brightness(&mut self, brightness: f64) {
        self.lazer.cancel_tiles();
        let brightness = if brightness.is_finite() {
            brightness.clamp(0.0, 1.0)
        } else {
            f64::from(crate::render::DEFAULT_BG_BRIGHTNESS)
        };
        self.bg_brightness = Some(brightness);
        if let Some(scene) = &mut self.lazer.scene {
            scene.set_bg_brightness(brightness);
        }
    }

    pub fn set_render_mode(&mut self, mode: RenderMode) {
        self.lazer.cancel_tiles();
        if mode == RenderMode::Lazer && self.render_mode != mode {
            // Capture the same judgement prefix as a session opened in lazer mode.
            self.processor = None;
        }
        self.render_mode = mode;
        self.apply_play_timing();
    }

    /// The stage, scene overlays and hit tests share one virtual frame.
    pub fn set_aspect_ratio(&mut self, aspect: AspectRatio) {
        self.aspect = aspect;
        self.lazer.cancel_tiles();
        self.lazer.select_cache = None;
        self.lazer.hud_canvas = aspect.canvas();
        if let Some(scene) = self.lazer.scene.as_mut() {
            scene.set_surface(aspect.canvas());
        }
    }

    /// Requested canvas dimensions of the native frame sampler.
    pub fn set_lazer_hud_canvas(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 {
            self.lazer.hud_canvas = [width as f32, height as f32];
        }
    }

    /// The replay's game-clock HUD animation inputs through the prepared frame.
    pub fn lazer_hud_events(&self) -> &[crate::lazer_play::hud::HudEvent] {
        &self.lazer.hud_events
    }

    /// 计分体系（播放页"计分模式"）：v1 / v2 / lazer（v3 = lazer 俗称）。
    /// 重建判定层（窗口族随 V2 切换）与 hub（对象数口径随 V2 变），会话
    /// 时间轴/音频不动——画面全链（判定图/combo/血条/结算）随重判结果。
    pub fn set_score_mode(&mut self, mode: &str) -> Result<(), String> {
        let (set, hub_mode) = match mode {
            "v1" => (crate::judge::WindowSet::V1, crate::hub::ScoreMode::V1),
            "v2" => (crate::judge::WindowSet::ScoreV2, crate::hub::ScoreMode::V2),
            "lazer" | "v3" => (crate::judge::WindowSet::Lazer, crate::hub::ScoreMode::Lazer),
            other => {
                return Err(format!("unknown score mode: {other}"))
            }
        };
        if self.score_mode == hub_mode && self.judge.set == set {
            return Ok(());
        }
        let mut judge = ManiaJudge::create_with(self.judge.od, self.judge.mode, set)
            .map_err(|e| format!("judge: {e}"))?;
        judge.set_rate(self.rate);
        // hub 预计算重跑（对象数口径随 V2 变）；drain 沿用，mod 倍率随计分
        // 体系重算（ScoreV2 下 NF 不扣分）。
        let mut pre = Processor::new(judge.clone(), self.notes.clone(), self.rate, &self.key_events);
        pre.process_entire();
        if let Some(counts) = self.lazer.recorded_counts {
            judge.reconcile_lazer_tails(&pre.events, counts);
        }
        self.hub_params = crate::hub::HubParams::from_events(
            &judge,
            &pre.events,
            self.notes.keys,
            self.hub_params.drain_rate,
            crate::hub::mod_multiplier(self.mods.hub_mods(hub_mode)),
        );
        self.judge = judge;
        self.score_mode = hub_mode;
        self.lazer.cancel_tiles();
        self.hub = self.hub_params.calculator();
        self.hub.set_mode(hub_mode);
        self.hub_consumed = 0;
        self.hub_last_judgement = None;
        self.meter_history.clear();
        // 判定层重建（advance 内 Processor::new 用新 judge）。
        self.processor = None;
        self.last_now_rel = f32::NEG_INFINITY;
        // Rebuild the results curve from the new scoring mode on the next results frame.
        self.results_curve = None;
        if self.lazer.scene.is_some() {
            self.lazer.completed_at = self.last_judgement_ms();
        }
        Ok(())
    }

    /// Sprites in the last built GPU draw list — HUD/status diagnostic.
    #[cfg(target_arch = "wasm32")]
    pub fn gpu_sprite_count(&self) -> u32 {
        self.gpu_draw_list.len() as u32
    }

    pub fn prepare_gpu(&mut self, frame: SceneFrame) {
        self.lazer.cancel_tiles();
        self.lazer.drawn = false;
        match (self.render_mode, frame) {
            // Until its scene arrives the lazer stage is a blank frame (not
            // a flash of the stable stage).
            (RenderMode::Lazer, SceneFrame::Play(ms)) => self.render_lazer_play_frame(ms, true),
            (RenderMode::Lazer, SceneFrame::Select(ms)) if self.has_lazer_select() => {
                self.render_lazer_select_frame(ms)
            }
            (RenderMode::Lazer, SceneFrame::Results(ms)) if self.lazer_select().is_some_and(|s| s.results.is_some()) => {
                self.render_lazer_results_frame(ms)
            }
            // Results and song select without a lazer spec use the stable path.
            (_, frame) => self.prepare_gpu_stable(frame),
        }
    }

    /// Sets the lazer gameplay scene (its skin and settings resolved by the
    /// native side).
    pub fn set_lazer_scene(&mut self, mut spec: crate::lazer_play::SceneSpec) -> Result<(), String> {
        if spec.stage.columns.len() != self.notes.keys {
            return Err(format!("lazer scene: {} columns for a {}K chart", spec.stage.columns.len(), self.notes.keys));
        }
        let chart = Beatmap::parse(&self.lazer.chart_text).map_err(|e| format!("chart: {e}"))?;
        let new_difficulty = spec.hud.uses_pp() && self.lazer.pp_difficulty.is_none();
        if new_difficulty && self.hub_consumed > 0 {
            // Rebuild the judgement history if a skin adds a PP counter
            // after a frame was already prepared.
            self.last_now_rel = f32::INFINITY;
        }
        if new_difficulty {
            self.lazer.pp_difficulty = Some(crate::lazer_play::difficulty::Difficulty::new(
                &chart, self.lazer.pp_mods.rate,
            ));
        }
        self.lazer.cancel_tiles();
        let assets = self.gpu_skin.load_lazer_assets(&mut spec);
        // Key presses stay in their recorded columns (Mirror and Random
        // move the notes only, as the judge does).
        let mut scene = crate::lazer_play::LazerPlay::new(
            spec,
            assets,
            &chart,
            &self.lazer.chart_text,
            f64::from(self.rate),
            &self.key_events,
            self.hub_params.drain_rate,
        );
        if let Some(brightness) = self.bg_brightness {
            scene.set_bg_brightness(brightness);
        }
        scene.set_surface(self.aspect.canvas());
        self.lazer.scene = Some(scene);
        self.update_lazer_scroll();
        self.lazer.completed_at = self.last_judgement_ms();
        self.apply_play_timing();
        Ok(())
    }

    /// The chart time of the replay's last judgement under the current
    /// judge: lazer's score completes once every judgement is applied.
    fn last_judgement_ms(&self) -> Option<f64> {
        let mut all = Processor::new(self.judge.clone(), self.notes.clone(), self.rate, &self.key_events);
        all.update(f32::MAX / 4.0);
        all.events.iter().map(|e| e.time).reduce(f32::max).map(|t| f64::from(t + self.now_offset_ms))
    }

    /// Folds new judge events into the hold note states.
    fn index_lazer_holds(&mut self) {
        use crate::judge::NoteCell;
        let Some(processor) = self.processor.as_ref() else { return };
        let first = processor.first_note();
        let lazer = &mut self.lazer;
        let judge = &self.judge;
        lazer.current.resize(self.notes.keys, None);
        for ev in &processor.events[lazer.consumed.min(processor.events.len())..] {
            let t = f64::from(ev.time + first);
            let k = ev.column;
            // Scoring follows the replay: the judge's grades, best first.
            if let Some(grade) = judge.judgement_of_event(ev) {
                let result = crate::lazer_play::judgement::LazerResult { time: t, column: k, result: 5 - grade.min(5) };
                let at = lazer.results.partition_point(|r| r.time <= t);
                lazer.results.insert(at, result);
            }
            match ev.inner {
                EventInner::Hold { missed: false, head_time, .. } => {
                    if let Some(head) = row_at(&self.notes, head_time + first, k, NoteCell::HoldHead) {
                        lazer.current[k] = Some(head);
                        lazer.holds.entry((head, k)).or_default().holding_since = Some(t);
                        lazer.intervals.entry((head, k)).or_default().push((t, f64::INFINITY));
                    }
                }
                EventInner::RegrabHold => {
                    if let Some(head) = lazer.current[k] {
                        lazer.holds.entry((head, k)).or_default().holding_since = Some(t);
                        lazer.intervals.entry((head, k)).or_default().push((t, f64::INFINITY));
                    }
                }
                EventInner::DropHold => {
                    if let Some(head) = lazer.current[k] {
                        close_interval(&mut lazer.intervals, (head, k), t);
                        let state = lazer.holds.entry((head, k)).or_default();
                        if state.drop.is_none() && t > f64::from(self.notes.rows[head].time) {
                            state.drop = Some(t);
                        }
                    }
                }
                EventInner::Release { tail_time, missed, .. } => {
                    let head = row_at(&self.notes, tail_time + first, k, NoteCell::HoldTail).and_then(|tail| {
                        (0..=tail).rev().find(|&i| {
                            self.notes.rows[i].cells[k] == NoteCell::HoldHead && self.notes.tail_row[i][k] == tail as i32
                        })
                    });
                    if let Some(head) = head {
                        close_interval(&mut lazer.intervals, (head, k), t);
                        lazer.holds.entry((head, k)).or_default().settle = Some((t, missed));
                        if lazer.current[k] == Some(head) {
                            lazer.current[k] = None;
                        }
                    }
                }
                _ => {}
            }
        }
        lazer.consumed = processor.events.len();
    }

    // Lazer only reads the static layer's size. A dim change affects its
    // background quad, not the stable texture cached for the CPU fallback.
    fn ensure_lazer_static_layer(&mut self) {
        let scale = self.gpu_skin.render_scale();
        let size = self.aspect.canvas().map(|v| (v * scale).round() as u32);
        if !self.renderer.cached_static_layer().is_some_and(|(_, w, h, _)| [w, h] == size) {
            self.select_static_layer();
        }
    }

    /// Both pipelines use the same gameplay commands. The results fade
    /// requests only the player's layers, without the background stack.
    fn collect_lazer_play_frame(&mut self, now_ms: f32, background: bool) -> FrameParams {
        // A final-score query consumes judgements without recording HUD
        // events. The suspended player still needs them during its fade.
        if self.lazer.hud_events.len() < self.hub_consumed {
            self.last_now_rel = f32::INFINITY;
        }
        let rows = self.lazer.scene.as_ref().map_or((0, 0), |scene| scene.visible_rows(&self.notes, f64::from(now_ms)));
        // Keep animating at now_ms, but stop judging at the results push.
        // Otherwise lazer_final rewinds from each fade frame to the push
        // and discards the HUD history we just built.
        let judge_ms = if background { now_ms } else { self.duration_ms() };
        let params = self.advance_rows(judge_ms, Some(rows));
        self.index_lazer_holds();
        let late_window = self.processor.as_ref().map_or(0.0, |p| f64::from(p.late_note_window()));
        let (skip, start, rate) = (self.skip, f64::from(self.play_start_ms), f64::from(self.rate));
        let clock = crate::lazer_play::skip_overlay::PlayClock { start, rate, skip };
        let RenderSession { notes, sets_hidden, sets_held, sets_reheld, sets_missed, lazer, .. } = self;
        let judged = crate::lazer_play::Judged {
            hidden: sets_hidden,
            held: sets_held,
            reheld: sets_reheld,
            missed: sets_missed,
            late_window,
            holds: &lazer.holds,
            intervals: &lazer.intervals,
            results: &lazer.results,
            events: &lazer.hud_events,
            completed: lazer.completed_at,
        };
        lazer.quads.clear();
        lazer.blur_layers.clear();
        #[cfg(any(target_arch = "wasm32", test))]
        {
            lazer.stage = 0..0;
        }
        if let Some(scene) = lazer.scene.as_ref() {
            if background {
                scene.draw_background(
                    &mut lazer.quads, &mut lazer.blur_layers, crate::gpu::SLOT_WHITE, lazer.hud_canvas,
                    f64::from(now_ms), lazer.completed_at, &clock,
                );
            }
            let under = lazer.quads.len();
            scene.draw(
                &mut lazer.quads, crate::gpu::SLOT_WHITE, notes, f64::from(now_ms), &judged,
                self.renderer.lane_overrides(),
            );
            #[cfg(any(target_arch = "wasm32", test))]
            {
                lazer.stage = under..lazer.quads.len();
            }
            let frame = crate::lazer_play::hud::legacy::Frame {
                now: f64::from(now_ms),
                play_start: f64::from(self.play_start_ms),
                first_hit: f64::from(self.first_hit_ms),
                last_hit: f64::from(self.last_hit_ms),
                events: &lazer.hud_events,
                snapshot: params.hub.as_ref(),
                player: &self.player_name,
                judge: &self.judge,
                score_mode: self.score_mode,
                rate: self.rate,
                health_rules: scene.health_rules,
                completed: lazer.completed_at,
                pp_available: lazer.pp_difficulty.as_ref()
                    .is_some_and(|difficulty| !difficulty.timed_attributes().is_empty()),
                clock,
                no_fail: self.mods.has(crate::mods::bits::NO_FAIL),
                breaks: scene.breaks(),
            };
            let (lowest_top, hud_alpha) = scene.draw_hud(&mut lazer.quads, crate::gpu::SLOT_WHITE, lazer.hud_canvas, frame);
            // `ModHidden.AdjustRank` (mania's FadeIn derives from it) and
            // `ModFlashlight.AdjustRank`.
            use crate::mods::bits::{FADE_IN, FLASHLIGHT, HIDDEN};
            let progress = crate::lazer_play::break_overlay::Progress::at(
                params.hub.as_ref(), self.mods.has(HIDDEN | FLASHLIGHT | FADE_IN),
            );
            scene.draw_break(
                &mut lazer.quads, &mut lazer.blur_layers, crate::gpu::SLOT_WHITE, lazer.hud_canvas, f64::from(now_ms), &progress,
            );
            scene.draw_skip(
                &mut lazer.quads, crate::gpu::SLOT_WHITE, lazer.hud_canvas, f64::from(now_ms), &clock, lazer.completed_at,
            );
            // The HUD's mod display; the replay player's own overlay is
            // not drawn, so the render looks like a local play.
            scene.draw_replay(
                &mut lazer.quads, crate::gpu::SLOT_WHITE, lazer.hud_canvas, clock.real(f64::from(now_ms)), lowest_top, hud_alpha,
            );
            // The PlayerLoader under the entering player; without
            // one, song select's fade over the start of gameplay.
            let real = clock.real(f64::from(now_ms));
            #[cfg(any(target_arch = "wasm32", test))]
            let before_loader = lazer.quads.len();
            scene.draw_loader_exit(&mut lazer.quads, crate::gpu::SLOT_WHITE, lazer.hud_canvas, real, under);
            // The loader may insert its own commands before the player.
            #[cfg(any(target_arch = "wasm32", test))]
            if before_loader != lazer.quads.len() {
                lazer.stage = 0..0;
            }
            let loader = scene.spec().select.as_ref().is_some_and(|s| s.loader.is_some());
            if !loader && scene.spec().select.is_some() && (0.0..crate::lazer_play::select::timeline::EXIT_MS).contains(&real) {
                let rate = f64::from(self.rate);
                let t = crate::lazer_play::select::timeline::confirm(rate) + clock.real(f64::from(now_ms));
                scene.draw_select(&mut lazer.quads, &mut lazer.blur_layers, crate::gpu::SLOT_WHITE, lazer.hud_canvas,
                    &lazer.select_actions, &mut lazer.select_cache, t, rate);
            }
        }
        params
    }

    fn render_lazer_play_frame(&mut self, now_ms: f32, background: bool) {
        self.collect_lazer_play_frame(now_ms, background);
        self.lazer.drawn = true;
        // One opaque black sprite under the quads; the static layer only
        // has to exist for the frame (gpuDraw sizes the surface by it).
        self.gpu_draw_list.clear();
        self.gpu_draw_list.push(crate::gpu::Sprite {
            tex: crate::gpu::SLOT_WHITE,
            tint: [0.0, 0.0, 0.0, 1.0],
            dst: [0.0, 0.0, self.aspect.width() as f32, 1080.0],
            uv: [0.0, 0.0, 1.0, 1.0],
            angle: 0.0,
            mode: crate::gpu::SpriteBlend::Normal,
        });
        self.ensure_lazer_static_layer();
    }

    /// lazer's song select; `now_ms` runs up to 0 at play start.
    fn render_lazer_select_frame(&mut self, now_ms: f32) {
        let rate = f64::from(self.rate);
        let t = crate::lazer_play::select::timeline::real(f64::from(now_ms) + f64::from(self.intro_ms()), rate);
        let lazer = &mut self.lazer;
        lazer.quads.clear();
        lazer.blur_layers.clear();
        if let Some(scene) = lazer.scene.as_ref() {
            scene.draw_select(&mut lazer.quads, &mut lazer.blur_layers, crate::gpu::SLOT_WHITE, lazer.hud_canvas,
                &lazer.select_actions, &mut lazer.select_cache, t, rate);
        }
        lazer.drawn = true;
        self.gpu_draw_list.clear();
        self.gpu_draw_list.push(crate::gpu::Sprite {
            tex: crate::gpu::SLOT_WHITE,
            tint: [0.0, 0.0, 0.0, 1.0],
            dst: [0.0, 0.0, self.aspect.width() as f32, 1080.0],
            uv: [0.0, 0.0, 1.0, 1.0],
            angle: 0.0,
            mode: crate::gpu::SpriteBlend::Normal,
        });
        self.ensure_lazer_static_layer();
    }

    /// lazer's results screen; `ms` is chart ms since the push.
    fn render_lazer_results_frame(&mut self, ms: f32) {
        let rate = f64::from(self.rate);
        let r = f64::from(ms) / rate;
        let play_end = f64::from(self.duration_ms());
        // `Player.OnSuspending` → `fadeOut`: the suspended player fades out
        // over 250 ms under the results screen, its clock running on.
        let fade = crate::lazer_play::select::results::PLAYER_FADE_OUT;
        let player = if r < fade {
            self.render_lazer_play_frame((play_end + r * rate) as f32, false);
            let alpha = 1.0 - (r / fade) as f32;
            std::mem::take(&mut self.lazer.quads).into_iter().map(|mut q| {
                q.colours.iter_mut().for_each(|c| c[3] *= alpha);
                if let Some(mask) = &mut q.mask {
                    mask.border_colour[3] *= alpha;
                }
                q
            }).collect()
        } else {
            self.lazer.blur_layers.clear();
            Vec::new()
        };
        let fin = self.lazer_final();
        // The toolbar's clock runs on through song select, the loader and
        // the played video; the track plays on from the play's end.
        let clock = crate::lazer_play::skip_overlay::PlayClock { start: f64::from(self.play_start_ms), rate, skip: self.skip };
        let toolbar = crate::lazer_play::select::timeline::real(f64::from(self.intro_ms()), rate) + clock.real(play_end) + r;
        let preview = self.lazer_select().map_or(0.0, |s| s.preview_ms);
        let beat = (play_end + r * rate - preview) / rate;
        let lazer = &mut self.lazer;
        lazer.quads.clear();
        if let Some(scene) = lazer.scene.as_ref() {
            scene.draw_results(
                &mut lazer.quads, &mut lazer.blur_layers, crate::gpu::SLOT_WHITE, lazer.hud_canvas, &fin, r, toolbar, beat, player,
            );
        }
        lazer.drawn = true;
        self.gpu_draw_list.clear();
        self.gpu_draw_list.push(crate::gpu::Sprite {
            tex: crate::gpu::SLOT_WHITE,
            tint: [0.0, 0.0, 0.0, 1.0],
            dst: [0.0, 0.0, self.aspect.width() as f32, 1080.0],
            uv: [0.0, 0.0, 1.0, 1.0],
            angle: 0.0,
            mode: crate::gpu::SpriteBlend::Normal,
        });
        self.ensure_lazer_static_layer();
    }

    fn prepare_gpu_stable(&mut self, frame: SceneFrame) {
        match frame {
            SceneFrame::Select(ms) => self.render_select_frame(ms),
            SceneFrame::Play(ms) => {
                self.render_play_frame(ms);
                if let Some(countdown) = self.opening.countdown {
                    countdown.draw(&mut self.gpu_draw_list, &self.gpu_skin, ms, self.aspect.width() as f32);
                }
                let (now, start, rate) = (f64::from(ms), f64::from(self.play_start_ms), f64::from(self.rate));
                if let Some(skip) = self.skip {
                    skip.draw_button(&mut self.gpu_draw_list, &self.gpu_skin, now, start, rate, self.aspect.width() as f32);
                }
                self.draw_scoreboard(ms);
                self.blend_select_exit(ms);
                if let Some(skip) = self.skip {
                    skip.draw_flash(&mut self.gpu_draw_list, now, start, rate, self.aspect.width() as f32);
                }
            }
            SceneFrame::Results(ms) => self.render_results_frame(ms),
        }
    }

    pub fn gpu_frame(&self) -> Result<crate::gpu::pipeline::GpuFrame<'_>, String> {
        if self.gpu_draw_list.is_empty() {
            return Err(format!("gpu: empty draw list at tier {}", self.gpu_tier));
        }
        let static_layer = self.renderer.cached_static_layer()
            .ok_or("gpu: static layer missing (prepare first)")?;
        Ok(crate::gpu::pipeline::GpuFrame {
            skin: &self.gpu_skin,
            sprites: &self.gpu_draw_list,
            quads: if self.lazer.drawn { &self.lazer.quads } else { &[] },
            blur_layers: if self.lazer.drawn { &self.lazer.blur_layers } else { &[] },
            static_layer,
            tier: self.gpu_tier,
        })
    }

    /// Current rendered state for native/WebView fixture comparisons.
    pub fn render_state(&self) -> serde_json::Value {
        let snapshot = self.hub.snapshot();
        let judgements: Vec<_> = self.processor.iter().flat_map(|p| &p.events)
            .filter_map(|ev| {
                self.judge.judgement_of_event(ev)
                    .map(|grade| (ev.time, ev.column, grade))
            })
            .collect();
        serde_json::json!({
            "score": snapshot.score.round() as i64,
            "accuracy": snapshot.acc,
            "combo": snapshot.combo,
            "max_combo": snapshot.max_combo,
            "counts": snapshot.counts,
            "last_judgement": self.hub_last_judgement,
            "board_index": self.board_index,
            "board_changes": self.board_changes,
            "judgements": judgements,
            "full_combo": self.full_combo,
            "silver": self.silver_grade,
            "play_start_ms": self.play_start_ms,
            "skip": self.skip.map(|skip| serde_json::json!({ "target": skip.target_ms, "jump": skip.jump })),
        })
    }

    pub fn rate(&self) -> f32 { self.rate }

    /// The lazer scene's gameplay samples: what each hit and
    /// press plays, and Nightcore's beat, with lazer's mixer gains
    /// relative to the music. Empty outside lazer mode.
    pub fn gameplay_audio(&self) -> crate::lazer_play::samples::GameplayAudio {
        use crate::lazer_play::samples::{
            balance_gains, chart_samples, hit_cues, nightcore_cues, plays_hats, AudioCue, GameplayAudio, Settled,
        };
        if self.render_mode == RenderMode::Stable {
            return self.stable_nightcore_audio();
        }
        let Some(scene) = self.lazer.scene.as_ref().filter(|_| self.render_mode == RenderMode::Lazer) else {
            return GameplayAudio::default();
        };
        let spec = scene.spec();
        let Ok(chart) = Beatmap::parse(&self.lazer.chart_text) else { return GameplayAudio::default() };
        let objects = chart_samples(&chart, &self.lazer.chart_text, &self.columns);
        let sounds: std::collections::HashMap<_, _> = spec.sounds.hit.iter().cloned().collect();

        // How the judge settled each object, and which presses judged.
        let keys = self.notes.keys;
        let mut all = Processor::new(self.judge.clone(), self.notes.clone(), self.rate, &self.key_events);
        all.update(f32::MAX / 4.0);
        let first = f64::from(all.first_note());
        let mut settled = vec![Settled::default(); objects.len()];
        let mut judged = vec![Vec::new(); keys];
        let locate = |column: usize, time: f64, hold: bool, end: bool| {
            objects.iter().position(|o| {
                o.column == column && o.hold == hold && ((if end { o.end } else { o.start }) - time).abs() < 1.0
            })
        };
        for ev in &all.events {
            let t = f64::from(ev.time) + first;
            match ev.inner {
                EventInner::Hit { missed, note_time, .. } => {
                    judged[ev.column].push(t);
                    if let Some(i) = locate(ev.column, f64::from(note_time) + first, false, false) {
                        settled[i].judged_at = Some(t);
                        if !missed {
                            settled[i].hit_at = Some(t);
                        }
                    }
                }
                EventInner::Hold { missed, head_time, .. } => {
                    judged[ev.column].push(t);
                    if let Some(i) = locate(ev.column, f64::from(head_time) + first, true, false) {
                        if !missed {
                            settled[i].hit_at = Some(t);
                        }
                    }
                }
                EventInner::Release { tail_time, .. } => {
                    if let Some(i) = locate(ev.column, f64::from(tail_time) + first, true, true) {
                        settled[i].judged_at = Some(t);
                    }
                }
                _ => {}
            }
        }
        let mut presses = vec![Vec::new(); keys];
        let mut last = 0u16;
        for &(t, mask) in &self.key_events {
            for (k, column) in presses.iter_mut().enumerate() {
                if (mask >> k) & 1 == 1 && (last >> k) & 1 == 0 {
                    column.push(t as f64);
                }
            }
            last = mask;
        }
        let settings = &spec.settings;
        let hits = hit_cues(
            &objects, &settled, &presses, &judged, f64::from(self.judge.miss_window()),
            settings.positional_hitsounds_level, &|key| sounds.get(key).copied(),
        );
        let gain = settings.hitsound_gain();
        let mut cues: Vec<AudioCue> = hits.into_iter().map(|c| AudioCue {
            time: c.time, sound: c.sound, gain: balance_gains(c.balance).map(|g| (g * c.volume * gain) as f32), rate: 1.0,
        }).collect();
        if self.lazer_rate_mod().is_some_and(|m| m.acronym == "NC") {
            let points = crate::lazer_play::timing::ControlPoints::from_chart(&chart);
            let jump = self.skip.and_then(|skip| skip.jump);
            let beats = nightcore_cues(
                &points, plays_hats(&self.lazer.chart_text), f64::from(self.play_start_ms), f64::from(self.duration_ms()), jump,
            );
            cues.extend(beats.into_iter().filter_map(|(time, sample)| Some(AudioCue {
                time, sound: spec.sounds.nightcore[sample as usize]?, gain: [gain as f32; 2], rate: 1.0,
            })));
        }
        cues.sort_by(|a, b| a.time.total_cmp(&b.time));
        GameplayAudio { sounds: spec.sounds.files.clone(), cues }
    }

    /// Nightcore's beat in the stable style: the skin's `nightcore-*`
    /// sounds (`sounds` holds skin sample names; a skin without them is
    /// silent — stable's own fallback samples are not shipped). The beat
    /// pattern is lazer's `NightcoreBeatContainer` (lazer source
    /// `osu.Game/Rulesets/Mods/ModNightcore.cs`), an approximation of
    /// stable's that has not been checked against it.
    fn stable_nightcore_audio(&self) -> crate::lazer_play::samples::GameplayAudio {
        use crate::lazer_play::samples::{nightcore_cues, plays_hats, AudioCue, GameplayAudio};
        if self.stable_pitch_mod() != Some("NC") {
            return GameplayAudio::default();
        }
        let Ok(chart) = Beatmap::parse(&self.lazer.chart_text) else { return GameplayAudio::default() };
        let points = crate::lazer_play::timing::ControlPoints::from_chart(&chart);
        let jump = self.skip.and_then(|skip| skip.jump);
        let beats = nightcore_cues(
            &points, plays_hats(&self.lazer.chart_text), f64::from(self.play_start_ms), f64::from(self.duration_ms()), jump,
        );
        GameplayAudio {
            sounds: STABLE_NIGHTCORE_SOUNDS.map(String::from).to_vec(),
            cues: beats.into_iter()
                .map(|(time, sample)| AudioCue { time, sound: sample as usize, gain: [1.0; 2], rate: 1.0 })
                .collect(),
        }
    }

    /// lazer's UI samples on the chart clock: song select's from
    /// its opening, the results screen's from the push. Judges the whole
    /// replay for the results' rank.
    pub fn ui_audio(&mut self) -> Vec<crate::lazer_play::samples::AudioCue> {
        use crate::lazer_play::{samples::{balance_gains, AudioCue}, select::{sounds, timeline}};
        let Some(select) = self.lazer_select() else { return Vec::new() };
        let rate = f64::from(self.rate);
        let gain = self.lazer.scene.as_ref().map_or(1.0, |scene| scene.spec().settings.effect_gain());
        let to_chart = |base: f64, c: sounds::UiCue| AudioCue {
            time: base + c.time * rate,
            sound: c.sound,
            gain: balance_gains(c.balance).map(|g| (g * c.volume * gain) as f32),
            rate: c.rate as f32,
        };
        let opening = f64::from(self.play_start_ms) - f64::from(self.intro_ms());
        let changes = timeline::changes(&select.carousel, &self.lazer.select_actions, rate);
        let size = crate::lazer_play::hud::HudViewport::new(self.lazer.hud_canvas).size;
        let mut cues: Vec<AudioCue> = sounds::select_cues(select, &select.sounds, &changes, timeline::confirm(rate), size)
            .into_iter().map(|c| to_chart(opening, c)).collect();
        if let Some(push) = self.lazer_results_push() {
            let (sounds, update_hz) = (select.sounds.clone(), select.carousel.update_hz);
            let (layout, has_mods) = select.results.as_ref().map(|r| (r.layout, !r.mods.is_empty())).unwrap_or_default();
            let silver = self.mods.has(crate::mods::bits::HIDDEN | crate::mods::bits::FLASHLIGHT | crate::mods::bits::FADE_IN);
            let fin = self.lazer_final();
            cues.extend(sounds::results_cues(&sounds, &fin, silver, update_hz, layout, has_mods)
                .into_iter().map(|c| to_chart(f64::from(push), c)));
        }
        cues.sort_by(|a, b| a.time.total_cmp(&b.time));
        cues
    }

    /// The replay's final score for lazer's results screen, judged to the
    /// end of the play.
    fn lazer_final(&mut self) -> crate::lazer_play::select::results::Final {
        use crate::mods::bits::{FADE_IN, FLASHLIGHT, HIDDEN};
        let end = self.duration_ms();
        if self.processor.is_none() || self.last_now_rel != end - self.now_offset_ms {
            self.advance(end);
        }
        let snap = self.hub.snapshot();
        let rank = crate::lazer_play::break_overlay::rank(snap.acc, &snap.counts, self.mods.has(HIDDEN | FLASHLIGHT | FADE_IN));
        let stars = self.lazer_select().and_then(|s| s.results.as_ref()).map_or(0.0, |r| r.stars);
        crate::lazer_play::select::results::Final {
            score: snap.score.round() as i64,
            accuracy: snap.acc,
            max_combo: snap.max_combo.max(0) as u32,
            counts: snap.counts,
            rank,
            pp: Some(self.lazer.pp_mods.final_performance(stars, snap.counts)),
        }
    }

    /// The gain of lazer's UI samples (the skip's confirm) relative to the
    /// music; 1 outside lazer mode.
    pub fn lazer_effect_gain(&self) -> f64 {
        self.lazer.scene.as_ref()
            .filter(|_| self.render_mode == RenderMode::Lazer)
            .map_or(1.0, |scene| scene.spec().settings.effect_gain())
    }

    /// NC or DC in the stable style.
    fn stable_pitch_mod(&self) -> Option<&'static str> {
        self.rate_mod.map(|m| m.acronym)
            .filter(|a| self.render_mode == RenderMode::Stable && matches!(*a, "NC" | "DC"))
    }

    /// The rate mod of a replay played in lazer's style, `None` otherwise.
    pub fn lazer_rate_mod(&self) -> Option<crate::osr::RateMod> {
        self.rate_mod.filter(|_| self.render_mode == RenderMode::Lazer)
    }

    /// The part of the music's speed played by resampling (pitch follows).
    /// Lazer source: osu.Game/Rulesets/Mods/{RateAdjustModHelper,
    /// ModNightcore,ModDaycore}.cs: "adjust pitch" moves DT/HT's speed
    /// from tempo to frequency; NC and DC take the default speed as
    /// frequency and the rest as tempo. Stable style stretches only,
    /// except NC/DC — osu wiki: Nightcore is DT with a higher pitch,
    /// Daycore HT with a lower one — whose whole rate resamples.
    pub fn music_frequency(&self) -> f64 {
        if self.render_mode == RenderMode::Stable {
            return if self.stable_pitch_mod().is_some() { f64::from(self.rate) } else { 1.0 };
        }
        match self.lazer_rate_mod() {
            Some(m) if matches!(m.acronym, "NC") => 1.5,
            Some(m) if matches!(m.acronym, "DC") => 0.75,
            Some(m) if m.adjust_pitch => m.speed,
            _ => 1.0,
        }
    }
    #[cfg(target_arch = "wasm32")]
    pub fn set_scroll_playback_rate(&mut self, rate: f32) {
        if rate.is_finite() && rate > 0.0 {
            self.scroll_playback_rate = rate;
            self.update_lazer_scroll();
        }
    }
    pub fn key_count(&self) -> usize { self.notes.keys }
    #[cfg(target_arch = "wasm32")]
    pub fn default_scroll_setting(&self) -> f64 {
        self.lazer.scene.as_ref().filter(|_| self.render_mode == RenderMode::Lazer)
            .map_or(f64::from(self.stable_scroll_setting), |scene| scene.spec().settings.scroll_speed)
    }

    pub fn set_scroll_setting(&mut self, setting: Option<f64>) -> Result<(), String> {
        if setting.is_some_and(|value| !(1.0..=40.0).contains(&value)) {
            return Err("scroll setting must be between 1 and 40".into());
        }
        self.scroll_override = setting;
        let stable_setting = stable_scroll_setting(setting, self.stable_scroll_setting);
        self.scroll_px_per_ms = chart_scroll_speed_px_per_ms(stable_setting, self.rate);
        self.update_lazer_scroll();
        Ok(())
    }

    fn update_lazer_scroll(&mut self) {
        self.lazer.cancel_tiles();
        if let Some(scene) = &mut self.lazer.scene {
            scene.set_scroll_setting(self.scroll_override, self.scroll_playback_rate);
        }
    }

    pub fn set_scroll_speed(&mut self, scroll_px_per_ms: f32) -> Result<(), String> {
        if !scroll_px_per_ms.is_finite() || scroll_px_per_ms <= 0.0 {
            return Err("scroll speed must be finite and positive".into());
        }
        self.scroll_px_per_ms = scroll_px_per_ms;
        Ok(())
    }
    pub fn first_hit_ms(&self) -> f32 { self.first_hit_ms }
    pub fn last_hit_ms(&self) -> f32 { self.last_hit_ms }
    pub fn play_start_ms(&self) -> f32 { self.play_start_ms }
    /// The play segment's end: lazer's push to its results screen, else
    /// stable's window (the notes gone, capped by the song).
    pub fn duration_ms(&self) -> f32 { self.lazer_results_push().unwrap_or(self.duration_ms) }
    pub fn missing(&self) -> &[String] { &self.missing }
}

/// Skin sample names of `NightcoreSample`, in its order.
const STABLE_NIGHTCORE_SOUNDS: [&str; 4] = ["nightcore-hat", "nightcore-clap", "nightcore-kick", "nightcore-finish"];

/// 结算场景资产装配（两构造器共用）：BG 进动态纹理槽，标题块三行
/// 用系统字体（native 侧经字节图注入，见 lib.rs）栅格化为动态纹理。
/// 缺字体/缺 BG → 对应元素缺席（与皮肤缺元素同一降级策略）。
fn setup_scene_assets(
    gpu_skin: &mut crate::gpu::GpuSkin,
    images: &HashMap<String, Vec<u8>>,
    artist: &str,
    title: &str,
    version: &str,
    creator: &str,
    player: &str,
    date_text: &str,
    od: f32,
    hp: f32,
    keys: usize,
    taps: usize,
    holds: usize,
    length_ms: f32,
    bpm_text: &str,
) -> Option<crate::text::SceneFont> {
    if let Some(bytes) = images.get("__bg__.png") {
        if let Some(pm) = crate::render::decode_pixmap_bytes(bytes) {
            gpu_skin.add_dynamic("__bg__", pm);
        }
    }
    // 选曲缩略图与头像（native 预裁切缩放，键名见 songselect_data）。
    for (name, bytes) in images {
        let Some(stem) = name.strip_suffix(".png") else { continue };
        if stem.starts_with("__ss_thumb") || stem == "__ss_avatar__" {
            if let Some(pm) = crate::render::decode_pixmap_bytes(bytes) {
                gpu_skin.add_dynamic(stem, pm);
            }
        }
    }
    add_select_art(gpu_skin);
    let font = crate::text::SceneFont::from_images(images)?;
    // 结算标题三行（stable 实机行为）：22 / 16 / 16 号，无投影。
    let lines = [
        format!("{artist} - {title} [{version}]"),
        format!("Beatmap by {creator}"),
        format!("Played by {player} on {date_text}."),
    ];
    for (i, text) in lines.iter().enumerate() {
        let style = crate::text::TextStyle::new(crate::gpu::results_draw::c::TITLE_SIZES[i]);
        add_text(gpu_skin, &font, &format!("__res_title{i}"), text, &style);
    }
    // 选曲信息栏前四行（stable zh-CHS 版式：全角冒号、字段间全角空格；
    // BPM 区间与主 BPM、长度取末物件时刻、千分位）。
    // 长度 = 末物件时刻（与 stable 的 total length 一致，抽查谱面吻合；
    // 含 3s 尾垫或首物件偏移都会多算）。
    let length_s = (length_ms.max(0.0) / 1000.0) as u64;
    let minutes = length_s / 60;
    let seconds = length_s % 60;
    let info = [
        format!("{artist} - {title} [{version}]"),
        format!("作者：{creator}"),
        format!(
            "长度：{minutes:02}:{seconds:02}\u{3000}BPM：{bpm_text}\u{3000}物件数：{}",
            group_digits(taps + holds)
        ),
        format!(
            "圈数：{}\u{3000}滑条数：{}\u{3000}转盘数：0",
            group_digits(taps),
            group_digits(holds)
        ),
    ];
    use crate::gpu::songselect_draw::c::INFO_STYLES;
    for (i, text) in info.iter().enumerate() {
        add_text(gpu_skin, &font, &format!("__ss_info{i}"), text, &INFO_STYLES[i]);
    }
    Some(font)
}

/// Uninherited timing points as (time, beat length), in chart order.
fn red_lines(chart: &Beatmap) -> Vec<(f64, f64)> {
    chart.timing_points.iter().filter_map(|tp| match tp {
        crate::osu::TimingPoint::Uninherited { time_ms, beat_length, .. } => Some((*time_ms, *beat_length)),
        _ => None,
    }).collect()
}

/// Beat length and in-beat phase (0..1) at song time `ms`: the last red
/// line at or before it, else the first one.
fn beat_at(red_lines: &[(f64, f64)], ms: f64) -> Option<(f64, f64)> {
    let &(start, beat) = red_lines.iter().rev().find(|(t, _)| *t <= ms).or_else(|| red_lines.first())?;
    (beat.is_finite() && beat > 0.0).then(|| (beat, (ms - start).rem_euclid(beat) / beat))
}

/// en-US 千分位（stable 榜单数字统一用 en-US 格式）。
pub(crate) fn group_thousands(value: i64) -> String {
    let digits = value.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if value < 0 { format!("-{out}") } else { out }
}

/// stable-laid-out text texture (`SceneFont::stable_text`, 1080p canvas).
fn add_text(
    gpu_skin: &mut crate::gpu::GpuSkin,
    font: &crate::text::SceneFont,
    name: &str,
    text: &str,
    style: &crate::text::TextStyle,
) {
    if let Some(image) = font.stable_text(text, style, 1080.0, gpu_skin.render_scale()) {
        gpu_skin.add_raster(name, (image.w, image.h), image.rgba);
    }
}

/// 选曲场景的基线锚文字纹理（`SceneFont::rasterize_line`；字号为 x768
/// 单位，画布恒 1080p）。
fn add_scene_line(
    gpu_skin: &mut crate::gpu::GpuSkin,
    font: &crate::text::SceneFont,
    name: &str,
    text: &str,
    size: f32,
    bold: bool,
) {
    const K: f32 = 1080.0 / 768.0;
    if let Some((w, h, rgba)) = font.rasterize_line(text, size * K, bold, gpu_skin.render_scale()) {
        gpu_skin.add_raster(name, (w, h), rgba);
    }
}

/// 选曲场景里 stable 用客户端内置图画的部件（程序化近似，见
/// gpu::songselect_art）：按输出像素尺寸（1080p × render scale）生成一次。
fn add_select_art(gpu_skin: &mut crate::gpu::GpuSkin) {
    use crate::gpu::{songselect_art as art, songselect_draw::{art as name, c}};
    let scale = gpu_skin.render_scale();
    let k = 1080.0 / 768.0 * scale;
    let px = |v: f32| (v * k).round().max(1.0) as u32;
    let (_, _, w, h) = c::LB_HEAD;
    let (_, _, gw, gh) = c::DROP_GROUP;
    let (_, _, sw, sh) = c::DROP_SORT;
    let (cw, ch, _) = c::CHEVRON;
    let (_, _, rw, rh) = c::RANKED_ICON;
    let (_, _, nw, nh) = c::LB_EMPTY;
    let (_, _, tw, th) = c::TROPHY;
    let (_, _, iw, ih) = c::ICON;
    let (_, _, aw, ah) = c::AVATAR;
    let (_, _, arrow_d) = c::LB_ARROW;
    let border = c::DROP_BORDER * k;
    let radius = c::DROP_RADIUS * k;
    for (key, pm) in [
        (name::DROP_LB, art::dropdown(px(w), px(h), c::LB_HEAD_COLOUR, border, radius)),
        (name::DROP_GROUP, art::dropdown(px(gw), px(gh), c::GROUP_COLOUR, border, radius)),
        (name::DROP_SORT, art::dropdown(px(sw), px(sh), c::SORT_COLOUR, border, radius)),
        (name::CHEVRON, art::chevron(px(cw), px(ch))),
        (name::RANKED, art::ranked(px(rw), px(rh), c::RANKED_COLOUR)),
        (name::NORECORDS, art::norecords_box(px(nw), px(nh), c::LB_EMPTY_BORDER * k)),
        (name::TROPHY, art::trophy(px(tw), px(th))),
        (name::PIANO, art::piano(px(iw), px(ih))),
        (name::AVATAR, art::avatar(px(aw), px(ah))),
        // Text-style shadow offset: 1 px at 1080p for an 18 pt icon.
        (name::NEW_SCORE, art::new_score_arrow(px(arrow_d + 2.0 * c::LB_ARROW_MARGIN), c::LB_ARROW_MARGIN * k, scale)),
    ] {
        if let Some(pm) = pm {
            gpu_skin.add_dynamic(key, pm);
        }
    }
}

/// Song-select info line 5 (stable 实机行为): `0.##` numbers, a small
/// triangle after OD and HP under DT/HT, stars cut (not rounded) to two
/// decimals. Unknown stars (chart not in osu!.db, or a lazer custom speed)
/// show a dash without the ★.
fn info_stats_text(keys: usize, od: f64, hp: f64, rate: f32, stars: Option<f64>) -> String {
    let num = |v: f64| format!("{}", (v * 100.0).round_ties_even() / 100.0);
    let arrow = if rate > 1.0 { "▴" } else if rate < 1.0 { "▾" } else { "" };
    let stars = stars.map_or("—".to_string(), |v| format!("{}★", (v * 100.0).floor() / 100.0));
    format!("Keys:{keys} OD:{}{arrow} HP:{}{arrow} Star Rating: {stars}", num(od), num(hp))
}

/// 选曲信息栏 BPM 段（stable 版式）："min-max (主)"，单 BPM 时只显示主值。
/// Rounded first, then scaled by the rate (stable 实机行为): the range test
/// uses the unscaled values, so 102–103 under HT reads "77-77 (77)".
/// 取整用显式 `f32::round`（half away from zero）——`{:.0}` 的平局取偶会
/// 把 170.5 打成 "170"，stable 显示 171。
fn bpm_display_text(chart: &crate::osu::Beatmap, end_ms: f32, fallback: f32, rate: f32) -> String {
    let at_rate = |bpm: f32| (bpm.round() * rate).round();
    match crate::osu::bpm_summary(chart, f64::from(end_ms)) {
        // 区间判据用**取整后**的值：170.5 与 171.0 显示上同为 171，不该
        // 拼成 "171-171 (171)"。
        Some((min, max, main)) if min.round() != max.round() => {
            format!("{}-{} ({})", at_rate(min), at_rate(max), at_rate(main))
        }
        Some((_, _, main)) => format!("{}", at_rate(main)),
        None => format!("{}", at_rate(fallback)),
    }
}

/// 千分位分组（选曲信息栏物件计数 = stable "8,854" 版式）。
fn group_digits(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// 物件普查（tap/LN 计数；meta() 与选曲信息栏共用口径）。
pub(crate) fn note_census(notes: &crate::judge::NoteData) -> (usize, usize) {
    let mut taps = 0usize;
    let mut holds = 0usize;
    for row in &notes.rows {
        for cell in &row.cells {
            match cell {
                crate::judge::NoteCell::Normal => taps += 1,
                crate::judge::NoteCell::HoldHead => holds += 1,
                _ => {}
            }
        }
    }
    (taps, holds)
}

/// The scroll speed setting stable draws with. stable's setting is a whole
/// number, so a chosen one (typed, or carried over from lazer's 0.1 steps)
/// is rounded the way the speed panel shows it; the one recovered from the
/// replay is kept as recovered. lazer reads the chosen one unrounded.
fn stable_scroll_setting(chosen: Option<f64>, from_replay: f32) -> f32 {
    chosen.map_or(from_replay, |value| value.round() as f32)
}


#[cfg(test)]
fn replay_session() -> RenderSession {
    replay_session_with_images(HashMap::new())
}

#[cfg(test)]
fn replay_session_with_images(images: HashMap<String, Vec<u8>>) -> RenderSession {
    let replay = include_bytes!(
        "../tests/fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr"
    );
    let chart = include_str!("../tests/fixtures/Cardboard Box - He He He (DannyPX) [SPEEEDDD!!!].osu");
    RenderSession::from_replay(replay, chart, images, "").unwrap()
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
fn cpu_light_bands_preserve_replay_pixels_and_judgements() {
    let session = || replay_session_with_images(HashMap::from([
        ("lightingN@2x.png".into(), include_bytes!("../assets/default-skin/lightingN@2x.png").to_vec()),
        ("lightingL-0@2x.png".into(), include_bytes!("../assets/default-skin/lightingL-0@2x.png").to_vec()),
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
            &reference.sets_hidden,
            &reference.sets_held,
            &reference.sets_reheld,
            &reference.sets_dropped,
            &reference.sets_missed,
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
        ("lightingN@2x.png".into(), include_bytes!("../assets/default-skin/lightingN@2x.png").to_vec()),
        ("lightingL-0@2x.png".into(), include_bytes!("../assets/default-skin/lightingL-0@2x.png").to_vec()),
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
        assert_eq!(s.lazer.hud_events.len(), s.hub_consumed);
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
    // A score query advances to the same boundary without sampling the HUD.
    s.lazer_final();
    assert!(s.lazer.hud_events.len() < s.hub_consumed);
    check(&mut s, end, 1000.0);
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
            seek.ui_audio();
            assert!(seek.lazer.hud_events.len() < seek.hub_consumed);
            let mut storage = None;
            for real in [if partial { 200.0 } else { 0.0 }, 220.0, 240.0, 0.0] {
                let ms = real * seek.rate;
                forward.prepare_gpu(SceneFrame::Results(ms));
                seek.prepare_gpu(SceneFrame::Results(ms));
                assert_eq!(seek.lazer.hud_events.len(), seek.hub_consumed, "{mode} at {real}");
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
        assert!(switched.hub_consumed > 0);
        let storage = switched.processor.as_ref().unwrap().events.as_ptr();
        switched.frame_prepare(15_000.0);
        switched.prepare_gpu(SceneFrame::Play(15_000.0));
        assert_eq!(switched.processor.as_ref().unwrap().events.as_ptr(), storage);

        // Resume at the CPU time, then after a CPU rewind and a forward step.
        for (cpu, resume) in [(45_000.0, 45_000.0), (20_000.0, 25_000.0)] {
            switched.frame_prepare(cpu);
            assert_eq!(switched.lazer.hud_events.len(), switched.hub_consumed);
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
            assert_eq!(seek.hub.curve, forward.hub.curve);
            assert_eq!(actual.pressed, expected.pressed);
            assert_eq!(actual.hit_elapsed_ms, expected.hit_elapsed_ms);
            assert_eq!(actual.light_fx.since_hold_start_ms, expected.light_fx.since_hold_start_ms);
            assert_eq!(actual.light_fx.since_hold_release_ms, expected.light_fx.since_hold_release_ms);
            assert_eq!(actual.light_fx.since_key_release_ms, expected.light_fx.since_key_release_ms);
            assert_eq!(seek.sets_hidden, forward.sets_hidden);
            assert_eq!(seek.sets_held, forward.sets_held);
            assert_eq!(seek.sets_reheld, forward.sets_reheld);
            assert_eq!(seek.sets_dropped, forward.sets_dropped);
            assert_eq!(seek.sets_missed, forward.sets_missed);
        }
    }
}

#[cfg(test)]
mod skin_loading_tests {
    use super::{RenderSession, SceneFrame};
    use crate::skin::ElementKind::*;

    fn session(first: i32, countdown: i32) -> RenderSession {
        let (_, chart) = crate::intro::tests::chart(first, countdown);
        let png = tiny_skia::Pixmap::new(8, 8).unwrap().encode_png().unwrap();
        let images = [
            "play-skip-0", "play-skip-1", "ready", "go-0", "go-1",
            "ranking-ss@2x", "ranking-xh", "ranking-s", "ranking-x-small",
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
    fn direct_results_seek_loads_each_grade_once_and_keeps_small_badges() {
        let mut s = session(1000, 0);
        let normal = RankingGrade { grade: 0, silver: false };
        let silver = RankingGrade { grade: 0, silver: true };
        assert!(s.gpu_skin.meta(&RankingGradeSmall { grade: 0 }).unwrap().decoded);
        let before = s.gpu_skin.uploads().len();
        for (use_silver, kind, extra) in [(false, &normal, 1), (true, &silver, 2), (false, &normal, 2)] {
            s.silver_grade = use_silver;
            s.prepare_gpu(SceneFrame::Results(4600.0));
            let meta = s.gpu_skin.meta(kind).unwrap();
            assert!(meta.decoded);
            assert_eq!(meta.is2x, !use_silver);
            assert!(s.gpu_draw_list.iter().any(|sprite| sprite.tex == meta.slot));
            assert_eq!(s.gpu_skin.uploads().len(), before + extra);
            s.prepare_gpu(SceneFrame::Play(0.0));
        }
        assert!(!s.gpu_skin.meta(&RankingGrade { grade: 1, silver: false }).is_some_and(|m| m.decoded));
    }
}

#[cfg(test)]
mod render_mode_tests {
    use super::RenderMode;

    #[test]
    fn parses_the_config_and_cli_values() {
        assert_eq!(RenderMode::parse("stable"), Ok(RenderMode::Stable));
        assert_eq!(RenderMode::parse("lazer"), Ok(RenderMode::Lazer));
        assert!(RenderMode::parse("Lazer").is_err());
        assert_eq!(RenderMode::default(), RenderMode::Stable);
    }

    #[test]
    fn stable_rounds_a_chosen_scroll_setting_only() {
        use super::stable_scroll_setting;
        assert_eq!(stable_scroll_setting(Some(32.1), 20.0), 32.0);
        assert_eq!(stable_scroll_setting(Some(32.5), 20.0), 33.0);
        assert_eq!(stable_scroll_setting(Some(32.0), 20.0), 32.0);
        assert_eq!(stable_scroll_setting(None, 22.7), 22.7);
    }
}

#[cfg(test)]
mod info_text_tests {
    use super::{bpm_display_text, info_stats_text};
    use crate::mods::{bits, ReplayMods};

    #[test]
    fn stats_line_follows_the_mods() {
        // OD 8, HP 8, 8.47 stars under DT: the stable client's own line.
        assert_eq!(info_stats_text(4, 8.0, 8.0, 1.5, Some(8.478)), "Keys:4 OD:8▴ HP:8▴ Star Rating: 8.47★");
        assert_eq!(info_stats_text(7, 8.0, 7.5, 0.75, Some(4.5)), "Keys:7 OD:8▾ HP:7.5▾ Star Rating: 4.5★");
        assert_eq!(info_stats_text(4, 8.0, 8.0, 1.0, None), "Keys:4 OD:8 HP:8 Star Rating: —");
        let line = |bit: u32| {
            let mods = ReplayMods(bit);
            info_stats_text(4, mods.hp_drain(8.2), mods.hp_drain(6.5), 1.0, Some(5.0))
        };
        assert_eq!(line(0), "Keys:4 OD:8.2 HP:6.5 Star Rating: 5★");
        assert_eq!(line(bits::HARD_ROCK), "Keys:4 OD:10 HP:9.1 Star Rating: 5★");
        assert_eq!(line(bits::EASY), "Keys:4 OD:4.1 HP:3.25 Star Rating: 5★");
    }

    #[test]
    fn bpm_follows_the_rate() {
        let chart = |bpms: &[f64]| {
            let mut text = String::from("osu file format v14\n\n[General]\nMode: 3\n\n[TimingPoints]\n");
            for (i, bpm) in bpms.iter().enumerate() {
                text.push_str(&format!("{},{},4,2,0,100,1,0\n", i * 10_000, 60_000.0 / bpm));
            }
            crate::osu::Beatmap::parse(&(text + "\n[HitObjects]\n")).unwrap()
        };
        let one = chart(&[238.0]);
        assert_eq!([1.0, 1.5, 0.75].map(|rate| bpm_display_text(&one, 60_000.0, 238.0, rate)), ["238", "357", "179"]);
        // Rounded before the rate applies: 170.6 → 171 → 256.5 → 257.
        assert_eq!(bpm_display_text(&chart(&[170.6]), 60_000.0, 170.6, 1.5), "257");
        assert_eq!(bpm_display_text(&chart(&[100.0, 200.0]), 60_000.0, 100.0, 1.5), "150-300 (300)");
        assert_eq!(bpm_display_text(&chart(&[102.0, 103.0]), 60_000.0, 102.0, 0.75), "77-77 (77)");
    }
}

#[cfg(test)]
mod beat_tests {
    use super::beat_at;

    #[test]
    fn beat_follows_the_active_red_line() {
        let lines = [(1000.0, 400.0), (9000.0, 500.0)];
        assert_eq!(beat_at(&lines, 1100.0), Some((400.0, 0.25)));
        assert_eq!(beat_at(&lines, 9250.0), Some((500.0, 0.5)));
        // Before the first red line its grid extends backwards.
        assert_eq!(beat_at(&lines, 900.0), Some((400.0, 0.75)));
        assert_eq!(beat_at(&[], 0.0), None);
        assert_eq!(beat_at(&[(0.0, f64::INFINITY)], 10.0), None);
    }
}
