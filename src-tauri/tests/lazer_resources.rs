//! lazer resources DLL reader against the user's local lazer install
//! (decision D14). Skipped when lazer is not installed.
//!
//! Expected hashes are git blob SHA-1s from ppy/osu-resources tag
//! `2026.1112.1`, the resources package lazer `2026.1117.0-lazer` ships
//! (`osu.Game/osu.Game.csproj`). Set `LAZER_RESOURCES_TREE` to that tag's
//! tree listing (GitHub `git/trees/2026.1112.1?recursive=1` JSON) to compare
//! every embedded resource instead of the sample below.

use osr_reply_loader::lazer::{install, resources::ResourceDll};
use sha1::{Digest, Sha1};

const BASELINE: &str = "2026.1117.0-lazer";

/// One file per resource kind; Torus-Alternate exercises the `-` → `_`
/// directory mapping.
const SAMPLE: [(&str, &str); 6] = [
    ("Fonts/Torus/Torus-Regular.bin", "1abcb67b999a316dfa70dbff6846e50160fa6d2e"),
    ("Fonts/Torus/Torus-Regular_0.png", "c028d614c28710858a2e6211b8debfcd78cd950b"),
    ("Fonts/Torus-Alternate/Torus-Alternate-Bold.fnt", "949cecf45187013a25ef151513dbef0e839bfff9"),
    ("Samples/Results/swoosh-up.wav", "80b0bf590685f1e1e033d00a4f7832b521ae827d"),
    ("Textures/Menu/logo.png", "70c9a6a304672b07bd8fa6a17a2717277de158da"),
    ("Skins/Legacy/mania-note1@2x.png", "f95008c5e5d4c26bd738e5d2ef0b82246576555c"),
];

fn git_blob_sha1(bytes: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("blob {}\0", bytes.len()));
    hasher.update(bytes);
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The resources DLL, and whether the install is the baseline version.
fn open() -> Option<(ResourceDll, bool)> {
    let Some(dir) = install::app_dir() else {
        eprintln!("lazer is not installed: skipped");
        return None;
    };
    let version = install::version(&dir);
    let baseline = version.as_deref() == Some(BASELINE);
    if !baseline {
        eprintln!("installed lazer {version:?} is not the baseline {BASELINE}: structural checks only");
    }
    Some((ResourceDll::open(&dir.join(install::RESOURCES_DLL)).unwrap(), baseline))
}

#[test]
fn reads_embedded_resources() {
    let Some((dll, baseline)) = open() else { return };
    assert!(dll.len() > 1000, "only {} resources", dll.len());
    let logo = dll.read("Textures/Menu/logo.png").unwrap().unwrap();
    assert_eq!(&logo[..8], b"\x89PNG\r\n\x1a\n");
    let font = dll.read("Fonts/Torus/Torus-Regular.bin").unwrap().unwrap();
    assert_eq!(&font[..4], b"BMF\x03", "binary BMFont header");
    assert_eq!(dll.read("Textures/Menu/no-such-file.png").unwrap(), None);
    if baseline {
        for (path, expected) in SAMPLE {
            let bytes = dll.read(path).unwrap().unwrap_or_else(|| panic!("{path} missing"));
            assert_eq!(git_blob_sha1(&bytes), expected, "{path}");
        }
    }
}

#[test]
fn torus_parses_and_lays_out() {
    use osr_reply_loader::framework::{bmfont::BmFont, text::{layout, TextStyle}};
    let Some((dll, _)) = open() else { return };
    let font = BmFont::parse(&dll.read("Fonts/Torus/Torus-Regular.bin").unwrap().unwrap()).unwrap();
    // Every page the font names ships beside it.
    for page in &font.pages {
        assert!(dll.read(&format!("Fonts/Torus/{page}")).unwrap().is_some(), "{page}");
    }
    let text = layout(&font, "osu!lazer 1234", TextStyle { size: 20.0, ..Default::default() });
    assert_eq!(text.glyphs.len(), 14);
    assert_eq!(text.bounds[1], 20.0);
    assert!(text.glyphs.windows(2).all(|pair| pair[0].dst[0] < pair[1].dst[0]));
    // Fixed width: every digit advances by the same amount.
    let digits = layout(&font, "1111", TextStyle { size: 20.0, fixed_width: Some(&[]), ..Default::default() });
    let wide = layout(&font, "0000", TextStyle { size: 20.0, fixed_width: Some(&[]), ..Default::default() });
    assert!((digits.bounds[0] - wide.bounds[0]).abs() < 1e-4);
}

#[test]
fn every_resource_matches_the_tree_listing() {
    let Some(tree) = std::env::var_os("LAZER_RESOURCES_TREE") else { return };
    let Some((dll, baseline)) = open() else { return };
    assert!(baseline, "the tree listing is pinned to {BASELINE}");
    let listing: serde_json::Value = serde_json::from_slice(&std::fs::read(tree).unwrap()).unwrap();
    let mut matched = 0;
    for entry in listing["tree"].as_array().unwrap() {
        let Some(path) = entry["path"].as_str().unwrap().strip_prefix("osu.Game.Resources/") else { continue };
        // Sources and licence files sit in the tree but are not embedded.
        if let Some(bytes) = dll.read(path).unwrap() {
            assert_eq!(git_blob_sha1(&bytes), entry["sha"].as_str().unwrap(), "{path}");
            matched += 1;
        }
    }
    // Localisation `.resx` files are compiled into `.resources` tables at
    // build time, so only they lack a byte-identical tree entry.
    let raw = dll.names().filter(|name| !name.ends_with(".resources")).count();
    assert_eq!(matched, raw, "every raw embedded resource has a tree entry");
}
