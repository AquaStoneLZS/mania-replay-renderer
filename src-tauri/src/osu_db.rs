//! osu!.db reader — stable's beatmap database (`osu!.db` next to osu!.exe).
//! Maps a beatmap MD5 to its `.osu` path relative to the Songs directory,
//! so a dropped `.osr` can find its chart without hashing the whole Songs
//! library.
//!
//! Field order per the osu! wiki "Legacy database file structure"
//! (github.com/ppy/osu/wiki); scalar/string primitives shared with the
//! .osr parser ([`crate::osr`]). Fields this app doesn't need are skipped
//! in order; the entries' MD5 → filename → mode are kept.

use crate::osr::{read_f32, read_f64, read_i16, read_i32, read_i64, read_osu_string, read_u8};
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct BeatmapEntry {
    pub md5: String,
    /// Online beatmap set ID (osu 官方 wiki). Zero for local-only sets.
    pub set_id: u32,
    /// Bare `.osu` file name (osu!.db keeps the set folder separately).
    pub filename: String,
    /// Set folder name relative to Songs (e.g. "2611891 Artist - Title");
    /// empty when the .osu sits directly in Songs.
    pub folder_name: String,
    /// 3 = osu!mania.
    pub mode: u8,
    /// Signed local beatmap offset in chart milliseconds (osu 官方 wiki).
    pub local_offset_ms: i16,
    /// Song-select fields: metadata + difficulty stats
    /// straight from the db (stable's own values, no re-computation).
    pub artist: String,
    pub title: String,
    /// Original-script artist/title (may be empty); search matches them too.
    pub artist_unicode: String,
    pub title_unicode: String,
    pub creator: String,
    pub version: String,
    /// CircleSize — for mania this IS the key count.
    pub cs: f32,
    pub ar: f32,
    pub od: f32,
    pub hp: f32,
    /// Object census as recorded by stable.
    pub hitcircles: i16,
    pub sliders: i16,
    pub spinners: i16,
    /// Drain seconds / total milliseconds.
    pub drain_time: i32,
    pub total_time: i32,
    /// First uninherited timing point's BPM (same convention as the
    /// preview's meta BPM).
    pub bpm: f32,
    /// Nomod star rating from the mania stars group (None when absent).
    pub stars: Option<f32>,
    /// The same group's DT and HT star ratings. HR/EZ do not change mania
    /// stars: their entries in the db repeat these values.
    pub stars_dt: Option<f32>,
    pub stars_ht: Option<f32>,
    /// "Last modification time" (Windows ticks). Song select's "Date Added"
    /// sort orders beatmaps by this field, ascending (stable 实机录像反推).
    pub modified: i64,
    /// Last played time (Windows ticks; 0 = never). Collapsed carousel
    /// panels are pink once played, orange before.
    pub last_played: i64,
    /// Ranked status byte (4 = ranked, 5 = approved).
    pub status: u8,
    /// The best recorded grade in the mania column, including unplayed.
    pub mania_grade: u8,
}

/// One star-rating group: `int count`, then `count` protobuf-style tagged
/// pairs — tag 0x08 + int32 mods + tag 0x0c + float32 stars (tag 0x0d +
/// double64 stars before version 20250107).
/// Returns the nomod, DT and HT star ratings when present.
fn read_stars(data: &[u8], pos: &mut usize, double_stars: bool) -> Result<[Option<f32>; 3], crate::osr::ParseError> {
    use crate::mods::bits::{DOUBLE_TIME, HALF_TIME};
    let count = read_i32(data, pos)?.max(0) as usize;
    let mut found = [None; 3];
    for _ in 0..count {
        let _tag_mods = read_u8(data, pos)?;
        let mods = read_i32(data, pos)?;
        let _tag_stars = read_u8(data, pos)?;
        let stars = if double_stars {
            read_f64(data, pos)? as f32
        } else {
            read_f32(data, pos)?
        };
        if let Some(i) = [0, DOUBLE_TIME, HALF_TIME].iter().position(|&m| m == mods as u32) {
            found[i] = Some(stars);
        }
    }
    Ok(found)
}

