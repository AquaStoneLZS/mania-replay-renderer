//! The localised strings the gameplay overlays show, with lazer's lookup
//! keys and English fallbacks (lazer 源码: osu.Game/Localisation/BreakInfoStrings.cs;
//! osu.Game.Resources/Localisation/Web/BeatmapsetsStrings.cs and
//! BeatmapsStrings.cs from osu-resources, keys only).

use super::spec::Translatable;

const fn t(lookup: &'static str, fallback: &'static str) -> Translatable {
    Translatable { lookup, fallback }
}

/// `BreakInfoStrings.CurrentProgressTitle`.
pub const CURRENT_PROGRESS: Translatable = t("osu.Game.Resources.Localisation.BreakInfo:current_progress_title", "Current Progress");
/// `BreakInfoStrings.ShowInfoGrade`.
pub const GRADE: Translatable = t("osu.Game.Resources.Localisation.BreakInfo:show_info_grade", "Grade");
/// `BeatmapsetsStrings.ShowScoreboardHeadersAccuracy`.
pub const ACCURACY: Translatable = t("osu.Game.Resources.Localisation.Web.Beatmapsets:show.scoreboard.headers.accuracy", "Accuracy");

/// `ScoreRank` descriptions (`BeatmapsStrings.Rank*`), D to XH.
pub const RANKS: [Translatable; 8] = [
    t("osu.Game.Resources.Localisation.Web.Beatmaps:rank.d", "D"),
    t("osu.Game.Resources.Localisation.Web.Beatmaps:rank.c", "C"),
    t("osu.Game.Resources.Localisation.Web.Beatmaps:rank.b", "B"),
    t("osu.Game.Resources.Localisation.Web.Beatmaps:rank.a", "A"),
    t("osu.Game.Resources.Localisation.Web.Beatmaps:rank.s", "S"),
    t("osu.Game.Resources.Localisation.Web.Beatmaps:rank.sh", "Silver S"),
    t("osu.Game.Resources.Localisation.Web.Beatmaps:rank.x", "SS"),
    t("osu.Game.Resources.Localisation.Web.Beatmaps:rank.xh", "Silver SS"),
];

/// Every string the native side translates into the scene.
pub fn all() -> impl Iterator<Item = Translatable> {
    [CURRENT_PROGRESS, GRADE, ACCURACY].into_iter().chain(RANKS)
}
