//! Resolves the lazer gameplay scene on the native side: the skin chain of
//! a lazer-mode stack, the stage lookups the mania pieces read, and the
//! user's lazer settings (`game.ini` and the mania ruleset settings in
//! `client.realm`).

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use super::{
    install,
    realm::Realm,
    resources::ResourceDll,
    skin::{
        chain::{Component, Judgement, Layer, Provider, SampleFound, SampleRequest, SkinChain, JUDGEMENTS},
        config::{ManiaLookup, Value, NOTE_BODY_STRETCH},
        import, info,
        layout::{DrawableInfo, Target},
        source::{SkinSource, Stored, Texture},
    },
};
use crate::beatmap_resources::SetFiles;
use crate::skin::TextureMode;
use crate::lazer_play::{
    legacy::{LegacyColumn, LegacyStage},
    settings::BeatmapDetailTab,
    spec::{
        is_special, Anim, ColumnSpec, FontRef, Fonts, JudgementPiece, Piece, Pieces, StageSpec, TextureRef, COLUMN_SPACING,
        COLUMN_WIDTH, HIT_TARGET_POSITION, SPECIAL_COLUMN_WIDTH,
    },
    assets::FontUsage,
    hud::{HudDrawable, HudLayer, HudLayout, Placement, defaults},
    SceneSpec, Settings,
};

/// The user's lazer settings, or lazer's defaults where they are missing.
pub fn settings() -> Settings {
    let mut settings = Settings::default();
    if let Some(text) = super::localisation::framework_ini() {
        settings.apply_framework_ini(&text);
        settings.platform_offset = platform_offset(&text);
    }
    let Some(dir) = install::data_root() else { return settings };
    let ini = std::fs::read_to_string(dir.join("game.ini"));
    if !dir.join("client.realm").is_file() {
        // Results routing is independent of the beatmap library.
        if let Ok(text) = ini {
            let mut local = Settings::default();
            local.apply_game_ini(&text);
            settings.use_results_v2 = local.use_results_v2;
        }
        return settings;
    }
    if let Ok(text) = ini {
        settings.apply_game_ini(&text);
    }
    if let Ok(realm) = Realm::open(&dir.join("client.realm")) {
        if let Err(e) = mania_settings(&realm, &mut settings) {
            eprintln!("warning: lazer mania settings unreadable: {e}");
        }
    }
    settings
}

/// `FramedBeatmapClock.updatePlatformOffset` for lazer on this (Windows)
/// machine: 15 ms, 25 ms less with experimental WASAPI.
fn platform_offset(framework_ini: &str) -> f64 {
    if !cfg!(windows) {
        return 0.0;
    }
    let experimental = framework_ini.lines().any(|line| {
        line.split_once('=').is_some_and(|(k, v)| k.trim() == "AudioUseExperimentalWasapi" && v.trim().eq_ignore_ascii_case("true"))
    });
    15.0 + if experimental { -25.0 } else { 0.0 }
}

/// The chart's `BeatmapUserSettings.Offset` in lazer's library (0 when
/// the chart is not there).
fn beatmap_offset(md5: &str) -> f64 {
    let Some(dir) = install::data_dir() else { return 0.0 };
    let Ok(realm) = Realm::open(&dir.join("client.realm")) else { return 0.0 };
    let offset = || -> Result<Option<f64>, String> {
        for beatmap in realm.table("Beatmap")?.rows() {
            if beatmap.string("MD5Hash")? != Some(md5) {
                continue;
            }
            if beatmap.link("BeatmapSet")?.map(|set| set.bool("DeletePending")).transpose()?.unwrap_or(false) {
                continue;
            }
            return Ok(beatmap.link("UserSettings")?.map(|s| s.double("Offset")).transpose()?.flatten());
        }
        Ok(None)
    };
    offset().ok().flatten().unwrap_or(0.0)
}

/// `RealmRulesetSetting` rows of the mania ruleset (variant 0, the one
/// `ManiaRulesetConfigManager` binds).
fn mania_settings(realm: &Realm, settings: &mut Settings) -> Result<(), String> {
    for row in realm.table("RulesetSetting")?.rows() {
        if row.string("RulesetName")? != Some("mania") || row.int("Variant")? != Some(0) {
            continue;
        }
        if let (Some(key), Some(value)) = (row.string("Key")?, row.string("Value")?) {
            settings.apply_mania_setting(key, value);
        }
    }
    Ok(())
}

pub fn resources() -> Option<Arc<ResourceDll>> {
    let app = install::app_dir()?;
    ResourceDll::open(&app.join(install::RESOURCES_DLL)).ok().map(Arc::new)
}

/// A UI sample from lazer's resources (`AudioManager.Samples`: the
/// `Samples` namespace, the name as given, then `.wav`, then `.mp3`;
/// osu-framework `SampleStore.cs`, `ResourceStore.cs`).
pub fn sample(name: &str) -> Option<Vec<u8>> {
    sample_from(&*resources()?, name)
}

/// [`sample`] from an already opened resources DLL.
pub fn sample_from(dll: &ResourceDll, name: &str) -> Option<Vec<u8>> {
    ["", ".wav", ".mp3"].iter().find_map(|ext| dll.read(&format!("Samples/{name}{ext}")).ok().flatten())
}

/// The layers of a lazer-mode stack (top first): `lazer:<guid>` for
/// lazer's skins (built-ins included), `import:<id>` for skins imported
/// here; unknown ids are skipped. No stack follows the skin lazer starts
/// with.
pub fn layers(stack: Option<&[String]>, store: Option<&Path>, resources: &Option<Arc<ResourceDll>>) -> Vec<Layer> {
    let realm = install::data_dir().and_then(|dir| Realm::open(&dir.join("client.realm")).ok().map(|r| (r, dir)));
    let lazer_skins = match &realm {
        Some((realm, dir)) => info::usable(realm, dir).unwrap_or_else(|_| info::builtins()),
        None => info::builtins(),
    };
    let imported = store.map(import::list).unwrap_or_default();
    let layer = |skin: info::LazerSkin| Layer {
        builtin: skin.protected,
        source: SkinSource::skin(skin.kind, skin.files, resources.clone()),
    };
    let Some(stack) = stack else {
        let current = match &realm {
            Some((realm, dir)) => info::current(realm, dir).ok(),
            None => None,
        };
        return vec![layer(current.or_else(|| info::LazerSkin::builtin(info::ARGON)).expect("built-in id"))];
    };
    stack
        .iter()
        .filter_map(|id| {
            if let Some(guid) = id.strip_prefix("lazer:") {
                lazer_skins.iter().find(|s| s.id == guid).cloned().map(layer)
            } else if let (Some(id), Some(store)) = (id.strip_prefix("import:"), store) {
                imported.iter().find(|s| s.id == id).map(|s| layer(s.to_lazer(store)))
            } else {
                None
            }
        })
        .collect()
}

