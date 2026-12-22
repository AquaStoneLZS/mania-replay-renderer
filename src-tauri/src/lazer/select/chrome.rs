//! Resolve the filter, footer, toolbar and logo from the local installation.

use super::{Assets, Library, Presented, ResourceDll, Settings, group_digits};
use crate::lazer_play::{
    replay_overlay::{ReplaySpec, replay_mods},
    select::chrome::{Chrome, Filter, Footer, Logo, SpectrumFrame, Toolbar, SPECTRUM_BINS, SPECTRUM_TICK},
    timing::ControlPoints,
};
use crate::osr::Replay;
use crate::songselect_data::{Profile, cover_png, output_px};
use std::path::Path;

#[allow(clippy::too_many_arguments)]
pub(super) fn resolve(
    library: &Library, beatmap: usize, presented: &Presented, dir: &Path, chart: &crate::osu::Beatmap,
    replay: Option<&Replay>, rate: f64, overlay: Option<&ReplaySpec>, settings: &Settings,
    tr: &impl Fn(&str, &str) -> String, assets: &mut Assets<'_>, dll: Option<&ResourceDll>, loader_ms: f64, profile: &Profile,
) -> (Chrome, Option<f64>) {
    let own = &library.beatmaps[beatmap];
    let song = |key, fallback| tr(&format!("osu.Game.Resources.Localisation.SongSelect:{key}"), fallback);
    let common = |key, fallback| tr(&format!("osu.Game.Resources.Localisation.Common:{key}"), fallback);
    let collections = |key, fallback| tr(&format!("osu.Game.Resources.Localisation.Collections:{key}"), fallback);
    let texture = |assets: &mut Assets<'_>, path: &str, scale| {
        assets.add(format!("res:{path}"), scale, || dll?.read(path).ok().flatten())
    };
    let icon = |assets: &mut Assets<'_>, name: &str| texture(assets, &format!("Textures/Icons/{name}.png"), 2.0);
    // Lazer source: osu.Game/Screens/Select/FilterControl.cs (SortMode and
    // GroupMode), Filter/GroupMode.cs, SongSelect.cs (MatchesCount) and
    // CollectionDropdown.cs.
    let count = presented.items.iter().filter(|i| matches!(i, super::Item::Beatmap { .. })).count();
    let matches = song("matches_count", "{0:#,0} match|{0:#,0} matches");
    let matches = matches.split('|').nth(if count == 1 { 0 } else { 1 }).unwrap_or(&matches);
    let matches = matches.replace("{0:#,0}", &group_digits(count)).replace("{0}", &group_digits(count));
    let filter = Filter {
        search: tr("osu.Game.Resources.Localisation.Web.Common:input.search", "Search"),
        matches,
        show_converts: tr("osu.Game.Resources.Localisation.UserInterface:show_converts", "Show converts"),
        converts_enabled: settings.select.show_converted_beatmaps,
        stars: tr("osu.Game.Resources.Localisation.Web.Beatmapsets:show.stats.stars", "Stars"),
        minimum: settings.select.display_stars_minimum,
        maximum: settings.select.display_stars_maximum,
        sort: [song("sort", "Sort"), match settings.select.sorting_mode.as_str() {
            "Difficulty" => song("difficulty", "Difficulty"),
            "Artist" => song("artist", "Artist"),
            "Author" => song("author", "Author"),
            "BPM" => song("bpm", "BPM"),
            "Length" => song("length", "Length"),
            _ => song("title", "Title"),
        }],
        group: [song("group", "Group"), {
            // `GroupMode.GetLocalisableDescription()`; the mania variant's
            // description is the ruleset's `VariantDescription`.
            use crate::lazer::carousel::GroupMode as Mode;
            match Mode::parse(&settings.select.group_mode).unwrap_or(Mode::None) {
                Mode::None => song("none", "None"),
                Mode::Artist => song("artist", "Artist"),
                Mode::Author => song("author", "Author"),
                Mode::Bpm => song("bpm", "BPM"),
                Mode::Collections => song("collections", "Collections"),
                Mode::DateAdded => song("date_added", "Date Added"),
                Mode::DateRanked => song("date_ranked", "Date Ranked"),
                Mode::Difficulty => song("difficulty", "Difficulty"),
                Mode::Favourites => song("favourites", "Favourites"),
                Mode::LastPlayed => song("last_played", "Last Played"),
                Mode::Length => song("length", "Length"),
                Mode::MyMaps => song("my_maps", "My Maps"),
                Mode::RankAchieved => song("rank_achieved", "Rank Achieved"),
                Mode::RankedStatus => song("ranked_status", "Ranked Status"),
                Mode::Source => song("source", "Source"),
                Mode::Title => song("title", "Title"),
                Mode::Variant => tr("osu.Game.Resources.Localisation.Mania.ManiaRuleset:variant_description", "Keys"),
            }
        }],
        collection: [collections("collection", "Collection"), collections("all_beatmaps", "All beatmaps")],
    };

    // Lazer source: osu.Game/Screens/Select/FooterButtonMods.cs and
    // osu.Game.Rulesets.Mania/Scoring/ManiaScoreMultiplierCalculator.cs.
    let mods = replay.map(|r| replay_mods(r.mods, r.osu_version, r.score_info_json.as_deref())).unwrap_or_default();
    let multiplier: f64 = mods.iter().map(|m| mania_multiplier(m.acronym, rate)).product();
    let rounded = (multiplier * 1_000_000.0).round_ties_even() / 10_000.0;
    let formatted_multiplier = if multiplier > 1.0 { rounded.ceil() } else { rounded.floor() } / 100.0;
    let footer = Footer {
        back: common("back", "Back"),
        labels: [song("mods", "Mods"), song("random", "Random"), song("options", "Options")],
        multiplier,
        multiplier_text: format!("{formatted_multiplier:.2}x"),
        mods: overlay.map(|r| r.mods.clone()).unwrap_or_default(),
        mod_background: overlay.and_then(|r| r.mod_background),
        mod_extender: overlay.and_then(|r| r.mod_extender),
    };

    // Lazer source: osu.Game/Overlays/Toolbar/Toolbar.cs,
    // ToolbarUserButton.cs, ToolbarClock.cs and osu.Game/Graphics/OsuIcon.cs.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let seconds = now.as_secs();
    let ticks = 621_355_968_000_000_000 + seconds as i64 * 10_000_000;
    let [_, _, _, hours, minutes] = crate::lazer::localisation::local_time(ticks).unwrap_or_default();
    let avatar_px = output_px((64, 64));
    let avatar = profile.avatar.as_deref().and_then(|path| {
        assets.add(format!("profile-avatar:{}", path.display()), 1.0, || cover_png(path, avatar_px))
    });
    let fallback = match replay {
        Some(replay) if avatar.is_some() => replay.player_name.as_str(),
        _ => "Guest",
    };
    let username = profile.name.as_deref().map(str::trim).filter(|name| !name.is_empty()).unwrap_or(fallback);
    let toolbar = Toolbar {
        left: ["settings", "home"].map(|name| icon(assets, name)),
        rulesets: ["RulesetOsu", "RulesetTaiko", "RulesetCatch", "RulesetMania"].map(|name| icon(assets, name)),
        right: ["news", "changelog-b", "wiki", "ranking", "beatmap", "chat", "global", "music", "notification"]
            .map(|name| icon(assets, name)),
        clock_mode: settings.select.toolbar_clock_mode.clone(),
        clock_start: hours * 3600 + minutes * 60 + (seconds % 60) as u32,
        clock_24h: settings.prefer_24_hour_time,
        runtime: tr("osu.Game.Resources.Localisation.Toolbar:time_running", "running"),
        username: username.into(),
        avatar,
        volume: settings.volume_music as f32,
    };

    let sound = library.sets[own.set].files.iter().find(|(name, _)| name.eq_ignore_ascii_case(&own.metadata.audio_file))
        .and_then(|(_, hash)| library.file_path(dir, hash))
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| match crate::audio::song::SongAudio::open(bytes, None) {
            Ok(audio) => Some(audio),
            Err(error) => {
                eprintln!("warning: lazer logo audio unreadable: {error}");
                None
            }
        });
    let (preview_ms, spectra) = sound.as_ref().map_or((None, Vec::new()), |song| {
        let length = song.frames as f64 * 1000.0 / f64::from(song.sample_rate);
        let preview = crate::intro::lazer_preview_point(own.metadata.preview_time, length);
        let read_rate = replay.and_then(Replay::rate_mod).map_or(1.0, |m| {
            if m.adjust_pitch || matches!(m.acronym, "NC" | "DC") { rate } else { 1.0 }
        });
        let frames = ((f64::from(crate::gpu::songselect_draw::c::CONFIRM_MS) / rate + loader_ms) / SPECTRUM_TICK).ceil() as usize;
        let spectra = (0..=frames).map(|i| {
            let position = preview + i as f64 * SPECTRUM_TICK * rate;
            let position = if position >= length && preview < length {
                preview + (position - preview) % (length - preview)
            } else {
                position
            };
            let start = position * f64::from(song.sample_rate) / 1000.0;
            spectrum_frame(song, start, read_rate)
        }).collect();
        (Some(preview), spectra)
    });
    let points = ControlPoints::from_chart(chart);
    let logo = Logo {
        texture: texture(assets, "Textures/Menu/logo.png", 2.0),
        spectra,
        kiai: points.effect.iter().map(|p| (p.time, p.kiai)).collect(),
    };
    (Chrome { filter, footer, toolbar, logo }, preview_ms)
}

