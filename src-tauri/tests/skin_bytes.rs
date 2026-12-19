//! Reproduce the wasm preview's skin path: byte-map probe instead of the
//! filesystem. Catches byte-handover bugs the dir-based tests can't see.

use std::collections::HashMap;

fn build_byte_map(skin_dir: &std::path::Path) -> HashMap<String, Vec<u8>> {
    let mut map = HashMap::new();
    let mut stack = vec![skin_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(_) => continue,
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_lowercase())
                .unwrap_or_default();
            if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "ini") {
                let rel = p
                    .strip_prefix(skin_dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if let Ok(bytes) = std::fs::read(&p) {
                    map.insert(rel, bytes);
                }
            }
        }
    }
    map
}

#[test]
fn byte_map_probe_resolves_local_skin() {
    // Machine-local skin: set MANIA_RENDERER_TEST_SKIN_DIR to a 4K skin whose
    // note files are numbered (LN body 4.png, tail 5.png) to run this check.
    let dir = match std::env::var("MANIA_RENDERER_TEST_SKIN_DIR") {
        Ok(d) => std::path::PathBuf::from(d),
        Err(_) => return,
    };
    if !dir.exists() {
        return;
    }
    let map = build_byte_map(&dir);
    assert!(!map.is_empty(), "byte map should collect the skin's images");

    let probe = |rel: &str| map.get(rel).cloned();
    let skin = osr_reply_loader::skin::load_with(&probe, 4);
    // What the wasm host actually ships: only the RESOLVED names ride the byte
    // map, plus skin.ini (the host injects it; without it the layout falls
    // back to defaults and the configured elements go missing).
    let mut shipped: HashMap<String, Vec<u8>> = skin
        .found
        .iter()
        .filter_map(|(_, name)| map.get(name.to_str().unwrap()).cloned().map(|b| (name.to_str().unwrap().to_string(), b)))
        .collect();
    shipped.insert(
        "skin.ini".to_string(),
        std::fs::read(dir.join("skin.ini")).unwrap_or_default(),
    );
    let probe2 = |rel: &str| shipped.get(rel).cloned();
    let skin2 = osr_reply_loader::skin::load_with(&probe2, 4);
    assert_eq!(
        skin2.found.len(),
        skin.found.len(),
        "shipped handover must resolve the same set ({} vs {})",
        skin2.found.len(),
        skin.found.len()
    );
    assert!(
        skin.found.len() >= 30,
        "byte-map probe should resolve most elements, got {}",
        skin.found.len()
    );
    // The troll-skin strip: LN body 4.png, transparent tail 5.png, hint.
    assert!(skin
        .found
        .iter()
        .any(|(k, p)| *k == osr_reply_loader::skin::ElementKind::NoteBody { column: 0 }
            && p.to_str().unwrap().ends_with("4.png")));
    assert!(skin
        .found
        .iter()
        .any(|(k, p)| *k == osr_reply_loader::skin::ElementKind::StageHint
            && p.to_str().unwrap().ends_with("mania-stage-hint.png")));
}