/// Every file of a beatmap set as (name, path): a folder is walked.
fn set_files(files: &SetFiles) -> Vec<(String, PathBuf)> {
    match files {
        SetFiles::Stored(files) => files.clone(),
        SetFiles::Folder(dir) => {
            let mut out = Vec::new();
            let mut queue = vec![(dir.clone(), String::new())];
            while let Some((dir, rel)) = queue.pop() {
                let Ok(entries) = std::fs::read_dir(&dir) else { continue };
                for e in entries.flatten() {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let path = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
                    match e.file_type() {
                        Ok(t) if t.is_dir() => queue.push((e.path(), path)),
                        Ok(_) => out.push((path, e.path())),
                        Err(_) => {}
                    }
                }
            }
            out
        }
    }
}

/// The beatmap's skin (`LegacyBeatmapSkin` over the set's files).
pub fn beatmap_skin(files: &SetFiles, chart_name: &str) -> SkinSource {
    SkinSource::beatmap(set_files(files), chart_name)
}

/// The whole scene for a chart under a stack: the chart's set (its lazer
/// set when lazer has the chart, else its folder) gives the beatmap skin
/// when the user allows beatmap skins.
/// `replay`: the replay being watched, for the replay player's overlays.
pub fn scene_spec(
    chart_path: &Path, stack: Option<&[String]>, store: Option<&Path>, replay: Option<&Path>,
) -> Result<SceneSpec, String> {
    scene_spec_with_profile(chart_path, stack, store, replay, 1.0, &Default::default(), TextureMode::Hd)
}

/// Resolve the visible name independently of the optional avatar. Stored
/// score lookups still receive the original replay, never this display name.
pub(super) fn display_name<'a>(profile: &'a crate::songselect_data::Profile, replay: Option<&'a crate::osr::Replay>) -> &'a str {
    profile.name.as_deref().map(str::trim).filter(|name| !name.is_empty())
        .or_else(|| replay.map(|r| r.player_name.as_str()).filter(|name| !name.trim().is_empty()))
        .unwrap_or("Guest")
}

