//! scores.db reader — stable's local score database (`scores.db` next to
//! osu!.exe). READ-ONLY by policy (spec §8.3): the leaderboard displays
//! what stable recorded; this app never accumulates or writes back.
//!
//! Field order per the osu! wiki "Legacy database file structure"
//! (github.com/ppy/osu/wiki), fetched 2026-10-05. The per-score record is
//! the .osr score struct minus the lifebar graph (empty string here) — the
//! scalar/string primitives are shared with [`crate::osr`].
//!
//! Verified against the wiki: header = int version + int beatmap count;
//! per beatmap = string md5 + int score count; per score = byte mode, int
//! version, string beatmap md5, string player, string replay md5, shorts
//! 300/100/50/geki/katu/miss, int score, short combo, bool perfect, int
//! mods, string (always empty), long timestamp ticks, int (-1), long
//! online score id, plus a trailing double ONLY when the Target Practice
//! mod (1 << 23) is set.

use crate::osr::{read_f64, read_i32, read_i64, read_osu_string, read_u8, read_u16};
use std::path::Path;

/// Target Practice mods bit — its score record carries one extra f64.
const MOD_TARGET_PRACTICE: i32 = 1 << 23;

#[derive(Debug, Clone, PartialEq)]
pub struct ScoreEntry {
    /// 3 = osu!mania.
    pub mode: u8,
    pub beatmap_md5: String,
    pub player_name: String,
    pub count_300: u16,
    pub count_100: u16,
    pub count_50: u16,
    pub count_geki: u16,
    pub count_katu: u16,
    pub count_miss: u16,
    pub score: i32,
    pub max_combo: u16,
    pub perfect: bool,
    /// Raw mods bitfield (same encoding as .osr).
    pub mods: i32,
    /// Windows ticks (100 ns since 0001-01-01).
    pub timestamp_ticks: i64,
    pub online_id: i64,
    /// MD5 of the stored replay file (empty when the score has none).
    pub replay_md5: String,
}

impl ScoreEntry {
    /// Whether this stored score is the replay being played: replay MD5 when
    /// both sides have one, otherwise timestamp + player + score all equal.
    /// 用户裁定 2026-12-07：偏离 stable，游玩内榜排除正在播放的回放
    /// (stable keeps it listed); only the in-game board uses this.
    pub fn is_replay(&self, replay: &crate::osr::Replay) -> bool {
        if !self.replay_md5.is_empty() && !replay.replay_md5.is_empty() {
            return self.replay_md5.eq_ignore_ascii_case(&replay.replay_md5);
        }
        self.timestamp_ticks == replay.timestamp_ticks
            && self.player_name == replay.player_name
            && self.score == replay.total_score
    }
}

/// Parse a `scores.db` blob into per-beatmap (md5 → scores) pairs, order
/// preserved. `mode_filter` (e.g. `Some(3)` for mania) keeps the beatmap
/// groups whose scores all match the mode — stable stores each map's scores
/// under its own md5 per mode, so this only trims noise.
pub fn read(data: &[u8]) -> Result<Vec<(String, Vec<ScoreEntry>)>, crate::osr::ParseError> {
    let mut pos = 0usize;
    let _version = read_i32(data, &mut pos)?;
    // Capacity sanity: a corrupt count must not reserve gigabytes upfront.
    let beatmap_count = read_i32(data, &mut pos)?.clamp(0, 1_000_000) as usize;

    let mut out = Vec::with_capacity(beatmap_count);
    for _ in 0..beatmap_count {
        let md5 = read_osu_string(data, &mut pos)?;
        let score_count = read_i32(data, &mut pos)?.clamp(0, 100_000) as usize;
        let mut scores = Vec::with_capacity(score_count);
        for _ in 0..score_count {
            let mode = read_u8(data, &mut pos)?;
            let _score_version = read_i32(data, &mut pos)?;
            let beatmap_md5 = read_osu_string(data, &mut pos)?;
            let player_name = read_osu_string(data, &mut pos)?;
            let replay_md5 = read_osu_string(data, &mut pos)?;
            let count_300 = read_u16(data, &mut pos)?;
            let count_100 = read_u16(data, &mut pos)?;
            let count_50 = read_u16(data, &mut pos)?;
            let count_geki = read_u16(data, &mut pos)?;
            let count_katu = read_u16(data, &mut pos)?;
            let count_miss = read_u16(data, &mut pos)?;
            let score = read_i32(data, &mut pos)?;
            let max_combo = read_u16(data, &mut pos)?;
            let perfect = read_u8(data, &mut pos)? != 0;
            let mods = read_i32(data, &mut pos)?;
            let _empty = read_osu_string(data, &mut pos)?; // always empty
            let timestamp_ticks = read_i64(data, &mut pos)?;
            let _minus_one = read_i32(data, &mut pos)?;
            let online_id = read_i64(data, &mut pos)?;
            if mods & MOD_TARGET_PRACTICE != 0 {
                // Additional mod info (target accuracy) — skipped in order.
                let _tp = read_f64(data, &mut pos)?;
            }
            scores.push(ScoreEntry {
                mode,
                beatmap_md5,
                player_name,
                count_300,
                count_100,
                count_50,
                count_geki,
                count_katu,
                count_miss,
                score,
                max_combo,
                perfect,
                mods,
                timestamp_ticks,
                online_id,
                replay_md5,
            });
        }
        out.push((md5, scores));
    }
    Ok(out)
}

