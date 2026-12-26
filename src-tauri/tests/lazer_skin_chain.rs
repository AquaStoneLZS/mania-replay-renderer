//! lazer-mode skin chains over the user's real skins (decision D14): every
//! lazer-installed skin and every stable skin folder, against the local
//! lazer resources. Skipped without a lazer install.

use std::{path::PathBuf, sync::Arc};

use osr_reply_loader::{
    lazer::{
        install,
        realm::Realm,
        resources::ResourceDll,
        skin::{
            chain::{Component, Judgement, Layer, Provider, SkinChain, COMPONENTS, JUDGEMENTS},
            config::ManiaLookup,
            info::{self, SkinKind},
            source::{SkinSource, Stored},
        },
    },
    shell::osu_path,
    skin::file_index,
};

fn resources() -> Option<Arc<ResourceDll>> {
    let Some(app) = install::app_dir() else {
        eprintln!("lazer is not installed: skipped");
        return None;
    };
    Some(Arc::new(ResourceDll::open(&app.join(install::RESOURCES_DLL)).unwrap()))
}

fn builtin(kind: SkinKind, resources: &Arc<ResourceDll>) -> Layer {
    Layer { source: SkinSource::skin(kind, Vec::new(), Some(resources.clone())), builtin: true }
}

/// Every lookup of a chain resolves, and every file it names reads.
fn exercise(chain: &SkinChain, label: &str) {
    for component in COMPONENTS {
        if let Provider::Legacy(i) | Provider::Argon(i) = chain.component(component) {
            assert!(i < chain.sources().len(), "{label}: {component:?}");
        }
    }
    for result in JUDGEMENTS {
        if let Provider::LegacyJudgement(i, name) = chain.judgement(result) {
            let (_, frames) = chain.animation(&name, true).unwrap_or_else(|| panic!("{label}: {name}"));
            assert!(!frames.is_empty());
            for frame in frames {
                assert!(chain.sources()[i].read(&frame.file).is_some() || chain.sources().iter().any(|s| s.read(&frame.file).is_some()), "{label}: {name}");
            }
        }
    }
    for column in 0..chain.keys() {
        let _ = chain.mania_config(ManiaLookup::ColumnWidth, column);
        let _ = chain.mania_config(ManiaLookup::NoteImage, column);
    }
}

#[test]
fn builtin_skins_resolve_like_lazer() {
    let Some(res) = resources() else { return };
    let classic = SkinChain::new(4, None, vec![builtin(SkinKind::Classic, &res)], Some(res.clone()));
    assert_eq!(classic.component(Component::Note), Provider::Legacy(0));
    assert_eq!(classic.component(Component::HitTarget), Provider::Empty);
    assert_eq!(classic.judgement(Judgement::Great), Provider::LegacyJudgement(0, "mania-hit300".into()));
    let (_, perfect) = classic.animation("mania-hit300g", true).unwrap();
    assert_eq!((perfect.len(), perfect[0].scale), (2, 2.0));

    // lazer 2026.1117.0-lazer: osu.Game/Skinning/SkinManager.cs (AllSources)
    // and osu.Game.Rulesets.Mania/Skinning/Legacy/ManiaLegacySkinTransformer.cs
    // (getResult). Retro falls back to Classic for missing judgements.
    let retro = SkinChain::new(
        4,
        None,
        vec![builtin(SkinKind::Retro, &res)],
        Some(res.clone()),
    );
    assert_eq!(retro.component(Component::Note), Provider::Legacy(1));
    const RETRO_GREAT: &str = "Skins/Retro/mania-hit300.png";
    let (provider, path, scale) = if res.contains(RETRO_GREAT) {
        (0, RETRO_GREAT, 1.0)
    } else {
        (1, "Skins/Legacy/mania-hit300@2x.png", 2.0)
    };
    assert_eq!(
        retro.judgement(Judgement::Great),
        Provider::LegacyJudgement(provider, "mania-hit300".into())
    );
    let (index, texture) = retro.texture("mania-hit300").unwrap();
    assert_eq!(
        (index, texture.scale, texture.file),
        (provider, scale, Stored::Resource(path.into()))
    );

    let argon = SkinChain::new(4, None, vec![builtin(SkinKind::Argon, &res)], Some(res.clone()));
    assert_eq!(argon.sources().len(), 2);
    assert_eq!(argon.component(Component::Note), Provider::Argon(0));
    assert_eq!(argon.component(Component::BarLine), Provider::Default);

    let triangles = SkinChain::new(4, None, vec![builtin(SkinKind::Triangles, &res)], Some(res.clone()));
    assert_eq!(triangles.sources().len(), 1);
    assert_eq!(triangles.component(Component::Note), Provider::Default);
    for chain in [&classic, &retro, &argon, &triangles] {
        exercise(chain, "builtin");
    }
}

/// Each skin alone and under Argon, at 4K and 7K: a legacy skin draws its
/// own mania pieces exactly when it has its own key texture, else Classic
/// does.
fn check_user_skin(kind: SkinKind, files: Vec<(String, PathBuf)>, res: &Arc<ResourceDll>, label: &str) {
    for keys in [4, 7] {
        let alone = SkinChain::new(keys, None, vec![Layer { source: SkinSource::skin(kind, files.clone(), Some(res.clone())), builtin: false }], Some(res.clone()));
        exercise(&alone, label);
        if kind == SkinKind::Legacy {
            let note = alone.component(Component::Note);
            assert!(matches!(note, Provider::Legacy(0 | 1)), "{label} {keys}K: {note:?}");
        }
        let mixed = SkinChain::new(
            keys,
            None,
            vec![builtin(SkinKind::Argon, res), Layer { source: SkinSource::skin(kind, files.clone(), Some(res.clone())), builtin: false }],
            Some(res.clone()),
        );
        assert_eq!(mixed.component(Component::Note), Provider::Argon(0), "{label}");
        exercise(&mixed, label);
    }
}

#[test]
fn lazer_installed_skins_resolve() {
    let (Some(res), Some(dir)) = (resources(), install::data_dir()) else { return };
    let realm = Realm::open(&dir.join("client.realm")).unwrap();
    let skins = info::usable(&realm, &dir).unwrap();
    for skin in skins.iter().filter(|s| !s.protected) {
        check_user_skin(skin.kind, skin.files.clone(), &res, &skin.display());
        let layer = Layer { source: SkinSource::skin(skin.kind, skin.files.clone(), Some(res.clone())), builtin: false };
        let chain = SkinChain::new(4, None, vec![layer], Some(res.clone()));
        eprintln!("4K note {:?} ← {}", chain.component(Component::Note), skin.display());
    }
    eprintln!("{} lazer skins checked", skins.len());
}

#[test]
fn stable_skin_folders_resolve() {
    let (Some(res), Some(osu)) = (resources(), osu_path::auto_detect()) else {
        eprintln!("no stable install: skipped");
        return;
    };
    let mut count = 0;
    let Ok(dirs) = std::fs::read_dir(osu_path::get_skins_path(&osu)) else { return };
    for dir in dirs.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let files = file_index(&dir).into_values().map(|rel| (rel.to_string_lossy().into_owned(), dir.join(&rel))).collect();
        check_user_skin(SkinKind::Legacy, files, &res, &dir.display().to_string());
        count += 1;
    }
    eprintln!("{count} stable skins checked");
}