/// `auto_rate`: the rate of an Auto play (no `replay`), which song select
/// applies to its beatmap info and audition as it does a replay's.
pub fn scene_spec_with_profile(
    chart_path: &Path, stack: Option<&[String]>, store: Option<&Path>, replay: Option<&Path>, auto_rate: f64,
    profile: &crate::songselect_data::Profile,
    texture_mode: TextureMode,
) -> Result<SceneSpec, String> {
    let bytes = std::fs::read(chart_path).map_err(|e| format!("read chart: {e}"))?;
    let text = String::from_utf8_lossy(&bytes);
    let chart = crate::osu::Beatmap::parse(text.strip_prefix('\u{feff}').unwrap_or(&text)).map_err(|e| format!("chart: {e}"))?;
    let keys = chart.circle_size.round().max(1.0) as usize;
    let md5 = {
        use md5::{Digest, Md5};
        Md5::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    let settings = settings();
    let resources = resources();
    let files = super::library::lookup(&md5)
        .ok()
        .flatten()
        .map(|found| found.files)
        .unwrap_or_else(|| SetFiles::Folder(chart_path.parent().unwrap_or(Path::new(".")).to_path_buf()));
    let chart_text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let background_file = crate::lazer_play::beatmap::ChartInfo::parse(chart_text).background;
    let storyboard = storyboard_times(&files, chart_text, &chart, &background_file);
    let beatmap = settings.beatmap_skins.then(|| {
        let name = match &files {
            SetFiles::Stored(list) => list.iter().find(|(_, p)| p == chart_path).map(|(n, _)| n.clone()),
            SetFiles::Folder(_) => None,
        }
        .or_else(|| chart_path.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
        beatmap_skin(&files, &name)
    });
    let mut stack = layers(stack, store, &resources);
    // Manual SD is an app override for external legacy skins. Leave lazer's
    // own resources, beatmap lookups and default fallback chain unchanged.
    if texture_mode == TextureMode::Sd {
        for layer in &mut stack {
            if !layer.builtin && layer.source.is_legacy() {
                layer.source.prefer_sd_textures = true;
            }
        }
    }
    let chain = SkinChain::new(keys, beatmap, stack, resources.clone());
    let stage = stage_spec(&chain);
    let mut assets = Assets::new(&chain);
    let legacy = [
        &stage.pieces.column_background, &stage.pieces.key_area, &stage.pieces.note, &stage.pieces.hold_note_head,
        &stage.pieces.hold_note_tail, &stage.pieces.hold_note_body, &stage.pieces.hit_explosion,
        &stage.pieces.stage_background, &stage.pieces.stage_foreground, &stage.pieces.bar_line,
    ]
    .iter()
    .any(|&&p| p == Piece::Legacy);
    let judgements: Vec<JudgementPiece> = JUDGEMENTS.iter().map(|&j| judgement_piece(&mut assets, j)).collect();
    let legacy_judgements = judgements.iter().any(|j| matches!(j, JudgementPiece::Legacy(_)));
    let legacy = (legacy || legacy_judgements).then(|| legacy_stage(&mut assets));
    let hud = hud_layout(&chain);
    let show_board = settings.gameplay_leaderboard && hud.uses_leaderboard();
    let modern = hud.uses_modern();
    let counter = hud.has_custom(defaults::JUDGEMENT_COUNTER);
    let argon_counter = hud.has_custom(defaults::ARGON_JUDGEMENT_COUNTER);
    let argon = hud.uses_argon() || argon_counter;
    let mut fonts = Fonts::default();
    if let Some(dll) = &resources {
        if argon || replay.is_some() || hud.has_custom(defaults::FLOW_KEYS) {
            // Argon and Flow labels plus mod rates.
            let mut chars: Vec<_> = "SCOREACUYMBP0123456789.,:-Bx".chars().collect();
            if argon_counter {
                chars.extend_from_slice(JUDGEMENT_TEXT);
            }
            fonts.torus_bold = assets.font(dll, "Fonts/Torus/Torus-Bold.bin", &chars);
        }
        if modern || counter {
            let mut chars: Vec<_> = JUDGEMENT_TEXT
                .iter()
                .copied()
                .chain("0123456789.,:%- BxXmpP?".chars())
                .collect();
            if counter {
                chars.extend("PerfectGreatGoodOKMehMiss".chars());
            }
            fonts.venera_bold = assets.font(dll, "Fonts/Venera/Venera-Bold.bin", &chars);
        } else if judgements.contains(&JudgementPiece::Default) {
            fonts.venera_bold = assets.font(dll, "Fonts/Venera/Venera-Bold.bin", JUDGEMENT_TEXT);
        }
        if show_board {
            // Replay names are known to the render session, which may
            // already be running in WASM when the scene is resolved.
            fonts.torus_semibold = assets.font(dll, "Fonts/Torus/Torus-SemiBold.bin", &[]);
        }
        if show_board || modern {
            let chars: Vec<_> = JUDGEMENT_TEXT.iter().copied().chain("0123456789,-…?EarlyLate".chars()).collect();
            fonts.torus_regular = assets.font(dll, "Fonts/Torus/Torus-Regular.bin", &chars);
        } else if judgements.contains(&JudgementPiece::Argon) {
            fonts.torus_regular = assets.font(dll, "Fonts/Torus/Torus-Regular.bin", JUDGEMENT_TEXT);
        }
    }
    // Argon notes, the modern HUD and the skip button's chevrons.
    let framework = install::app_dir().and_then(|dir| ResourceDll::open_assembly(&dir.join("osu.Framework.dll"), "osu.Framework").ok());
    if let Some(dll) = framework {
        fonts.awesome_solid = assets.font(&dll, "Resources/Fonts/FontAwesome5/FontAwesome-Solid.fnt",
            &[crate::lazer_play::ANGLE_DOWN, crate::lazer_play::hud::bar_error::CHEVRON_RIGHT,
              crate::lazer_play::break_overlay::CHEVRON_LEFT, crate::lazer_play::replay_overlay::COG,
              crate::lazer_play::replay_overlay::CIRCLE, crate::lazer_play::select::panels::STAR,
              crate::lazer_play::select::panels::CHEVRON_DOWN, crate::lazer_play::select::chrome::SEARCH,
              crate::lazer_play::select::loader::CIRCLE_NOTCH, crate::lazer_play::select::loader::UNDO,
              crate::lazer_play::select::loader::BARS]);
    }
    let mut spec = SceneSpec::new(stage, settings);
    spec.hud = hud;
    let parsed = replay.and_then(|path| std::fs::read(path).ok()).and_then(|bytes| crate::osr::Replay::parse(&bytes).ok());
    let username = display_name(profile, parsed.as_ref());
    if show_board {
        let local = spec.settings.beatmap_detail_tab == BeatmapDetailTab::Local;
        spec.leaderboard = Some(leaderboard(&mut assets, resources.as_deref(), &md5, local, parsed.as_ref(), username));
    }
    if modern {
        spec.modern_hud = Some(modern_hud(&mut assets, resources.as_deref()));
    }
    if argon {
        spec.argon_hud = Some(argon_hud(&mut assets, resources.as_deref()));
    }
    spec.legacy_hud = spec.hud.uses_legacy().then(|| legacy_hud(&mut assets));
    spec.judgements = judgements;
    spec.fonts = fonts;
    spec.legacy = legacy;
    spec.storyboard = storyboard;
    spec.background = background(&mut assets, &files, &background_file, resources.as_deref());
    spec.culture = super::localisation::user_culture();
    spec.replay = replay.and_then(|path| replay_spec(path, &mut assets, resources.as_deref()));
    spec.visual_mods = replay.map(visual_mods).unwrap_or_default();
    if let Some(app) = install::app_dir() {
        let localiser = super::localisation::Localiser::open(&app, &spec.culture);
        spec.strings = crate::lazer_play::strings::all()
            .filter_map(|s| Some((s.lookup.to_string(), localiser.get(s.lookup)?)))
            .collect();
    }
    // Song select, at the replay's rate (lazer applies mods to the
    // track there too).
    spec.beatmap_offset = beatmap_offset(&md5);
    let select_start = assets.textures.len();
    spec.select = super::select::select_spec(
        install::data_root().as_deref(), &mut assets, &spec.settings, &md5, &chart, &set_files(&files), parsed.as_ref(), auto_rate, &spec.culture, resources.as_deref(), spec.replay.as_ref(),
        spec.beatmap_offset, super::select::epilepsy_warning(chart_text), username, profile.avatar.as_deref(),
    );
    if let Some(dll) = &resources {
        let framework = install::app_dir().and_then(|dir| ResourceDll::open_assembly(&dir.join("osu.Framework.dll"), "osu.Framework").ok());
        let mut requests = crate::lazer_play::overlay_texts(&spec);
        if let Some(select) = &spec.select {
            requests.extend(crate::lazer_play::select::texts(select));
        }
        let requests: Vec<_> = requests.iter().map(|(usage, text)| (*usage, text.as_str())).collect();
        spec.fonts.text = assets.text_fonts(dll, framework.as_ref(), &requests);
    }
    spec.texture_boundaries = [select_start, assets.results.start, assets.results.end];
    if let Some(results) = spec.select.as_mut().and_then(|select| select.results.as_mut()) {
        results.deferred_ranks = results.ranks.map(|i| i.is_some_and(|i| assets.exclusive_texture(i)));
    }
    spec.sounds = sounds(&mut assets, &chart, chart_text, spec.settings.beatmap_hitsounds);
    (spec.textures, spec.files, spec.sounds.files) = assets.finish();
    Ok(spec)
}

/// The samples gameplay plays: each hit sample of the chart and
/// Nightcore's beat, through the chain.
fn sounds(
    assets: &mut Assets<'_>, chart: &crate::osu::Beatmap, chart_text: &str, beatmap_hitsounds: bool,
) -> crate::lazer_play::samples::SoundSpec {
    use crate::lazer_play::samples::{chart_samples, sample_keys, SoundSpec, NIGHTCORE_NAMES};
    // Only the samples matter here, so the columns stay the chart's.
    let columns: Vec<usize> = (0..chart.circle_size.round().max(1.0) as usize).collect();
    let objects = chart_samples(chart, chart_text, &columns);
    let hit = sample_keys(&objects).into_iter()
        .filter_map(|key| Some((key.clone(), assets.sound(SampleRequest::Hit(&key), beatmap_hitsounds)?)))
        .collect();
    let nightcore = NIGHTCORE_NAMES.map(|name| assets.sound(SampleRequest::Named(name), beatmap_hitsounds));
    SoundSpec { files: Vec::new(), hit, nightcore }
}

/// Lazer source: osu.Game/Beatmaps/WorkingBeatmapCache.cs, `GetStoryboard`:
/// the chart's events, then the set's main `.osb` (matched ignoring case).
/// Lazer source: osu.Game/Beatmaps/WorkingBeatmapCache.cs, `GetBackground`
/// (`BeatmapSetInfo.GetPathForFile`: the one file of that name, ignoring
/// case), and osu.Game/Graphics/Backgrounds/BeatmapBackground.cs (the
/// default `Backgrounds/bg1` when the chart has none or it fails to load).
fn background(assets: &mut Assets<'_>, files: &SetFiles, name: &str, dll: Option<&ResourceDll>) -> Option<usize> {
    let decodes = |bytes: &Vec<u8>| image::load_from_memory(bytes).is_ok();
    if !name.is_empty() {
        let matches: Vec<_> = set_files(files).into_iter().filter(|(file, _)| file.to_uppercase() == name.to_uppercase()).collect();
        if let [(_, path)] = matches.as_slice() {
            let key = format!("bg:{}", path.display());
            if let Some(bytes) = std::fs::read(path).ok().filter(decodes) {
                return assets.add(key, 1.0, || Some(bytes));
            }
        }
    }
    let dll = dll?;
    let path = "Textures/Backgrounds/bg1.jpg";
    assets.add(format!("res:{path}"), 1.0, || dll.read(path).ok().flatten())
}

fn storyboard_times(
    files: &SetFiles, chart_text: &str, chart: &crate::osu::Beatmap, background: &str,
) -> crate::lazer_play::storyboard::StoryboardTimes {
    use crate::lazer_play::storyboard;
    let name = storyboard::main_storyboard_filename(&chart.artist, &chart.title, &chart.creator, &chart.audio_filename);
    let osb = set_files(files)
        .into_iter()
        .find(|(file, _)| file.to_uppercase() == name.to_uppercase())
        .and_then(|(_, path)| std::fs::read(path).ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    storyboard::StoryboardTimes::decode(chart_text, osb.as_deref(), background)
}

/// Lazer source: osu.Game/Screens/Play/HUD/ArgonCounterTextComponent.cs,
/// ArgonCounterSpriteText.GlyphStore. Glyph metrics use texture pixels
/// at 1/8 scale, independent of the texture store's display scale.
fn argon_hud(assets: &mut Assets<'_>, dll: Option<&ResourceDll>) -> crate::lazer_play::hud::argon::ArgonAssets {
    use crate::lazer_play::hud::argon::{ArgonAssets, DIGITS};
    ArgonAssets {
        numbers: DIGITS.map(|suffix| {
            let dll = dll?;
            let path = format!("Textures/Gameplay/Fonts/argon-counter-{suffix}.png");
            assets.add(format!("res:{path}"), 8.0, || dll.read(&path).ok().flatten())
        }),
    }
}

/// Lazer source: osu.Game/Scoring/Legacy/LegacyScoreDecoder.cs (mods) and
/// osu.Game/Rulesets/UI/ModIcon.cs with osu.Game/Graphics/OsuIcon.cs (textures).
fn replay_spec(
    path: &Path, assets: &mut Assets<'_>, dll: Option<&ResourceDll>,
) -> Option<crate::lazer_play::replay_overlay::ReplaySpec> {
    use crate::lazer_play::replay_overlay::{has_non_default_settings, rate_information, replay_mods, ModIconSpec, ReplaySpec};
    let bytes = std::fs::read(path).ok()?;
    let replay = crate::osr::Replay::parse(&bytes).ok()?;
    let mut texture = |path: String| {
        let dll = dll?;
        assets.add(format!("res:{path}"), 2.0, || dll.read(&path).ok().flatten())
    };
    let info = replay.score_info_json.as_deref();
    let rate = replay.rate_mod();
    let mods = replay_mods(replay.mods, replay.osu_version, info)
        .into_iter()
        .map(|m| ModIconSpec {
            kind: m.kind,
            icon: texture(format!("Textures/Icons/Mods/{}.png", m.icon)),
            extended: rate_information(rate, m.acronym),
            adjusted: has_non_default_settings(info, m.acronym),
        })
        .collect();
    let mod_background = texture("Textures/Icons/BeatmapDetails/mod-icon.png".into());
    let mod_extender = texture("Textures/Icons/BeatmapDetails/mod-icon-extender.png".into());
    Some(ReplaySpec { mods, mod_background, mod_extender })
}

/// The replay's visual mods as `LegacyScoreDecoder` reads them (lazer
/// source: osu.Game/Scoring/Legacy/LegacyScoreDecoder.cs).
fn visual_mods(path: &Path) -> crate::lazer_play::visual_mods::VisualMods {
    use crate::lazer_play::{replay_overlay::replay_mods, visual_mods::VisualMods};
    let Some(replay) = std::fs::read(path).ok().and_then(|bytes| crate::osr::Replay::parse(&bytes).ok()) else {
        return VisualMods::default();
    };
    let info = replay.score_info_json.as_deref();
    let acronyms: Vec<&str> = replay_mods(replay.mods, replay.osu_version, info).iter().map(|m| m.acronym).collect();
    VisualMods::new(&acronyms, info)
}

/// Lazer source: DefaultKeyCounter.cs and osu.Game/Graphics/OsuIcon.cs.
fn modern_hud(assets: &mut Assets<'_>, dll: Option<&ResourceDll>) -> crate::lazer_play::hud::triangles::ModernAssets {
    let mut texture = |path: &str| {
        let dll = dll?;
        // Lazer source: osu.Framework/Game.cs and
        // osu.Framework/Graphics/Textures/TextureStore.cs.
        assets.add(format!("res:{path}"), 2.0, || dll.read(path).ok().flatten())
    };
    crate::lazer_play::hud::triangles::ModernAssets {
        key_up: texture("Textures/KeyCounter/key-up.png"),
        key_glow: texture("Textures/KeyCounter/key-glow.png"),
        hare: texture("Textures/Icons/hare.png"),
        tortoise: texture("Textures/Icons/tortoise.png"),
    }
}

/// Lazer source: osu.Game/Screens/Play/Leaderboards/SoloGameplayLeaderboardProvider.cs
/// and osu.Game/Users/Drawables/DrawableAvatar.cs.
fn leaderboard(
    assets: &mut Assets<'_>, dll: Option<&ResourceDll>, md5: &str, local: bool, replay: Option<&crate::osr::Replay>, username: &str,
) -> crate::lazer_play::hud::leaderboard::Leaderboard {
    let scores = if local {
        install::data_dir().and_then(|dir| {
            match Realm::open(&dir.join("client.realm")).and_then(|realm| super::leaderboard::local_scores(&realm, md5, replay)) {
                Ok(scores) => Some(scores),
                Err(err) => {
                    eprintln!("warning: lazer local leaderboard unreadable: {err}");
                    None
                }
            }
        }).unwrap_or_default()
    } else {
        Vec::new()
    };
    let path = "Textures/Online/avatar-guest.png";
    let guest_avatar = dll.and_then(|dll| assets.add(format!("res:{path}"), 1.0, || dll.read(path).ok().flatten()));
    let display_name = replay.map(|_| username.to_owned());
    crate::lazer_play::hud::leaderboard::Leaderboard { scores, guest_avatar, display_name }
}

/// Lazer source: osu.Game/Skinning/SkinnableContainer.cs, Reload.
/// Resolve each target separately so a present empty custom list also
/// suppresses the default for that layer.
fn hud_layout(chain: &SkinChain) -> HudLayout {
    let types = install::app_dir().map(|app| super::types::TypeIndex::new(&app));
    let layer = |ruleset| {
        let custom = types.as_ref().and_then(|types| chain.user_layout(Target::MainHUDComponents, ruleset, types));
        match custom {
            Some((_, drawables)) => HudLayer::Custom(drawables.into_iter().filter_map(hud_drawable).collect()),
            None => HudLayer::Default(chain.hud_default(ruleset.is_some())),
        }
    };
    let mut layout = HudLayout { global: layer(None), mania: layer(Some("mania")), ..HudLayout::default() };
    layout.collect_unsupported();
    layout
}

/// Lazer source: osu.Game/Skinning/SerialisedDrawableInfo.cs.
fn hud_drawable(info: DrawableInfo) -> Option<HudDrawable> {
    let geometry = info.position.into_iter().chain(info.scale).chain([info.rotation]).chain(info.width).chain(info.height);
    if info.anchor == 0 || info.origin == 0 || !geometry.into_iter().all(f32::is_finite) {
        return None;
    }
    Some(HudDrawable {
        kind: info.kind?.name,
        placement: Placement {
            position: info.position,
            rotation: info.rotation,
            scale: info.scale,
            width: info.width,
            height: info.height,
            anchor: info.anchor,
            origin: info.origin,
            uses_fixed_anchor: info.uses_fixed_anchor,
        },
        settings: info.settings,
        children: info.children.into_iter().filter_map(hud_drawable).collect(),
    })
}

/// lazer 源码: osu.Game/Skinning/{LegacySpriteText,LegacySkinExtensions}.cs.
fn legacy_hud(assets: &mut Assets<'_>) -> crate::lazer_play::hud::legacy::LegacyHud {
    use crate::lazer_play::hud::legacy::{Digits, GLYPHS, LegacyHud};

    let chain = assets.chain;
    let setting = |key: &str| chain.sources().iter()
        .filter(|source| source.is_legacy())
        .find_map(|source| source.config.settings.get(key).map(String::as_str));
    let mut font = |prefix_key, overlap_key| {
        let prefix = setting(prefix_key).unwrap_or("score");
        let overlap = setting(overlap_key).and_then(|value| value.parse::<f32>().ok())
            .filter(|value| value.is_finite()).unwrap_or(0.0);
        Digits {
            glyphs: GLYPHS.map(|symbol| assets.texture(&format!("{prefix}-{symbol}"))),
            overlap,
        }
    };
    LegacyHud {
        score: font("ScorePrefix", "ScoreOverlap"),
        combo: font("ComboPrefix", "ComboOverlap"),
        combo_position: float(chain, ManiaLookup::ComboPosition, 0).unwrap_or(0.0),
        combo_break_colour: colour_of(chain, ManiaLookup::ComboBreakColour, 0).unwrap_or([255, 0, 0, 255]),
        health: legacy_health_assets(assets),
    }
}

/// lazer 源码: osu.Game/Skinning/LegacyHealthDisplay.cs, load.
/// Select the provider of scorebar-bg once, then resolve the fill and
/// markers within that same skin.
fn legacy_health_assets(assets: &mut Assets<'_>) -> crate::lazer_play::hud::health::HealthAssets {
    use crate::lazer_play::hud::health::HealthAssets;

    let chain = assets.chain;
    let Some((source, background)) = chain.texture("scorebar-bg") else { return HealthAssets::default() };
    let skin = &chain.sources()[source];
    let background = assets.source_texture(source, &background);
    let mut texture = |name| {
        let texture = skin.texture(name)?;
        assets.source_texture(source, &texture)
    };
    let marker = texture("scorebar-marker");
    let old_markers = if marker.is_none() {
        ["scorebar-ki", "scorebar-kidanger", "scorebar-kidanger2"].map(texture)
    } else {
        [None; 3]
    };
    let frame_rate = skin.config.settings.get("AnimationFramerate")
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|&value| value.is_finite() && value > 0.0);
    let fill = assets.source_animation(source, "scorebar-colour", true, frame_rate.map(|rate| 1_000.0 / rate));
    HealthAssets { background, fill, marker, old_markers }
}

/// Every character the judgement texts use (`HitResult` descriptions,
/// upper-cased by `TextJudgementPiece`).
const JUDGEMENT_TEXT: &[char] = &['M', 'I', 'S', 'E', 'H', 'O', 'K', 'G', 'D', 'R', 'A', 'T', 'P', 'F'];

/// lazer `SkinnableTextureAnimation` frame length when none is given
/// (`LegacySkinExtensions.SIXTY_FRAME_TIME`).
pub const SIXTY_FRAME_TIME: f64 = 1000.0 / 60.0;

fn judgement_piece(assets: &mut Assets<'_>, result: Judgement) -> JudgementPiece {
    match assets.chain.judgement(result) {
        // `ManiaLegacySkinTransformer.getResult`: that skin's own frames,
        // 20 frames per second, looping.
        Provider::LegacyJudgement(source, name) => match assets.source_animation(source, &name, true, Some(1000.0 / 20.0)) {
            Some(anim) => JudgementPiece::Legacy(anim),
            None => JudgementPiece::Default,
        },
        Provider::Argon(_) => JudgementPiece::Argon,
        Provider::Empty => JudgementPiece::Empty,
        Provider::Legacy(_) | Provider::Default => JudgementPiece::Default,
    }
}

fn image(chain: &SkinChain, lookup: ManiaLookup, column: usize) -> Option<String> {
    match chain.mania_config(lookup, column) {
        Some(Value::Image(name)) => Some(name),
        _ => None,
    }
}

fn colour_of(chain: &SkinChain, lookup: ManiaLookup, column: usize) -> Option<[u8; 4]> {
    match chain.mania_config(lookup, column) {
        Some(Value::Colour(c)) => Some(c),
        _ => None,
    }
}

fn flag(chain: &SkinChain, lookup: ManiaLookup, column: usize) -> Option<bool> {
    match chain.mania_config(lookup, column) {
        Some(Value::Bool(b)) => Some(b),
        _ => None,
    }
}

const WHITE: [u8; 4] = [255; 4];

/// `LegacyManiaColumnElement.FallbackColumnIndex`.
fn fallback_index(keys: usize, column: usize) -> &'static str {
    if is_special(keys, column) {
        return "S";
    }
    let column = column % keys.max(1);
    if column.min(keys - 1 - column) % 2 == 0 { "1" } else { "2" }
}

/// The frame length lazer derives from a light or explosion's frame count
/// (`LegacyBodyPiece`, `LegacyHitExplosion`); 0 for a single texture.
fn light_frame_length(assets: &Assets<'_>, name: &str) -> f64 {
    let count = assets.frame_count(name);
    if count > 1 { (1000.0 / 60.0f64).max(170.0 / count as f64) } else { 0.0 }
}

/// Every lookup the legacy pieces make, through the whole chain.
fn legacy_stage(assets: &mut Assets<'_>) -> LegacyStage {
    let chain = assets.chain;
    let keys = chain.keys();
    let version = chain.sources().iter().find_map(|s| s.legacy_version());
    let mut columns = Vec::with_capacity(keys);
    for k in 0..keys {
        let fallback = fallback_index(keys, k);
        // `LegacyNotePiece.GetAnimationFromLookup`.
        let note_lookup = |assets: &mut Assets<'_>, lookup: ManiaLookup, suffix: &str| {
            let name = image(chain, lookup, k).unwrap_or_else(|| format!("mania-note{fallback}{suffix}"));
            assets.animation(&name, true, true, None)
        };
        let note = note_lookup(assets, ManiaLookup::NoteImage, "");
        let head = note_lookup(assets, ManiaLookup::HoldNoteHeadImage, "H").or_else(|| note.clone());
        let tail = note_lookup(assets, ManiaLookup::HoldNoteTailImage, "T").or_else(|| head.clone());
        let body_name = image(chain, ManiaLookup::HoldNoteBodyImage, k).unwrap_or_else(|| format!("mania-note{fallback}L"));
        let body = assets.animation(&body_name, true, true, Some(30.0));
        let light_name = image(chain, ManiaLookup::HoldNoteLightImage, k).unwrap_or_else(|| "lightingL".into());
        let light_length = light_frame_length(assets, &light_name);
        let hold_light = assets.animation(&light_name, true, true, Some(light_length));
        let explosion_name = image(chain, ManiaLookup::ExplosionImage, k).unwrap_or_else(|| "lightingN".into());
        let explosion_length = light_frame_length(assets, &explosion_name);
        let explosion = assets.animation(&explosion_name, true, false, Some(explosion_length));
        let key_up = image(chain, ManiaLookup::KeyImage, k).unwrap_or_else(|| format!("mania-key{fallback}"));
        let key_down = image(chain, ManiaLookup::KeyImageDown, k).unwrap_or_else(|| format!("mania-key{fallback}D"));
        let stage_light_name = image(chain, ManiaLookup::LightImage, 0).unwrap_or_else(|| "mania-stage-light".into());
        let fps = match chain.mania_config(ManiaLookup::LightFramePerSecond, 0) {
            Some(Value::Int(fps)) => fps,
            _ => 60,
        };
        let right_line_width = float(chain, ManiaLookup::RightLineWidth, k).unwrap_or(1.0);
        columns.push(LegacyColumn {
            note,
            head,
            tail,
            body,
            hold_light,
            hold_light_scale: float(chain, ManiaLookup::HoldNoteLightScale, k).unwrap_or(1.0),
            explosion,
            explosion_scale: float(chain, ManiaLookup::ExplosionScale, k).unwrap_or(1.0),
            key_up: assets.texture(&key_up),
            key_down: assets.texture(&key_down),
            keys_under_notes: flag(chain, ManiaLookup::KeysUnderNotes, k).unwrap_or(false),
            stage_light: assets.animation(&stage_light_name, true, true, Some(1000.0 / f64::from(fps))),
            light_position: float(chain, ManiaLookup::LightPosition, k).unwrap_or(0.0),
            light_colour: colour_of(chain, ManiaLookup::ColumnLightColour, k).unwrap_or(WHITE),
            left_line_width: float(chain, ManiaLookup::LeftLineWidth, k).unwrap_or(1.0),
            right_line_width,
            has_right_line: (right_line_width > 0.0 && version.is_some_and(|v| v >= 2.4)) || k + 1 == keys,
            line_colour: colour_of(chain, ManiaLookup::ColumnLineColour, k).unwrap_or(WHITE),
            background_colour: colour_of(chain, ManiaLookup::ColumnBackgroundColour, k).unwrap_or([0, 0, 0, 255]),
        });
    }
    let named = |assets: &mut Assets<'_>, lookup: ManiaLookup, default: &str| {
        let name = image(chain, lookup, 0).unwrap_or_else(|| default.into());
        assets.texture(&name)
    };
    let bottom_name = image(chain, ManiaLookup::BottomStageImage, 0).unwrap_or_else(|| "mania-stage-bottom".into());
    LegacyStage {
        columns,
        note_height_width: float(chain, ManiaLookup::WidthForNoteHeightScale, 0),
        body_stretch: matches!(chain.mania_config(ManiaLookup::NoteBodyStyle, 0), Some(Value::NoteBodyStyle(NOTE_BODY_STRETCH))),
        left_stage: named(assets, ManiaLookup::LeftStageImage, "mania-stage-left"),
        right_stage: named(assets, ManiaLookup::RightStageImage, "mania-stage-right"),
        hint: named(assets, ManiaLookup::HitTargetImage, "mania-stage-hint"),
        show_judgement_line: flag(chain, ManiaLookup::ShowJudgementLine, 0).unwrap_or(true),
        judgement_line_colour: colour_of(chain, ManiaLookup::JudgementLineColour, 0).unwrap_or(WHITE),
        bottom: assets.animation(&bottom_name, true, true, None),
        bar_line_height: float(chain, ManiaLookup::BarLineHeight, 0).unwrap_or(1.2),
        bar_line_colour: colour_of(chain, ManiaLookup::BarLineColour, 0).unwrap_or(WHITE),
        judgement_hit_position: float(chain, ManiaLookup::HitPosition, 0).unwrap_or(0.0),
        score_position: float(chain, ManiaLookup::ScorePosition, 0).unwrap_or(0.0),
    }
}

