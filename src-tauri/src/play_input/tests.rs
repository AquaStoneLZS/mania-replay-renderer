use super::*;
use std::fs;

fn fixture(extension: &str) -> PathBuf {
    fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.extension().is_some_and(|ext| ext == extension)
                && path
                    .file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .contains("DONUT HOLE")
        })
        .unwrap()
}

fn scratch_chart(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../temp");
    fs::create_dir_all(&dir).unwrap();
    dir.join(format!("play-input-{name}-{}.osu", std::process::id()))
}

#[test]
fn replay_and_auto_share_the_matching_chart_and_sidecars() {
    let (bytes, replay) = read_replay(&fixture("osr")).unwrap();
    assert_eq!(bytes, fs::read(fixture("osr")).unwrap());
    let path = fixture("osu");
    let input = PlayInput::load(&path, None, Play::Replay(&replay)).unwrap();
    let auto = PlayInput::load(&path, None, Play::Auto(1.25)).unwrap();
    assert_eq!(input.md5, replay.beatmap_md5);
    assert_eq!(input.md5, auto.md5);
    assert_eq!(input.rate, replay.rate());
    assert_eq!(auto.rate, 1.25);
    assert_eq!(auto.date_text(Some("fixed")), "fixed");
    assert_eq!(input.date_text(Some("fixed")), replay_date_text(&replay));
    assert_eq!(input.text(), auto.text());
    assert_eq!((input.keys, auto.keys), (4, 4));
    assert_eq!(input.chart.mode, 3);
    assert_eq!(input.resources, auto.resources);
    assert_eq!(input.resources.preview_time_ms, 66293);
    assert_eq!(
        input.resources.audio_path,
        Some(path.with_file_name("audio.mp3"))
    );

    let audio = path.with_file_name("stored-track");
    let files = SetFiles::Stored(vec![("AUDIO.MP3".into(), audio.clone())]);
    let stored = PlayInput::load(&path, Some(files.clone()), Play::Replay(&replay)).unwrap();
    assert_eq!(stored.files, files);
    assert_eq!(stored.resources.audio_path, Some(audio));
    assert!(stored.resources.background.is_none());

    let other = path.with_file_name("Camellia - Backbeat Maniac (Evening) [Rewind VIP].osu");
    assert_eq!(
        PlayInput::load(&other, None, Play::Replay(&replay))
            .err()
            .unwrap(),
        "beatmap contents do not match the replay"
    );
}

#[test]
fn chart_identity_includes_bom_and_line_endings_but_text_omits_bom() {
    let path = scratch_chart("encoding");
    let mut hashes = std::collections::HashSet::new();
    for newline in ["\n", "\r\n"] {
        let text = ["[General]", "Mode: 3", "[Difficulty]", "CircleSize:4"].join(newline);
        for prefix in ["", "\u{feff}"] {
            let raw = format!("{prefix}{text}");
            fs::write(&path, &raw).unwrap();
            let auto = PlayInput::load(&path, None, Play::Auto(1.0)).unwrap();
            assert_eq!(auto.text(), text);
            assert_eq!(auto.md5, crate::shell::import::md5_hex(raw.as_bytes()));
            assert!(hashes.insert(auto.md5.clone()));
        }
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn invalid_chart_data_mode_and_key_count_fail_before_asset_loading() {
    let path = scratch_chart("validation");
    let error = |bytes: &[u8]| {
        fs::write(&path, bytes).unwrap();
        PlayInput::load(&path, None, Play::Auto(1.0)).err().unwrap()
    };
    assert!(error(b"\xff").starts_with("chart parse failed:"));
    assert!(error(b"[General]\nMode: 3\n[HitObjects]\nbroken").starts_with("chart parse failed:"));
    assert_eq!(
        error(b"[General]\nMode: 0"),
        "the beatmap is not an osu!mania chart"
    );
    let chart = |cs: &str| format!("[General]\nMode: 3\n[Difficulty]\nCircleSize:{cs}");
    for cs in ["0", "-1", "NaN"] {
        assert_eq!(
            error(chart(cs).as_bytes()),
            "chart parse failed: circle size decodes to 0 keys"
        );
    }
    assert_eq!(
        error(chart("16.5").as_bytes()),
        "unsupported key count: 17K (at most 16K)"
    );
    fs::write(&path, chart("16.49")).unwrap();
    assert_eq!(
        PlayInput::load(&path, None, Play::Auto(1.0)).unwrap().keys,
        16
    );
    fs::remove_file(&path).unwrap();
    assert!(
        PlayInput::load(&path, None, Play::Auto(1.0))
            .err()
            .unwrap()
            .starts_with("cannot read chart")
    );
}

#[test]
fn replay_validation_normalizes_md5_and_requires_mania_input_frames() {
    let (_, mut replay) = read_replay(&fixture("osr")).unwrap();
    let parse = |r: &crate::osr::Replay| parse_replay(&r.write().unwrap());
    let hash = replay.beatmap_md5.clone();
    replay.beatmap_md5.make_ascii_uppercase();
    assert_eq!(parse(&replay).unwrap().beatmap_md5, hash);
    replay.mode = 0;
    assert_eq!(
        parse(&replay).unwrap_err(),
        "the replay is not an osu!mania replay"
    );
    replay.mode = 3;
    replay.beatmap_md5 = "g".repeat(32);
    assert_eq!(parse(&replay).unwrap_err(), "invalid replay beatmap MD5");
    replay.beatmap_md5 = hash;
    replay.frames.retain(|frame| frame.delta_ms == -12345);
    assert_eq!(replay.frames.len(), 1);
    assert_eq!(
        parse(&replay).unwrap_err(),
        "the replay has no input frames"
    );
}

#[test]
fn replay_column_order_must_be_restorable_for_the_matched_chart() {
    let (_, mut replay) = read_replay(&fixture("osr")).unwrap();
    let path = fixture("osu");
    replay.mods |= crate::mods::bits::RANDOM;
    assert!(PlayInput::load(&path, None, Play::Replay(&replay)).is_ok());
    replay.frames.retain(|frame| frame.delta_ms != -12345);
    assert_eq!(
        PlayInput::load(&path, None, Play::Replay(&replay))
            .err()
            .unwrap(),
        "Random (RD) replay cannot be restored: it has no random seed"
    );
}

#[test]
fn export_rejects_replays_without_input_before_chart_lookup() {
    let mut replay = read_replay(&fixture("osr")).unwrap().1;
    replay.frames.retain(|frame| frame.delta_ms == -12345);
    let path = scratch_chart("no-frames").with_extension("osr");
    fs::write(&path, replay.write().unwrap()).unwrap();
    let source = crate::export::Source::Replay {
        osr: path.clone(),
        chart: Some(path.with_extension("osu")),
    };
    let result = crate::export::open(
        &source,
        None,
        &[],
        "v1",
        &Default::default(),
        &Default::default(),
    );
    fs::remove_file(path).unwrap();
    assert_eq!(result.err().unwrap(), "the replay has no input frames");
}

#[test]
fn damaged_frame_blob_is_not_a_missing_chart() {
    let bytes = fs::read(fixture("osr")).unwrap();
    let truncated = &bytes[..bytes.len() - 100];
    assert!(Replay::parse_header(truncated).is_ok());
    assert!(
        parse_replay(truncated)
            .unwrap_err()
            .starts_with("replay parse failed:")
    );
}
