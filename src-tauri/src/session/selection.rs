//! Song-select data, scene textures and editing the replay's intro.

use std::collections::HashMap;

use super::{RenderMode, RenderSession};
use crate::gpu::scoreboard_draw as board;
use crate::gpu::songselect_draw::{c, Pulse, SsData};
use crate::text::{SceneFont, TextStyle};
use crate::osu::Beatmap;

pub(super) struct SongSelect {
    pub(super) font: Option<SceneFont>,
    pub(super) data: Option<SsData>,
    pub(super) actions: Vec<crate::intro::Action>,
    pub(super) overlay: Vec<crate::gpu::Sprite>,
    red_lines: Vec<(f64, f64)>,
    pulse: Option<Pulse>,
    od: f32,
    hp: f32,
    counts: (usize, usize),
    length_ms: f32,
    bpm_text: String,
}

/// The info line describes the chart up to the last object, excluding
/// the playfield tail. None of the source strings outlive construction.
pub(super) struct SceneInfo<'a> {
    pub(super) chart: &'a Beatmap,
    pub(super) player: &'a str,
    pub(super) date_text: &'a str,
    pub(super) counts: (usize, usize),
    pub(super) length_ms: f32,
    pub(super) bpm_text: String,
}

impl SongSelect {
    pub(super) fn new(
        gpu_skin: &mut crate::gpu::GpuSkin,
        images: &HashMap<String, Vec<u8>>,
        info: SceneInfo<'_>,
    ) -> Self {
        let chart = info.chart;
        let font = setup_scene_assets(gpu_skin, images, &info);
        Self {
            font,
            data: None,
            actions: Vec::new(),
            overlay: Vec::new(),
            red_lines: red_lines(chart),
            pulse: None,
            od: chart.overall_difficulty,
            hp: chart.hp_drain,
            counts: info.counts,
            length_ms: info.length_ms,
            bpm_text: info.bpm_text,
        }
    }
}

impl RenderSession {
    /// Song-select audition start (song ms): the leaderboard rows pulse on
    /// the beat of the red line playing there. Scene time runs `rate`
    /// times faster than the audition audio, so the beat is scaled by it.
    pub fn set_audition_ms(&mut self, source_ms: f64) {
        self.select.pulse = beat_at(&self.select.red_lines, source_ms).map(|(beat, phase)| {
            Pulse { beat_ms: (beat * f64::from(self.rate)) as f32, phase: phase as f32 }
        });
        if let Some(data) = self.select.data.as_mut() {
            data.pulse = self.select.pulse;
        }
    }