/// Collects the textures a scene draws and the bytes of their files.
pub struct Assets<'a> {
    pub chain: &'a SkinChain,
    pub(super) results: std::ops::Range<usize>,
    textures: Vec<TextureRef>,
    files: BTreeMap<String, Vec<u8>>,
    index: HashMap<(String, u32), usize>,
    shared_files: HashSet<String>,
    sounds: Vec<String>,
}

fn file_key(file: &Stored) -> String {
    match file {
        Stored::Own(path) => format!("own:{}", path.display()),
        Stored::Resource(path) => format!("res:{path}"),
    }
}

impl<'a> Assets<'a> {
    pub fn new(chain: &'a SkinChain) -> Self {
        Assets {
            chain, results: 0..0, textures: Vec::new(), files: BTreeMap::new(),
            index: HashMap::new(), shared_files: HashSet::new(), sounds: Vec::new(),
        }
    }

    pub(super) fn texture_count(&self) -> usize {
        self.textures.len()
    }

    pub fn finish(self) -> (Vec<TextureRef>, BTreeMap<String, Vec<u8>>, Vec<String>) {
        (self.textures, self.files, self.sounds)
    }

    /// A sample through the chain, as an index into the sound table;
    /// `None` when nothing plays.
    pub fn sound(&mut self, request: SampleRequest<'_>, beatmap_hitsounds: bool) -> Option<usize> {
        let SampleFound::File(key, bytes) = self.chain.sample(request, beatmap_hitsounds)? else { return None };
        if let Some(i) = self.sounds.iter().position(|s| *s == key) {
            return Some(i);
        }
        self.files.entry(key.clone()).or_insert(bytes);
        self.sounds.push(key);
        Some(self.sounds.len() - 1)
    }

