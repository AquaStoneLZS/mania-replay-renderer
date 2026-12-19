//! lazer's song select carousel contents (PLAN D14, L4.1a): the beatmap
//! library read from `client.realm`, then matched, sorted and grouped the
//! way the carousel's three filters do.
//!
//! Lazer source: osu.Game/Database/RealmDetachedBeatmapStore.cs (the sets),
//! osu.Game/Screens/Select/BeatmapCarousel.cs (one item per beatmap, set by
//! set), BeatmapCarouselFilterMatching.cs, BeatmapCarouselFilterSorting.cs
//! and BeatmapCarouselFilterGrouping.cs (every `GroupMode` of
//! Filter/GroupMode.cs; the group definitions are in BeatmapCarousel.cs, the
//! titles in osu.Game/Localisation/BeatmapCarouselFilterGroupingStrings.cs,
//! the key-count variants in osu.Game.Rulesets.Mania/ManiaRuleset.cs, the
//! guest's top ranks in osu.Game/Scoring/ScoreInfoExtensions.cs) and
//! osu-framework osu.Framework/Localisation/PluralisableString.cs.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

use super::{
    library::Collection,
    realm::{Obj, Realm},
};

/// A realm timestamp: UTC seconds and a same-signed nanosecond remainder,
/// so tuple order is time order (`DateTimeOffset.CompareTo`).
pub type Timestamp = (i64, i32);

pub use crate::lazer_play::select::spec::status;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metadata {
    pub title: String,
    pub title_unicode: String,
    pub artist: String,
    pub artist_unicode: String,
    pub author: String,
    pub author_online_id: i64,
    pub source: String,
    pub tags: String,
    /// `UserTags` (a realm string list; missing in older schemas: empty).
    pub user_tags: Vec<String>,
    pub preview_time: i64,
    pub audio_file: String,
    pub background_file: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Set {
    pub id: [u8; 16],
    pub online_id: i64,
    pub date_added: Timestamp,
    pub date_ranked: Option<Timestamp>,
    pub date_submitted: Option<Timestamp>,
    pub status: i64,
    /// Its beatmaps, in the set's list order.
    pub beatmaps: Vec<usize>,
    /// Its files as (name, stored hash).
    pub files: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Beatmap {
    pub id: [u8; 16],
    pub set: usize,
    pub ruleset: String,
    pub ruleset_online_id: i64,
    pub difficulty_name: String,
    pub star_rating: f64,
    pub status: i64,
    pub hidden: bool,
    pub md5: String,
    pub hash: String,
    pub online_id: i64,
    pub length: f64,
    pub bpm: f64,
    pub drain_rate: f32,
    pub circle_size: f32,
    pub overall_difficulty: f32,
    pub approach_rate: f32,
    pub end_time_object_count: i64,
    pub total_object_count: i64,
    pub last_played: Option<Timestamp>,
    pub metadata: Metadata,
}

/// The carousel's source: every live, unprotected set and its beatmaps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub sets: Vec<Set>,
    pub beatmaps: Vec<Beatmap>,
    /// Files outside lazer's store (`folder_set`): stored hash → path.
    pub external: HashMap<String, std::path::PathBuf>,
}

impl Library {
    /// `RealmDetachedBeatmapStore`: `All<BeatmapSetInfo>()` without
    /// `DeletePending` or `Protected`, in realm's order.
    pub fn read(realm: &Realm) -> Result<Library, String> {
        let mut library = Library::default();
        let mut user_tags_error = None;
        for set in realm.table("BeatmapSet")?.rows() {
            if set.bool("DeletePending")? || set.bool("Protected")? {
                continue;
            }
            let index = library.sets.len();
            let mut beatmaps = Vec::new();
            for beatmap in set.links("Beatmaps")? {
                beatmaps.push(library.beatmaps.len());
                library.beatmaps.push(read_beatmap(&beatmap, index, &mut user_tags_error)?);
            }
            library.sets.push(Set {
                id: set.uuid("ID")?.ok_or("realm: beatmap set without an ID")?,
                online_id: set.int("OnlineID")?.unwrap_or(-1),
                date_added: set.timestamp("DateAdded")?.ok_or("realm: beatmap set without DateAdded")?,
                date_ranked: set.timestamp("DateRanked")?,
                date_submitted: set.timestamp("DateSubmitted")?,
                status: set.int("Status")?.unwrap_or(status::NONE),
                beatmaps,
                files: set.links("Files")?.iter()
                    .filter_map(|usage| Some((usage.string("Filename").ok()??.to_string(), super::library::stored_hash(usage).ok()??.to_string())))
                    .collect(),
            });
        }
        if let Some(error) = user_tags_error {
            eprintln!("warning: lazer user tags unreadable: {error}");
        }
        Ok(library)
    }

    /// `BeatmapSetInfo.Metadata`: its first beatmap's.
    pub fn set_metadata(&self, set: usize) -> Option<&Metadata> {
        self.sets[set].beatmaps.first().map(|&b| &self.beatmaps[b].metadata)
    }

    /// Where a stored hash's file is: lazer's file store under `data_dir`,
    /// or the folder of a set added by `add_folder_set`.
    pub fn file_path(&self, data_dir: &std::path::Path, hash: &str) -> Option<std::path::PathBuf> {
        match self.external.get(hash) {
            Some(path) => Some(path.clone()),
            None => super::library::store_path(data_dir, hash),
        }
    }

    /// The beatmap with this MD5 in a live set.
    pub fn find_md5(&self, md5: &str) -> Option<usize> {
        self.beatmaps.iter().position(|b| b.md5 == md5)
    }
}

fn string(obj: &Obj<'_>, name: &str) -> Result<String, String> {
    Ok(obj.string(name)?.unwrap_or_default().to_string())
}

fn read_beatmap(beatmap: &Obj<'_>, set: usize, user_tags_error: &mut Option<String>) -> Result<Beatmap, String> {
    let ruleset = beatmap.link("Ruleset")?;
    let difficulty = beatmap.link("Difficulty")?;
    let float = |name: &str| -> Result<f32, String> {
        // `IBeatmapDifficultyInfo.DEFAULT_DIFFICULTY`.
        Ok(difficulty.map(|d| d.float(name)).transpose()?.flatten().unwrap_or(5.0))
    };
    let metadata = match beatmap.link("Metadata")? {
        Some(m) => {
            let author = m.link("Author")?;
            Metadata {
                title: string(&m, "Title")?,
                title_unicode: string(&m, "TitleUnicode")?,
                artist: string(&m, "Artist")?,
                artist_unicode: string(&m, "ArtistUnicode")?,
                author: author.map(|a| string(&a, "Username")).transpose()?.unwrap_or_default(),
                author_online_id: author.map(|a| a.int("OnlineID")).transpose()?.flatten().unwrap_or(1),
                source: string(&m, "Source")?,
                tags: string(&m, "Tags")?,
                user_tags: match m.optional_strings("UserTags") {
                    Ok(tags) => tags.into_iter().flatten().map(str::to_string).collect(),
                    Err(error) => {
                        user_tags_error.get_or_insert(error);
                        Vec::new()
                    }
                },
                preview_time: m.int("PreviewTime")?.unwrap_or(-1),
                audio_file: string(&m, "AudioFile")?,
                background_file: string(&m, "BackgroundFile")?,
            }
        }
        None => Metadata { preview_time: -1, author_online_id: 1, ..Metadata::default() },
    };
    Ok(Beatmap {
        id: beatmap.uuid("ID")?.ok_or("realm: beatmap without an ID")?,
        set,
        ruleset: ruleset.map(|r| string(&r, "ShortName")).transpose()?.unwrap_or_default(),
        ruleset_online_id: ruleset.map(|r| r.int("OnlineID")).transpose()?.flatten().unwrap_or(-1),
        difficulty_name: string(beatmap, "DifficultyName")?,
        star_rating: beatmap.double("StarRating")?.unwrap_or(-1.0),
        status: beatmap.int("Status")?.unwrap_or(status::NONE),
        hidden: beatmap.bool("Hidden")?,
        md5: string(beatmap, "MD5Hash")?,
        hash: string(beatmap, "Hash")?,
        online_id: beatmap.int("OnlineID")?.unwrap_or(-1),
        length: beatmap.double("Length")?.unwrap_or(0.0),
        bpm: beatmap.double("BPM")?.unwrap_or(0.0),
        drain_rate: float("DrainRate")?,
        circle_size: float("CircleSize")?,
        overall_difficulty: float("OverallDifficulty")?,
        approach_rate: float("ApproachRate")?,
        end_time_object_count: beatmap.int("EndTimeObjectCount")?.unwrap_or(-1),
        total_object_count: beatmap.int("TotalObjectCount")?.unwrap_or(-1),
        last_played: beatmap.timestamp("LastPlayed")?,
        metadata,
    })
}

/// `SortMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortMode {
    Artist,
    Author,
    Bpm,
    DateAdded,
    DateRanked,
    DateSubmitted,
    Difficulty,
    LastPlayed,
    Length,
    Source,
    Title,
}

