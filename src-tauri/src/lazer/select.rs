//! Resolves lazer's song select on the native side (decision D14): the
//! carousel window around the replay's beatmap, each panel's text, star
//! ratings, local rank and background.

use std::collections::HashMap;

use super::{
    carousel::{column_count, local_top_ranks, status, Criteria, GroupInputs, GroupKind, GroupMode, Item, Library, Presented},
    install,
    library,
    localisation::Localiser,
    play::Assets,
    realm::Realm,
    resources::ResourceDll,
};
use crate::lazer_play::select::spec::{
    BeatmapDetails, BeatmapPanel, CarouselSpec, GroupKind as SpecGroupKind, GroupPanel, Labels, PanelSpec, SelectSpec,
};
use crate::lazer_play::{settings::BeatmapDetailTab, Settings};

mod chrome;
mod loader;
mod results;

pub use loader::epilepsy_warning;

/// Panels beyond the selection path that can still reach the screen: half
/// the carousel (`visibleHalfHeight` 364) over the 69-unit pitch of
/// standalone panels, with room for the preload band.
const WINDOW_MARGIN: usize = 12;
/// Panels around a resting position that stay long enough to load their
/// background and receive their mod-adjusted stars: the six either side
/// of the centre on screen, and two more.
const NEAR_MARGIN: usize = 8;
/// Panel backgrounds are cropped to lazer's 512:80 and shipped at most this
/// wide (the panel is at most 700 UI units, about 1000 px at 1080p).
const BACKGROUND_WIDTH: u32 = 1024;
const SPACING: f32 = crate::lazer_play::select::carousel::SPACING;