    /// A sample from lazer's resources alone (`AudioManager.Samples`, not
    /// a skin lookup).
    pub fn resource_sound(&mut self, name: &str) -> Option<usize> {
        let key = format!("res-sample:{name}");
        if let Some(i) = self.sounds.iter().position(|s| *s == key) {
            return Some(i);
        }
        let bytes = sample(name)?;
        self.files.entry(key.clone()).or_insert(bytes);
        self.sounds.push(key);
        Some(self.sounds.len() - 1)
    }

    // A rank file may also supply another sprite, even at a different scale.
    fn exclusive_texture(&self, index: usize) -> bool {
        !self.shared_files.contains(&self.textures[index].file)
    }

    pub(super) fn add(&mut self, key: String, scale: f32, read: impl FnOnce() -> Option<Vec<u8>>) -> Option<usize> {
        if self.files.contains_key(&key) {
            self.shared_files.insert(key.clone());
        } else {
            self.files.insert(key.clone(), read()?);
        }
        if let Some(&i) = self.index.get(&(key.clone(), scale.to_bits())) {
            return Some(i);
        }
        let i = self.textures.len();
        self.textures.push(TextureRef { file: key.clone(), scale });
        self.index.insert((key, scale.to_bits()), i);
        Some(i)
    }

    pub(super) fn source_texture(&mut self, source: usize, texture: &Texture) -> Option<usize> {
        let chain = self.chain;
        let source = &chain.sources()[source];
        self.add(file_key(&texture.file), texture.scale, || source.read(&texture.file))
    }