impl SortMode {
    /// A `SongSelectSortingMode` value of game.ini.
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "Artist" => Self::Artist,
            "Author" => Self::Author,
            "BPM" => Self::Bpm,
            "DateAdded" => Self::DateAdded,
            "DateRanked" => Self::DateRanked,
            "DateSubmitted" => Self::DateSubmitted,
            "Difficulty" => Self::Difficulty,
            "LastPlayed" => Self::LastPlayed,
            "Length" => Self::Length,
            "Source" => Self::Source,
            "Title" => Self::Title,
            _ => return None,
        })
    }
}

/// `GroupMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupMode {
    None,
    Artist,
    Author,
    Bpm,
    Collections,
    DateAdded,
    DateRanked,
    Difficulty,
    Favourites,
    LastPlayed,
    Length,
    MyMaps,
    RankAchieved,
    RankedStatus,
    Source,
    Title,
    Variant,
}

impl GroupMode {
    /// A `SongSelectGroupMode` value of game.ini.
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "None" => Self::None,
            "Artist" => Self::Artist,
            "Author" => Self::Author,
            "BPM" => Self::Bpm,
            "Collections" => Self::Collections,
            "DateAdded" => Self::DateAdded,
            "DateRanked" => Self::DateRanked,
            "Difficulty" => Self::Difficulty,
            "Favourites" => Self::Favourites,
            "LastPlayed" => Self::LastPlayed,
            "Length" => Self::Length,
            "MyMaps" => Self::MyMaps,
            "RankAchieved" => Self::RankAchieved,
            "RankedStatus" => Self::RankedStatus,
            "Source" => Self::Source,
            "Title" => Self::Title,
            "Variant" => Self::Variant,
            _ => return None,
        })
    }
}

/// The `FilterCriteria` song select builds from its controls
/// (`FilterControl.CreateCriteria`) with an empty search.
#[derive(Clone, Debug, PartialEq)]
pub struct Criteria {
    pub ruleset: String,
    pub ruleset_online_id: i64,
    pub allow_converted: bool,
    /// `UserStarDifficulty`, inclusive at both ends; set only when the
    /// slider bound is not at its default.
    pub stars_min: Option<f64>,
    pub stars_max: Option<f64>,
    pub sort: SortMode,
    pub group: GroupMode,
    /// `LocalUserId` and `LocalUserUsername`: set only for a logged-in user
    /// (`localUser.Value.Id > 1`), so `None` offline.
    pub local_user: Option<(i64, String)>,
}

/// `DisplayStarsMinimum` / `DisplayStarsMaximum` defaults.
const STARS_MIN_DEFAULT: f64 = 0.0;
const STARS_MAX_DEFAULT: f64 = 10.1;

impl Criteria {
    /// Mania criteria from the song select settings, for the offline guest
    /// (`FilterControl.CreateCriteria`). A group mode the config cannot
    /// parse is `GroupMode.None`, the config's default.
    pub fn from_settings(select: &crate::lazer_play::settings::SelectSettings) -> Criteria {
        Criteria {
            ruleset: "mania".into(),
            ruleset_online_id: 3,
            allow_converted: select.show_converted_beatmaps,
            stars_min: (select.display_stars_minimum != STARS_MIN_DEFAULT).then_some(select.display_stars_minimum),
            stars_max: (select.display_stars_maximum != STARS_MAX_DEFAULT).then_some(select.display_stars_maximum),
            sort: SortMode::parse(&select.sorting_mode).unwrap_or(SortMode::Title),
            group: GroupMode::parse(&select.group_mode).unwrap_or(GroupMode::None),
            local_user: None,
        }
    }

    /// `BeatmapCarouselFilterGrouping.ShouldGroupBeatmapsTogether`.
    pub fn sets_grouped_together(&self) -> bool {
        // Difficulties are split out where that is the point of the view.
        if self.sort == SortMode::Difficulty || self.group == GroupMode::Difficulty {
            return false;
        }
        if self.sort == SortMode::LastPlayed && self.group == GroupMode::LastPlayed {
            return false;
        }
        self.group != GroupMode::RankAchieved
    }
}

/// `ManiaBeatmapConverter.GetColumnCount` without mods: `TotalColumns`.
/// .NET's `Math.Round` rounds half to even.
pub fn column_count(beatmap: &Beatmap) -> i64 {
    let cs = f64::from(beatmap.circle_size).round_ties_even();
    let target = if beatmap.ruleset == "mania" {
        cs.max(1.0) as i64
    } else {
        let od = f64::from(beatmap.overall_difficulty).round_ties_even();
        let (total, special) = (beatmap.total_object_count, beatmap.end_time_object_count);
        if total > 0 && special >= 0 {
            let percent = special as f64 / total as f64;
            if percent < 0.2 {
                7
            } else if percent < 0.3 || cs >= 5.0 {
                if od > 5.0 { 7 } else { 6 }
            } else if percent > 0.6 {
                if od > 4.0 { 5 } else { 4 }
            } else {
                (od as i64 + 1).clamp(4, 7)
            }
        } else {
            (od as i64 + 1).clamp(4, 7)
        }
    };
    // `ManiaRuleset.MAX_STAGE_KEYS`: wider mania charts play as two stages.
    if beatmap.ruleset == "mania" && target > 10 { target / 2 * 2 } else { target }
}

/// `BeatmapCarouselFilterMatching.CheckCriteriaMatch` for an empty search,
/// with `ManiaFilterCriteria` (every key count from 1 to 20).
pub fn matches(beatmap: &Beatmap, criteria: &Criteria) -> bool {
    // `AllowGameplayWithRuleset`.
    let ruleset = beatmap.ruleset == criteria.ruleset
        || (criteria.allow_converted && beatmap.ruleset_online_id == 0 && criteria.ruleset_online_id != 0);
    if beatmap.hidden || !ruleset {
        return false;
    }
    let stars = beatmap.star_rating;
    if criteria.stars_min.is_some_and(|min| stars < min) || criteria.stars_max.is_some_and(|max| stars > max) {
        return false;
    }
    (1..=20).contains(&column_count(beatmap))
}

/// `StringComparer.OrdinalIgnoreCase` then, negated, `StringComparer.Ordinal`
/// (lazer `OrdinalSortByCaseStringComparer`): UTF-16 code units, each
/// upper-cased on its own (Rust's simple case mapping stands in for .NET's).
pub fn compare_by_case(a: &str, b: &str) -> Ordering {
    fn upper(unit: u16) -> u16 {
        let Some(c) = char::from_u32(u32::from(unit)) else { return unit };
        let mut upper = c.to_uppercase();
        match (upper.next(), upper.next()) {
            (Some(u), None) if (u as u32) <= 0xFFFF => u as u32 as u16,
            _ => unit,
        }
    }
    let ignore_case = a.encode_utf16().map(upper).cmp(b.encode_utf16().map(upper));
    ignore_case.then_with(|| b.encode_utf16().cmp(a.encode_utf16()))
}

fn compare_f64(a: f64, b: f64) -> Ordering {
    // `Double.CompareTo`: NaN sorts first.
    a.partial_cmp(&b).unwrap_or_else(|| a.is_nan().cmp(&b.is_nan()).reverse())
}

impl Library {
    fn set_title(&self, b: &Beatmap) -> &str {
        self.set_metadata(b.set).map_or("", |m| m.title.as_str())
    }

