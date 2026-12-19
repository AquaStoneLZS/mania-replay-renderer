//! What the native side resolves for lazer's song select (PLAN D14, L4.1):
//! the carousel's panels around the selection, with their text, colours
//! and backgrounds already looked up.

use serde::{Deserialize, Serialize};

/// Lazer source: osu.Game/Beatmaps/BeatmapOnlineStatus.cs.
pub mod status {
    pub const LOCALLY_MODIFIED: i64 = -4;
    pub const NONE: i64 = -3;
    pub const GRAVEYARD: i64 = -2;
    pub const WIP: i64 = -1;
    pub const PENDING: i64 = 0;
    pub const RANKED: i64 = 1;
    pub const APPROVED: i64 = 2;
    pub const QUALIFIED: i64 = 3;
    pub const LOVED: i64 = 4;
}

/// The song select scene.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SelectSpec {
    pub carousel: CarouselSpec,
    /// The selected chart's red lines as (time, beat length, beats per
    /// bar), for the beat-synced selection pulse.
    pub timing: Vec<(f64, f64, i32)>,
    /// The track's rate (mods with `ApplyModTrackAdjustments`).
    pub rate: f64,
    /// Where the track plays from when song select opens.
    pub preview_ms: f64,
    /// `OsuIcon.RulesetMania` in the scene's textures.
    pub ruleset_icon: Option<usize>,
    /// The left wedges' content for each beatmap the selection can rest on
    /// (the replay's and its set's), by carousel item.
    pub details: Vec<BeatmapDetails>,
    /// `OsuIcon.Play`, `Clock` and `Metronome` in the scene's textures.
    pub icons: [Option<usize>; 3],
    /// Localised labels of the wedges.
    pub labels: Labels,
    /// `Online/avatar-guest`, and the mod icon's hexagon and extender.
    pub guest_avatar: Option<usize>,
    pub mod_background: Option<usize>,
    pub mod_extender: Option<usize>,
    /// The ranking wedge's `ScoreDisplayMode` and selected-mods toggle.
    pub classic_score_display: bool,
    pub detail_mods_filter: bool,
    pub chrome: Option<super::chrome::Chrome>,
    /// The PlayerLoader after confirmation (L4.2).
    pub loader: Option<super::loader::LoaderSpec>,
    /// The results screen after the replay (L4.3).
    pub results: Option<super::results::ResultsSpec>,
    /// The UI samples of song select and the results screen (L4.4).
    pub sounds: super::sounds::UiSounds,
}

/// The title wedge's and difficulty display's content for one beatmap
/// (`BeatmapTitleWedge`, `DifficultyDisplay`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BeatmapDetails {
    pub item: usize,
    pub status: i64,
    pub status_text: String,
    pub title: String,
    pub artist: String,
    /// Hit length and BPM at the track's rate.
    pub length: String,
    pub bpm: String,
    pub stored_stars: f64,
    pub stars: f64,
    pub difficulty: String,
    pub mapper: String,
    /// `GetStatistics`: (label, count text, share of objects).
    pub counts: Vec<(String, String, f32)>,
    /// `GetBeatmapAttributesForDisplay`: (label, original, adjusted, max).
    pub attributes: Vec<(String, f32, f32, f32)>,
    /// The local leaderboard (`BeatmapLeaderboardWedge`), in order.
    pub scores: Vec<ScoreRow>,
    /// `BeatmapMetadataWedge`: the metadata's source (empty: "-"), its
    /// tags split on spaces, and the set's submitted and ranked dates
    /// humanised at resolve time (`None`: "-").
    pub source: String,
    pub tags: Vec<String>,
    /// `Metadata.UserTags` from realm (`updateUserTags`).
    pub user_tags: Vec<String>,
    pub submitted: Option<String>,
    pub ranked: Option<String>,
}

