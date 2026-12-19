//! Local gameplay scores from the read-only Realm snapshot.

use super::realm::Realm;
use crate::lazer_play::hud::leaderboard::Score;

pub(super) const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;

/// How a replay is recognised among stored Realm scores: (player name,
/// date to the second, max combo).
pub(super) type ReplayKey<'a> = (&'a str, i64, i64);

pub(super) fn replay_key(replay: &crate::osr::Replay) -> ReplayKey<'_> {
    (replay.player_name.as_str(), (replay.timestamp_ticks - UNIX_EPOCH_TICKS) / 10_000_000, i64::from(replay.max_combo))
}

/// Whether a stored score (name, Realm date seconds, max combo) is the replay.
pub(super) fn is_replay_row(key: Option<ReplayKey<'_>>, name: &str, seconds: i64, combo: i64) -> bool {
    key.is_some_and(|(n, s, c)| n == name && s == seconds && c == combo)
}

/// Lazer source: osu.Game/Online/Leaderboards/LeaderboardManager.cs (Local)
/// and osu.Game/Screens/Play/Leaderboards/SoloGameplayLeaderboardProvider.cs.
/// The local result contains all matching scores. The scroll view limits
/// the visible rows, and the current replay is inserted by the HUD.
/// 用户裁定 2026-12-07：偏离 lazer。SoloGameplayLeaderboardProvider.cs
/// (tag 2026.1117.0-lazer) does not exclude the replay being played from the
/// local list; here the first stored score matching `replay` is dropped so the
/// board does not show it twice.
pub(super) fn local_scores(realm: &Realm, md5: &str, replay: Option<&crate::osr::Replay>) -> Result<Vec<Score>, String> {
    let own_key = replay.map(replay_key);
    let mut skipped_own = false;
    let mut beatmap_id = None;
    for beatmap in realm.table("Beatmap")?.rows() {
        if beatmap.string("MD5Hash")? != Some(md5) {
            continue;
        }
        let Some(set) = beatmap.link("BeatmapSet")? else { continue };
        if set.bool("DeletePending")? {
            continue;
        }
        beatmap_id = beatmap.uuid("ID")?;
        break;
    }
    let Some(beatmap_id) = beatmap_id else { return Ok(Vec::new()) };

    let mut scores = Vec::new();
    for row in realm.table("Score")?.rows() {
        if row.bool("DeletePending")? {
            continue;
        }
        let Some(beatmap) = row.link("BeatmapInfo")? else { continue };
        if beatmap.uuid("ID")? != Some(beatmap_id) || beatmap.string("Hash")? != row.string("BeatmapHash")? {
            continue;
        }
        let Some(ruleset) = row.link("Ruleset")? else { continue };
        if ruleset.string("ShortName")? != Some("mania") {
            continue;
        }
        let name = row.link("User")?.map(|user| user.string("Username")).transpose()?.flatten().unwrap_or_default();
        let score = Score {
            username: name.to_string(),
            total: row.int("TotalScore")?.ok_or("realm: score missing TotalScore")?,
            accuracy: row.double("Accuracy")?.ok_or("realm: score missing Accuracy")?,
            combo: row.int("MaxCombo")?.ok_or("realm: score missing MaxCombo")?,
        };
        let online_id = row.int("OnlineID")?.unwrap_or(-1);
        let date = row.timestamp("Date")?.ok_or("realm: score missing Date")?;
        if !skipped_own && is_replay_row(own_key, &score.username, date.0, score.combo) {
            skipped_own = true;
            continue;
        }
        // Lazer source: osu.Game/Scoring/ScoreInfoExtensions.cs and
        // osu.Game/Screens/Play/Leaderboards/GameplayLeaderboardScore.cs.
        // Stable sort by the provider key, preserving the input sort's ID
        // and full timestamp when the provider keys themselves tie.
        let tiebreaker = if online_id > 0 { online_id } else { date.0 - i64::from(date.1 < 0) };
        scores.push((score, tiebreaker, online_id, date));
    }
    scores.sort_by_key(|(score, tiebreaker, online_id, date)| {
        (std::cmp::Reverse(score.total), *tiebreaker, *online_id, *date)
    });
    Ok(scores.into_iter().map(|(score, ..)| score).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_row_matches_on_name_second_and_combo() {
        let ticks = UNIX_EPOCH_TICKS + 1_700_000_000 * 10_000_000 + 9_999_999;
        let replay = crate::osr::Replay {
            mode: 3, osu_version: 0, beatmap_md5: String::new(), player_name: "me".into(),
            replay_md5: String::new(), count_300: 0, count_100: 0, count_50: 0, count_geki: 0,
            count_katu: 0, count_miss: 0, total_score: 0, max_combo: 321, full_combo: false,
            mods: 0, lifebar_raw: String::new(), timestamp_ticks: ticks, frames: Vec::new(),
            score_id: 0, score_info_json: None,
        };
        let key = Some(replay_key(&replay));
        assert_eq!(key, Some(("me", 1_700_000_000, 321)));
        assert!(is_replay_row(key, "me", 1_700_000_000, 321));
        assert!(!is_replay_row(key, "you", 1_700_000_000, 321));
        assert!(!is_replay_row(key, "me", 1_700_000_001, 321));
        assert!(!is_replay_row(key, "me", 1_700_000_000, 320));
        assert!(!is_replay_row(None, "me", 1_700_000_000, 321));
    }
}