    /// `compareUsingAggregateMax` over the set's unhidden beatmaps.
    fn aggregate_max(&self, a: &Beatmap, b: &Beatmap, f: impl Fn(&Beatmap) -> f64) -> Ordering {
        let max = |beatmap: &Beatmap| {
            self.sets[beatmap.set].beatmaps.iter().map(|&i| &self.beatmaps[i]).filter(|x| !x.hidden).map(&f)
                .fold(None, |acc: Option<f64>, v| Some(acc.map_or(v, |m| if compare_f64(v, m).is_gt() { v } else { m })))
        };
        match (max(a), max(b)) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Less,
            (Some(_), None) => Ordering::Greater,
            (Some(x), Some(y)) => compare_f64(x, y),
        }
    }

    /// `BeatmapCarouselFilterSorting.compare`.
    fn compare(&self, a: &Beatmap, b: &Beatmap, sort: SortMode, aggregate: bool) -> Ordering {
        let (sa, sb) = (&self.sets[a.set], &self.sets[b.set]);
        let meta = |b: &Beatmap| self.set_metadata(b.set).cloned().unwrap_or_default();
        let unix = |t: Option<Timestamp>| t.map_or(i64::MIN, |(s, _)| s);
        let mut c = match sort {
            SortMode::Artist => {
                let c = compare_by_case(&meta(a).artist, &meta(b).artist);
                if c.is_eq() { compare_by_case(self.set_title(a), self.set_title(b)) } else { c }
            }
            SortMode::Title => compare_by_case(self.set_title(a), self.set_title(b)),
            SortMode::Author => compare_by_case(&meta(a).author, &meta(b).author),
            SortMode::Source => compare_by_case(&meta(a).source, &meta(b).source),
            SortMode::Difficulty => compare_f64(a.star_rating, b.star_rating),
            SortMode::DateAdded => sb.date_added.cmp(&sa.date_added),
            // `Nullable.Compare`: null first.
            SortMode::DateRanked => sb.date_ranked.cmp(&sa.date_ranked),
            SortMode::DateSubmitted => sb.date_submitted.cmp(&sa.date_submitted),
            SortMode::LastPlayed if aggregate => {
                // `(LastPlayed ?? DateTimeOffset.MinValue).ToUnixTimeSeconds()`.
                self.aggregate_max(b, a, |x| unix(x.last_played) as f64)
            }
            SortMode::LastPlayed => b.last_played.cmp(&a.last_played),
            SortMode::Bpm if aggregate => self.aggregate_max(a, b, |x| x.bpm),
            SortMode::Bpm => compare_f64(a.bpm, b.bpm),
            SortMode::Length if aggregate => self.aggregate_max(a, b, |x| x.length),
            SortMode::Length => compare_f64(a.length, b.length),
        };
        if c.is_eq() {
            c = compare_by_case(self.set_title(a), self.set_title(b));
        }
        if c.is_eq() {
            c = sb.date_added.cmp(&sa.date_added);
        }
        if c.is_eq() {
            // `Guid.CompareTo` orders by the textual form.
            c = sb.id.cmp(&sa.id);
        }
        c
    }

    /// `compareDifficulty` within one set: ruleset, then stars.
    fn compare_difficulty(&self, a: &Beatmap, b: &Beatmap) -> Ordering {
        // `RulesetInfo.CompareTo`: online IDs first, both known.
        let ruleset = match (a.ruleset_online_id >= 0, b.ruleset_online_id >= 0) {
            (true, true) => a.ruleset_online_id.cmp(&b.ruleset_online_id),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
            (false, false) => a.ruleset.cmp(&b.ruleset),
        };
        ruleset.then_with(|| compare_f64(a.star_rating, b.star_rating))
    }

    /// Matching then sorting: the beatmaps in carousel order. LINQ `Order`
    /// is a stable sort over the store's order.
    pub fn matched_sorted(&self, criteria: &Criteria) -> Vec<usize> {
        let mut items: Vec<usize> = self.sets.iter().flat_map(|s| s.beatmaps.iter().copied())
            .filter(|&i| matches(&self.beatmaps[i], criteria))
            .collect();
        let grouped = criteria.sets_grouped_together();
        items.sort_by(|&x, &y| {
            let (a, b) = (&self.beatmaps[x], &self.beatmaps[y]);
            if grouped && a.set == b.set {
                self.compare_difficulty(a, b)
            } else {
                self.compare(a, b, criteria.sort, grouped)
            }
        });
        items
    }
}

/// `RankedStatusGroupDefinition` order (`defineGroupByStatus`): Approved
/// joins Ranked.
pub fn status_group(status: i64) -> (i32, i64) {
    match status {
        status::RANKED | status::APPROVED => (0, status::RANKED),
        status::QUALIFIED => (1, status),
        status::WIP => (2, status),
        status::PENDING => (3, status),
        status::GRAVEYARD => (4, status),
        status::LOCALLY_MODIFIED => (5, status),
        status::LOVED => (7, status),
        _ => (6, status::NONE),
    }
}

/// `BeatmapCarouselFilterGroupingStrings` and `BeatmapsStrings` prefixes.
const GROUPING_PREFIX: &str = "osu.Game.Resources.Localisation.BeatmapCarouselFilterGrouping";
const BEATMAPS_PREFIX: &str = "osu.Game.Resources.Localisation.Web.Beatmaps";

/// `PluralisableString.getPluralIndex` (osu-framework
/// osu.Framework/Localisation/PluralisableString.cs) for the cultures lazer
/// localises with. It switches on `CultureInfo.Name` against underscore
/// spellings (`pt_BR`), so a regional culture (`pt-br`, `zh-tw`) matches no
/// case and takes the default, the first form.
pub fn plural_index(culture: &str, quantity: i64) -> usize {
    let q = quantity;
    match culture {
        "id" | "ja" | "ko" | "th" | "tr" | "vi" | "zh" => 0,
        "en" | "bg" | "ca" | "da" | "de" | "el" | "es" | "fi" | "hu" | "it" | "nl" | "no" | "pt" | "sv" => usize::from(q != 1),
        "fil" | "fr" => usize::from(q != 0 && q != 1),
        "be" | "ru" | "sr" | "uk" => {
            if q % 10 == 1 && q % 100 != 11 {
                0
            } else if (2..=4).contains(&(q % 10)) && (q % 100 < 10 || q % 100 >= 20) {
                1
            } else {
                2
            }
        }
        "cs" | "sk" => if q == 1 { 0 } else if (2..=4).contains(&q) { 1 } else { 2 },
        "lt" => {
            if q % 10 == 1 && q % 100 != 11 {
                0
            } else if q % 10 >= 2 && (q % 100 < 10 || q % 100 >= 20) {
                1
            } else {
                2
            }
        }
        "pl" => {
            if q == 1 {
                0
            } else if (2..=4).contains(&(q % 10)) && (q % 100 < 12 || q % 100 > 14) {
                1
            } else {
                2
            }
        }
        "ro" => if q == 1 { 0 } else if q == 0 || (q % 100 > 0 && q % 100 < 20) { 1 } else { 2 },
        "sl" => match q % 100 {
            1 => 0,
            2 => 1,
            3 | 4 => 2,
            _ => 3,
        },
        _ => 0,
    }
}

/// Replaces `{0}`, `{1}`, … of a format string.
fn format_args(template: &str, args: &[i64]) -> String {
    args.iter().enumerate().fold(template.to_string(), |text, (i, a)| text.replace(&format!("{{{i}}}"), &a.to_string()))
}

/// What the grouping filter reads besides the library and the criteria
/// (`BeatmapCarouselFilterGrouping`'s `Get…` callbacks, the clock and the
/// localisation).
pub struct GroupInputs<'a> {
    /// `DateTimeOffset.Now` as Unix seconds.
    pub now: f64,
    /// The culture titles are localised and pluralised in.
    pub culture: &'a str,
    /// Translation of `namespace:key`, with the English fallback.
    pub tr: &'a dyn Fn(&str, &str) -> String,
    /// `BeatmapOnlineStatus.GetLocalisableDescription()`.
    pub status_title: &'a dyn Fn(i64) -> String,
    /// `GetAllCollections()`.
    pub collections: Vec<Collection>,
    /// `GetBeatmapInfoGuidToTopRankMapping`: the local user's top `ScoreRank`
    /// per beatmap ID.
    pub top_ranks: HashMap<[u8; 16], i64>,
    /// `ILocalUserState.FavouriteBeatmapSets` (online IDs): empty offline.
    pub favourite_sets: HashSet<i64>,
}

