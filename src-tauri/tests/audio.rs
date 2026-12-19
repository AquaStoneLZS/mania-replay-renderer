//! Song decoding acceptance. Songs decode on demand from their packets
//! (the preview's wasm build and the export share the code): the committed
//! fixtures must decode to sane, non-silent PCM, and reads in any order
//! must return the samples of one decode from the start. `song_corpus`
//! repeats that comparison on a folder of real songs.

use osr_reply_loader::audio::{song::SongAudio, tempo::Tempo};

const MP3: &str = "tests/fixtures/audio/sine-440.mp3";
const OGG: &str = "tests/fixtures/audio/sine-440.ogg";

fn open(path: &str) -> SongAudio {
    SongAudio::open(std::fs::read(path).unwrap(), None).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// One decode from the start, as stereo frames: as the pre-on-demand
/// decoder gave them (failed packets dropped), as `SongAudio` lays them
/// out (each packet at its container length), and how many packets failed.
fn decode_whole(bytes: Vec<u8>) -> (Vec<[f32; 2]>, Vec<[f32; 2]>, usize) {
    use symphonia::core::{
        audio::SampleBuffer, codecs::CODEC_TYPE_NULL, errors::Error, formats::FormatOptions,
        io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
    };
    let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
    let options = FormatOptions { enable_gapless: true, ..Default::default() };
    let mut format = symphonia::default::get_probe()
        .format(&Hint::new(), mss, &options, &MetadataOptions::default())
        .unwrap()
        .format;
    let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).unwrap().clone();
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &Default::default()).unwrap();
    let (mut frames, mut padded, mut failed) = (Vec::new(), Vec::new(), 0);
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => panic!("packet: {e}"),
        };
        if packet.track_id() != track.id {
            continue;
        }
        let target = padded.len() + packet.dur as usize;
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                let channels = spec.channels.count();
                let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                buf.copy_interleaved_ref(decoded);
                let stereo: Vec<_> = buf.samples().chunks_exact(channels).map(|f| [f[0], f[usize::from(channels > 1)]]).collect();
                padded.extend(stereo.iter().take(packet.dur as usize));
                frames.extend(stereo);
            }
            Err(_) => failed += 1,
        }
        padded.resize(target, [0.0; 2]);
    }
    (frames, padded, failed)
}

/// Frames where reads in a seeking order differ from `whole`: one pass
/// front to back, then blocks at scattered positions, each followed by a
/// short step back.
fn mismatches(song: &SongAudio, whole: &[[f32; 2]], seeks: usize, seed: u64) -> usize {
    let mut bad = (0..song.frames).filter(|&f| song.stereo_at(f) != whole[f]).count();
    let mut state = seed | 1;
    for _ in 0..seeks {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        let at = (state >> 33) as usize % song.frames;
        for start in [at, at.saturating_sub(3000)] {
            let end = (start + 2048).min(song.frames);
            bad += (start..end).filter(|&f| song.stereo_at(f) != whole[f]).count();
        }
    }
    bad
}

#[test]
fn decodes_mp3_and_ogg_to_pcm() {
    for path in [MP3, OGG] {
        let pcm = open(path);
        assert_eq!(pcm.channels, 1, "{path}");
        assert_eq!(pcm.sample_rate, 44100, "{path}");
        // 0.5 s at 44.1 kHz = 22050 frames; mp3 encoder delay/padding may
        // shave/add a frame or two of granularity — 10% tolerance.
        let drift = (pcm.frames as f32 - 22050.0).abs() / 22050.0;
        assert!(drift < 0.10, "{path}: {} frames vs 22050", pcm.frames);
        // A 440 Hz sine is clearly not silence.
        let rms = ((0..pcm.frames).map(|f| pcm.stereo_at(f)[0].powi(2)).sum::<f32>() / pcm.frames as f32).sqrt();
        assert!(rms > 0.01, "{path}: rms {rms}");
    }
}

#[test]
fn rejects_garbage() {
    assert!(SongAudio::open(b"definitely not audio".to_vec(), None).is_err());
}

#[test]
fn refuses_songs_over_the_limit() {
    let bytes = std::fs::read(MP3).unwrap();
    let error = SongAudio::open(bytes.clone(), Some(0)).err().unwrap();
    assert_eq!(error, "audio longer than 0 minutes");
    assert!(SongAudio::open(bytes, Some(1)).is_ok());
}

#[test]
fn seeks_read_what_one_decode_from_the_start_reads() {
    for path in [MP3, OGG] {
        let (whole, padded, failed) = decode_whole(std::fs::read(path).unwrap());
        assert_eq!(failed, 0, "{path}");
        assert_eq!(padded, whole, "{path}");
        let song = open(path);
        assert_eq!(song.frames, whole.len(), "{path}");
        assert_eq!(mismatches(&song, &whole, 200, 7), 0, "{path}");
    }
}

