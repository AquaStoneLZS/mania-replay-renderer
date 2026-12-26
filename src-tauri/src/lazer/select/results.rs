//! Resolve the results screen from the local installation: the
//! beatmap's metadata, the replay's identity and the beatmap's other local
//! scores.
//!
//! Lazer source: osu.Game/Screens/Ranking/SoloResultsScreen.cs (`FetchScores`:
//! the song select's scope and exact mods, the presented score once, sorted by
//! `OrderByTotalScore`), osu.Game/Online/Leaderboards/LeaderboardManager.cs
//! (local scope), osu.Game/Scoring/ScoreInfoExtensions.cs, osu.Game/Screens/Ranking/
//! Expanded/{ExpandedPanelMiddleContent,PlayedOnText}.cs, osu.Game/Screens/Ranking/
//! Expanded/Statistics/PerformanceStatistic.cs (the dimmed PP),
//! osu.Game/Beatmaps/BeatmapOnlineStatus.cs (`GrantsPerformancePoints`), the mods'
//! `Ranked` (osu.Game/Rulesets/Mods/*.cs, osu.Game.Rulesets.Mania/Mods/*.cs),
//! osu.Game/Rulesets/Scoring/HitResult.cs, osu.Game/Screens/Ranking/FavouriteButton.cs
//! and osu.Game/Screens/Ranking/CollectionButton.cs (green when any collection holds
//! the beatmap's MD5).

use super::{Assets, Library, Realm, ResourceDll, Settings};
use crate::lazer_play::select::{results::{LegacyAssets, OtherScore, RANK_NAMES, ResultsLayout, ResultsSpec}, spec::status};

/// Mods whose `Ranked` holds with default settings (mania and the shared
/// ones); everything else (HR, RD, keys 1–3 and 10, DS, AT, CN, …) is not.
const RANKED: [&str; 20] = [
    "EZ", "NF", "HT", "DC", "DT", "NC", "HD", "FI", "FL", "SD", "PF", "MR", "CO", "MU", "AC",
    "4K", "5K", "6K", "7K", "8K",
];
const RANKED_9K: &str = "9K";