    /// `ISkinSource.GetTexture` through the chain.
    pub fn texture(&mut self, name: &str) -> Option<usize> {
        let (source, texture) = self.chain.texture(name)?;
        self.source_texture(source, &texture)
    }

    fn frames(&mut self, source: usize, textures: &[Texture], looping: bool, frame_length: Option<f64>) -> Option<Anim> {
        let frames: Vec<usize> = textures.iter().filter_map(|t| self.source_texture(source, t)).collect();
        (!frames.is_empty()).then(|| Anim { frames, frame_length: frame_length.unwrap_or(SIXTY_FRAME_TIME), looping })
    }

    /// `GetAnimation(name, animatable, looping, frameLength)` through the
    /// chain: one source supplies every frame.
    pub fn animation(&mut self, name: &str, animatable: bool, looping: bool, frame_length: Option<f64>) -> Option<Anim> {
        let (source, textures) = self.chain.animation(name, animatable)?;
        self.frames(source, &textures, looping, frame_length)
    }

    /// The number of frames `GetAnimation(name, true, …)` would have.
    pub fn frame_count(&self, name: &str) -> usize {
        self.chain.animation(name, true).map_or(0, |(_, t)| t.len())
    }

    /// `GetAnimation` on one source alone.
    pub fn source_animation(&mut self, source: usize, name: &str, looping: bool, frame_length: Option<f64>) -> Option<Anim> {
        let textures = self.chain.sources()[source].frames(name, true);
        self.frames(source, &textures, looping, frame_length)
    }