/// Parse an `osu!.db` file into its beatmap entries (order preserved).
pub fn read(data: &[u8]) -> Result<Vec<BeatmapEntry>, crate::osr::ParseError> {
    let mut pos = 0usize;
    let version = read_i32(data, &mut pos)?;
    let _folder_count = read_i32(data, &mut pos)?;
    let _account_unlocked = read_u8(data, &mut pos)?; // bool
    let _unlocked_at = read_i64(data, &mut pos)?; // DateTime ticks
    let _player_name = read_osu_string(data, &mut pos)?;
    let count = read_i32(data, &mut pos)?;

    // Star ratings moved from Double to Float in version 20250107.
    let double_stars = version < 20250107;

    // Capacity sanity: a corrupt count must not reserve gigabytes upfront.
    let mut entries = Vec::with_capacity(count.clamp(0, 1_000_000) as usize);
    for _ in 0..count {
        let artist = read_osu_string(data, &mut pos)?;
        let artist_unicode = read_osu_string(data, &mut pos)?;
        let title = read_osu_string(data, &mut pos)?;
        let title_unicode = read_osu_string(data, &mut pos)?;
        let creator = read_osu_string(data, &mut pos)?;
        let difficulty = read_osu_string(data, &mut pos)?;
        let _audio_filename = read_osu_string(data, &mut pos)?;
        let md5 = read_osu_string(data, &mut pos)?;
        let filename = read_osu_string(data, &mut pos)?;
        let status = read_u8(data, &mut pos)?;
        let hitcircles = read_i16(data, &mut pos)?;
        let sliders = read_i16(data, &mut pos)?;
        let spinners = read_i16(data, &mut pos)?;
        let modified = read_i64(data, &mut pos)?;
        let ar = read_f32(data, &mut pos)?;
        let cs = read_f32(data, &mut pos)?;
        let hp = read_f32(data, &mut pos)?;
        let od = read_f32(data, &mut pos)?;
        let _slider_velocity = read_f64(data, &mut pos)?;
        read_stars(data, &mut pos, double_stars)?; // osu!standard
        read_stars(data, &mut pos, double_stars)?; // taiko
        read_stars(data, &mut pos, double_stars)?; // catch
        let [stars, stars_dt, stars_ht] = read_stars(data, &mut pos, double_stars)?; // mania
        let drain_time = read_i32(data, &mut pos)?; // seconds
        let total_time = read_i32(data, &mut pos)?; // milliseconds
        let _preview_time = read_i32(data, &mut pos)?;
        // timing points: count × (double beat_length_ms, double offset, bool
        // uninherited). The db stores MILLISECONDS PER BEAT (NOT BPM —
        // e.g. a db value of 419.58 ↔ 60000/419.58 ≈ 143 BPM). The first
        // uninherited point feeds the display BPM (same convention as the
        // preview meta).
        let mut bpm = 0.0f32;
        let timing_count = read_i32(data, &mut pos)?;
        for _ in 0..timing_count {
            let beat_length_ms = read_f64(data, &mut pos)?;
            let _offset = read_f64(data, &mut pos)?;
            let uninherited = read_u8(data, &mut pos)?;
            if uninherited != 0 && bpm == 0.0 && beat_length_ms > 0.0 {
                bpm = (60_000.0 / beat_length_ms) as f32;
            }
        }
        let _difficulty_id = read_i32(data, &mut pos)?;
        let set_id = u32::try_from(read_i32(data, &mut pos)?).unwrap_or_default();
        let _thread_id = read_i32(data, &mut pos)?;
        let _grade_standard = read_u8(data, &mut pos)?;
        let _grade_taiko = read_u8(data, &mut pos)?;
        let _grade_ctb = read_u8(data, &mut pos)?;
        let mania_grade = read_u8(data, &mut pos)?;
        let local_offset_ms = read_i16(data, &mut pos)?;
        let _stack_leniency = read_f32(data, &mut pos)?;
        let mode = read_u8(data, &mut pos)?;
        let _source = read_osu_string(data, &mut pos)?;
        let _tags = read_osu_string(data, &mut pos)?;
        let _online_offset = read_i16(data, &mut pos)?;
        let _title_font = read_osu_string(data, &mut pos)?;
        let _unplayed = read_u8(data, &mut pos)?; // bool
        let last_played = read_i64(data, &mut pos)?;
        let _is_osz2 = read_u8(data, &mut pos)?; // bool
        let folder_name_clone = read_osu_string(data, &mut pos)?;
        let _last_checked_against_repo = read_i64(data, &mut pos)?;
        let _ignore_hitsound_samples = read_u8(data, &mut pos)?; // bool
        let _ignore_skin = read_u8(data, &mut pos)?; // bool
        let _disable_storyboard = read_u8(data, &mut pos)?; // bool
        let _disable_video = read_u8(data, &mut pos)?; // bool
        let _visual_override = read_u8(data, &mut pos)?; // bool
        if version < 20140609 {
            let _unknown_short = read_i16(data, &mut pos)?;
        }
        let _unknown_last_modified = read_i32(data, &mut pos)?;
        let _mania_scroll_speed = read_u8(data, &mut pos)?;

        entries.push(BeatmapEntry {
            md5,
            set_id,
            filename,
            folder_name: folder_name_clone,
            mode,
            local_offset_ms,
            artist,
            title,
            artist_unicode,
            title_unicode,
            creator,
            version: difficulty,
            cs,
            ar,
            od,
            hp,
            hitcircles,
            sliders,
            spinners,
            drain_time,
            total_time,
            bpm,
            stars,
            stars_dt,
            stars_ht,
            modified,
            last_played,
            status,
            mania_grade,
        });
    }
    Ok(entries)
}