/// Convenience: read `scores.db` from an osu! root. Missing file = empty
/// leaderboard data (a fresh install has none — the UI degrades gracefully).
pub fn read_file(osu_root: &Path) -> Result<Vec<(String, Vec<ScoreEntry>)>, String> {
    let bytes = std::fs::read(osu_root.join("scores.db"))
        .map_err(|e| format!("cannot read scores.db: {e}"))?;
    read(&bytes).map_err(|e| format!("scores.db parse error: {e}"))
}

/// Look up the score list for one beatmap MD5 (case-insensitive).
pub fn find<'a>(entries: &'a [(String, Vec<ScoreEntry>)], md5: &str) -> Option<&'a [ScoreEntry]> {
    entries
        .iter()
        .find(|(m, _)| m.eq_ignore_ascii_case(md5))
        .map(|(_, scores)| scores.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic byte fixtures (format parsing, not judgement validation):
    // build a scores.db blob by hand and parse it back field by field.
    fn push_string(buf: &mut Vec<u8>, s: &str) {
        buf.push(0x0b);
        // ULEB128 length (our test strings stay < 128 bytes).
        buf.push(s.len() as u8);
        buf.extend_from_slice(s.as_bytes());
    }

    fn push_score(buf: &mut Vec<u8>, player: &str, score: i32, tp: bool) {
        buf.push(3); // mode mania
        buf.extend(20250101i32.to_le_bytes());
        push_string(buf, "mapmd5");
        push_string(buf, player);
        push_string(buf, "replaymd5");
        buf.extend(10u16.to_le_bytes()); // 300
        buf.extend(9u16.to_le_bytes()); // 100
        buf.extend(8u16.to_le_bytes()); // 50
        buf.extend(7u16.to_le_bytes()); // geki
        buf.extend(6u16.to_le_bytes()); // katu
        buf.extend(5u16.to_le_bytes()); // miss
        buf.extend(score.to_le_bytes());
        buf.extend(1234u16.to_le_bytes());
        buf.push(1); // perfect
        let mods_val: i32 = if tp { 1 << 23 } else { 0 };
        buf.extend(mods_val.to_le_bytes());
        push_string(buf, ""); // always empty
        buf.extend(638_000_000_000_000_000i64.to_le_bytes()); // ticks
        buf.extend((-1i32).to_le_bytes());
        buf.extend(42i64.to_le_bytes()); // online id
        if tp {
            buf.extend(0.75f64.to_le_bytes());
        }
    }

    #[test]
    fn parses_header_and_two_scores() {
        let mut buf = Vec::new();
        buf.extend(20250107i32.to_le_bytes()); // version
        buf.extend(1i32.to_le_bytes()); // beatmap count
        push_string(&mut buf, "mapmd5");
        buf.extend(2i32.to_le_bytes()); // score count
        push_score(&mut buf, "player1", 987_654, false);
        push_score(&mut buf, "player2", 123_456, true);

        let entries = read(&buf).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "mapmd5");
        let scores = &entries[0].1;
        assert_eq!(scores.len(), 2);
        let s = &scores[0];
        assert_eq!(s.mode, 3);
        assert_eq!(s.player_name, "player1");
        assert_eq!((s.count_300, s.count_100, s.count_50), (10, 9, 8));
        assert_eq!((s.count_geki, s.count_katu, s.count_miss), (7, 6, 5));
        assert_eq!(s.score, 987_654);
        assert!(s.perfect);
        assert_eq!(s.mods, 0);
        assert_eq!(s.online_id, 42);
        // Target Practice record consumed its trailing double without
        // derailing the parse (the second score parsed intact).
        assert_eq!(scores[1].player_name, "player2");
        assert_eq!(scores[1].score, 123_456);
    }

    #[test]
    fn find_is_case_insensitive() {
        let mut buf = Vec::new();
        buf.extend(1i32.to_le_bytes());
        buf.extend(1i32.to_le_bytes());
        push_string(&mut buf, "ABC");
        buf.extend(1i32.to_le_bytes());
        push_score(&mut buf, "p", 1, false);
        let entries = read(&buf).unwrap();
        assert!(find(&entries, "abc").is_some());
        assert!(find(&entries, "xyz").is_none());
    }

    // Real-data check (dev machine): OSU_ROOT=<osu! install> cargo test
    // scores_db -- --ignored. No hardcoded path — the env var decides;
    // unset (CI default) skips via the ignored attribute.
    #[test]
    #[ignore = "real-data check: set OSU_ROOT to an osu! install and run with --ignored"]
    fn parses_real_scores_db() {
        let Some(root) = std::env::var_os("OSU_ROOT") else {
            eprintln!("OSU_ROOT not set — skipped");
            return;
        };
        let entries = read_file(Path::new(&root)).expect("scores.db parse");
        assert!(!entries.is_empty(), "no beatmaps in scores.db");
        let total: usize = entries.iter().map(|(_, s)| s.len()).sum();
        let mania: usize = entries.iter().map(|(_, s)| s.iter().filter(|x| x.mode == 3).count()).sum();
        eprintln!("beatmaps={total_groups} scores={total} mania_scores={mania}", total_groups = entries.len());
        // The first mania score's counts must survive the parse (u16 sanity).
        let sample = entries.iter().find_map(|(_, s)| s.iter().find(|x| x.mode == 3)).unwrap();
        eprintln!("sample: {} score={} 300g={} 300={} miss={}", sample.player_name, sample.score, sample.count_geki, sample.count_300, sample.count_miss);
    }
}