/// What a group header is drawn as (lazer picks the panel class by the
/// definition's type).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupKind {
    /// `GroupDefinition`.
    Plain,
    /// `RankedStatusGroupDefinition`: the `BeatmapOnlineStatus`.
    Status(i64),
    /// `StarDifficultyGroupDefinition`: `Difficulty.Stars` as an integer.
    Stars(i32),
    /// `RankDisplayGroupDefinition`: the `ScoreRank` value.
    Rank(i64),
}

/// `GroupDefinition`.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupDef {
    pub order: i32,
    /// The localised title the header shows.
    pub title: String,
    pub kind: GroupKind,
    /// The title's default-parameter text (`Title.ToString()`, the first
    /// plural form): what group equality (lower-cased) and the ordering
    /// tiebreak read.
    default_title: String,
}

impl GroupDef {
    /// `GroupDefinition.Equals`: the lower-cased default text.
    fn key(&self) -> String {
        self.default_title.to_lowercase()
    }
}

impl GroupInputs<'_> {
    fn def(&self, order: i32, title: String, default_title: String, kind: GroupKind) -> GroupDef {
        GroupDef { order, title, kind, default_title }
    }

    /// A title that is not localised (a name from the data).
    fn plain(&self, order: i32, text: impl Into<String>) -> GroupDef {
        let text = text.into();
        self.def(order, text.clone(), text, GroupKind::Plain)
    }

    /// A `TranslatableString` of `BeatmapCarouselFilterGroupingStrings`.
    fn translated(&self, order: i32, key: &str, fallback: &str) -> GroupDef {
        let title = (self.tr)(&format!("{GROUPING_PREFIX}:{key}"), fallback);
        self.def(order, title, fallback.to_string(), GroupKind::Plain)
    }

    /// A `PluralisableString` of the same class: the form `quantity` picks,
    /// formatted with `args`.
    fn pluralised(&self, order: i32, key: &str, fallback: &str, args: &[i64], quantity: i64) -> GroupDef {
        self.pluralised_kind(order, &format!("{GROUPING_PREFIX}:{key}"), fallback, args, quantity, GroupKind::Plain)
    }

    fn pluralised_kind(&self, order: i32, lookup: &str, fallback: &str, args: &[i64], quantity: i64, kind: GroupKind) -> GroupDef {
        let template = (self.tr)(lookup, fallback);
        let forms: Vec<&str> = template.split('|').collect();
        let form = forms[plural_index(self.culture, quantity).min(forms.len() - 1)];
        let default = fallback.split('|').next().unwrap_or(fallback);
        self.def(order, format_args(form, args), format_args(default, args), kind)
    }

    /// `defineGroupAlphabetically`: by the first UTF-16 unit.
    fn alphabetical(&self, name: &str) -> GroupDef {
        let first = name.encode_utf16().next().unwrap_or(0);
        if (u16::from(b'0')..=u16::from(b'9')).contains(&first) {
            return self.plain(i32::MIN, "0-9");
        }
        if let Some(letter) = u8::try_from(first).ok().filter(u8::is_ascii_alphabetic) {
            let upper = letter.to_ascii_uppercase();
            return self.plain(i32::from(upper - b'A'), char::from(upper).to_string());
        }
        self.translated(i32::MAX, "other_symbols", "Other")
    }

    /// `defineGroupByDate`, against `DateTimeOffset.Now`.
    fn by_date(&self, date: Timestamp) -> GroupDef {
        let days = (self.now - date.0 as f64 - f64::from(date.1) / 1e9) / 86_400.0;
        if days < 1.0 {
            return self.translated(0, "today", "Today");
        }
        if days < 2.0 {
            return self.translated(1, "yesterday", "Yesterday");
        }
        if days < 7.0 {
            return self.translated(2, "last_week", "Last week");
        }
        if days < 30.0 {
            return self.translated(3, "last_month", "Last month");
        }
        for i in (60..=150).step_by(30) {
            if days < f64::from(i) {
                return self.pluralised(i, "months_ago", "{0} month ago|{0} months ago", &[i64::from(i / 30 - 1)], i64::from(i / 30 - 1));
            }
        }
        self.pluralised(151, "over_months_ago", "Over {0} month ago|Over {0} months ago", &[5], 5)
    }

    /// `defineGroupByRankedDate`: newest year first, unranked last.
    fn by_ranked_date(&self, date: Option<Timestamp>) -> GroupDef {
        match date {
            None => self.translated(0, "unranked", "Unranked"),
            Some((seconds, _)) => {
                let year = civil_year(seconds);
                self.plain(-(year as i32), year.to_string())
            }
        }
    }

    /// `defineGroupByStatus`.
    fn by_status(&self, status: i64) -> GroupDef {
        let (order, status) = status_group(status);
        let title = (self.status_title)(status);
        self.def(order, title.clone(), title, GroupKind::Status(status))
    }

    /// `defineGroupByBPM` of `FormatUtils.RoundBPM`.
    fn by_bpm(&self, bpm: f64) -> GroupDef {
        let bpm = bpm.round_ties_even();
        if bpm < 60.0 {
            return self.def_bpm(60, "under_bpm", "Under {0} BPM", &[60]);
        }
        for i in (70..=300).step_by(10) {
            if bpm < f64::from(i) {
                return self.def_bpm(i, "range_bpm", "{0} - {1} BPM", &[i64::from(i - 10), i64::from(i)]);
            }
        }
        self.def_bpm(301, "over_bpm", "Over {0} BPM", &[300])
    }

    /// The BPM titles are plain translated strings (no plural forms).
    fn def_bpm(&self, order: i32, key: &str, fallback: &str, args: &[i64]) -> GroupDef {
        let title = format_args(&(self.tr)(&format!("{GROUPING_PREFIX}:{key}"), fallback), args);
        self.def(order, title, format_args(fallback, args), GroupKind::Plain)
    }

    /// `defineGroupByStars`: the star rating truncated, not rounded.
    fn by_stars(&self, stars: f64) -> GroupDef {
        let whole = stars as i32;
        let (order, key, fallback, count, shown) = if whole == 0 {
            (0, "below_stars", "Below {0} star|Below {0} stars", 1, 0)
        } else if whole < 15 {
            (whole, "stars", "{0} star|{0} stars", i64::from(whole), whole)
        } else {
            (15, "over_stars", "Over {0} star|Over {0} stars", 15, 15)
        };
        self.pluralised_kind(order, &format!("{GROUPING_PREFIX}:{key}"), fallback, &[count], count, GroupKind::Stars(shown))
    }

    /// `defineGroupByLength` (milliseconds).
    fn by_length(&self, length: f64) -> GroupDef {
        let minutes_or_less = |minutes: i32| {
            self.pluralised(minutes, "minutes_or_less", "{0} minute or less|{0} minutes or less", &[i64::from(minutes)], i64::from(minutes))
        };
        for i in 1..6 {
            if length <= f64::from(i) * 60_000.0 {
                return minutes_or_less(i);
            }
        }
        if length <= 10.0 * 60_000.0 {
            return minutes_or_less(10);
        }
        self.pluralised(11, "over_minutes", "Over {0} minute|Over {0} minutes", &[10], 10)
    }

    /// `defineGroupBySource`.
    fn by_source(&self, source: &str) -> GroupDef {
        if source.is_empty() {
            return self.translated(1, "unsourced", "Unsourced");
        }
        self.plain(0, source)
    }

    /// `RankDisplayGroupDefinition`: `ScoreRank.GetLocalisableDescription()`
    /// (`BeatmapsStrings.Rank…`; F has no description).
    fn by_rank(&self, rank: i64) -> GroupDef {
        let (key, fallback) = match rank {
            7 => ("rank.xh", "Silver SS"),
            6 => ("rank.x", "SS"),
            5 => ("rank.sh", "Silver S"),
            4 => ("rank.s", "S"),
            3 => ("rank.a", "A"),
            2 => ("rank.b", "B"),
            1 => ("rank.c", "C"),
            0 => ("rank.d", "D"),
            _ => {
                return self.def(-(rank as i32), "F".into(), "F".into(), GroupKind::Rank(rank));
            }
        };
        let title = (self.tr)(&format!("{BEATMAPS_PREFIX}:{key}"), fallback);
        self.def(-(rank as i32), title, fallback.to_string(), GroupKind::Rank(rank))
    }
}

