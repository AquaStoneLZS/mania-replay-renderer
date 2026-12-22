//! lazer layout files against the user's lazer install (decision D14):
//! type lookups in the installed assemblies, and every layout file of every
//! lazer-installed skin. Skipped without a lazer install.

use std::sync::Arc;

use osr_reply_loader::lazer::{
    install,
    realm::Realm,
    resources::ResourceDll,
    skin::{
        chain::{Layer, SkinChain},
        info,
        layout::{Target, Types},
        source::SkinSource,
    },
    types::TypeIndex,
};

fn index() -> Option<TypeIndex> {
    let Some(app) = install::app_dir() else {
        eprintln!("lazer is not installed: skipped");
        return None;
    };
    Some(TypeIndex::new(&app))
}

#[test]
fn types_resolve_like_type_get_type() {
    let Some(types) = index() else { return };
    let serialisable = |name: &str| Types::resolve(&types, name).map(|(_, s)| s);
    // Direct and inherited implementations, across assemblies.
    assert_eq!(serialisable("osu.Game.Skinning.LegacyScoreCounter, osu.Game, Version=2026.1005.0.0, Culture=neutral, PublicKeyToken=null"), Some(true));
    assert_eq!(serialisable("osu.Game.Screens.Play.HUD.ArgonComboCounter, osu.Game"), Some(true));
    assert_eq!(serialisable("osu.Game.Rulesets.Mania.Skinning.Argon.ArgonManiaComboCounter, osu.Game.Rulesets.Mania"), Some(true));
    assert_eq!(serialisable("osu.Game.Skinning.SkinnableSprite, osu.Game"), Some(true));
    // Resolvable but not a serialisable drawable.
    assert_eq!(serialisable("osu.Game.Skinning.LegacySkin, osu.Game"), Some(false));
    assert_eq!(serialisable("osu.Framework.Graphics.Sprites.Sprite, osu.Framework"), Some(false));
    // Unresolvable: Type.GetType would throw.
    assert_eq!(serialisable("osu.Game.Skinning.NoSuchThing, osu.Game"), None);
    assert_eq!(serialisable("osu.Game.Skinning.LegacyScoreCounter"), None);
    assert_eq!(serialisable("osu.Game.Skinning.LegacyScoreCounter, osu.Game.NoSuchAssembly"), None);
}

/// With `LAZER_SERIALISABLE_LIST` pointing at a list of full type names
/// found by scanning the lazer sources, each is serialisable in the
/// installed assemblies.
#[test]
fn scanned_serialisable_types_agree() {
    let (Some(types), Ok(list)) = (index(), std::env::var("LAZER_SERIALISABLE_LIST")) else { return };
    let text = std::fs::read_to_string(list).unwrap();
    let mut checked = 0;
    for name in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let assembly = if name.starts_with("osu.Game.Rulesets.") { name.split('.').take(4).collect::<Vec<_>>().join(".") } else { "osu.Game".into() };
        let qualified = format!("{name}, {assembly}");
        assert_eq!(Types::resolve(&types, &qualified).map(|(_, s)| s), Some(true), "{qualified}");
        checked += 1;
    }
    eprintln!("{checked} scanned types are serialisable");
}

/// Every layout file of every installed skin either parses or is one lazer
/// skips; the chain finds the mania HUD the way lazer would.
#[test]
fn installed_skin_layouts_parse() {
    let (Some(types), Some(app), Some(dir)) = (index(), install::app_dir(), install::data_dir()) else { return };
    let res = Arc::new(ResourceDll::open(&app.join(install::RESOURCES_DLL)).unwrap());
    let realm = Realm::open(&dir.join("client.realm")).unwrap();
    for skin in info::usable(&realm, &dir).unwrap() {
        let source = SkinSource::skin(skin.kind, skin.files.clone(), Some(res.clone()));
        for target in Target::ALL {
            let has_file = skin.files.iter().any(|(n, _)| n.eq_ignore_ascii_case(target.file_name()));
            let layout = source.layout(target, &types);
            if has_file {
                let layout = layout.unwrap_or_else(|| panic!("{}: {} skipped", skin.display(), target.file_name()));
                let counts: Vec<String> = layout.drawables.iter().map(|(k, v)| format!("{k}={}", v.len())).collect();
                eprintln!("{} {:?}: {}", skin.display(), target, counts.join(" "));
            } else {
                assert!(layout.is_none());
            }
        }
        let chain = SkinChain::new(4, None, vec![Layer { source, builtin: skin.protected }], Some(res.clone()));
        let _ = chain.user_layout(Target::MainHUDComponents, Some("mania"), &types);
    }
}