/// The scene for the chart with this MD5; `None` when lazer's library does
/// not show it (hidden or filtered out). A chart lazer has not imported is
/// listed from `set_files` (its set's files as (name, path)) as lazer would
/// list it right after importing it (`folder_set`). `data_dir` is lazer's
/// data folder ([`install::data_root`]); when its database is missing or
/// unreadable the library is empty, so only that listed chart shows.
pub fn select_spec(
    data_dir: Option<&std::path::Path>,
    assets: &mut Assets<'_>, settings: &Settings, md5: &str, chart: &crate::osu::Beatmap, set_files: &[(String, std::path::PathBuf)],
    replay: Option<&crate::osr::Replay>, auto_rate: f64,
    culture: &str, dll: Option<&ResourceDll>, replay_overlay: Option<&crate::lazer_play::replay_overlay::ReplaySpec>,
    beatmap_offset: f64, epilepsy: bool, username: &str, avatar_path: Option<&std::path::Path>,
) -> Option<SelectSpec> {
    let (rate, mods) = replay.map_or((auto_rate, 0), |r| (f64::from(r.rate()), r.mods));
    let dir = data_dir?.to_path_buf();
    let realm_path = dir.join("client.realm");
    let realm = realm_path.is_file()
        .then(|| Realm::open(&realm_path).map_err(|e| eprintln!("warning: lazer song select: {e}")).ok())
        .flatten();
    let realm = realm.as_ref();
    let mut library = realm
        .and_then(|realm| Library::read(realm).map_err(|e| eprintln!("warning: lazer song select: {e}")).ok())
        .unwrap_or_default();
    let now_stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map_or((0, 0), |d| (d.as_secs() as i64, d.subsec_nanos() as i32));
    let beatmap = match library.find_md5(md5) {
        Some(beatmap) => beatmap,
        None => library.add_folder_set(set_files, md5, now_stamp)?,
    };
    let library = library;
    let criteria = Criteria::from_settings(&settings.select);
    let localiser = install::app_dir().map(|app| Localiser::open(&app, culture));
    let tr = |lookup: &str, fallback: &str| localiser.as_ref().and_then(|l| l.get(lookup)).unwrap_or_else(|| fallback.to_string());
    // What the grouping reads besides the library: only the modes that use
    // a table read it. Offline there are no favourites.
    let table_error = |what: &str, e: String| eprintln!("warning: lazer {what} unreadable for grouping: {e}");
    let collections = match realm {
        Some(realm) if criteria.group == GroupMode::Collections => library::collections(realm).unwrap_or_else(|e| {
            table_error("collections", e);
            Vec::new()
        }),
        _ => Vec::new(),
    };
    let top_ranks = match realm {
        Some(realm) if criteria.group == GroupMode::RankAchieved => local_top_ranks(realm, &criteria.ruleset).unwrap_or_else(|e| {
            table_error("scores", e);
            HashMap::new()
        }),
        _ => HashMap::new(),
    };
    let status_title = |s: i64| status_name(s, &tr);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let inputs = GroupInputs {
        now, culture, tr: &tr, status_title: &status_title, collections, top_ranks, favourite_sets: Default::default(),
    };
    let presented = Presented::new(&library, &criteria, &inputs);
    let selected_item = presented.find(beatmap)?;
    let expanded = match presented.items[selected_item] {
        Item::Beatmap { group, .. } => group,
        _ => None,
    };
    let group_panel = |def: usize, nested: usize, is_expanded: bool| {
        let def = &presented.defs[def];
        PanelSpec::Group(GroupPanel {
            kind: match def.kind {
                GroupKind::Plain => SpecGroupKind::Plain,
                GroupKind::Status(s) => SpecGroupKind::Status(s),
                GroupKind::Stars(n) => SpecGroupKind::Stars(n),
                GroupKind::Rank(rank) => SpecGroupKind::Rank(rank_name(rank).to_string()),
            },
            title: def.title.clone(),
            count: group_digits(nested),
            expanded: is_expanded,
        })
    };
    // `IsVisible`: group headers, and beatmaps of no group or the expanded one.
    let visible: Vec<usize> = (0..presented.items.len())
        .filter(|&i| match presented.items[i] {
            Item::Group { .. } => true,
            Item::Beatmap { group, .. } => group.is_none() || group == expanded,
            Item::Set { .. } => false,
        })
        .collect();
    let at = |item: usize| visible.iter().position(|&v| v == item);
    let selected = at(selected_item)?;
    let set = library.beatmaps[beatmap].set;
    let rows: Vec<usize> = visible.iter().enumerate()
        .filter(|&(_, &item)| matches!(presented.items[item], Item::Beatmap { beatmap: b, .. } if library.beatmaps[b].set == set))
        .map(|(i, _)| i)
        .collect();
    let low = rows.iter().copied().min().unwrap_or(selected).min(selected).saturating_sub(WINDOW_MARGIN);
    let high = (rows.iter().copied().max().unwrap_or(selected).max(selected) + WINDOW_MARGIN).min(visible.len() - 1);
    let near = |i: usize| rows.iter().chain(std::iter::once(&selected)).any(|&r| r.abs_diff(i) <= NEAR_MARGIN);

    let unicode = super::localisation::show_unicode();
    let ranks = realm.map_or_else(|| Ok(HashMap::new()), guest_top_ranks).unwrap_or_else(|e| {
        eprintln!("warning: lazer local ranks unreadable: {e}");
        HashMap::new()
    });

    let is_group = |i: usize| matches!(presented.items[visible[i]], Item::Group { .. });
    let height = |i: usize| if is_group(i) { 54.0 } else { 72.0 };
    // Unselected spacing (`GetSpacingBetweenPanels` away from the selection).
    let gap = |a: usize, b: usize| if is_group(a) != is_group(b) { SPACING * 2.0 } else { -SPACING };
    let mut before = 0.0;
    for i in 0..low {
        before += height(i) + gap(i, i + 1);
    }
    let mut after = 0.0;
    for i in high + 1..visible.len() {
        after += gap(i - 1, i) + height(i);
    }

    let mut items = Vec::with_capacity(high - low + 1);
    for i in low..=high {
        items.push(match presented.items[visible[i]] {
            Item::Group { def, nested } => group_panel(def, nested, Some(visible[i]) == expanded),
            Item::Beatmap { beatmap: b, .. } => {
                let near = near(i);
                PanelSpec::Beatmap(beatmap_panel(&library, b, &criteria, &tr, unicode, &ranks, near, assets, &dir))
            }
            Item::Set { .. } => unreachable!("sets are not visible with difficulties split out"),
        });
    }
    if rate != 1.0 {
        mod_stars(&library, &visible, &presented, low, &mut items, near, rate, &dir);
    }
    let timing = crate::lazer_play::timing::ControlPoints::from_chart(chart)
        .timing
        .iter()
        .map(|p| (p.time, p.beat_length, p.numerator))
        .collect();
    let ruleset_icon = dll.and_then(|dll| {
        let path = "Textures/Icons/RulesetMania.png";
        assets.add(format!("res:{path}"), 2.0, || dll.read(path).ok().flatten())
    });
    // The wedges for each beatmap the selection can rest on.
    let selected_mods = settings.select.detail_mods_filter.then(|| {
        crate::lazer_play::replay_overlay::replay_mods(mods, replay.map_or(0, |r| r.osu_version), replay.and_then(|r| r.score_info_json.as_deref()))
            .into_iter().map(|m| m.acronym).collect::<std::collections::BTreeSet<_>>()
    });
    let tab = settings.beatmap_detail_tab;
    let details: Vec<BeatmapDetails> = rows.iter().chain(std::iter::once(&selected)).copied()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(|i| match presented.items[visible[i]] {
            Item::Beatmap { beatmap: b, .. } => match &items[i - low] {
                PanelSpec::Beatmap(panel) => beatmap_details(&library, b, i - low, panel, rate, mods, &tr, unicode, &dir)
                    .map(|mut details| {
                        if tab == BeatmapDetailTab::Local {
                            details.scores = realm
                                .map_or_else(|| Ok(Vec::new()), |realm| {
                                    local_rows(realm, &library.beatmaps[b], settings, selected_mods.as_ref(), assets, dll)
                                })
                                .unwrap_or_else(|e| {
                                    eprintln!("warning: lazer local scores unreadable: {e}");
                                    Vec::new()
                                });
                        }
                        details
                    }),
                PanelSpec::Group(_) => None,
            },
            _ => None,
        })
        .collect();
    // `OsuIconMapping` descriptions name the textures.
    let icons = ["play", "clock", "metronome"].map(|name| {
        let dll = dll?;
        let path = format!("Textures/Icons/{name}.png");
        assets.add(format!("res:{path}"), 2.0, || dll.read(&path).ok().flatten())
    });
    let wedge = |key: &str, fallback: &str| tr(&format!("osu.Game.Resources.Localisation.BeatmapLeaderboardWedge:{key}"), fallback);
    let song_select = |key: &str, fallback: &str| tr(&format!("osu.Game.Resources.Localisation.SongSelect:{key}"), fallback);
    let beatmapsets = |key: &str, fallback: &str| tr(&format!("osu.Game.Resources.Localisation.Web.Beatmapsets:{key}"), fallback);
    let sort_mode = if tab == BeatmapDetailTab::Local { settings.select.leaderboard_sort_mode.as_str() } else { "Score" };
    let labels = Labels {
        details: song_select("details", "Details"),
        ranking: song_select("ranking", "Ranking"),
        ranking_tab: tab != BeatmapDetailTab::Details,
        selected_mods: tr("osu.Game.Resources.Localisation.UserInterface:selected_mods", "Selected Mods"),
        sort: wedge("sort", "Sort"),
        sort_value: match sort_mode {
            "Accuracy" => wedge("accuracy", "Accuracy"),
            "MaxCombo" => wedge("max_combo", "Max Combo"),
            "Misses" => wedge("misses", "Misses"),
            "Date" => wedge("date", "Date"),
            _ => wedge("score", "Score"),
        },
        scope: wedge("scope", "Scope"),
        scope_value: match tab {
            BeatmapDetailTab::Details | BeatmapDetailTab::Local => wedge("local", "Local"),
            BeatmapDetailTab::Global => wedge("global", "Global"),
            BeatmapDetailTab::Country => wedge("country", "Country"),
            BeatmapDetailTab::Friends => wedge("friend", "Friend"),
            BeatmapDetailTab::Team => wedge("team", "Team"),
        },
        combo: tr("osu.Game.Resources.Localisation.Web.Beatmapsets:show.scoreboard.headers.combo", "Max Combo").to_uppercase(),
        accuracy: tr("osu.Game.Resources.Localisation.Web.Beatmapsets:show.scoreboard.headers.accuracy", "Accuracy").to_uppercase(),
        no_records: tr("osu.Game.Resources.Localisation.Leaderboard:no_records_yet", "No records yet!"),
        creator: tr("osu.Game.Resources.Localisation.EditorSetup:creator", "Creator"),
        genre: beatmapsets("show.info.genre", "Genre"),
        source: beatmapsets("show.info.source", "Source"),
        language: beatmapsets("show.info.language", "Language"),
        submitted: song_select("submitted", "Submitted"),
        ranked: song_select("ranked", "Ranked"),
        mapper_tags: beatmapsets("show.info.mapper_tags", "Mapper Tags"),
        user_tags: beatmapsets("show.info.user_tags", "User Tags"),
    };
    let mut resource = |path: &str, scale: f32| {
        let dll = dll?;
        assets.add(format!("res:{path}"), scale, || dll.read(path).ok().flatten())
    };
    let guest_avatar = resource("Textures/Online/avatar-guest.png", 1.0);
    let mod_background = resource("Textures/Icons/BeatmapDetails/mod-icon.png", 2.0);
    let mod_extender = resource("Textures/Icons/BeatmapDetails/mod-icon-extender.png", 2.0);
    let metadata = &library.beatmaps[beatmap].metadata;
    let mut loader = loader::resolve(&library, beatmap, settings, replay_overlay, beatmap_offset, epilepsy, unicode, &tr, assets, dll);
    if let Some(own) = details.iter().find(|d| d.item == selected - low) {
        loader.stars = own.stars;
    }
    let results_start = assets.texture_count();
    let results = results::resolve(
        realm, &library, beatmap, loader.stars, settings, replay, replay_overlay, culture, unicode, &tr, assets, dll, username,
    );
    assets.results = results_start..assets.texture_count();
    // The logo's visualiser runs on through the loader.
    let (chrome, preview_ms) = chrome::resolve(
        &library, beatmap, &presented, &dir, chart, replay, rate, replay_overlay, settings, &tr, assets, dll, loader.push(), username, avatar_path,
    );
    Some(SelectSpec {
        carousel: CarouselSpec {
            before,
            after,
            items,
            selected: selected - low,
            rows: rows.iter().map(|r| r - low).collect(),
            update_hz: update_hz(),
        },
        timing,
        rate,
        preview_ms: preview_ms.unwrap_or(metadata.preview_time.max(0) as f64),
        ruleset_icon,
        details,
        icons,
        labels,
        guest_avatar,
        mod_background,
        mod_extender,
        classic_score_display: settings.classic_score_display,
        detail_mods_filter: settings.select.detail_mods_filter,
        chrome: Some(chrome),
        loader: Some(loader),
        sounds: ui_sounds(assets, results.layout),
        results: Some(results),
    })
}