/// The calendar year of a Unix time (UTC), the `Year` of the realm
/// timestamp's `DateTimeOffset`.
fn civil_year(seconds: i64) -> i64 {
    let z = seconds.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let month_from_march = (5 * doy + 2) / 153;
    yoe + era * 400 + i64::from(month_from_march >= 10)
}

/// The order .NET's default string comparer gives titles of equal group
/// order (`ThenBy(g => g.Group.Title.ToString())`, culture-sensitive).
/// Approximation of the ICU collation: symbols, then digits, then letters;
/// case-insensitive first and lower case before upper case on a tie.
fn culture_compare(a: &str, b: &str) -> Ordering {
    fn class(c: char) -> u8 {
        if c.is_whitespace() {
            0
        } else if c.is_alphabetic() {
            3
        } else if c.is_numeric() {
            2
        } else {
            1
        }
    }
    let fold = |s: &str| s.chars().flat_map(char::to_lowercase).map(|c| (class(c), c)).collect::<Vec<_>>();
    fold(a).cmp(&fold(b)).then_with(|| a.chars().cmp(b.chars()).reverse())
}

/// `BeatmapCarousel.GetBeatmapInfoGuidToTopRankMapping` for the offline
/// guest: `GetAllLocalScoresForUser(null)` (users with an online ID of at
/// most 1, scores of the beatmap's current version), the ruleset's, best
/// total first and earliest on a tie; the first score per beatmap ID.
pub fn local_top_ranks(realm: &Realm, ruleset: &str) -> Result<HashMap<[u8; 16], i64>, String> {
    let mut best: HashMap<[u8; 16], (i64, Timestamp, i64)> = HashMap::new();
    for row in realm.table("Score")?.rows() {
        if row.bool("DeletePending")? {
            continue;
        }
        match row.link("User")?.map(|u| u.int("OnlineID")).transpose()?.flatten() {
            Some(id) if id <= 1 => {}
            _ => continue,
        }
        let Some(info) = row.link("BeatmapInfo")? else { continue };
        if info.string("Hash")? != row.string("BeatmapHash")? {
            continue;
        }
        if row.link("Ruleset")?.map(|r| r.string("ShortName")).transpose()?.flatten() != Some(ruleset) {
            continue;
        }
        let Some(id) = info.uuid("ID")? else { continue };
        let total = row.int("TotalScore")?.unwrap_or(0);
        let date = row.timestamp("Date")?.unwrap_or((0, 0));
        let rank = row.int("Rank")?.unwrap_or(-1);
        let entry = best.entry(id).or_insert((total, date, rank));
        if (total, std::cmp::Reverse(date)) > (entry.0, std::cmp::Reverse(entry.1)) {
            *entry = (total, date, rank);
        }
    }
    Ok(best.into_iter().map(|(id, (_, _, rank))| (id, rank)).collect())
}

/// One carousel item (`CarouselItem.Model`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    /// A group header: its definition (an index into
    /// [`Presented::defs`]) and how many panels it holds (`NestedItemCount`).
    Group { def: usize, nested: usize },
    /// A beatmap set header (only when sets are grouped together).
    Set { set: usize, group: Option<usize> },
    /// A beatmap; `group` indexes the presented items.
    Beatmap { beatmap: usize, group: Option<usize> },
}

/// `BeatmapCarouselFilterGrouping.Run`'s items.
#[derive(Clone, Debug, PartialEq)]
pub struct Presented {
    pub items: Vec<Item>,
    /// The group definitions of the `Group` items.
    pub defs: Vec<GroupDef>,
    pub sets_grouped_together: bool,
}

/// A group (`None`: the single ungrouped list) and its beatmaps.
type GroupMapping = (Option<GroupDef>, Vec<usize>);

impl Presented {
    pub fn new(library: &Library, criteria: &Criteria, inputs: &GroupInputs<'_>) -> Presented {
        let sorted = library.matched_sorted(criteria);
        let grouped = criteria.sets_grouped_together();
        let groups = Self::groups(library, criteria, inputs, sorted);
        let mut items = Vec::new();
        let mut defs = Vec::new();
        for (definition, beatmaps) in groups {
            let group = definition.map(|def| {
                defs.push(def);
                items.push(Item::Group { def: defs.len() - 1, nested: 0 });
                items.len() - 1
            });
            let mut last_set = None;
            for b in beatmaps {
                let set = library.beatmaps[b].set;
                let new_set = last_set != Some(set);
                if !grouped || new_set {
                    if let Some(Item::Group { nested, .. }) = group.and_then(|g| items.get_mut(g)) {
                        *nested += 1;
                    }
                }
                if grouped && new_set {
                    items.push(Item::Set { set, group });
                }
                items.push(Item::Beatmap { beatmap: b, group });
                last_set = Some(set);
            }
        }
        Presented { items, defs, sets_grouped_together: grouped }
    }

    /// `getGroups`.
    fn groups(library: &Library, criteria: &Criteria, inputs: &GroupInputs<'_>, sorted: Vec<usize>) -> Vec<GroupMapping> {
        let empty = Metadata::default();
        let meta = |b: usize| library.set_metadata(library.beatmaps[b].set).unwrap_or(&empty);
        let set = |b: usize| &library.sets[library.beatmaps[b].set];
        match criteria.group {
            GroupMode::None => vec![(None, sorted)],
            GroupMode::Artist => group_by(sorted, |b| vec![inputs.alphabetical(&meta(b).artist)]),
            GroupMode::Author => group_by(sorted, |b| vec![inputs.alphabetical(&meta(b).author)]),
            GroupMode::Title => group_by(sorted, |b| vec![inputs.alphabetical(&meta(b).title)]),
            GroupMode::DateAdded => group_by(sorted, |b| vec![inputs.by_date(set(b).date_added)]),
            GroupMode::DateRanked => group_by(sorted, |b| vec![inputs.by_ranked_date(set(b).date_ranked)]),
            GroupMode::LastPlayed => group_by(sorted, |b| {
                vec![match library.beatmaps[b].last_played {
                    None => inputs.translated(i32::MAX, "never_played", "Never"),
                    Some(date) => inputs.by_date(date),
                }]
            }),
            GroupMode::RankedStatus => group_by(sorted, |b| vec![inputs.by_status(set(b).status)]),
            GroupMode::Bpm => group_by(sorted, |b| vec![inputs.by_bpm(library.beatmaps[b].bpm)]),
            GroupMode::Difficulty => group_by(sorted, |b| vec![inputs.by_stars(library.beatmaps[b].star_rating)]),
            GroupMode::Length => group_by(sorted, |b| vec![inputs.by_length(library.beatmaps[b].length)]),
            GroupMode::Source => group_by(sorted, |b| vec![inputs.by_source(&meta(b).source)]),
            GroupMode::Collections => by_collection(library, inputs, sorted),
            GroupMode::MyMaps => group_by(sorted, |b| {
                // `defineGroupByOwnMaps`: beatmaps of other authors are dropped.
                let author = meta(b);
                let own = criteria.local_user.as_ref().is_some_and(|(id, name)| {
                    author.author_online_id == *id || (author.author_online_id <= 1 && author.author == *name)
                });
                if own { vec![inputs.translated(0, "my_maps", "My maps")] } else { Vec::new() }
            }),
            GroupMode::RankAchieved => group_by(sorted, |b| {
                vec![match inputs.top_ranks.get(&library.beatmaps[b].id) {
                    Some(&rank) => inputs.by_rank(rank),
                    None => inputs.translated(i32::MAX, "unplayed", "Unplayed"),
                }]
            }),
            GroupMode::Favourites => group_by(sorted, |b| {
                let online = set(b).online_id;
                if online > 0 && inputs.favourite_sets.contains(&online) {
                    vec![inputs.translated(0, "favourites", "Favourites")]
                } else {
                    Vec::new()
                }
            }),
            // Mania has gameplay variants; the mods are the song select's
            // (none here), so a variant is the beatmap's key count and its
            // name `ManiaRuleset.GetVariantName` (below 1000: `{n}K`).
            GroupMode::Variant => group_by(sorted, |b| {
                let keys = column_count(&library.beatmaps[b]);
                vec![inputs.plain(keys as i32, format!("{keys}K"))]
            }),
        }
    }

    /// The item of this beatmap (its first, as the carousel selects).
    pub fn find(&self, beatmap: usize) -> Option<usize> {
        self.items.iter().position(|i| matches!(i, Item::Beatmap { beatmap: b, .. } if *b == beatmap))
    }
}