/// A leading ID3v2 tag, even an empty one declaring size 0 that symphonia's
/// tag reader fails on, is skipped: the song reads as without it.
#[test]
fn skips_leading_id3v2_tags() {
    let plain = std::fs::read(MP3).unwrap();
    let reference = open(MP3);
    let mut tagged = b"ID3\x03\0\0\0\0\0\0".to_vec();
    tagged.extend_from_slice(b"ID3\x04\0\0\0\0\0\x05TXXX\0");
    tagged.extend_from_slice(&plain);
    let song = SongAudio::open(tagged, None).unwrap();
    assert_eq!(song.frames, reference.frames);
    assert!((0..song.frames).all(|f| song.stereo_at(f) == reference.stereo_at(f)));
}

#[test]
fn tempo_starts_at_the_seek_sample_and_keeps_pitch() {
    let audio = open(OGG);
    let start = 827;
    for rate in [0.75, 1.0, 1.5] {
        let mut tempo = Tempo::new(&audio, start, rate);
        assert_eq!(tempo.sample(&audio), Some(audio.stereo_at(start)));
        let samples: Vec<_> = std::iter::from_fn(|| tempo.sample(&audio)).collect();
        assert_eq!(samples.len() + 1, ((audio.frames - start) as f64 / rate).round() as usize);
        let crossings = samples[1000..11_000].windows(2)
            .filter(|pair| pair[0][0] < 0.0 && pair[1][0] >= 0.0)
            .count() as f64;
        let expected = 440.0 * 9999.0 / f64::from(audio.sample_rate);
        assert!((crossings - expected).abs() < 2.0, "{rate}×: {crossings} vs {expected}");
    }
}

/// `SONG_CORPUS=<folder or list file> cargo test --test audio -- --ignored song_corpus`:
/// every `SONG_CORPUS_STRIDE`-th mp3/ogg under the folder (default 1) must
/// read, in seeking order, exactly what one decode from the start gives
/// (each packet at its container length). Files where that layout differs
/// from the old decoder's (packets that fail or decode to another length),
/// files that do not open, and files only `SongAudio` opens (by skipping
/// a malformed ID3v2 tag the reference decode fails on) are listed.
#[test]
#[ignore]
fn song_corpus() {
    let Ok(root) = std::env::var("SONG_CORPUS") else {
        eprintln!("SONG_CORPUS not set; skipped");
        return;
    };
    let stride: usize = std::env::var("SONG_CORPUS_STRIDE").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    let mut files = Vec::new();
    // A folder, or a file listing one song path per line.
    let mut dirs = vec![std::path::PathBuf::from(&root)];
    if dirs[0].is_file() {
        files.extend(std::fs::read_to_string(&root).unwrap().lines().map(std::path::PathBuf::from));
        dirs.clear();
    }
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("mp3") || e.eq_ignore_ascii_case("ogg"))
            {
                files.push(path);
            }
        }
    }
    files.sort();
    let (mut compared, mut unreadable, mut changed, mut failures) = (0, Vec::new(), Vec::new(), Vec::new());
    let mut tag_skipped = Vec::new();
    for (index, path) in files.iter().enumerate().filter(|(i, _)| i % stride == 0) {
        eprintln!("[{index}/{}] {}", files.len(), path.display());
        let bytes = std::fs::read(path).unwrap();
        let song = match SongAudio::open(bytes.clone(), None) {
            Ok(song) => song,
            Err(e) => {
                let old = std::panic::catch_unwind(|| decode_whole(bytes).0.len()).ok().filter(|&n| n > 0);
                unreadable.push(format!("{}: {e} (old decoder: {old:?} frames)", path.display()));
                continue;
            }
        };
        let Ok((whole, padded, failed)) = std::panic::catch_unwind(|| decode_whole(bytes)) else {
            tag_skipped.push(format!("{}: {} frames", path.display(), song.frames));
            continue;
        };
        if padded != whole {
            changed.push(format!("{}: {failed} failed packets, {} → {} frames", path.display(), whole.len(), padded.len()));
        }
        compared += 1;
        if padded.len() != song.frames {
            failures.push(format!("{}: {} frames, one decode gives {}", path.display(), song.frames, padded.len()));
            continue;
        }
        let bad = mismatches(&song, &padded, 40, index as u64);
        if bad > 0 {
            failures.push(format!("{}: {bad} frames differ", path.display()));
        }
    }
    eprintln!(
        "compared {compared}, unreadable {}, layout changed {}, opened by skipping a tag {}",
        unreadable.len(), changed.len(), tag_skipped.len(),
    );
    for line in unreadable.iter().chain(&changed).chain(&tag_skipped) {
        eprintln!("  {line}");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