/// Convenience: read the database from `osu!.db` at `osu_root`.
pub fn read_file(osu_root: &Path) -> Result<Vec<BeatmapEntry>, String> {
    let bytes = std::fs::read(osu_root.join("osu!.db"))
        .map_err(|e| format!("cannot read osu!.db: {e}"))?;
    read(&bytes).map_err(|e| format!("osu!.db parse error: {e}"))
}

/// An unreadable osu!.db (missing, corrupt, wrong folder) means "no stable
/// library", not a hard failure: chart lookup then continues with the
/// imported packs and the lazer library.
pub fn or_no_stable<T: Default>(result: Result<T, String>) -> T {
    result.unwrap_or_else(|e| {
        eprintln!("warning: continuing without a stable library: {e}");
        T::default()
    })
}

/// Find the entry whose MD5 matches (case-insensitive), if present.
pub fn find<'a>(entries: &'a [BeatmapEntry], md5: &str) -> Option<&'a BeatmapEntry> {
    entries.iter().find(|e| e.md5.eq_ignore_ascii_case(md5))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_osu_db_degrades_to_no_stable_library() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../temp")
            .join(format!("osu-db-degrade-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Missing file.
        assert!(read_file(&dir).is_err());
        assert!(or_no_stable(read_file(&dir)).is_empty());
        // Corrupt file.
        std::fs::write(dir.join("osu!.db"), b"not a database").unwrap();
        assert!(read_file(&dir).is_err());
        assert!(or_no_stable(read_file(&dir)).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    // Real-data check (dev machine): OSU_ROOT=<osu! install> cargo test
    // osu_db -- --ignored. Validates the extended song-select fields
    // against stable's own database (drain seconds, keys, NM stars).
    #[test]
    #[ignore = "real-data check: set OSU_ROOT to an osu! install and run with --ignored"]
    fn parses_real_osu_db() {
        let Some(root) = std::env::var_os("OSU_ROOT") else {
            eprintln!("OSU_ROOT not set — skipped");
            return;
        };
        let entries = read_file(Path::new(&root)).expect("osu!.db parse");
        assert!(!entries.is_empty(), "no beatmaps in osu!.db");
        let mania: Vec<&BeatmapEntry> = entries.iter().filter(|e| e.mode == 3).collect();
        eprintln!("total={} mania={}", entries.len(), mania.len());
        // Every mania entry must carry a sane key count and BPM (the db's
        // ms/beat → BPM conversion must land in a musical range).
        for e in mania.iter().take(200) {
            assert!(e.cs >= 1.0 && e.cs <= 18.0, "keys out of range: {}", e.cs);
            assert!(
                e.bpm >= 20.0 && e.bpm <= 1000.0,
                "bpm out of musical range: {}",
                e.bpm
            );
            if let Some(stars) = e.stars {
                assert!(stars > 0.0 && stars < 40.0, "stars out of range: {stars}");
                // Placeholder charts (a few notes) rate about 0 at any speed.
                if stars > 1.0 {
                    let (dt, ht) = (e.stars_dt.expect("DT stars"), e.stars_ht.expect("HT stars"));
                    assert!(dt > stars && stars > ht, "DT > nomod > HT: {}", e.version);
                }
            }
        }
        let sample = mania.first().unwrap();
        eprintln!(
            "sample: {} - {} [{}] keys={} stars={:?} drain={}s bpm={}",
            sample.artist, sample.title, sample.version, sample.cs, sample.stars, sample.drain_time, sample.bpm
        );
    }
}
