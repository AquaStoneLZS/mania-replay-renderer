//! Skin texture lookup — port of YAVSRG prelude
//! `Skins/Conversions/osu!/TextureSearchResult.fs` + `OsuSkinFileSystem.fs`
//! (F#, MIT): `@2x.png` before `.png`, requested name before fallback name,
//! keys normalised to lowercase forward-slash paths. `.jpg` is probed after
//! `.png` (stable also accepts jpg; extension beyond prelude).
//! TIFF filenames are tried after the legacy names.

/// Probes one candidate file name relative to the skin root. Native hosts
/// back this with the filesystem, the wasm preview with a byte map.
pub type Probe<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// Port of `OsuSkinFileSystem.NormaliseKey`.
pub fn normalise_key(name: &str) -> String {
    name.to_lowercase().replace("\\\\", "\\").replace('\\', "/")
}

/// Try one element name using the legacy PNG/JPEG order, then TIFF.
/// Returns the found relative name, else the names that were tried.
fn try_name(probe: Probe, key: &str) -> Result<String, Vec<String>> {
    // stable strips an embedded "@2x" from the component name before
    // probing (`ScorePrefix: score@2x` finds score-0@2x.png) — lazer
    // LegacySkin.GetTexture does the same "to match stable behaviour".
    let key = key.replace("@2x", "");
    let mut tried = Vec::new();
    for candidate in [
        format!("{key}@2x.png"),
        format!("{key}.png"),
        format!("{key}.jpg"),
        format!("{key}@2x.tif"),
        format!("{key}@2x.tiff"),
        format!("{key}.tif"),
        format!("{key}.tiff"),
    ] {
        if probe(&candidate).is_some() {
            return Ok(candidate);
        }
        tried.push(candidate);
    }
    Err(tried)
}

/// Search a skin texture: requested name first, then the fallback name
/// (prelude `SearchForTexture(name, fallback)`). `Err` carries every file
/// name that was tried (for the missing-element report). The result is the
/// found file's name RELATIVE to the skin root — that name is the byte
/// source's key (and carries the @2x marker for size folding).
pub fn search_texture(
    probe: Probe,
    name: &str,
    fallback: Option<&str>,
) -> Result<String, Vec<String>> {
    let name = normalise_key(name);
    let mut tried = Vec::new();
    let mut try_one = |key: &str, tried: &mut Vec<String>| -> Option<String> {
        match try_name(probe, key) {
            Ok(p) => Some(p),
            Err(mut t) => {
                tried.append(&mut t);
                None
            }
        }
    };
    if let Some(p) = try_one(&name, &mut tried) {
        return Ok(p);
    }
    if let Some(fallback) = fallback {
        let fallback = normalise_key(fallback);
        if fallback != name {
            if let Some(p) = try_one(&fallback, &mut tried) {
                return Ok(p);
            }
        }
    }
    Err(tried)
}

/// One resolved element: a single texture or a frame sequence.
#[derive(Debug)]
pub enum ElementSource {
    Single(String),
    Frames(Vec<String>),
}

/// Probe one animation frame `{key}-{i}` with the same extension/@2x order
/// as `try_name` (per-frame HD: `name-0@2x.png`).
fn try_frame(probe: Probe, key: &str, i: usize) -> Result<String, Vec<String>> {
    try_name(probe, &format!("{key}-{i}"))
}

/// Search one element as either a frame sequence or a static texture
/// (stable's animation naming, lazer LegacySkinExtensions.GetTextures
/// parity): `{name}-0`, `{name}-1`, … enumerated until the first miss;
/// ≥2 frames is an animation, exactly one frame stands in as the static
/// image (that frame — not the base name), zero frames falls through to the
/// plain single-texture search. The fallback name is static-only: neither
/// stable nor lazer enumerate a fallback's frames. `Err` carries every
/// probed candidate (frames + static + fallback) for the missing report.
pub fn search_element(
    probe: Probe,
    name: &str,
    fallback: Option<&str>,
) -> Result<ElementSource, Vec<String>> {
    let name = normalise_key(name);
    let mut tried = Vec::new();
    match try_frame(probe, &name, 0) {
        Ok(first) => {
            let mut frames = vec![first];
            let mut i = 1;
            while let Ok(next) = try_frame(probe, &name, i) {
                frames.push(next);
                i += 1;
            }
            return Ok(if frames.len() >= 2 {
                ElementSource::Frames(frames)
            } else {
                ElementSource::Single(frames.pop().unwrap())
            });
        }
        Err(mut frame_tried) => tried.append(&mut frame_tried),
    }
    match search_texture(probe, &name, fallback) {
        Ok(p) => Ok(ElementSource::Single(p)),
        Err(mut t) => {
            tried.append(&mut t);
            Err(tried)
        }
    }
}