/// The UI samples: `AudioManager.Samples` reads lazer's resources;
/// the accuracy circle's and the applause are skinnable (the user's skin
/// chain, outside the beatmap's). Lazer source: see `lazer_play::select::sounds`
/// and osu.Game/Screens/Ranking/ResultsScreen.cs (`PlayApplause`: the legacy
/// `applause` first from rank B), osu.Game/Screens/RankingV2/SkinnableApplauseSample.cs
/// and Argon/{ArgonScoreRankDisplay,ArgonTotalScorePanel,ArgonScoreStatisticsGrid}.cs.
fn ui_sounds(
    assets: &mut Assets<'_>, layout: crate::lazer_play::select::results::ResultsLayout,
) -> crate::lazer_play::select::sounds::UiSounds {
    use super::skin::chain::SampleRequest;
    use crate::lazer_play::select::{results::ResultsLayout, sounds::UiSounds};
    let mut skinned = |names: &[&str]| assets.sound(SampleRequest::Names(names), false);
    let mut sounds = UiSounds::default();
    if layout != ResultsLayout::Legacy {
        sounds.swoosh_up = skinned(&["Results/swoosh-up"]);
        sounds.score_tick = skinned(&["Results/score-tick"]);
        sounds.badge_dink = skinned(&["Results/badge-dink"]);
        sounds.badge_dink_max = skinned(&["Results/badge-dink-max"]);
        for (i, kind) in ["fail-d", "fail", "pass", "pass-ss"].into_iter().enumerate() {
            if i != 0 || layout == ResultsLayout::Original {
                sounds.rank_impact[i] = skinned(&[&format!("Results/rank-impact-{kind}")]);
            }
        }
    }
    // D … XH.
    for (rank, kind) in ["d", "c", "b", "a", "s"].into_iter().enumerate() {
        let named = format!("Results/applause-{kind}");
        sounds.applause[rank] = if rank >= 2 { skinned(&["applause", &named]) } else { skinned(&[&named]) };
    }
    let s = sounds.applause[4];
    sounds.applause[5..].fill(s);
    sounds.select_difficulty = assets.resource_sound("SongSelect/select-difficulty");
    sounds.confirm_selection = assets.resource_sound("SongSelect/confirm-selection");
    sounds.leaderboard_score = assets.resource_sound("SongSelect/leaderboard-score");
    match layout {
        ResultsLayout::Original => {
            sounds.overlay_pop_in = assets.resource_sound("UI/overlay-pop-in");
            sounds.panel_top_appear = assets.resource_sound("Results/score-panel-top-appear");
        }
        ResultsLayout::Argon => {
            sounds.rank_swoosh_in = assets.resource_sound("Results/V2/rank-swoosh-in");
            sounds.total_score_tick = assets.resource_sound("Results/V2/score-tick");
            sounds.perfect = assets.resource_sound("UI/bss-complete");
            sounds.item_swap = assets.resource_sound("UI/item-swap");
        }
        ResultsLayout::Legacy => {}
    }
    sounds
}

/// Lazer source: osu.Game/Extensions/TimeDisplayExtensions.cs.
/// `ToShortRelativeTime(TimeSpan.FromSeconds(30))` of a UTC time against
/// `now` (both Unix seconds), with Humanizer's `ToQuantity` plurals.
fn short_relative_time(time: i64, now: i64) -> String {
    if time < -62_135_510_400 {
        return "-".into();
    }
    let difference = now - time;
    if difference < 30 {
        return "now".into();
    }
    let quantity = |n: i64, unit: &str| if n == 1 { format!("1 {unit}") } else { format!("{n} {unit}s") };
    if difference < 60 {
        return quantity(difference, "sec");
    }
    if difference < 3600 {
        return quantity(difference / 60, "min");
    }
    if difference < 86400 {
        return quantity(difference / 3600, "hr");
    }
    // Calendar months back from now (`AddMonths`: the day clamped).
    let civil = |s: i64| {
        let days = s.div_euclid(86400);
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        (yoe + era * 400 + i64::from(m <= 2), m, d, s.rem_euclid(86400))
    };
    let (ny, nm, nd, nt) = civil(now);
    let months_back = |k: i64| {
        let total = ny * 12 + (nm - 1) - k;
        let (y, m) = (total.div_euclid(12), total.rem_euclid(12) + 1);
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        let len = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(m - 1) as usize];
        (y, m, nd.min(len), nt)
    };
    let then = civil(time);
    if then > months_back(1) {
        let days = difference / 86400;
        return if days < 2 { "1dy".into() } else { format!("{days}dys") };
    }
    for months in 1..=11 {
        if then > months_back(months + 1) {
            return if months == 1 { "1mo".into() } else { format!("{months}mos") };
        }
    }
    let mut years = 1;
    while then <= months_back(12 * (years + 1)) {
        years += 1;
    }
    if years == 1 { "1yr".into() } else { format!("{years}yrs") }
}

/// Lazer source: osu.Game/Rulesets/Scoring/HitResult.cs and
/// osu.Game/Scoring/ScoreInfoExtensions.cs (`IsPerfect`).
const COMBO_RESULTS: [&str; 11] = [
    "miss", "meh", "ok", "good", "great", "perfect", "large_tick_hit", "large_tick_miss", "legacy_combo_increase",
    "combo_break", "slider_tail_hit",
];

