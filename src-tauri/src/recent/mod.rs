//! Recent replays on the start screen: every local osu!mania replay that
//! stable (`Data/r`) and lazer (`client.realm`) have stored, exported or
//! not, newest first. Read-only on both sides.
//!
//! - [`stable`]: `Data/r/{beatmap MD5}-{FileTime}.osr` files; only headers
//!   are parsed, metadata comes from osu!.db.
//! - [`lazer`]: mania scores in the realm and their stored replay files.
//! - [`thumb`]: small JPEG thumbnails of a chart's background image.
//!
//! The frontend polls [`crate`]'s `recent_replays_poll` (cheap file-stamp
//! check) and re-lists with `recent_replays_list` when the generation moves.

pub mod lazer;
pub mod stable;
pub mod thumb;

use serde::Serialize;
use std::path::PathBuf;

/// Where a replay came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Stable,
    Lazer,
}

/// Chart metadata shown on a group card.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BeatmapMeta {
    pub artist: String,
    pub title: String,
    /// Original-script artist/title (may be empty): matched by search.
    pub artist_unicode: String,
    pub title_unicode: String,
    /// Difficulty name.
    pub version: String,
    pub creator: String,
    /// mania key count (stable: CircleSize).
    pub keys: u32,
    /// Nomod star rating when the source records one.
    pub stars: Option<f32>,
}

/// One stored replay.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentReplay {
    /// Stable across rescans: `stable:<file name>` or `lazer:<score ID hex>`.
    pub id: String,
    pub source: Source,
    /// The `.osr` to open (`preview_load_bytes`); lazer's is a hash-named
    /// file in its store.
    pub replay_path: PathBuf,
    /// When it was played, Unix milliseconds (UTC).
    pub played_at_ms: i64,
    pub beatmap_md5: String,
    pub player: String,
    /// Total score as the source recorded it (stable v1/v2, lazer standardised).
    pub score: i64,
    /// 0..=1.
    pub accuracy: f64,
    pub max_combo: u32,
    /// Grade as the source shows it: "XH", "X", "SH", "S", "A", "B", "C", "D" (lazer may add "F").
    pub rank: String,
    /// Display acronyms, e.g. ["DT", "HD"].
    pub mods: Vec<String>,
    /// [geki (MAX/300g), 300, katu (200), 100, 50, miss].
    pub counts: [u32; 6],
    /// `None` when the chart is not in the source's library.
    pub beatmap: Option<BeatmapMeta>,
}

/// Availability of one source for the panel's empty/error states.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceStatus {
    /// The install / data folder was found.
    pub found: bool,
    /// Scan failure, when there was one (the other source still lists).
    pub error: Option<String>,
}

/// A start-screen search: whitespace-separated terms, each of which must
/// occur (case-insensitive) in one of the replay's title, artist (both
/// scripts), difficulty name, mapper or player name.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    terms: Vec<String>,
}

impl Query {
    /// `None` for a blank query (no filtering).
    pub fn parse(text: &str) -> Option<Self> {
        let terms: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        (!terms.is_empty()).then_some(Self { terms })
    }

    pub fn matches(&self, replay: &RecentReplay) -> bool {
        self.matches_fields(&replay.player, replay.beatmap.as_ref())
    }

    /// [`Query::matches`] on the searched fields alone.
    pub fn matches_fields(&self, player: &str, beatmap: Option<&BeatmapMeta>) -> bool {
        let mut fields = vec![player.to_lowercase()];
        if let Some(m) = beatmap {
            for text in [&m.title, &m.title_unicode, &m.artist, &m.artist_unicode, &m.version, &m.creator] {
                if !text.is_empty() {
                    fields.push(text.to_lowercase());
                }
            }
        }
        self.terms.iter().all(|term| fields.iter().any(|field| field.contains(term.as_str())))
    }
}

/// Newest first; ties keep a stable order by id.
pub fn sort_newest_first(list: &mut [RecentReplay]) {
    list.sort_by(|a, b| b.played_at_ms.cmp(&a.played_at_ms).then_with(|| a.id.cmp(&b.id)));
}

/// Unix milliseconds from .NET ticks (100 ns since 0001-01-01 UTC);
/// saturating, so a corrupt header cannot overflow.
pub fn ticks_to_unix_ms(ticks: i64) -> i64 {
    const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;
    ticks.saturating_sub(UNIX_EPOCH_TICKS) / 10_000
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replay(player: &str, beatmap: Option<BeatmapMeta>) -> RecentReplay {
        RecentReplay {
            id: "stable:x".into(),
            source: Source::Stable,
            replay_path: PathBuf::new(),
            played_at_ms: 0,
            beatmap_md5: String::new(),
            player: player.into(),
            score: 0,
            accuracy: 1.0,
            max_combo: 0,
            rank: "X".into(),
            mods: Vec::new(),
            counts: [0; 6],
            beatmap,
        }
    }

    #[test]
    fn query_matches_every_term_in_any_field() {
        let meta = BeatmapMeta {
            artist: "DJ Mars".into(),
            title: "Lemon Tree".into(),
            artist_unicode: String::new(),
            title_unicode: "レモンツリー".into(),
            version: "Challenge 0.9x".into(),
            creator: "Mapper".into(),
            keys: 4,
            stars: None,
        };
        let r = replay("ChiZeSQR", Some(meta));
        assert!(Query::parse("  ").is_none());
        let hit = |q: &str| Query::parse(q).unwrap().matches(&r);
        assert!(hit("lemon"));
        assert!(hit("MARS challenge"));
        assert!(hit("レモン"));
        assert!(hit("chize mapper"));
        assert!(!hit("lemon orange"));
        // No metadata: only the player name can match.
        let bare = replay("Someone", None);
        assert!(Query::parse("some").unwrap().matches(&bare));
        assert!(!Query::parse("lemon").unwrap().matches(&bare));
    }

    #[test]
    fn ticks_convert_and_saturate() {
        assert_eq!(super::ticks_to_unix_ms(621_355_968_000_000_000 + 12_340_000), 1234);
        assert_eq!(super::ticks_to_unix_ms(i64::MIN), i64::MIN / 10_000);
    }
}