    /// The glyph stores `requests` draw from, each with only the pages of
    /// its characters, in lazer's store order.
    pub fn text_fonts(
        &mut self, resources: &ResourceDll, framework: Option<&ResourceDll>, requests: &[(FontUsage, &str)],
    ) -> Vec<(String, FontRef)> {
        use super::fonts::{asset_path, Catalog, FONT_STORES};
        let catalog = Catalog::load(resources, framework);
        let providers = catalog.providers(requests);
        providers
            .into_iter()
            .enumerate()
            .filter(|(i, chars)| !chars.is_empty() && catalog.is_present(*i))
            .filter_map(|(i, chars)| {
                let (name, in_framework, stem) = FONT_STORES[i];
                let dll = if in_framework { framework? } else { resources };
                let path = asset_path(dll, stem)?;
                Some((name.to_string(), self.font(dll, &path, &chars)?))
            })
            .collect()
    }

    /// A glyph store and the pages the characters `chars` sit on. An
    /// empty slice retains every page for text supplied by the renderer.
    pub fn font(&mut self, dll: &ResourceDll, path: &str, chars: &[char]) -> Option<FontRef> {
        let bytes = dll.read(path).ok()??;
        let font = crate::framework::bmfont::BmFont::parse(&bytes).ok()?;
        let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
        let key = format!("font:{path}");
        let mut pages = vec![None; font.pages.len()];
        for (page, name) in font.pages.iter().enumerate() {
            if !chars.is_empty() && !chars.iter().any(|&ch| font.glyph(ch).is_some_and(|glyph| usize::from(glyph.page) == page)) {
                continue;
            }
            let page_path = format!("{dir}/{name}");
            pages[page] = self.add(format!("font:{page_path}"), 1.0, || dll.read(&page_path).ok().flatten());
        }
        self.files.insert(key.clone(), bytes);
        Some(FontRef { file: key, pages })
    }
}