/// One `BeatmapLeaderboardScore`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScoreRow {
    pub username: String,
    /// `Flags/<code>` (else `Flags/__`) in the scene's textures.
    pub flag: Option<usize>,
    /// `ToShortRelativeTime` at resolve time.
    pub date: String,
    pub combo: String,
    pub combo_perfect: bool,
    pub accuracy: String,
    pub accuracy_perfect: bool,
    /// `GetDisplayScore` formatted `N0`.
    pub total: String,
    /// `ScoreRank` name.
    pub rank: String,
    pub mods: Vec<crate::lazer_play::replay_overlay::ModIconSpec>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Labels {
    pub details: String,
    pub ranking: String,
    /// Whether the details area opens on its ranking tab.
    pub ranking_tab: bool,
    pub selected_mods: String,
    pub sort: String,
    pub sort_value: String,
    pub scope: String,
    pub scope_value: String,
    /// "COMBO" and "ACCURACY" (`BeatmapsetsStrings` scoreboard headers).
    pub combo: String,
    pub accuracy: String,
    pub no_records: String,
    /// `BeatmapMetadataWedge`'s labels.
    pub creator: String,
    pub genre: String,
    pub source: String,
    pub language: String,
    pub submitted: String,
    pub ranked: String,
    pub mapper_tags: String,
    pub user_tags: String,
}

/// A window of the carousel's visible items (`CarouselItem`s with
/// `IsVisible`): every item that can reach the screen while the
/// selection moves between `rows`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CarouselSpec {
    /// Layout before `items[0]`: the visible items above the window with
    /// their spacing, up to the first window item's top.
    pub before: f32,
    /// Layout after the window's last item.
    pub after: f32,
    pub items: Vec<PanelSpec>,
    /// The replay's beatmap.
    pub selected: usize,
    /// The beatmaps of the selected one's set, in carousel order: what the
    /// intro's actions select between.
    pub rows: Vec<usize>,
    /// Updates per second of lazer's update thread on the user's machine
    /// (0: unknown).
    pub update_hz: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PanelSpec {
    /// A group header (`PanelGroup` and its variants).
    Group(GroupPanel),
    /// `PanelBeatmapStandalone`.
    Beatmap(BeatmapPanel),
}

/// Which panel class lazer draws a group header with, by the type of the
/// group's definition.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum GroupKind {
    /// `PanelGroup`.
    #[default]
    Plain,
    /// `PanelGroupRankedStatus`: the `BeatmapOnlineStatus`.
    Status(i64),
    /// `PanelGroupStarDifficulty`: the whole star number.
    Stars(i32),
    /// `PanelGroupRankDisplay`: the `ScoreRank` name (`X`, `S`, …).
    Rank(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GroupPanel {
    pub kind: GroupKind,
    pub title: String,
    /// `NestedItemCount` formatted `N0`.
    pub count: String,
    /// Whether it holds the selection (its group is expanded).
    pub expanded: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BeatmapPanel {
    /// `RomanisableString` of the set's metadata, as the user's
    /// `ShowUnicode` picks it.
    pub title: String,
    pub artist: String,
    pub difficulty: String,
    /// "mapped by …".
    pub author: String,
    /// The beatmap's `BeatmapOnlineStatus` and its pill text.
    pub status: i64,
    pub status_text: String,
    /// The stored (no-mod) star rating the panel opens with, and the one
    /// the difficulty cache delivers for the current mods.
    pub stored_stars: f64,
    pub stars: f64,
    /// `[4K] ` (mania's variants).
    pub key_count: String,
    /// The local top score's `ScoreRank` name (`X`, `S`, …).
    pub rank: Option<String>,
    /// Panel background (`GetPanelBackground`) in the scene's textures.
    pub background: Option<usize>,
    /// The other difficulties' stored stars in the set, ascending.
    pub spread: Vec<f64>,
}

impl PanelSpec {
    /// `CarouselItem.DrawHeight`: `PanelGroup.HEIGHT` and
    /// `PanelBeatmapStandalone.HEIGHT`.
    pub fn height(&self) -> f32 {
        match self {
            PanelSpec::Group(_) => super::carousel::DEFAULT_HEIGHT * 1.2,
            PanelSpec::Beatmap(_) => super::carousel::DEFAULT_HEIGHT * 1.6,
        }
    }

    pub fn is_group(&self) -> bool {
        matches!(self, PanelSpec::Group(_))
    }
}