/// Lazer source: osu.Game/Online/Leaderboards/LeaderboardManager.cs
/// (local scope) and osu.Game/Scoring/ScoreInfoExtensions.cs (ordering).
fn local_rows(
    realm: &Realm, beatmap: &super::carousel::Beatmap, settings: &Settings, selected_mods: Option<&std::collections::BTreeSet<&str>>,
    assets: &mut Assets<'_>, dll: Option<&ResourceDll>,
) -> Result<Vec<crate::lazer_play::select::spec::ScoreRow>, String> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut rows = Vec::new();
    for row in realm.table("Score")?.rows() {
        if row.bool("DeletePending")? {
            continue;
        }
        let Some(info) = row.link("BeatmapInfo")? else { continue };
        if info.uuid("ID")? != Some(beatmap.id) || row.string("BeatmapHash")? != Some(beatmap.hash.as_str()) {
            continue;
        }
        if row.link("Ruleset")?.map(|r| r.string("ShortName")).transpose()?.flatten() != Some("mania") {
            continue;
        }
        let user = row.link("User")?;
        let username = user.map(|u| u.string("Username")).transpose()?.flatten().unwrap_or_default().to_string();
        let country = user.map(|u| u.string("CountryCode")).transpose()?.flatten().unwrap_or("Unknown").to_string();
        let total = row.int("TotalScore")?.unwrap_or(0);
        let combo = row.int("MaxCombo")?.unwrap_or(0);
        let accuracy = row.double("Accuracy")?.unwrap_or(0.0);
        let date = row.timestamp("Date")?.unwrap_or((0, 0));
        let maximum: serde_json::Value = serde_json::from_str(row.string("MaximumStatistics")?.unwrap_or("{}")).unwrap_or_default();
        let max_combo: i64 = COMBO_RESULTS.iter().filter_map(|k| maximum.get(*k).and_then(|v| v.as_i64())).sum();
        let mods: Vec<serde_json::Value> = serde_json::from_str(row.string("Mods")?.unwrap_or("[]")).unwrap_or_default();
        if selected_mods.is_some_and(|selected| mods.iter().filter_map(|m| m.get("acronym").and_then(|a| a.as_str())).collect::<std::collections::BTreeSet<_>>() != *selected) {
            continue;
        }
        let icons = score_mod_icons(&mods, assets, dll);
        let flag = dll.and_then(|dll| {
            let path = format!("Textures/Flags/{country}.png");
            let asset = |assets: &mut Assets<'_>, path: &str| assets.add(format!("res:{path}"), 2.0, || dll.read(path).ok().flatten());
            asset(assets, &path).or_else(|| asset(assets, "Textures/Flags/__.png"))
        });
        let misses = if settings.select.leaderboard_sort_mode == "Misses" {
            let stats: serde_json::Value = serde_json::from_str(row.string("Statistics")?.unwrap_or("{}")).unwrap_or_default();
            stats.get("miss").and_then(|v| v.as_i64()).unwrap_or(0)
        } else {
            0
        };
        // Lazer source: osu.Game/Scoring/ScoreManager.cs,
        // osu.Game/Scoring/Legacy/ScoreInfoExtensions.cs (mania keeps the
        // standardised total in both modes), osu.Game/Utils/FormatUtils.cs.
        rows.push(((total, accuracy, combo, misses, date), crate::lazer_play::select::spec::ScoreRow {
            username,
            flag,
            date: short_relative_time(date.0, now),
            combo: format!("{combo}x"),
            combo_perfect: combo == max_combo,
            accuracy: format!("{:.2}%", (accuracy * 10000.0).floor() / 100.0),
            accuracy_perfect: accuracy == 1.0,
            total: group_digits(total.max(0) as usize),
            rank: rank_name(row.int("Rank")?.unwrap_or(-1)).to_string(),
            mods: icons,
        }));
    }
    rows.sort_by(|(a, _), (b, _)| {
        let total = || b.0.cmp(&a.0);
        match settings.select.leaderboard_sort_mode.as_str() {
            "Accuracy" => b.1.total_cmp(&a.1).then_with(total),
            "MaxCombo" => b.2.cmp(&a.2).then_with(total),
            "Misses" => a.3.cmp(&b.3).then_with(total),
            "Date" => b.4.cmp(&a.4),
            _ => total(),
        }
    });
    Ok(rows.into_iter().map(|(_, row)| row).collect())
}

/// A stored score's `Mods` JSON as `ModIcon`s, in `AsOrdered` order.
fn score_mod_icons(
    mods: &[serde_json::Value], assets: &mut Assets<'_>, dll: Option<&ResourceDll>,
) -> Vec<crate::lazer_play::replay_overlay::ModIconSpec> {
    use crate::lazer_play::replay_overlay::{find, ModIconSpec};
    let mut icons = mods.iter().filter_map(|m| {
        let def = find(m.get("acronym")?.as_str()?)?;
        let settings = m.get("settings").and_then(|s| s.as_object());
        let speed = settings.and_then(|s| s.get("speed_change")).and_then(|v| v.as_f64());
        let icon = dll.and_then(|dll| {
            let path = format!("Textures/Icons/Mods/{}.png", def.icon);
            assets.add(format!("res:{path}"), 2.0, || dll.read(&path).ok().flatten())
        });
        let default_speed = match def.acronym {
            "DT" | "NC" => Some(1.5),
            "HT" | "DC" => Some(0.75),
            _ => None,
        };
        Some((def.acronym, ModIconSpec {
            kind: def.kind,
            icon,
            // `ModRateAdjust.ExtendedIconInformation`.
            extended: speed.filter(|s| default_speed.is_some_and(|d| *s != d)).map_or_else(String::new, |s| format!("{s:.2}x")),
            adjusted: settings.is_some_and(|s| !s.is_empty()),
        }))
    }).collect::<Vec<_>>();
    // Lazer source: osu.Game/Rulesets/Mods/ModExtensions.cs.
    icons.sort_by_key(|(acronym, icon)| (icon.kind, *acronym));
    icons.into_iter().map(|(_, icon)| icon).collect()
}

/// `IBeatmapDifficultyInfo.DifficultyRange` (two linear pieces around 5).
fn difficulty_range(difficulty: f64, (min, mid, max): (f64, f64, f64)) -> f64 {
    let d = (difficulty - 5.0) / 5.0;
    if difficulty > 5.0 {
        mid + (max - mid) * d
    } else if difficulty < 5.0 {
        mid + (mid - min) * d
    } else {
        mid
    }
}

