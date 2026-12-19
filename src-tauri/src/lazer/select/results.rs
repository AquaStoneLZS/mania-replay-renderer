//! Resolve the results screen (L4.3) from the local installation: the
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
use crate::lazer_play::select::{results::{OtherScore, ResultsSpec}, spec::status};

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
    tr: &impl Fn(&str, &str) -> String, assets: &mut Assets<'_>, dll: Option<&ResourceDll>,
) -> ResultsSpec {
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
        .map(|local| format!("Played on {}", super::super::localisation::played_on(local, culture, settings.prefer_24_hour_time)))
        .unwrap_or_default();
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
    ResultsSpec {
        title: pick(&metadata.title_unicode, &metadata.title),
        artist: pick(&metadata.artist_unicode, &metadata.artist),
        difficulty: own.difficulty_name.clone(),
        creator: metadata.author.clone(),
        stars,
        stored_stars: own.star_rating,
        pp_dimmed: !grants || unranked_mod,
        username: replay.map(|r| r.player_name.clone()).unwrap_or_default(),
        played_on,
        headers: [accuracy.to_uppercase(), combo.to_uppercase(), pp.to_uppercase()],
        titles: [title_case(&combo), title_case(&accuracy)],
        results_upper: names.map(str::to_uppercase),
        results_title: names.map(title_case),
        mods: overlay.map(|o| o.mods.clone()).unwrap_or_default(),
        others,
        in_collection,
        favourite: set.online_id > 0,
    }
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
    fn title_case_keeps_capital_words() {
        assert_eq!(title_case("Max Combo"), "Max Combo");
        assert_eq!(title_case("max combo"), "Max Combo");
        assert_eq!(title_case("OK"), "OK");
        assert_eq!(title_case("准确率"), "准确率");
    }
}
