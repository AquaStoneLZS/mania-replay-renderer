//! lazer UI strings from the local install's satellite assemblies (PLAN D14
//! L3.4). Skipped when lazer is not installed. The expected texts are the
//! installed resources' own entries, printed for review.

use osr_reply_loader::lazer::{install, localisation::Localiser};

#[test]
fn chinese_tables_translate_and_fall_back() {
    let Some(app) = install::app_dir() else {
        eprintln!("lazer is not installed: skipped");
        return;
    };
    let zh = Localiser::open(&app, "zh");
    let lookups = [
        "osu.Game.Resources.Localisation.BreakInfo:current_progress_title",
        "osu.Game.Resources.Localisation.BreakInfo:show_info_grade",
        "osu.Game.Resources.Localisation.Web.Beatmapsets:show.scoreboard.headers.accuracy",
        "osu.Game.Resources.Localisation.Web.Beatmaps:rank.x",
    ];
    for lookup in lookups {
        let text = zh.get(lookup);
        eprintln!("{lookup} = {text:?}");
        let text = text.expect("translated");
        assert!(!text.is_empty());
    }
    // A translation differs from the English fallback.
    assert_ne!(zh.get(lookups[0]).as_deref(), Some("Current Progress"));
    // Unknown keys and English go to the caller's fallback.
    assert_eq!(zh.get("osu.Game.Resources.Localisation.BreakInfo:no_such_key"), None);
    assert_eq!(Localiser::open(&app, "en").get(lookups[0]), None);
}