/// `IBeatmapDifficultyInfo.InverseDifficultyRange`.
fn inverse_difficulty_range(value: f64, (min, mid, max): (f64, f64, f64)) -> f64 {
    if (value - mid).signum() == (max - mid).signum() {
        (value - mid) / (max - mid) * 5.0 + 5.0
    } else {
        (value - mid) / (mid - min) * 5.0 + 5.0
    }
}

/// `ManiaHitWindows.PERFECT_WINDOW_RANGE`.
const PERFECT_WINDOW_RANGE: (f64, f64, f64) = (22.4, 19.4, 13.9);

/// `ManiaRuleset.GetAdjustedDisplayDifficulty` for HR / EZ (the only
/// difficulty mods a replay carries here): (OD, HP) as floats.
fn adjusted_difficulty(od: f32, hp: f32, mods: u32) -> (f32, f32) {
    use crate::mods::bits::{EASY, HARD_ROCK};
    // `ModHardRock` / `ModEasy.ApplyToDifficulty` (ADJUST_RATIO 1.4 / 0.5).
    let hp = if mods & HARD_ROCK != 0 {
        (hp * 1.4).min(10.0)
    } else if mods & EASY != 0 {
        hp * 0.5
    } else {
        hp
    };
    let mut perfect = difficulty_range(f64::from(od), PERFECT_WINDOW_RANGE);
    if mods & HARD_ROCK != 0 {
        perfect /= 1.4;
    } else if mods & EASY != 0 {
        perfect /= 1.0 / 1.4;
    }
    (inverse_difficulty_range(perfect, PERFECT_WINDOW_RANGE) as f32, hp)
}