fn mania_multiplier(acronym: &str, rate: f64) -> f64 {
    match acronym {
        "EZ" | "NF" | "DA" | "WU" | "WD" | "AS" => 0.5,
        "CS" | "HO" | "NR" | "1K" | "2K" | "3K" | "4K" | "5K" | "6K" | "7K" | "8K" | "9K" | "10K" => 0.9,
        "HT" | "DC" => {
            let adjustment = (rate * 10.0).trunc() / 10.0 - 1.0;
            if rate >= 1.0 { 1.0 + adjustment / 5.0 } else { 0.6 + adjustment }
        }
        _ => 1.0,
    }
}

/// Lazer source: osu.Framework/Audio/BassAmplitudeProcessor.cs and
/// Audio/Track/ChannelAmplitudes.cs. Approximate FFT512 / stereo peak
/// sampling from decoded PCM, once on the native side.
fn spectrum_frame(song: &impl crate::audio::Pcm, start: f64, step: f64) -> SpectrumFrame {
    const WINDOW: usize = SPECTRUM_BINS * 2;
    let mut fft = [[0.0f32; 2]; WINDOW];
    let mut peak = 0.0f32;
    let sample = |index: usize| {
        let position = start + index as f64 * step;
        let before = song.stereo_at(position as usize);
        let after = song.stereo_at(position as usize + 1);
        let part = position.fract() as f32;
        [before[0] + (after[0] - before[0]) * part, before[1] + (after[1] - before[1]) * part]
    };
    for i in 0..(song.sample_rate() / 60) as usize {
        let [left, right] = sample(i);
        peak = peak.max(left.abs()).max(right.abs());
    }
    for i in 0..WINDOW {
        let [left, right] = sample(i);
        let phase = std::f32::consts::TAU * i as f32 / (WINDOW - 1) as f32;
        let reversed = i.reverse_bits() >> (usize::BITS - WINDOW.ilog2());
        fft[reversed][0] = (left + right) * 0.5 * (0.5 - 0.5 * phase.cos());
    }
    let mut width = 2;
    while width <= WINDOW {
        for chunk in fft.chunks_exact_mut(width) {
            let (even, odd) = chunk.split_at_mut(width / 2);
            for (i, (a, b)) in even.iter_mut().zip(odd).enumerate() {
                let (s, c) = (-std::f32::consts::TAU * i as f32 / width as f32).sin_cos();
                let [re, im] = [b[0] * c - b[1] * s, b[0] * s + b[1] * c];
                *b = [a[0] - re, a[1] - im];
                *a = [a[0] + re, a[1] + im];
            }
        }
        width *= 2;
    }
    let bins = fft[..SPECTRUM_BINS].iter().map(|[re, im]| re.hypot(*im) * 4.0 / WINDOW as f32).collect();
    SpectrumFrame { peak, bins }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_dt_has_no_mania_score_bonus() {
        assert_eq!(mania_multiplier("DT", 1.5), 1.0);
        assert_eq!(mania_multiplier("CL", 1.5), 1.0);
        assert!((mania_multiplier("HT", 0.75) - 0.3).abs() < 1.0e-9);
    }

    #[test]
    fn fft512_finds_a_known_bin_and_peak() {
        let samples = (0..1024).map(|i| (std::f32::consts::TAU * 8.0 * i as f32 / 512.0).sin()).collect();
        let audio = crate::audio::DecodedAudio { sample_rate: 48_000, channels: 1, frames: 1024, samples };
        let spectrum = spectrum_frame(&audio, 0.0, 1.0);
        assert_eq!(spectrum.bins.len(), 256);
        assert_eq!(spectrum.peak, 1.0);
        assert!(spectrum.bins[8] > 0.99);
        assert!(spectrum.bins[12] < 0.01);
    }
}