    /// Load the selected difficulty, local scores and text textures.
    /// Missing fonts leave the scene usable without text.
    pub fn set_songselect(&mut self, json: &str) -> Result<(), String> {
        let Ok(data) = serde_json::from_str::<SsData>(json) else {
            return Err("songselect: invalid scene payload".into());
        };
        // Only the in-game leaderboard excludes the current replay.
        let play_board = board::without_current(&data.scores);
        use crate::mods::bits::{EASY, HARD_ROCK};
        let colour = |raised: bool, lowered: bool| {
            if raised { Some(c::INFO_RAISED) } else { lowered.then_some(c::INFO_LOWERED) }
        };
        self.select.data = Some(SsData {
            pulse: self.select.pulse,
            play_board,
            rate_colour: colour(self.rate > 1.0, self.rate < 1.0),
            difficulty_colour: colour(self.mods.has(HARD_ROCK), self.mods.has(EASY)),
            ..data
        });
        // Rebuild rank history against the new local scores on the next frame.
        self.processor = None;
        self.score.last_now_rel = f32::NEG_INFINITY;
        let Some(font) = self.select.font.as_ref() else { return Ok(()) };
        let data = self.select.data.as_ref().unwrap();
        let gpu_skin = &mut self.gpu_skin;
        add_local_scores(gpu_skin, font, data);
        if !data.play_board.is_empty() {
            add_play_board(gpu_skin, font, data, &self.player_name);
        }
        // The empty-list art uses a text fallback.
        let labels = &data.captions;
        add_text(gpu_skin, font, "__ss_lb_title", &labels.local, &TextStyle::new(14.0).shadow());
        let info = info_lines(data, self.select.counts, self.select.length_ms, &self.select.bpm_text);
        for (i, text) in info.iter().enumerate() {
            add_text(gpu_skin, font, &format!("__ss_info{i}"), text, &c::INFO_STYLES[i]);
        }
        add_scene_line(gpu_skin, font, "__ss_lb_empty", "No records set!", c::LB_EMPTY_TEXT.2, false);
        let stars = data.diffs.iter().find(|d| d.selected).and_then(|d| d.stars);
        let text = info_stats_text(
            self.notes.keys, self.mods.hp_drain(self.select.od), self.mods.hp_drain(self.select.hp), self.rate, stars,
        );
        add_text(gpu_skin, font, "__ss_info4", &text, &c::INFO_STYLES[4]);
        add_text(gpu_skin, font, "__ss_group", &data.group_label, &TextStyle::new(13.0).shadow());
        add_text(gpu_skin, font, "__ss_sort", &data.sort_label, &TextStyle::new(13.0).shadow());
        // Tab dimensions arrive later in the deferred preview batch.
        // Rasterise labels once and let the draw list decide which are visible.
        for (name, caption) in c::TAB_TEXT.into_iter().zip(&labels.tabs) {
            add_text(gpu_skin, font, name, caption, &TextStyle::new(10.0).bold().shadow());
        }
        for (name, caption) in [("__ss_group_title", &labels.group), ("__ss_sort_title", &labels.sort)] {
            add_text(gpu_skin, font, name, caption, &TextStyle::new(22.0).shadow());
        }
        for (name, caption) in [("__ss_search", &labels.search), ("__ss_search_hint", &labels.hint)] {
            add_text(gpu_skin, font, name, caption, &TextStyle::new(13.0).bold().shadow());
        }
        add_text(gpu_skin, font, "__ss_back", &labels.back, &TextStyle::new(16.0).shadow());
        add_carousel_rows(gpu_skin, font, data);

        let profile = &data.profile;
        add_text(gpu_skin, font, "__ss_user_name", &profile.name, &TextStyle::new(14.0).shadow());
        if let Some(rank) = profile.rank {
            add_text(gpu_skin, font, "__ss_user_rank", &format!("#{rank}"), &TextStyle::new(28.0));
        }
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
        let rows = lazer.map_or_else(|| self.select.data.as_ref().map_or(0, |data| data.diffs.len()), |spec| spec.carousel.rows.len());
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
            self.select.actions = actions;
        }
        Ok(())
    }

    pub(super) fn lazer_select(&self) -> Option<&crate::lazer_play::select::SelectSpec> {
        (self.render_mode == RenderMode::Lazer).then_some(())?;
        self.lazer.scene.as_ref()?.spec().select.as_ref()
    }

    pub fn has_lazer_select(&self) -> bool {
        self.lazer_select().is_some()
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn edit_intro(&mut self, time: f32, command: &str, x: f32, y: f32) -> Option<String> {
        use crate::{gpu::songselect_draw as select, intro::{Action, Selection}};

        if !(0.0..crate::intro::ACTION_END_MS).contains(&time) { return None; }
        if self.has_lazer_select() {
            return self.edit_lazer_intro(time, command, x, y);
        }
        let data = self.select.data.as_ref()?;
        let diffs = &data.diffs;
        if diffs.is_empty() { return None; }
        let target = diffs.iter().position(|diff| diff.selected).unwrap_or(0);
        let state = Selection::at(time, target, &self.select.actions);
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
        let end = self.select.actions.partition_point(|action| action.time_ms < time);
        if end == crate::intro::MAX_ACTIONS { return None; }
        self.select.actions.truncate(end);
        self.select.actions.push(Action { time_ms: time, row, expanded });
        serde_json::to_string(&self.select.actions).ok()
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
}

fn add_local_scores(gpu_skin: &mut crate::gpu::GpuSkin, font: &SceneFont, data: &SsData) {
    // The rank itself is invisible before hover (stable 实机录像反推).
    let rows = data.scores.iter().take(c::LB_ROWS);
    for (r, score) in rows.enumerate() {
        let diff = data.scores.get(r + 1)
            .map_or("-".to_string(), |next| format!("+{}", group_thousands(score.score - next.score)));
        let right = format!("{} {:.2}% {diff}", crate::mods::short_string(score.mods), score.acc);
        add_text(gpu_skin, font, &format!("__ss_lb{r}_name"), &score.player, &TextStyle::new(16.0).shadow());
        let line = format!("{}{}\u{3000}({}x)", data.captions.score, group_thousands(score.score), group_thousands(score.combo));
        add_text(gpu_skin, font, &format!("__ss_lb{r}_line"), &line, &TextStyle::new(12.0).shadow());
        add_text(gpu_skin, font, &format!("__ss_lb{r}_right"), &right,
            &TextStyle::new(10.0).outline().word_lines(100.0).far());
        if let Some(age) = &score.age {
            add_text(gpu_skin, font, &format!("__ss_lb{r}_age"), age, &TextStyle::new(10.0).outline());
        }
    }
}

fn add_play_board(gpu_skin: &mut crate::gpu::GpuSkin, font: &SceneFont, data: &SsData, player: &str) {
    use board::{c as bc, UNIT};
    let name_style = TextStyle::new(bc::NAME_SIZE).shadow();
    let names = data.play_board.iter().map(|s| s.player.as_str())
        .chain(std::iter::once(player));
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

fn add_carousel_rows(gpu_skin: &mut crate::gpu::GpuSkin, font: &SceneFont, data: &SsData) {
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
}

/// Rasterise scene text and art once at the output scale. Missing fonts and
/// background images omit only their own elements.
fn setup_scene_assets(
    gpu_skin: &mut crate::gpu::GpuSkin,
    images: &HashMap<String, Vec<u8>>,
    info: &SceneInfo<'_>,
) -> Option<SceneFont> {
    if let Some(bytes) = images.get("__bg__.png") {
        if let Some(pm) = crate::render::decode_pixmap_bytes(bytes) {
            gpu_skin.add_dynamic("__bg__", pm);
        }
    }
    // The native loader prepares the thumbnails and avatar.
    for (name, bytes) in images {
        let Some(stem) = name.strip_suffix(".png") else { continue };
        if stem.starts_with("__ss_thumb") || stem == "__ss_avatar__" {
            if let Some(pm) = crate::render::decode_pixmap_bytes(bytes) {
                gpu_skin.add_dynamic(stem, pm);
            }
        }
    }
    add_select_art(gpu_skin);
    let font = SceneFont::from_images(images)?;
    let SceneInfo { chart, player, date_text, .. } = info;
    let Beatmap { artist, title, version, creator, .. } = chart;
    // Three title lines without shadows (stable 实机录像反推).
    let lines = [
        format!("{artist} - {title} [{version}]"),
        format!("Beatmap by {creator}"),
        format!("Played by {player} on {date_text}."),
    ];
    for (i, text) in lines.iter().enumerate() {
        let style = TextStyle::new(crate::gpu::results_draw::c::TITLE_SIZES[i]);
        add_text(gpu_skin, &font, &format!("__res_title{i}"), text, &style);
    }
    Some(font)
}

// Build once after the native loader has supplied the local language and
// original-language metadata. Chart length excludes lead-in and padding.
fn info_lines(data: &SsData, (taps, holds): (usize, usize), length_ms: f32, bpm: &str) -> [String; 4] {
    let l = &data.captions;
    let seconds = (length_ms.max(0.0) / 1000.0) as u64;
    [
        data.info_title.clone(),
        format!("{}{}", l.mapper, data.creator),
        format!("{}{:02}:{:02}\u{3000}{}{bpm}\u{3000}{}{}",
            l.length, seconds / 60, seconds % 60, l.bpm, l.objects, group_digits(taps + holds)),
        format!("{}{}\u{3000}{}{}\u{3000}{}0",
            l.circles, group_digits(taps), l.sliders, group_digits(holds), l.spinners),
    ]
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

/// Group leaderboard numbers in thousands using the en-US separator.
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
    font: &SceneFont,
    name: &str,
    text: &str,
    style: &TextStyle,
) {
    if let Some(image) = font.stable_text(text, style, 1080.0, gpu_skin.render_scale()) {
        gpu_skin.add_raster(name, (image.w, image.h), image.rgba);
    }
}

/// Baseline-anchored text in 768-high units on the virtual 1080p canvas.
fn add_scene_line(
    gpu_skin: &mut crate::gpu::GpuSkin,
    font: &SceneFont,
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

/// Prepare procedural song-select art at the output scale.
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
        (name::BACK_ICON, art::back_icon(px(20.0))),
        (name::AVATAR, art::avatar(px(aw), px(ah))),
        // Text-style shadow offset: 1 px at 1080p for an 18 pt icon.
        (name::NEW_SCORE, art::new_score_arrow(px(arrow_d + 2.0 * c::LB_ARROW_MARGIN), c::LB_ARROW_MARGIN * k, scale)),
    ] {
        if let Some(pm) = pm {
            gpu_skin.add_dynamic(key, pm);
        }
    }
}

/// Song-select info line 5 (stable 实机录像反推): `0.##` numbers, a small
/// triangle after OD and HP under DT/HT, stars cut (not rounded) to two
/// decimals. Unknown stars (chart not in osu!.db, or a lazer custom speed)
/// show a dash without the ★.
fn info_stats_text(keys: usize, od: f64, hp: f64, rate: f32, stars: Option<f64>) -> String {
    let num = |v: f64| format!("{}", (v * 100.0).round_ties_even() / 100.0);
    let arrow = if rate > 1.0 { "▴" } else if rate < 1.0 { "▾" } else { "" };
    let stars = stars.map_or("—".to_string(), |v| format!("{}★", (v * 100.0).floor() / 100.0));
    format!("Keys:{keys} OD:{}{arrow} HP:{}{arrow} Star Rating: {stars}", num(od), num(hp))
}

/// Rounded first, then scaled by the rate (stable 实机录像反推): the range test
/// uses the unscaled values, so 102–103 under HT reads "77-77 (77)".
/// Round halves away from zero (170.5 becomes 171).
pub(super) fn bpm_display_text(chart: &crate::osu::Beatmap, end_ms: f32, fallback: f32, rate: f32) -> String {
    let at_rate = |bpm: f32| (bpm.round() * rate).round();
    match crate::osu::bpm_summary(chart, f64::from(end_ms)) {
        // Suppress a range if the displayed endpoints already match before scaling.
        Some((min, max, main)) if min.round() != max.round() => {
            format!("{}-{} ({})", at_rate(min), at_rate(max), at_rate(main))
        }
        Some((_, _, main)) => format!("{}", at_rate(main)),
        None => format!("{}", at_rate(fallback)),
    }
}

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

#[cfg(test)]
mod info_text_tests {
    use super::{bpm_display_text, info_stats_text};
    use crate::mods::{bits, ReplayMods};

    #[test]
    fn localised_metadata_keeps_the_same_counts_and_song_time() {
        let labels: serde_json::Value =
            serde_json::from_str(include_str!("../../assets/songselect-tabs.json")).unwrap();
        for (language, mapper, length, circles) in [
            ("en", "Mapped by C", "Length: 01:23　BPM: 120　Objects: 1,040", "Circles: 1,000　Sliders: 40　Spinners: 0"),
            ("zh", "作者：C", "长度：01:23　BPM：120　物件数：1,040", "圈数：1,000　滑条数：40　转盘数：0"),
        ] {
            let data = super::SsData {
                captions: serde_json::from_value(labels[language]["captions"].clone()).unwrap(),
                creator: "C".into(),
                info_title: "T".into(),
                ..Default::default()
            };
            assert_eq!(super::info_lines(&data, (1000, 40), 83999.0, "120"), ["T", mapper, length, circles]);
        }
    }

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