/// `TimeSpan.ToFormattedDuration` below a day.
fn formatted_duration(ms: f64) -> String {
    let total = (ms / 1000.0).floor().max(0.0) as i64;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h >= 1 { format!("{h:02}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

#[allow(clippy::too_many_arguments)]
fn beatmap_details(
    library: &Library, b: usize, item: usize, panel: &BeatmapPanel, rate: f64, mods: u32,
    tr: &impl Fn(&str, &str) -> String, unicode: bool, dir: &std::path::Path,
) -> Option<BeatmapDetails> {
    let beatmap = &library.beatmaps[b];
    let set = &library.sets[beatmap.set];
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or((0, 0), |d| (d.as_secs() as i64, d.subsec_nanos() as i32));
    let bytes = std::fs::read(library.file_path(dir, &beatmap.hash)?).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let chart = crate::osu::Beatmap::parse(text.strip_prefix('\u{feff}').unwrap_or(&text)).ok()?;
    // `updateLengthAndBpmStatistics`.
    use crate::lazer_play::timing;
    let points = timing::ControlPoints::from_chart(&chart);
    let lengths = points.timing.iter().map(|p| p.beat_length);
    let shortest = lengths.clone().fold(None, |m: Option<f64>, l| Some(m.map_or(l, |m| m.min(l)))).unwrap_or(1000.0);
    let longest = lengths.fold(None, |m: Option<f64>, l| Some(m.map_or(l, |m| m.max(l)))).unwrap_or(1000.0);
    let round_bpm = |bpm: f64| (bpm * rate).round_ties_even() as i64;
    let (max, min) = (round_bpm(60000.0 / shortest), round_bpm(60000.0 / longest));
    let common = round_bpm(60000.0 / timing::most_common_beat_length(&points, timing::last_object_time(&chart)));
    let bpm = if min == max {
        min.to_string()
    } else {
        let mostly = tr("osu.Game.Resources.Localisation.SongSelect:mostly_bpm", "mostly {0}").replace("{0}", &common.to_string());
        format!("{min}-{max} ({mostly})")
    };
    // `ManiaBeatmap.GetStatistics`.
    let holds = chart.hit_objects.iter().filter(|o| matches!(o.kind, crate::osu::ObjectKind::Hold { .. })).count();
    let notes = chart.hit_objects.len() - holds;
    let sum = (notes + holds).max(1) as f32;
    let stat = |key: &str, fallback: &str| tr(&format!("osu.Game.Resources.Localisation.BeatmapStatisticStrings:{key}"), fallback);
    let song_select = |key: &str, fallback: &str| tr(&format!("osu.Game.Resources.Localisation.SongSelect:{key}"), fallback);
    let (od, hp) = adjusted_difficulty(beatmap.overall_difficulty, beatmap.drain_rate, mods);
    let keys = column_count(beatmap) as f32;
    let pick = |unicode_form: &str, plain: &str| if unicode && !unicode_form.is_empty() { unicode_form.to_string() } else { plain.to_string() };
    Some(BeatmapDetails {
        item,
        status: beatmap.status,
        status_text: status_name(beatmap.status, tr).to_uppercase(),
        // `working.Value.Metadata`: the beatmap's own.
        title: pick(&beatmap.metadata.title_unicode, &beatmap.metadata.title),
        artist: pick(&beatmap.metadata.artist_unicode, &beatmap.metadata.artist),
        length: formatted_duration((beatmap.length / rate).round_ties_even()),
        bpm,
        stored_stars: panel.stored_stars,
        stars: panel.stars,
        difficulty: beatmap.difficulty_name.clone(),
        mapper: beatmap.metadata.author.clone(),
        counts: vec![
            (stat("notes", "Notes"), notes.to_string(), notes as f32 / sum),
            (stat("hold_notes", "Hold Notes"), holds.to_string(), holds as f32 / sum),
        ],
        attributes: vec![
            (song_select("key_count", "Key Count"), keys, keys, 18.0),
            (song_select("accuracy", "Accuracy"), beatmap.overall_difficulty, od, 10.0),
            (song_select("hp_drain", "HP Drain"), beatmap.drain_rate, hp, 10.0),
        ],
        scores: Vec::new(),
        // `BeatmapMetadataWedge.updateDisplay`: `Tags.Split(' ')` keeps
        // empty entries; the set's dates go through `DrawableDate`.
        source: beatmap.metadata.source.clone(),
        tags: if beatmap.metadata.tags.is_empty() { Vec::new() } else { beatmap.metadata.tags.split(' ').map(str::to_string).collect() },
        user_tags: beatmap.metadata.user_tags.clone(),
        submitted: set.date_submitted.map(|d| humanize_date(d, now)),
        ranked: set.date_ranked.map(|d| humanize_date(d, now)),
    })
}

/// `DrawableDate`'s text: Humanizer's `DateTimeOffset.Humanize()` against
/// `now` (both realm timestamps, UTC), with its default strategy
/// (`DateTimeHumanizeAlgorithms.DefaultHumanize`) and neutral English
/// resources. Lazer's culture `zh` has no Humanizer satellite, so .NET
/// falls back to these; other languages' Humanizer strings are not read.
///
/// Lazer source: osu.Game/Graphics/DrawableDate.cs,
/// osu.Game/Utils/HumanizerUtils.cs; Humanizer 3.0.10 (MIT):
/// DateTimeHumanizeStrategy/DateTimeHumanizeAlgorithms.cs,
/// Localisation/ResourceKeys.DateHumanize.cs, Properties/Resources.resx.
fn humanize_date(input: super::carousel::Timestamp, now: super::carousel::Timestamp) -> String {
    const TICKS: i64 = 10_000_000;
    let ticks = |(s, n): super::carousel::Timestamp| s * TICKS + i64::from(n) / 100;
    let future = input > now;
    let span = (ticks(now) - ticks(input)).abs();
    let total_ms = span as f64 / 10_000.0;
    let (total_s, total_min, total_h, total_d) = (total_ms / 1000.0, total_ms / 60_000.0, total_ms / 3_600_000.0, total_ms / 86_400_000.0);
    // `TimeSpan` components.
    let (seconds, minutes, hours, days_part) = (span / TICKS % 60, span / TICKS / 60 % 60, span / TICKS / 3600 % 24, span / TICKS / 86_400);
    // UTC calendar dates (`DateTime.Date`) and `AddMonths(±1)` with the day clamped.
    let civil = |s: i64| {
        let z = s.div_euclid(86_400) + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        (yoe + era * 400 + i64::from(m <= 2), m, d)
    };
    let (by, bm, bd) = civil(now.0);
    let shifted = {
        let total = by * 12 + (bm - 1) + if future { 1 } else { -1 };
        let (y, m) = (total.div_euclid(12), total.rem_euclid(12) + 1);
        let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
        let len = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][(m - 1) as usize];
        (y, m, bd.min(len))
    };
    let same_month = shifted == civil(input.0);
    let calendar_days = (input.0.div_euclid(86_400) - now.0.div_euclid(86_400)).abs();

    let date = |unit: &str, count: i64| -> String {
        if count == 0 {
            return "now".into();
        }
        if count == 1 {
            let single = match unit {
                "second" => "one second",
                "minute" => "a minute",
                "hour" => "an hour",
                "month" => "one month",
                "year" => "one year",
                _ => return (if future { "tomorrow" } else { "yesterday" }).into(),
            };
            return format!("{single} {}", if future { "from now" } else { "ago" });
        }
        format!("{count} {unit}s {}", if future { "from now" } else { "ago" })
    };
    if total_ms < 500.0 {
        return date("second", 0);
    }
    if total_s < 60.0 {
        return date("second", seconds);
    }
    if total_s < 120.0 {
        return date("minute", 1);
    }
    if total_min < 60.0 {
        return date("minute", minutes);
    }
    if total_min < 90.0 {
        return date("hour", 1);
    }
    if total_h < 24.0 {
        return date("hour", hours);
    }
    if total_h < 48.0 {
        return date("day", calendar_days);
    }
    if total_d < 28.0 {
        return date("day", days_part);
    }
    if total_d < 30.0 {
        return if same_month { date("month", 1) } else { date("day", days_part) };
    }
    if total_d < 345.0 {
        return date("month", (total_d / 29.5).floor() as i64);
    }
    date("year", ((total_d / 365.0).floor() as i64).max(1))
}

/// `N0` with the invariant group separator.
fn group_digits(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `BeatmapOnlineStatus.GetLocalisableDescription()`.
fn status_name(s: i64, tr: &impl Fn(&str, &str) -> String) -> String {
    let web = |key: &str, fallback: &str| tr(&format!("osu.Game.Resources.Localisation.Web.Beatmapsets:show.status.{key}"), fallback);
    match s {
        status::LOCALLY_MODIFIED => tr("osu.Game.Resources.Localisation.SongSelect:locally_modified", "Local"),
        status::NONE => tr("osu.Game.Resources.Localisation.SongSelect:status_unknown", "Unknown"),
        status::GRAVEYARD => web("graveyard", "Graveyard"),
        status::WIP => web("wip", "WIP"),
        status::PENDING => web("pending", "Pending"),
        status::RANKED => web("ranked", "Ranked"),
        status::APPROVED => web("approved", "Approved"),
        status::QUALIFIED => web("qualified", "Qualified"),
        _ => web("loved", "Loved"),
    }
}

/// `ScoreRank` names by value (F = −1 … XH = 7).
fn rank_name(rank: i64) -> &'static str {
    match rank {
        0 => "D",
        1 => "C",
        2 => "B",
        3 => "A",
        4 => "S",
        5 => "SH",
        6 => "X",
        7 => "XH",
        _ => "F",
    }
}

/// `PanelLocalRankDisplay`: per beatmap hash, the rank of the top mania
/// score (`TotalScore`, then the earliest) by the local user, which is the
/// guest offline (`UserID <= 1`).
fn guest_top_ranks(realm: &Realm) -> Result<HashMap<String, i64>, String> {
    let mut best: HashMap<String, (i64, std::cmp::Reverse<(i64, i32)>, i64)> = HashMap::new();
    for row in realm.table("Score")?.rows() {
        if row.bool("DeletePending")? {
            continue;
        }
        if row.link("Ruleset")?.map(|r| r.string("ShortName")).transpose()?.flatten() != Some("mania") {
            continue;
        }
        let user = row.link("User")?.map(|u| u.int("OnlineID")).transpose()?.flatten().unwrap_or(1);
        if user > 1 {
            continue;
        }
        let Some(hash) = row.string("BeatmapHash")? else { continue };
        let key = (row.int("TotalScore")?.unwrap_or(0), std::cmp::Reverse(row.timestamp("Date")?.unwrap_or((0, 0))));
        let rank = row.int("Rank")?.unwrap_or(-1);
        let entry = best.entry(hash.to_string()).or_insert((key.0, key.1, rank));
        if (key.0, key.1) > (entry.0, entry.1) {
            *entry = (key.0, key.1, rank);
        }
    }
    Ok(best.into_iter().map(|(hash, (_, _, rank))| (hash, rank)).collect())
}

#[allow(clippy::too_many_arguments)]
fn beatmap_panel(
    library: &Library, b: usize, criteria: &Criteria, tr: &impl Fn(&str, &str) -> String, unicode: bool,
    ranks: &HashMap<String, i64>, near: bool, assets: &mut Assets<'_>, dir: &std::path::Path,
) -> BeatmapPanel {
    let beatmap = &library.beatmaps[b];
    let set = library.set_metadata(beatmap.set).cloned().unwrap_or_default();
    let pick = |unicode_form: &str, plain: &str| if unicode && !unicode_form.is_empty() { unicode_form.to_string() } else { plain.to_string() };
    let mapped_by = tr("osu.Game.Resources.Localisation.Web.Beatmapsets:show.details.mapped_by", "mapped by {0}");
    let mut spread: Vec<f64> = library.sets[beatmap.set].beatmaps.iter()
        .filter(|&&other| other != b)
        .map(|&other| &library.beatmaps[other])
        .filter(|other| other.ruleset == criteria.ruleset
            || (criteria.allow_converted && other.ruleset_online_id == 0 && criteria.ruleset_online_id != 0))
        .map(|other| other.star_rating)
        .collect();
    spread.sort_by(|a, b| a.total_cmp(b));
    let background = near.then(|| panel_background(library, b, dir, assets)).flatten();
    BeatmapPanel {
        title: pick(&set.title_unicode, &set.title),
        artist: pick(&set.artist_unicode, &set.artist),
        difficulty: beatmap.difficulty_name.clone(),
        author: mapped_by.replace("{0}", &beatmap.metadata.author),
        status: beatmap.status,
        status_text: status_name(beatmap.status, tr).to_uppercase(),
        stored_stars: beatmap.star_rating,
        stars: beatmap.star_rating,
        key_count: format!("[{}K] ", column_count(beatmap)),
        rank: ranks.get(&beatmap.hash).map(|&r| rank_name(r).to_string()),
        background,
        spread,
    }
}

/// The difficulty cache's ratings for the replay's rate, for the panels
/// that stay long enough to receive them, computed across threads.
#[allow(clippy::too_many_arguments)]
fn mod_stars(
    library: &Library, visible: &[usize], presented: &Presented, low: usize, items: &mut [PanelSpec],
    near: impl Fn(usize) -> bool, rate: f64, dir: &std::path::Path,
) {
    let jobs: Vec<(usize, std::path::PathBuf)> = (0..items.len())
        .filter(|&k| near(low + k))
        .filter_map(|k| match presented.items[visible[low + k]] {
            Item::Beatmap { beatmap, .. } => Some((k, library.file_path(dir, &library.beatmaps[beatmap].hash)?)),
            _ => None,
        })
        .collect();
    if jobs.is_empty() {
        return;
    }
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(jobs.len());
    let results: Vec<(usize, f64)> = std::thread::scope(|scope| {
        let handles: Vec<_> = jobs.chunks(jobs.len().div_ceil(threads)).map(|chunk| {
            scope.spawn(move || chunk.iter().filter_map(|(k, path)| {
                let bytes = std::fs::read(path).ok()?;
                let text = String::from_utf8_lossy(&bytes);
                let chart = crate::osu::Beatmap::parse(text.strip_prefix('\u{feff}').unwrap_or(&text)).ok()?;
                Some((*k, crate::lazer_play::difficulty::Difficulty::new(&chart, rate).full.stars))
            }).collect::<Vec<_>>())
        }).collect();
        handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    for (k, stars) in results {
        if let PanelSpec::Beatmap(panel) = &mut items[k] {
            panel.stars = stars;
        }
    }
}

/// `BeatmapPanelBackgroundTextureLoaderStore`: the background cropped to
/// the middle rows at 512:80, shipped as a JPEG at most
/// [`BACKGROUND_WIDTH`] (times the render scale) wide.
fn panel_background(library: &Library, b: usize, dir: &std::path::Path, assets: &mut Assets<'_>) -> Option<usize> {
    let beatmap = &library.beatmaps[b];
    let name = &beatmap.metadata.background_file;
    if name.is_empty() {
        return None;
    }
    let files = &library.sets[beatmap.set].files;
    let (_, hash) = files.iter().find(|(file, _)| file.eq_ignore_ascii_case(name))?;
    let path = library.file_path(dir, hash)?;
    let key = format!("panel-bg:{hash}");
    let max_width = (BACKGROUND_WIDTH as f32 * crate::gpu::render_scale()).round() as u32;
    assets.add(key, 1.0, || {
        let image = image::load_from_memory(&std::fs::read(&path).ok()?).ok()?;
        let (w, h) = (image.width(), image.height());
        let usable = ((f64::from(w) * 80.0 / 512.0).ceil() as u32).min(h);
        let cropped = image.crop_imm(0, (h - usable) / 2, w, usable);
        let scaled = if w > max_width {
            cropped.resize(max_width, u32::MAX, image::imageops::FilterType::Triangle)
        } else {
            cropped
        };
        let mut out = std::io::Cursor::new(Vec::new());
        scaled.to_rgb8().write_to(&mut out, image::ImageFormat::Jpeg).ok()?;
        Some(out.into_inner())
    })
}

/// The update thread's rate for the user's frame limiter and display.
fn update_hz() -> f64 {
    let setting = super::localisation::framework_setting;
    update_rate(
        setting("FrameSync").as_deref().unwrap_or("Limit2x"),
        setting("ExecutionMode").as_deref() == Some("SingleThread"),
        display_refresh_rate(),
    )
}

/// `MaximumUpdateHz`. osu-framework source:
/// osu.Framework/Platform/GameHost.cs `updateFrameSyncMode`
/// (`maximum_sane_fps` is `GameThread.DEFAULT_ACTIVE_HZ`).
fn update_rate(frame_sync: &str, single_thread: bool, refresh_rate: f64) -> f64 {
    const MAXIMUM_SANE_FPS: f64 = 1000.0;
    // For invalid refresh rates the source assumes 60 Hz.
    let refresh_rate = if refresh_rate <= 0.0 { 60.0 } else { refresh_rate };
    let mut draw = refresh_rate;
    let mut update = draw * 2.0;
    match frame_sync {
        "VSync" => {
            draw = f64::from(i32::MAX);
            update *= 2.0;
        }
        "VSyncVRR" => {
            draw = (refresh_rate * 0.985).min((refresh_rate - 2.0).max(0.0));
            update = draw * 4.0;
        }
        "Limit2x" => {
            draw *= 2.0;
            update *= 2.0;
        }
        "Limit4x" => {
            draw *= 4.0;
            update *= 4.0;
        }
        "Limit8x" => {
            draw *= 8.0;
            update *= 8.0;
        }
        "Unlimited" => {
            draw = f64::from(i32::MAX);
            update = f64::from(i32::MAX);
        }
        _ => {}
    }
    let (draw, update) = (draw.min(MAXIMUM_SANE_FPS), update.min(MAXIMUM_SANE_FPS));
    if single_thread { draw } else { update }
}

/// The primary display's current refresh rate (0 when unknown).
#[cfg(windows)]
fn display_refresh_rate() -> f64 {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS};
    let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
    // A null device name is the display the calling thread is on; the
    // output is an initialised buffer of the size it states.
    let ok = unsafe { EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut mode) } != 0;
    // 0 and 1 stand for the hardware default.
    if ok && mode.dmDisplayFrequency > 1 { f64::from(mode.dmDisplayFrequency) } else { 0.0 }
}

#[cfg(not(windows))]
fn display_refresh_rate() -> f64 {
    0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_rate_follows_the_frame_limiter_and_display() {
        assert_eq!(update_rate("Limit2x", false, 60.0), 240.0);
        assert_eq!(update_rate("Limit2x", false, 165.0), 660.0);
        assert_eq!(update_rate("Limit2x", false, 0.0), 240.0);
        assert_eq!(update_rate("Limit2x", true, 60.0), 120.0);
        assert_eq!(update_rate("Limit2x", false, 300.0), 1000.0);
        assert_eq!(update_rate("VSync", false, 60.0), 240.0);
        assert_eq!(update_rate("Limit8x", false, 60.0), 960.0);
        assert_eq!(update_rate("Unlimited", false, 60.0), 1000.0);
    }

    #[test]
    fn hard_rock_shortens_the_perfect_window_and_raises_drain() {
        use crate::mods::bits::{EASY, HARD_ROCK};
        assert_eq!(adjusted_difficulty(8.0, 7.0, 0), (8.0, 7.0));
        let (od, hp) = adjusted_difficulty(8.0, 8.0, HARD_ROCK);
        // 16.1 ms / 1.4 = 11.5 ms, past OD 10's 13.9: (11.5 − 19.4) / (13.9 − 19.4) · 5 + 5.
        assert!((od - 12.1818).abs() < 1e-3, "{od}");
        assert_eq!(hp, 10.0);
        assert_eq!(adjusted_difficulty(5.0, 6.0, EASY).1, 3.0);
        assert_eq!(formatted_duration(225_400.0), "03:45");
        assert_eq!(formatted_duration(3_725_000.0), "01:02:05");
    }

    #[test]
    fn relative_time_steps_through_units_and_calendar_months() {
        let day = 86_400;
        // 2026-11-28 00:00:00 UTC.
        let now = 1_795_824_000;
        assert_eq!(short_relative_time(now - 10, now), "now");
        assert_eq!(short_relative_time(now - 90, now), "1 min");
        assert_eq!(short_relative_time(now - 5 * 3600, now), "5 hrs");
        assert_eq!(short_relative_time(now - day - 10, now), "1dy");
        assert_eq!(short_relative_time(now - 10 * day, now), "10dys");
        assert_eq!(short_relative_time(now - 45 * day, now), "1mo");
        assert_eq!(short_relative_time(now - 400 * day, now), "1yr");
        assert_eq!(short_relative_time(now - 800 * day, now), "2yrs");
    }

    #[test]
    fn dates_humanise_like_humanizer_default_strategy() {
        let day = 86_400;
        // 2026-12-01 12:00 UTC.
        let now = (1_796_126_400, 0);
        let ago = |s: i64| humanize_date((now.0 - s, 0), now);
        assert_eq!(ago(0), "now");
        assert_eq!(ago(1), "one second ago");
        assert_eq!(ago(45), "45 seconds ago");
        assert_eq!(ago(90), "a minute ago");
        assert_eq!(ago(30 * 60), "30 minutes ago");
        assert_eq!(ago(80 * 60), "an hour ago");
        assert_eq!(ago(5 * 3600), "5 hours ago");
        // 24–48 h counts calendar days: 13:00 two days back is 47 h ago.
        assert_eq!(ago(30 * 3600), "yesterday");
        assert_eq!(ago(47 * 3600), "2 days ago");
        assert_eq!(ago(10 * day), "10 days ago");
        // 28–29 days: a month only on the same day of the previous month.
        assert_eq!(ago(29 * day), "29 days ago");
        // 2026-02-01 12:00 against 2026-03-01 13:00: 28.04 days, same month.
        assert_eq!(humanize_date((1_769_947_200, 0), (1_772_370_000, 0)), "one month ago");
        assert_eq!(ago(100 * day), "3 months ago");
        assert_eq!(ago(344 * day), "11 months ago");
        assert_eq!(ago(345 * day), "one year ago");
        assert_eq!(ago(800 * day), "2 years ago");
        assert_eq!(humanize_date((now.0 + 3 * day, 0), now), "3 days from now");
    }

    #[test]
    fn counts_group_thousands() {
        assert_eq!(group_digits(1895), "1,895");
        assert_eq!(group_digits(63), "63");
        assert_eq!(group_digits(1_234_567), "1,234,567");
    }

    #[test]
    fn a_missing_database_still_lists_the_replayed_chart() {
        use md5::{Digest, Md5};
        const CHART: &str = "osu file format v14\n\n[General]\nAudioFilename: audio.mp3\nMode: 3\n\n\
            [Metadata]\nTitle:T\nArtist:A\nCreator:C\nVersion:V\n\n\
            [Difficulty]\nHPDrainRate:8\nCircleSize:4\nOverallDifficulty:8\nApproachRate:5\n\n\
            [TimingPoints]\n0,500,4,1,0,100,1,0\n\n[HitObjects]\n64,192,1000,1,0,0:0:0:0:\n";
        let root = std::env::temp_dir().join(format!("select-no-realm-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let chart_path = root.join("map.osu");
        std::fs::write(&chart_path, CHART).unwrap();
        let md5: String = Md5::digest(CHART.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
        let chart = crate::osu::Beatmap::parse(CHART).unwrap();
        let chain = super::super::skin::chain::SkinChain::new(4, None, Vec::new(), None);
        let files = vec![("map.osu".to_string(), chart_path)];
        let settings = Settings::default();
        let data = root.join("lazer-data");
        let select = |replay: Option<&crate::osr::Replay>, name: &str, v2| {
            let mut assets = Assets::new(&chain);
            let settings = Settings { use_results_v2: v2, ..settings.clone() };
            let profile = crate::songselect_data::Profile { name: Some(name.into()), ..Default::default() };
            let username = super::super::play::display_name(&profile, replay);
            select_spec(Some(&data), &mut assets, &settings, &md5, &chart, &files, replay, 1.0, "en", None, None,
                0.0, false, username, None).expect("the replayed chart is listed")
        };
        // lazer installed but never run: no `client.realm` in its data folder.
        let spec = select(None, "", false);
        assert!(spec.carousel.items.iter().any(|item| matches!(item, PanelSpec::Beatmap(_))));
        assert_eq!(spec.chrome.unwrap().toolbar.username, "Guest");
        assert!(spec.results.unwrap().username.is_empty());
        let replay = crate::osr::Replay::parse(include_bytes!(
            "../../tests/fixtures/Lylcaruis - Cardboard Box - He He He [SPEEEDDD!!!] (2023-09-29) OsuMania.osr"
        )).unwrap();
        for v2 in [false, true] {
            for (profile, expected) in [("   ", replay.player_name.as_str()), ("  自定义  ", "自定义")] {
                let spec = select(Some(&replay), profile, v2);
                let toolbar = spec.chrome.unwrap().toolbar;
                assert_eq!(toolbar.avatar, None);
                assert_eq!(toolbar.username, expected);
                assert_eq!(spec.results.unwrap().username, expected);
            }
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