/// `getGroupsBy`: a beatmap lands in every group its definitions name,
/// groups are keyed by `GroupDefinition` equality (the first definition is
/// kept) and ordered by definition order, then title (a stable sort).
fn group_by(items: Vec<usize>, define: impl Fn(usize) -> Vec<GroupDef>) -> Vec<GroupMapping> {
    let mut slots: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<(GroupDef, Vec<usize>)> = Vec::new();
    for beatmap in items {
        for def in define(beatmap) {
            let slot = *slots.entry(def.key()).or_insert_with(|| {
                groups.push((def, Vec::new()));
                groups.len() - 1
            });
            groups[slot].1.push(beatmap);
        }
    }
    groups.sort_by(|a, b| a.0.order.cmp(&b.0.order).then_with(|| culture_compare(&a.0.default_title, &b.0.default_title)));
    groups.into_iter().map(|(def, beatmaps)| (Some(def), beatmaps)).collect()
}

/// `defineGroupsByCollection`: one group per collection (in the list's
/// order), then "Not in collection"; a beatmap is in each collection
/// holding its MD5, and a hash listed twice adds it twice.
fn by_collection(library: &Library, inputs: &GroupInputs<'_>, items: Vec<usize>) -> Vec<GroupMapping> {
    // A `Dictionary` keeps the position and key of the first definition
    // with a given title; assigning again replaces its mapping, definition
    // included.
    let mut slots: HashMap<String, usize> = HashMap::new();
    let mut mappings: Vec<(GroupDef, Vec<usize>)> = Vec::new();
    let mut assign = |def: GroupDef| {
        let key = def.key();
        match slots.get(&key) {
            Some(&slot) => mappings[slot] = (def, Vec::new()),
            None => {
                slots.insert(key.clone(), mappings.len());
                mappings.push((def, Vec::new()));
            }
        }
        key
    };
    let mut keys_of_md5: HashMap<&str, Vec<String>> = HashMap::new();
    for (i, collection) in inputs.collections.iter().enumerate() {
        let key = assign(inputs.plain(i as i32, collection.name.clone()));
        for md5 in &collection.md5s {
            keys_of_md5.entry(md5.as_str()).or_default().push(key.clone());
        }
    }
    let not_in_collection = assign(inputs.translated(i32::MAX, "not_in_collection", "Not in collection"));
    for beatmap in items {
        let md5 = library.beatmaps[beatmap].md5.as_str();
        if md5.is_empty() {
            continue;
        }
        match keys_of_md5.get(md5) {
            Some(keys) => {
                for key in keys {
                    mappings[slots[key]].1.push(beatmap);
                }
            }
            None => mappings[slots[&not_in_collection]].1.push(beatmap),
        }
    }
    // Eagerly created groups can be empty (collections of unknown hashes).
    mappings.retain(|(_, beatmaps)| !beatmaps.is_empty());
    mappings.sort_by_key(|(def, _)| def.order);
    mappings.into_iter().map(|(def, beatmaps)| (Some(def), beatmaps)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beatmap(set: usize, stars: f64, ruleset: &str) -> Beatmap {
        Beatmap {
            id: [set as u8; 16],
            set,
            ruleset: ruleset.into(),
            ruleset_online_id: if ruleset == "mania" { 3 } else { 0 },
            difficulty_name: String::new(),
            star_rating: stars,
            status: status::RANKED,
            hidden: false,
            md5: String::new(),
            hash: String::new(),
            online_id: -1,
            length: 0.0,
            bpm: 0.0,
            drain_rate: 5.0,
            circle_size: 4.0,
            overall_difficulty: 8.0,
            approach_rate: 5.0,
            end_time_object_count: 0,
            total_object_count: 10,
            last_played: None,
            metadata: Metadata::default(),
        }
    }

    fn library(sets: &[(i64, &str, i64, &[f64])]) -> Library {
        let mut lib = Library::default();
        for (i, &(status, title, added, stars)) in sets.iter().enumerate() {
            let mut ids = Vec::new();
            for &s in stars {
                let mut b = beatmap(i, s, "mania");
                b.metadata.title = title.into();
                ids.push(lib.beatmaps.len());
                lib.beatmaps.push(b);
            }
            let mut id = [0; 16];
            id[0] = i as u8;
            lib.sets.push(Set {
                id, online_id: -1, date_added: (added, 0), date_ranked: None, date_submitted: None, status, beatmaps: ids,
                files: Vec::new(),
            });
        }
        lib
    }

    fn criteria(sort: SortMode, group: GroupMode) -> Criteria {
        Criteria {
            ruleset: "mania".into(), ruleset_online_id: 3, allow_converted: false,
            stars_min: None, stars_max: None, sort, group, local_user: None,
        }
    }

    /// 2027-01-15 08:00:00 UTC.
    const NOW: f64 = 1_800_000_000.0;
    const DAY: f64 = 86_400.0;

    fn english(_lookup: &str, fallback: &str) -> String {
        fallback.to_string()
    }

    fn status_text(status: i64) -> String {
        format!("status {status}")
    }

    fn inputs() -> GroupInputs<'static> {
        GroupInputs {
            now: NOW, culture: "en", tr: &english, status_title: &status_text, collections: Vec::new(),
            top_ranks: HashMap::new(), favourite_sets: HashSet::new(),
        }
    }

    /// One mania beatmap per set, in separate ranked sets.
    fn singles(count: usize) -> Library {
        let spec: Vec<(i64, &str, i64, &[f64])> = (0..count).map(|_| (status::RANKED, "t", 0, &[1.0][..])).collect();
        library(&spec)
    }

    /// The group headers as (order, title, nested panels, kind), in order.
    fn headers(lib: &Library, sort: SortMode, group: GroupMode, inputs: &GroupInputs<'_>) -> Vec<(i32, String, usize, GroupKind)> {
        let presented = Presented::new(lib, &criteria(sort, group), inputs);
        presented.items.iter().filter_map(|item| match *item {
            Item::Group { def, nested } => {
                let def = &presented.defs[def];
                Some((def.order, def.title.clone(), nested, def.kind.clone()))
            }
            _ => None,
        }).collect()
    }

    /// `headers` without the kind.
    fn titles(lib: &Library, group: GroupMode, inputs: &GroupInputs<'_>) -> Vec<(i32, String, usize)> {
        headers(lib, SortMode::Difficulty, group, inputs).into_iter().map(|(o, t, n, _)| (o, t, n)).collect()
    }

    #[test]
    fn difficulty_sort_splits_sets_and_breaks_ties_by_title_then_newest() {
        let lib = library(&[
            (status::RANKED, "b", 10, &[3.0, 1.0]),
            (status::RANKED, "a", 10, &[3.0]),
            (status::RANKED, "a", 20, &[3.0]),
        ]);
        let order = lib.matched_sorted(&criteria(SortMode::Difficulty, GroupMode::None));
        // 1.0 first; the 3.0 ties go by title ("a" sets before "b"), the
        // newer "a" first.
        assert_eq!(order, vec![1, 3, 2, 0]);
    }

    #[test]
    fn grouped_sets_sort_inside_by_stars_and_outside_by_the_sort() {
        let lib = library(&[(status::RANKED, "b", 0, &[5.0, 2.0]), (status::RANKED, "a", 0, &[9.0])]);
        let order = lib.matched_sorted(&criteria(SortMode::Title, GroupMode::None));
        assert_eq!(order, vec![2, 1, 0]);
        let presented = Presented::new(&lib, &criteria(SortMode::Title, GroupMode::None), &inputs());
        assert!(matches!(presented.items[0], Item::Set { set: 1, .. }));
        assert_eq!(presented.items.len(), 5);
    }

    #[test]
    fn status_groups_follow_lazer_order_and_count_panels() {
        let lib = library(&[
            (status::LOVED, "a", 0, &[1.0]),
            (status::APPROVED, "b", 0, &[2.0, 3.0]),
            (status::GRAVEYARD, "c", 0, &[4.0]),
        ]);
        let presented = Presented::new(&lib, &criteria(SortMode::Difficulty, GroupMode::RankedStatus), &inputs());
        let groups = headers(&lib, SortMode::Difficulty, GroupMode::RankedStatus, &inputs());
        // Approved joins Ranked, whose title the status callback names.
        let ranked = format!("status {}", status::RANKED);
        assert_eq!(groups, vec![
            (0, ranked, 2, GroupKind::Status(status::RANKED)),
            (4, format!("status {}", status::GRAVEYARD), 1, GroupKind::Status(status::GRAVEYARD)),
            (7, format!("status {}", status::LOVED), 1, GroupKind::Status(status::LOVED)),
        ]);
        assert_eq!(presented.find(2), Some(2));
    }

    #[test]
    fn group_modes_parse_their_enum_names() {
        let names = [
            "None", "Artist", "Author", "BPM", "Collections", "DateAdded", "DateRanked", "Difficulty", "Favourites",
            "LastPlayed", "Length", "MyMaps", "RankAchieved", "RankedStatus", "Source", "Title", "Variant",
        ];
        let modes: Vec<_> = names.iter().map(|n| GroupMode::parse(n).unwrap_or_else(|| panic!("{n}"))).collect();
        assert_eq!(modes.len(), 17);
        assert_eq!(modes.iter().map(|m| format!("{m:?}")).collect::<HashSet<_>>().len(), 17);
        assert_eq!(GroupMode::parse("bpm"), None);
    }

    #[test]
    fn sets_stay_together_except_where_difficulties_are_the_point() {
        let together = |sort, group| criteria(sort, group).sets_grouped_together();
        assert!(together(SortMode::Title, GroupMode::None));
        assert!(!together(SortMode::Difficulty, GroupMode::None));
        assert!(!together(SortMode::Title, GroupMode::Difficulty));
        assert!(together(SortMode::LastPlayed, GroupMode::None));
        assert!(together(SortMode::Title, GroupMode::LastPlayed));
        assert!(!together(SortMode::LastPlayed, GroupMode::LastPlayed));
        assert!(!together(SortMode::Title, GroupMode::RankAchieved));
        assert!(together(SortMode::Title, GroupMode::Collections));
    }

    #[test]
    fn alphabetical_groups_use_the_first_utf16_unit() {
        let mut lib = singles(6);
        for (i, artist) in ["Zed", "apple", "9lives", "日本", "", "~x"].iter().enumerate() {
            lib.beatmaps[i].metadata.artist = (*artist).into();
            lib.beatmaps[i].metadata.author = "bob".into();
            lib.beatmaps[i].metadata.title = "Title".into();
        }
        // Digits first, letters by position, everything else last.
        assert_eq!(titles(&lib, GroupMode::Artist, &inputs()), vec![
            (i32::MIN, "0-9".into(), 1), (0, "A".into(), 1), (25, "Z".into(), 1), (i32::MAX, "Other".into(), 3),
        ]);
        // Author and title read their own fields (the set's metadata).
        assert_eq!(titles(&lib, GroupMode::Author, &inputs()), vec![(1, "B".into(), 6)]);
        assert_eq!(titles(&lib, GroupMode::Title, &inputs()), vec![(19, "T".into(), 6)]);
    }

    #[test]
    fn date_groups_step_through_days_then_months() {
        let days = [0.5, 1.5, 6.0, 29.0, 45.0, 61.0, 100.0, 149.0, 151.0, 3000.0];
        let mut lib = singles(days.len());
        for (set, d) in lib.sets.iter_mut().zip(days) {
            set.date_added = ((NOW - d * DAY) as i64, 0);
        }
        let expected = [
            (0, "Today", 1), (1, "Yesterday", 1), (2, "Last week", 1), (3, "Last month", 1), (60, "1 month ago", 1),
            (90, "2 months ago", 1), (120, "3 months ago", 1), (150, "4 months ago", 1), (151, "Over 5 months ago", 2),
        ].map(|(o, t, n)| (o, t.to_string(), n));
        assert_eq!(titles(&lib, GroupMode::DateAdded, &inputs()), expected);
        // Beatmaps are grouped by their own last played time, never played last.
        let mut lib = singles(3);
        lib.beatmaps[0].last_played = Some(((NOW - 0.5 * DAY) as i64, 0));
        lib.beatmaps[1].last_played = Some(((NOW - 10.0 * DAY) as i64, 0));
        assert_eq!(titles(&lib, GroupMode::LastPlayed, &inputs()), vec![
            (0, "Today".into(), 1), (3, "Last month".into(), 1), (i32::MAX, "Never".into(), 1),
        ]);
        // The panels of a sort by last played are split in that group mode only.
        let both = Presented::new(&lib, &criteria(SortMode::LastPlayed, GroupMode::LastPlayed), &inputs());
        assert!(!both.sets_grouped_together);
    }

    #[test]
    fn ranked_date_groups_newest_year_first_and_unranked_last() {
        let mut lib = singles(4);
        lib.sets[0].date_ranked = Some((1_717_200_000, 0));
        lib.sets[1].date_ranked = Some((1_780_000_000, 0));
        lib.sets[3].date_ranked = Some((1_717_200_000, 0));
        assert_eq!(titles(&lib, GroupMode::DateRanked, &inputs()), vec![
            (-2026, "2026".into(), 1), (-2024, "2024".into(), 2), (0, "Unranked".into(), 1),
        ]);
        assert_eq!([0, -1, 951_782_400, 1_735_689_599, 1_735_689_600].map(civil_year), [1970, 1969, 2000, 2024, 2025]);
    }

    #[test]
    fn bpm_groups_round_half_to_even_then_step_by_ten() {
        let bpms = [59.4, 59.5, 60.0, 69.9, 250.0, 299.5, 400.0];
        let mut lib = singles(bpms.len());
        for (beatmap, bpm) in lib.beatmaps.iter_mut().zip(bpms) {
            beatmap.bpm = bpm;
        }
        assert_eq!(titles(&lib, GroupMode::Bpm, &inputs()), vec![
            (60, "Under 60 BPM".into(), 1), (70, "60 - 70 BPM".into(), 2), (80, "70 - 80 BPM".into(), 1),
            (260, "250 - 260 BPM".into(), 1), (301, "Over 300 BPM".into(), 2),
        ]);
    }

    #[test]
    fn difficulty_groups_truncate_the_stars_and_split_the_sets() {
        let stars = [0.5, 1.0, 4.99, 14.9, 15.2, 20.0];
        let mut lib = singles(stars.len());
        for (beatmap, s) in lib.beatmaps.iter_mut().zip(stars) {
            beatmap.star_rating = s;
        }
        assert_eq!(headers(&lib, SortMode::Title, GroupMode::Difficulty, &inputs()), vec![
            (0, "Below 1 star".into(), 1, GroupKind::Stars(0)),
            (1, "1 star".into(), 1, GroupKind::Stars(1)),
            (4, "4 stars".into(), 1, GroupKind::Stars(4)),
            (14, "14 stars".into(), 1, GroupKind::Stars(14)),
            (15, "Over 15 stars".into(), 2, GroupKind::Stars(15)),
        ]);
        let presented = Presented::new(&lib, &criteria(SortMode::Title, GroupMode::Difficulty), &inputs());
        assert!(!presented.sets_grouped_together);
        assert!(presented.items.iter().all(|i| !matches!(i, Item::Set { .. })));
    }

    #[test]
    fn length_groups_are_inclusive_minutes() {
        let lengths = [30_000.0, 60_000.0, 60_001.0, 300_000.0, 300_001.0, 600_000.0, 600_001.0];
        let mut lib = singles(lengths.len());
        for (beatmap, length) in lib.beatmaps.iter_mut().zip(lengths) {
            beatmap.length = length;
        }
        assert_eq!(titles(&lib, GroupMode::Length, &inputs()), vec![
            (1, "1 minute or less".into(), 2), (2, "2 minutes or less".into(), 1), (5, "5 minutes or less".into(), 1),
            (10, "10 minutes or less".into(), 2), (11, "Over 10 minutes".into(), 1),
        ]);
    }

    #[test]
    fn source_groups_merge_cases_and_put_unsourced_last() {
        let mut lib = singles(5);
        for (i, source) in ["", "Foo", "foo", "Bar", ""].iter().enumerate() {
            lib.beatmaps[i].metadata.source = (*source).into();
        }
        let groups = titles(&lib, GroupMode::Source, &inputs());
        // Equal order 0: by title; "Foo" and "foo" are one group.
        let lowered: Vec<_> = groups.iter().map(|(o, t, n)| (*o, t.to_lowercase(), *n)).collect();
        assert_eq!(lowered, vec![(0, "bar".into(), 1), (0, "foo".into(), 2), (1, "unsourced".into(), 2)]);
        // The ICU-like tiebreak: symbols, digits, letters; lower case first.
        assert_eq!(culture_compare("apple", "Banana"), Ordering::Less);
        assert_eq!(culture_compare("a", "A"), Ordering::Less);
        assert_eq!(culture_compare("-x", "1"), Ordering::Less);
        assert_eq!(culture_compare("1", "a"), Ordering::Less);
    }

    #[test]
    fn collection_groups_follow_the_list_and_repeat_beatmaps() {
        let mut lib = singles(4);
        for (i, beatmap) in lib.beatmaps.iter_mut().enumerate() {
            beatmap.md5 = format!("m{i}");
            beatmap.star_rating = i as f64 + 1.0;
        }
        let collection = |name: &str, md5s: &[&str]| Collection { name: name.into(), md5s: md5s.iter().map(|m| m.to_string()).collect() };
        let mut input = inputs();
        input.collections = vec![
            collection("B", &["m1", "m1", "m3"]),
            collection("A", &["m3", "unknown"]),
            collection("C", &["unknown"]),
        ];
        // The list's order, not the names'; a repeated hash repeats the
        // beatmap; a collection nothing matches is dropped; the rest last.
        assert_eq!(titles(&lib, GroupMode::Collections, &input), vec![
            (0, "B".into(), 3), (1, "A".into(), 1), (i32::MAX, "Not in collection".into(), 2),
        ]);
        let presented = Presented::new(&lib, &criteria(SortMode::Difficulty, GroupMode::Collections), &input);
        let beatmaps: Vec<_> = presented.items.iter().filter_map(|i| match i {
            Item::Beatmap { beatmap, .. } => Some(*beatmap),
            _ => None,
        }).collect();
        assert_eq!(beatmaps, vec![1, 1, 3, 3, 0, 2]);
        // Titles that differ in case are one group: the last definition's
        // order and title, the first one's position.
        input.collections = vec![collection("x", &["m0"]), collection("X", &["m1"])];
        assert_eq!(titles(&lib, GroupMode::Collections, &input), vec![
            (1, "X".into(), 2), (i32::MAX, "Not in collection".into(), 2),
        ]);
    }

    #[test]
    fn my_maps_and_favourites_drop_beatmaps_offline() {
        let mut lib = singles(3);
        lib.beatmaps[0].metadata.author_online_id = 5;
        lib.beatmaps[1].metadata.author_online_id = 1;
        lib.beatmaps[1].metadata.author = "me".into();
        lib.beatmaps[2].metadata.author_online_id = 7;
        lib.sets[0].online_id = 100;
        // Offline the song select has no local user and no favourites.
        let presented = Presented::new(&lib, &criteria(SortMode::Difficulty, GroupMode::MyMaps), &inputs());
        assert!(presented.items.is_empty());
        let presented = Presented::new(&lib, &criteria(SortMode::Difficulty, GroupMode::Favourites), &inputs());
        assert!(presented.items.is_empty() && presented.find(0).is_none());
        // Logged in: the user's ID, or an unknown author by name.
        let mut mine = criteria(SortMode::Difficulty, GroupMode::MyMaps);
        mine.local_user = Some((5, "me".into()));
        let presented = Presented::new(&lib, &mine, &inputs());
        assert_eq!(presented.items.iter().filter(|i| matches!(i, Item::Beatmap { .. })).count(), 2);
        assert_eq!(presented.defs[0].title, "My maps");
        let mut input = inputs();
        input.favourite_sets.insert(100);
        assert_eq!(titles(&lib, GroupMode::Favourites, &input), vec![(0, "Favourites".into(), 1)]);
    }

    #[test]
    fn rank_groups_order_best_first_and_split_the_sets() {
        let lib = singles(5);
        let mut input = inputs();
        for (set, rank) in [(0, 4), (1, 7), (2, -1), (4, 4)] {
            input.top_ranks.insert([set as u8; 16], rank);
        }
        assert_eq!(headers(&lib, SortMode::Title, GroupMode::RankAchieved, &input), vec![
            (-7, "Silver SS".into(), 1, GroupKind::Rank(7)),
            (-4, "S".into(), 2, GroupKind::Rank(4)),
            (1, "F".into(), 1, GroupKind::Rank(-1)),
            (i32::MAX, "Unplayed".into(), 1, GroupKind::Plain),
        ]);
        assert!(!Presented::new(&lib, &criteria(SortMode::Title, GroupMode::RankAchieved), &input).sets_grouped_together);
    }

    #[test]
    fn variant_groups_are_key_counts() {
        let mut lib = singles(4);
        for (beatmap, cs) in lib.beatmaps.iter_mut().zip([7.0, 4.0, 12.0, 10.0]) {
            beatmap.circle_size = cs;
        }
        assert_eq!(titles(&lib, GroupMode::Variant, &inputs()), vec![
            (4, "4K".into(), 1), (7, "7K".into(), 1), (10, "10K".into(), 1), (12, "12K".into(), 1),
        ]);
    }

    #[test]
    fn plural_forms_follow_the_framework_rules() {
        let forms = |culture, values: &[i64]| values.iter().map(|&q| plural_index(culture, q)).collect::<Vec<_>>();
        assert_eq!(forms("en", &[0, 1, 2]), [1, 0, 1]);
        assert_eq!(forms("fr", &[0, 1, 2]), [0, 0, 1]);
        assert_eq!(forms("zh", &[0, 1, 2]), [0, 0, 0]);
        assert_eq!(forms("ru", &[1, 2, 5, 11, 21, 22]), [0, 1, 2, 2, 0, 1]);
        assert_eq!(forms("pl", &[1, 2, 5, 12, 22]), [0, 1, 2, 2, 1]);
        assert_eq!(forms("cs", &[1, 3, 5]), [0, 1, 2]);
        assert_eq!(forms("ro", &[0, 1, 5, 20, 21]), [1, 0, 1, 2, 2]);
        assert_eq!(forms("sl", &[101, 102, 103, 5]), [0, 1, 2, 3]);
        // `pt-br` matches no `pt_BR` case: the first form.
        assert_eq!(forms("pt-br", &[1, 5]), [0, 0]);
        // The translated string's form is picked by the culture.
        let tr = |lookup: &str, fallback: &str| {
            if lookup.ends_with(":months_ago") { "{0} A|{0} B|{0} C".to_string() } else { fallback.to_string() }
        };
        let input = GroupInputs {
            now: NOW, culture: "ru", tr: &tr, status_title: &status_text, collections: Vec::new(), top_ranks: HashMap::new(),
            favourite_sets: HashSet::new(),
        };
        let mut lib = singles(1);
        lib.sets[0].date_added = ((NOW - 70.0 * DAY) as i64, 0);
        assert_eq!(titles(&lib, GroupMode::DateAdded, &input), vec![(90, "2 B".into(), 1)]);
    }

    #[test]
    fn matching_drops_hidden_converts_and_out_of_range_stars() {
        let mut c = criteria(SortMode::Title, GroupMode::None);
        let mut b = beatmap(0, 4.0, "osu");
        assert!(!matches(&b, &c));
        c.allow_converted = true;
        assert!(matches(&b, &c));
        b.ruleset = "mania".into();
        b.hidden = true;
        assert!(!matches(&b, &c));
        b.hidden = false;
        c.stars_max = Some(4.0);
        assert!(matches(&b, &c));
        c.stars_min = Some(4.5);
        assert!(!matches(&b, &c));
    }

    #[test]
    fn column_count_rounds_half_to_even_and_splits_wide_stages() {
        let mut b = beatmap(0, 0.0, "mania");
        b.circle_size = 4.5;
        assert_eq!(column_count(&b), 4);
        b.circle_size = 15.0;
        assert_eq!(column_count(&b), 14);
        b.circle_size = 0.0;
        assert_eq!(column_count(&b), 1);
        let mut convert = beatmap(0, 0.0, "osu");
        convert.end_time_object_count = 1;
        assert_eq!(column_count(&convert), 7);
    }

    #[test]
    fn by_case_puts_lowercase_first_and_ignores_case_otherwise() {
        let mut words = vec!["B", "a", "A", "b"];
        words.sort_by(|a, b| compare_by_case(a, b));
        assert_eq!(words, vec!["a", "A", "b", "B"]);
    }
}