/// `TextInfo.ToTitleCase`: each word's first letter up and the rest down,
/// leaving all-capital words.
fn title_case(text: &str) -> String {
    text.split(' ')
        .map(|word| {
            if word.chars().any(char::is_lowercase) || word.chars().count() <= 1 {
                let mut chars = word.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect(),
                    None => String::new(),
                }
            } else {
                word.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve(
    realm: Option<&Realm>, library: &Library, beatmap: usize, stars: f64, settings: &Settings, replay: Option<&crate::osr::Replay>,
    overlay: Option<&crate::lazer_play::replay_overlay::ReplaySpec>, culture: &str, unicode: bool,
    tr: &impl Fn(&str, &str) -> String, assets: &mut Assets<'_>, dll: Option<&ResourceDll>, username: &str,
) -> ResultsSpec {
    let layout = assets.chain.results_layout(settings.use_results_v2);
    let loc = |key: &str, fallback: &str| tr(&format!("osu.Game.Resources.Localisation.ResultsScreen:{key}"), fallback);
    let own = &library.beatmaps[beatmap];
    let metadata = &own.metadata;
    let pick = |unicode_text: &str, text: &str| {
        if unicode && !unicode_text.is_empty() { unicode_text.to_string() } else { text.to_string() }
    };
    let header = |key: &str, fallback: &str| tr(&format!("osu.Game.Resources.Localisation.Web.Beatmapsets:show.scoreboard.headers.{key}"), fallback);
    let (accuracy, combo, pp) = (header("accuracy", "Accuracy"), header("combo", "Max Combo"), header("pp", "pp"));
    // `HitResult` descriptions (not localised), Perfect … Miss.
    let names = ["Perfect", "Great", "Good", "OK", "Meh", "Miss"];

    let replay_mods = replay.map(|r| crate::lazer_play::replay_overlay::replay_mods(r.mods, r.osu_version, r.score_info_json.as_deref()))
        .unwrap_or_default();
    let info = replay.and_then(|r| r.score_info_json.as_deref());
    let legacy = replay.is_some_and(|r| r.osu_version < crate::lazer_play::replay_overlay::FIRST_LAZER_VERSION);
    let unranked_mod = replay_mods.iter().any(|m| {
        // `PerformanceStatistic.hasUnrankedMods`: Classic is ignored on a
        // legacy score.
        if legacy && m.acronym == "CL" {
            return false;
        }
        let ranked = RANKED.contains(&m.acronym) || m.acronym == RANKED_9K;
        !ranked || crate::lazer_play::replay_overlay::has_non_default_settings(info, m.acronym)
    });
    let grants = own.status == status::RANKED || own.status == status::APPROVED;

    let played_on = replay
        .and_then(|r| super::super::localisation::local_time(r.timestamp_ticks))
        .map(|local| {
            let date = super::super::localisation::played_on(local, culture, settings.prefer_24_hour_time);
            match layout {
                ResultsLayout::Original => format!("Played on {date}"),
                ResultsLayout::Argon => loc("achieved_on_date", "Achieved on {0}").replace("{0}", &date),
                ResultsLayout::Legacy => date,
            }
        })
        .unwrap_or_default();
    let realm = realm.filter(|_| layout == ResultsLayout::Original);
    let exact_mods = settings.select.detail_mods_filter
        .then(|| replay_mods.iter().map(|m| m.acronym).collect::<std::collections::BTreeSet<_>>());
    // No database (lazer not run yet): no other scores, no collections.
    let others = realm.map_or_else(|| Ok(Vec::new()), |realm| other_scores(realm, own, replay, exact_mods.as_ref(), assets, dll)).unwrap_or_else(|e| {
        eprintln!("warning: lazer local scores unreadable: {e}");
        Vec::new()
    });
    let set = &library.sets[own.set];
    // `CollectionButton.collectionsChanged`: any collection holding the
    // beatmap's MD5.
    let in_collection = realm.map_or_else(|| Ok(Vec::new()), super::super::library::collections)
        .map(|collections| super::super::library::in_any_collection(&collections, &own.md5))
        .unwrap_or_else(|e| {
            eprintln!("warning: lazer collections unreadable: {e}");
            false
        });
    let mut spec = ResultsSpec {
        layout,
        title: pick(&metadata.title_unicode, &metadata.title),
        artist: pick(&metadata.artist_unicode, &metadata.artist),
        difficulty: own.difficulty_name.clone(),
        creator: metadata.author.clone(),
        stars,
        stored_stars: own.star_rating,
        pp_dimmed: !grants || unranked_mod,
        username: replay.map(|_| username.to_string()).unwrap_or_default(),
        played_on,
        headers: [accuracy.to_uppercase(), combo.to_uppercase(), pp.to_uppercase()],
        titles: [title_case(&combo), title_case(&accuracy)],
        results_upper: names.map(str::to_uppercase),
        results_title: names.map(title_case),
        mods: overlay.map(|o| o.mods.clone()).unwrap_or_default(),
        others,
        in_collection,
        favourite: set.online_id > 0,
        ..Default::default()
    };
    if layout == ResultsLayout::Original {
        return spec;
    }
    spec.buttons = [
        loc("ranking_footer_button_text", "Ranking"),
        loc("more_statistics_footer_button_text", "More statistics"),
        loc("catalogue_footer_button_text", "Catalogue"),
        loc("watch_replay_footer_button_text", "Watch replay"),
        loc("play_again_footer_button_text", "Play again"),
    ];
    if layout == ResultsLayout::Argon {
        spec.headers[2] = loc("performance_points_header", "Performance").to_uppercase();
        spec.mods_label = header("mods", "Mods").to_uppercase();
        spec.ranks = RANK_NAMES.map(|name| classic_texture(assets, dll, &format!("ranking-{name}")));
        let mut perfect = |name| {
            let path = format!("Textures/Icons/Ranking/perfect-{name}.png");
            assets.add(format!("res:{path}"), 2.0, || dll?.read(&path).ok().flatten())
        };
        spec.perfect_star = perfect("star");
        spec.perfect_sparkle = perfect("sparkle");
        spec.perfect_text = perfect("text");
    } else {
        spec.ranks = RANK_NAMES.map(|name| skin_texture(assets, &format!("ranking-{name}")));
        let online = loc("legacy_online_ranking_button_text", "▼ Online Ranking ▼");
        spec.legacy = Some(legacy_assets(assets, dll, replay, online));
    }
    spec
}

/// lazer source: osu.Game/Screens/RankingV2/{Argon/ArgonScoreRankDisplay,
/// Legacy/LegacyRankingBackgroundOverlay}.cs, DefaultClassicSkin.
fn classic_texture(assets: &mut Assets<'_>, dll: Option<&ResourceDll>, name: &str) -> Option<usize> {
    let dll = dll?;
    let folder = crate::lazer::skin::info::SkinKind::Classic.resource_folder()?;
    [("@2x", 2.0), ("", 1.0)].into_iter().find_map(|(suffix, scale)| {
        let path = format!("{folder}/{name}{suffix}.png");
        assets.add(format!("res:{path}"), scale, || dll.read(&path).ok().flatten())
    })
}

fn skin_texture(assets: &mut Assets<'_>, name: &str) -> Option<usize> {
    let (source, texture) = assets.chain.results_sources().find_map(|(i, s)| s.texture(name).map(|t| (i, t)))?;
    assets.source_texture(source, &texture)
}

/// lazer source: osu.Game/Screens/RankingV2/Legacy/{LegacyRankingPanel,
/// LegacyRankingButton,LegacyRankingHealthGraph}.cs, osu.Game/Skinning/LegacySpriteText.cs.
fn legacy_assets(assets: &mut Assets<'_>, dll: Option<&ResourceDll>, replay: Option<&crate::osr::Replay>, online: String) -> LegacyAssets {
    use crate::lazer_play::hud::legacy::{Digits, GLYPHS};
    let chain = assets.chain;
    let setting = |key: &str| chain.results_sources().filter(|(_, s)| s.is_legacy())
        .find_map(|(_, s)| s.config.settings.get(key).map(String::as_str));
    let prefix = setting("ScorePrefix").unwrap_or("score");
    let score = Digits {
        glyphs: GLYPHS.map(|symbol| skin_texture(assets, &format!("{prefix}-{symbol}"))),
        overlap: setting("ScoreOverlap").and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or_default(),
    };
    LegacyAssets {
        modern: chain.results_sources().find_map(|(_, s)| s.legacy_version()).is_some_and(|v| v > 1.0),
        score,
        online,
        button: ["button-left", "button", "button-right"].map(|name| skin_texture(assets, name)),
        overlay: classic_texture(assets, dll, "ranking-background-overlay"),
        title: skin_texture(assets, "ranking-title"),
        panel: skin_texture(assets, "ranking-panel"),
        graph: skin_texture(assets, "ranking-graph"),
        perfect: skin_texture(assets, "ranking-perfect"),
        replay: skin_texture(assets, "ranking-replay").or_else(|| skin_texture(assets, "pause-replay")),
        elements: ["mania-hit300", "mania-hit200", "mania-hit50", "mania-hit300g", "mania-hit100", "mania-hit0",
            "ranking-maxcombo", "ranking-accuracy"].map(|name| {
            skin_texture(assets, name).or_else(|| skin_texture(assets, &format!("{name}-0")))
        }),
        health: replay.map(|r| health_graph(&r.lifebar_raw)).unwrap_or_default(),
    }
}

/// LegacyRankingHealthGraph.getDownsampledGraph. Scan twice so even a long
/// replay only allocates the sampled points, never a second full HP history.
fn health_graph(raw: &str) -> Vec<[f32; 2]> {
    let points = raw.split(',').filter_map(|point| {
        let (t, hp) = point.trim().split_once('|')?;
        let (t, hp) = (t.parse::<f64>().ok()?, hp.parse::<f32>().ok()?);
        (t.is_finite() && hp.is_finite()).then_some((t, hp.clamp(0.0, 1.0)))
    });
    let mut iter = points.clone();
    let Some((start, _)) = iter.next() else { return Vec::new() };
    let (mut end, mut count) = (start, 1);
    for (t, _) in iter {
        end = t;
        count += 1;
    }
    if end <= start || !(end - start).is_finite() {
        return Vec::new();
    }
    let mut stride = 1;
    while count / stride > 100 {
        stride *= 2;
    }
    points.step_by(stride).map(|(t, hp)| [((t - start) / (end - start)).clamp(0.0, 1.0) as f32, 1.0 - hp]).collect()
}

/// The beatmap's local mania scores other than the replay's, sorted by
/// `OrderByTotalScore` (total, online ID, date).
fn other_scores(
    realm: &Realm, beatmap: &super::super::carousel::Beatmap, replay: Option<&crate::osr::Replay>,
    exact_mods: Option<&std::collections::BTreeSet<&str>>, assets: &mut Assets<'_>, dll: Option<&ResourceDll>,
) -> Result<Vec<OtherScore>, String> {
    // The replay's own row, if lazer stored it: same player, time (to the
    // second) and max combo.
    let replay_key = replay.map(super::super::leaderboard::replay_key);
    let mut rows = Vec::new();
    let mut skipped_own = false;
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
        let mods: Vec<serde_json::Value> = serde_json::from_str(row.string("Mods")?.unwrap_or("[]")).unwrap_or_default();
        if exact_mods.is_some_and(|exact| mods.iter().filter_map(|m| m.get("acronym").and_then(|a| a.as_str())).collect::<std::collections::BTreeSet<_>>() != *exact) {
            continue;
        }
        let user = row.link("User")?;
        let username = user.map(|u| u.string("Username")).transpose()?.flatten().unwrap_or_default().to_string();
        let max_combo = row.int("MaxCombo")?.unwrap_or(0);
        let date = row.timestamp("Date")?.unwrap_or((0, 0));
        if !skipped_own && super::super::leaderboard::is_replay_row(replay_key, &username, date.0, max_combo) {
            skipped_own = true;
            continue;
        }
        let statistics: serde_json::Value = serde_json::from_str(row.string("Statistics")?.unwrap_or("{}")).unwrap_or_default();
        let counts = ["perfect", "great", "good", "ok", "meh", "miss"]
            .map(|k| statistics.get(k).and_then(|v| v.as_u64()).unwrap_or(0) as u32);
        let online = row.int("OnlineID")?.unwrap_or(-1);
        let total = row.int("TotalScore")?.unwrap_or(0);
        rows.push(((total, online, date), OtherScore {
            username,
            total,
            rank: super::rank_name(row.int("Rank")?.unwrap_or(-1)).to_string(),
            max_combo,
            accuracy: row.double("Accuracy")?.unwrap_or(0.0),
            counts,
            mods: super::score_mod_icons(&mods, assets, dll),
        }));
    }
    rows.sort_by(|(a, _), (b, _)| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    Ok(rows.into_iter().map(|(_, score)| score).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_graph_is_normalised_and_bounded() {
        assert!(health_graph("1|1,1|0,").is_empty());
        assert_eq!(health_graph("10|1,NaN|0,20|0.25,"), [[0.0, 0.0], [1.0, 0.75]]);
        let input: String = (0..401).map(|i| format!("{i}|0.5,")).collect();
        let graph = health_graph(&input);
        assert_eq!(graph.len(), 101);
        assert_eq!(graph.last(), Some(&[1.0, 0.5]));
    }

    #[test]
    fn title_case_keeps_capital_words() {
        assert_eq!(title_case("Max Combo"), "Max Combo");
        assert_eq!(title_case("max combo"), "Max Combo");
        assert_eq!(title_case("OK"), "OK");
        assert_eq!(title_case("准确率"), "准确率");
    }
}
