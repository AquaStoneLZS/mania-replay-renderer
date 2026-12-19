//! lazer's glyph store fallback against the local install (PLAN D14 L3.4):
//! Chinese falls through Torus to the Noto CJK store, Latin stays in Torus.
//! Skipped when lazer is not installed.

use osr_reply_loader::lazer::{fonts::{Catalog, FONT_STORES}, install, resources::ResourceDll};
use osr_reply_loader::lazer_play::assets::FontUsage;

#[test]
fn chinese_falls_back_to_noto_and_latin_stays_in_torus() {
    let Some(app) = install::app_dir() else {
        eprintln!("lazer is not installed: skipped");
        return;
    };
    let resources = ResourceDll::open(&app.join(install::RESOURCES_DLL)).unwrap();
    let framework = ResourceDll::open_assembly(&app.join("osu.Framework.dll"), "osu.Framework").ok();
    let catalog = Catalog::load(&resources, framework.as_ref());
    for (i, (name, _, _)) in FONT_STORES.iter().enumerate() {
        assert!(catalog.is_present(i), "{name} missing from the install");
    }
    let providers = catalog.providers(&[(FontUsage::torus("Bold"), "当前进度 CURRENT"), (FontUsage::torus("Regular"), "十一月")]);
    for (i, chars) in providers.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
        eprintln!("{}: {}", FONT_STORES[i].0, chars.iter().collect::<String>());
    }
    let index = |name: &str| FONT_STORES.iter().position(|(n, _, _)| *n == name).unwrap();
    assert!("CURENT ".chars().all(|c| providers[index("Torus-Bold")].contains(&c)));
    let cjk: Vec<char> = "当前进度十一月".chars().collect();
    let found: Vec<char> = providers.iter().enumerate()
        .filter(|(i, _)| FONT_STORES[*i].0.starts_with("Noto-"))
        .flat_map(|(_, c)| c.iter().copied())
        .collect();
    assert!(cjk.iter().all(|c| found.contains(c)), "CJK resolved to {found:?}");
}