fn piece(provider: Provider) -> Piece {
    match provider {
        Provider::Legacy(_) | Provider::LegacyJudgement(..) => Piece::Legacy,
        Provider::Argon(_) => Piece::Argon,
        Provider::Empty => Piece::Empty,
        Provider::Default => Piece::Default,
    }
}

fn float(chain: &SkinChain, lookup: ManiaLookup, column: usize) -> Option<f32> {
    match chain.mania_config(lookup, column) {
        Some(Value::Float(v)) => Some(v),
        _ => None,
    }
}

/// The stage lookups (`ColumnFlow`, `Column`, `Stage`,
/// `HitPositionPaddedContainer`) and the component providers.
pub fn stage_spec(chain: &SkinChain) -> StageSpec {
    let keys = chain.keys();
    let columns = (0..keys)
        .map(|i| {
            let special = is_special(keys, i);
            ColumnSpec {
                width: float(chain, ManiaLookup::ColumnWidth, i)
                    .unwrap_or(if special { SPECIAL_COLUMN_WIDTH } else { COLUMN_WIDTH }),
                left_spacing: float(chain, ManiaLookup::LeftColumnSpacing, i).unwrap_or(COLUMN_SPACING),
                right_spacing: float(chain, ManiaLookup::RightColumnSpacing, i).unwrap_or(COLUMN_SPACING),
                accent: match chain.mania_config(ManiaLookup::ColumnBackgroundColour, i) {
                    Some(Value::Colour(c)) => c,
                    _ => [0, 0, 0, 255],
                },
                special,
            }
        })
        .collect();
    let p = |c| piece(chain.component(c));
    StageSpec {
        columns,
        hit_position: float(chain, ManiaLookup::HitPosition, 0).unwrap_or(HIT_TARGET_POSITION),
        padding_top: float(chain, ManiaLookup::StagePaddingTop, 0).unwrap_or(0.0),
        padding_bottom: float(chain, ManiaLookup::StagePaddingBottom, 0).unwrap_or(0.0),
        pieces: Pieces {
            column_background: p(Component::ColumnBackground),
            hit_target: p(Component::HitTarget),
            key_area: p(Component::KeyArea),
            note: p(Component::Note),
            hold_note_head: p(Component::HoldNoteHead),
            hold_note_tail: p(Component::HoldNoteTail),
            hold_note_body: p(Component::HoldNoteBody),
            hit_explosion: p(Component::HitExplosion),
            stage_background: p(Component::StageBackground),
            stage_foreground: p(Component::StageForeground),
            bar_line: p(Component::BarLine),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rank_files_shared_with_other_elements_must_stay_eager() {
        let chain = SkinChain::new(4, None, Vec::new(), None);
        let mut assets = Assets::new(&chain);
        for scale in [1.0, 2.0] {
            let key = format!("sprite-{scale}");
            let rank = assets.add(key.clone(), 2.0, || Some(vec![0])).unwrap();
            assert!(assets.exclusive_texture(rank));
            let other = assets.add(key, scale, || unreachable!()).unwrap();
            assert!(!assets.exclusive_texture(rank));
            assert!(!assets.exclusive_texture(other));
        }
    }

    #[test]
    fn replay_display_name_does_not_change_the_stored_identity_or_require_song_select() {
        let mut replay = crate::osr::Replay::parse(include_bytes!(
            "../../tests/fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr"
        )).unwrap();
        let profile = crate::songselect_data::Profile { name: Some("  昵称  ".into()), ..Default::default() };
        let original = replay.player_name.clone();
        let name = display_name(&profile, Some(&replay));
        assert_eq!(name, "昵称");
        let chain = SkinChain::new(4, None, Vec::new(), None);
        let mut assets = Assets::new(&chain);
        let mut scene = SceneSpec::new(StageSpec::unskinned(4), Settings::default());
        scene.leaderboard = Some(leaderboard(&mut assets, None, "", false, Some(&replay), name));
        assert_eq!(scene.leaderboard.as_ref().unwrap().display_name.as_deref(), Some("昵称"));
        assert!(scene.select.is_none());
        assert!(crate::lazer_play::overlay_texts(&scene).iter().any(|(font, s)| {
            *font == FontUsage::torus("SemiBold") && s.contains("昵称")
        }));
        assert_eq!(super::super::leaderboard::replay_key(&replay).0, original);
        assert_eq!(display_name(&Default::default(), Some(&replay)), original);
        assert!(leaderboard(&mut assets, None, "", false, None, name).display_name.is_none());
        replay.player_name.clear();
        assert_eq!(display_name(&Default::default(), Some(&replay)), "Guest");
    }

    #[test]
    #[cfg(windows)]
    fn platform_offset_follows_experimental_wasapi() {
        assert_eq!(super::platform_offset("AudioUseExperimentalWasapi = True
"), -10.0);
        assert_eq!(super::platform_offset("AudioUseExperimentalWasapi = False
"), 15.0);
        assert_eq!(super::platform_offset(""), 15.0);
    }
}
