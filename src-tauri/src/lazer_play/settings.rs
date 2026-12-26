//! The lazer settings the gameplay screen reads, with lazer's defaults
//! (lazer `osu.Game/Configuration/OsuConfigManager.cs`,
//! `osu.Game.Rulesets.Mania/Configuration/ManiaRulesetConfigManager.cs`).
//! The native side fills them from the user's `game.ini` and the mania
//! ruleset settings in `client.realm`.

use serde::{Deserialize, Serialize};

/// Lazer source: osu.Game/Screens/Select/BeatmapDetailsArea.Header.cs.
/// Details is a tab, while the other values select a ranking scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BeatmapDetailTab {
    Details,
    #[default]
    Local,
    Global,
    Country,
    Friends,
    Team,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `ManiaRulesetSetting.ScrollSpeed` (1–40).
    pub scroll_speed: f64,
    /// `ManiaRulesetSetting.ScrollDirection` is Up.
    pub scroll_up: bool,
    pub timing_based_note_colouring: bool,
    pub dim_level: f64,
    pub blur_level: f64,
    pub lighten_during_breaks: bool,
    pub show_storyboard: bool,
    /// `MenuParallaxScale` (0–2).
    pub menu_parallax_scale: f64,
    /// `HUDVisibilityMode`: Never, HideDuringGameplay or Always.
    pub hud_visibility_mode: String,
    pub show_health_display_when_cant_fail: bool,
    pub fade_playfield_when_health_low: bool,
    pub key_overlay: bool,
    pub replay_playback_controls_expanded: bool,
    pub gameplay_leaderboard: bool,
    pub beatmap_detail_tab: BeatmapDetailTab,
    pub classic_score_display: bool,
    pub hitsound_volume: f64,
    pub audio_offset: f64,
    pub beatmap_skins: bool,
    pub beatmap_colours: bool,
    pub beatmap_hitsounds: bool,
    /// `ComboColourNormalisationAmount` and `MouseDisableButtons`, shown
    /// by the PlayerLoader's settings.
    pub combo_colour_normalisation: f64,
    pub mouse_disable_buttons: bool,
    /// `Prefer24HourTime`. lazer defaults it from the system culture's
    /// short time pattern; a missing key is taken as 24-hour here.
    pub prefer_24_hour_time: bool,
    /// lazer source: osu.Game/Screens/Play/ReplayPlayer.cs.
    pub use_results_v2: bool,
    /// `PositionalHitsoundsLevel` (0–1).
    pub positional_hitsounds_level: f64,
    /// framework.ini `VolumeMusic` and `VolumeEffect` (0–1).
    pub volume_music: f64,
    pub volume_effect: f64,
    /// `FramedBeatmapClock`'s platform offset (real ms), filled natively.
    pub platform_offset: f64,
    pub select: SelectSettings,
}

/// The song select settings, with `OsuConfigManager`'s defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SelectSettings {
    /// `SongSelectGroupMode` and `SongSelectSortingMode` (enum names).
    pub group_mode: String,
    pub sorting_mode: String,
    pub show_converted_beatmaps: bool,
    /// `DisplayStarsMinimum` (0–10) and `DisplayStarsMaximum` (0–10.1).
    pub display_stars_minimum: f64,
    pub display_stars_maximum: f64,
    /// `SongSelectCollectionFilter`: a collection GUID, or empty.
    pub collection_filter: String,
    pub background_blur: bool,
    /// `BeatmapLeaderboardSortMode` (enum name).
    pub leaderboard_sort_mode: String,
    pub detail_mods_filter: bool,
    pub toolbar_clock_mode: String,
}

impl Default for SelectSettings {
    fn default() -> Self {
        SelectSettings {
            group_mode: "None".into(),
            sorting_mode: "Title".into(),
            show_converted_beatmaps: true,
            display_stars_minimum: 0.0,
            display_stars_maximum: 10.1,
            collection_filter: String::new(),
            background_blur: false,
            leaderboard_sort_mode: "Score".into(),
            detail_mods_filter: false,
            toolbar_clock_mode: "Full".into(),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            scroll_speed: 8.0,
            scroll_up: false,
            timing_based_note_colouring: false,
            dim_level: 0.7,
            blur_level: 0.0,
            lighten_during_breaks: true,
            show_storyboard: true,
            menu_parallax_scale: 1.0,
            hud_visibility_mode: "Always".into(),
            show_health_display_when_cant_fail: true,
            fade_playfield_when_health_low: true,
            key_overlay: false,
            replay_playback_controls_expanded: true,
            gameplay_leaderboard: true,
            beatmap_detail_tab: BeatmapDetailTab::Local,
            classic_score_display: false,
            hitsound_volume: 0.6,
            audio_offset: 0.0,
            beatmap_skins: true,
            beatmap_colours: true,
            beatmap_hitsounds: true,
            combo_colour_normalisation: 0.2,
            mouse_disable_buttons: false,
            prefer_24_hour_time: true,
            use_results_v2: false,
            positional_hitsounds_level: 0.2,
            volume_music: 1.0,
            volume_effect: 1.0,
            platform_offset: 0.0,
            select: SelectSettings::default(),
        }
    }
}

fn parse_bool(v: &str) -> Option<bool> {
    match v {
        "True" | "true" => Some(true),
        "False" | "false" => Some(false),
        _ => None,
    }
}

impl Settings {
    /// Applies `game.ini` lines (`Key = Value`); values lazer would reject
    /// keep the default. Ranges follow the `SetDefault` calls.
    pub fn apply_game_ini(&mut self, text: &str) {
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let (key, value) = (key.trim(), value.trim());
            let num = |min: f64, max: f64| value.parse::<f64>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(min, max));
            match key {
                "DimLevel" => self.dim_level = num(0.0, 1.0).unwrap_or(self.dim_level),
                "BlurLevel" => self.blur_level = num(0.0, 1.0).unwrap_or(self.blur_level),
                "MenuParallaxScale" => self.menu_parallax_scale = num(0.0, 2.0).unwrap_or(self.menu_parallax_scale),
                "HitsoundVolume" => self.hitsound_volume = num(0.0, 1.0).unwrap_or(self.hitsound_volume),
                "ComboColourNormalisationAmount" => {
                    self.combo_colour_normalisation = num(0.0, 1.0).unwrap_or(self.combo_colour_normalisation);
                }
                "AudioOffset" => self.audio_offset = num(-500.0, 500.0).unwrap_or(self.audio_offset),
                "PositionalHitsoundsLevel" => {
                    self.positional_hitsounds_level = num(0.0, 1.0).unwrap_or(self.positional_hitsounds_level);
                }
                "HUDVisibilityMode" if matches!(value, "Never" | "HideDuringGameplay" | "Always") => {
                    self.hud_visibility_mode = value.to_string();
                }
                "ScoreDisplayMode" if matches!(value, "Classic" | "Standardised") => {
                    self.classic_score_display = value == "Classic";
                }
                "BeatmapDetailTab" => {
                    self.beatmap_detail_tab = match value {
                        "Details" => BeatmapDetailTab::Details,
                        "Local" => BeatmapDetailTab::Local,
                        "Global" => BeatmapDetailTab::Global,
                        "Country" => BeatmapDetailTab::Country,
                        "Friends" => BeatmapDetailTab::Friends,
                        "Team" => BeatmapDetailTab::Team,
                        _ => self.beatmap_detail_tab,
                    };
                }
                // `SetDefault` precisions round the stored values; the
                // bounds clamp them.
                "DisplayStarsMinimum" => {
                    self.select.display_stars_minimum = num(0.0, 10.0).unwrap_or(self.select.display_stars_minimum);
                }
                "DisplayStarsMaximum" => {
                    self.select.display_stars_maximum = num(0.0, 10.1).unwrap_or(self.select.display_stars_maximum);
                }
                "SongSelectGroupMode" if !value.is_empty() => self.select.group_mode = value.to_string(),
                "SongSelectSortingMode" if !value.is_empty() => self.select.sorting_mode = value.to_string(),
                "SongSelectCollectionFilter" => self.select.collection_filter = value.to_string(),
                "BeatmapLeaderboardSortMode" if !value.is_empty() => self.select.leaderboard_sort_mode = value.to_string(),
                "ToolbarClockDisplayMode" if matches!(value, "Analog" | "Digital" | "DigitalWithRuntime" | "Full") => {
                    self.select.toolbar_clock_mode = value.to_string();
                }
                _ => {
                    let Some(b) = parse_bool(value) else { continue };
                    match key {
                        "LightenDuringBreaks" => self.lighten_during_breaks = b,
                        "ShowStoryboard" => self.show_storyboard = b,
                        "ShowHealthDisplayWhenCantFail" => self.show_health_display_when_cant_fail = b,
                        "FadePlayfieldWhenHealthLow" => self.fade_playfield_when_health_low = b,
                        "KeyOverlay" => self.key_overlay = b,
                        "ReplayPlaybackControlsExpanded" => self.replay_playback_controls_expanded = b,
                        "GameplayLeaderboard" => self.gameplay_leaderboard = b,
                        "BeatmapSkins" => self.beatmap_skins = b,
                        "BeatmapColours" => self.beatmap_colours = b,
                        "BeatmapHitsounds" => self.beatmap_hitsounds = b,
                        "MouseDisableButtons" => self.mouse_disable_buttons = b,
                        "Prefer24HourTime" => self.prefer_24_hour_time = b,
                        "UseResultsV2" => self.use_results_v2 = b,
                        "ShowConvertedBeatmaps" => self.select.show_converted_beatmaps = b,
                        "SongSelectBackgroundBlur" => self.select.background_blur = b,
                        "BeatmapDetailModsFilter" => self.select.detail_mods_filter = b,
                        _ => {}
                    }
                }
            }
        }
    }

    /// Applies framework.ini's volumes (osu-framework
    /// `FrameworkConfigManager`, 0–1).
    pub fn apply_framework_ini(&mut self, text: &str) {
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let Some(v) = value.trim().parse::<f64>().ok().filter(|v| v.is_finite()) else { continue };
            match key.trim() {
                "VolumeMusic" => self.volume_music = v.clamp(0.0, 1.0),
                "VolumeEffect" => self.volume_effect = v.clamp(0.0, 1.0),
                _ => {}
            }
        }
    }

    /// Gameplay samples relative to the music, which stays at unit gain
    /// (the user's mixer: `VolumeEffect` × `HitsoundVolume` against
    /// `VolumeMusic`; the universal volume scales both).
    pub fn hitsound_gain(&self) -> f64 {
        self.effect_gain() * self.hitsound_volume
    }

    /// UI and other effect samples relative to the music.
    pub fn effect_gain(&self) -> f64 {
        if self.volume_music > 0.0 { self.volume_effect / self.volume_music } else { 1.0 }
    }

    /// Applies one mania ruleset setting (`RealmRulesetSetting` key/value).
    pub fn apply_mania_setting(&mut self, key: &str, value: &str) {
        match key {
            "ScrollSpeed" => {
                if let Some(v) = value.parse::<f64>().ok().filter(|v| v.is_finite()) {
                    self.scroll_speed = v.clamp(1.0, 40.0);
                }
            }
            "ScrollDirection" => match value {
                "Up" => self.scroll_up = true,
                "Down" => self.scroll_up = false,
                _ => {}
            },
            "TimingBasedNoteColouring" => {
                if let Some(b) = parse_bool(value) {
                    self.timing_based_note_colouring = b;
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_v2_is_opt_in() {
        let mut settings = Settings::default();
        assert!(!settings.use_results_v2);
        settings.apply_game_ini("UseResultsV2 = True\nUseResultsV2 = invalid");
        assert!(settings.use_results_v2);
        settings.apply_game_ini("UseResultsV2 = False");
        assert!(!settings.use_results_v2);
    }

    #[test]
    fn game_ini_overrides_defaults_within_range() {
        let mut s = Settings::default();
        s.apply_game_ini("DimLevel = 1.0\nBlurLevel = 2\nBeatmapHitsounds = False\nAudioOffset = -140.0\nHUDVisibilityMode = Bogus\nKeyOverlay = maybe\n");
        assert_eq!(s.dim_level, 1.0);
        assert_eq!(s.blur_level, 1.0);
        assert!(!s.beatmap_hitsounds);
        assert_eq!(s.audio_offset, -140.0);
        assert_eq!(s.hud_visibility_mode, "Always");
        assert!(!s.key_overlay);
    }

    #[test]
    fn song_select_settings_read_from_game_ini() {
        let mut s = Settings::default();
        assert_eq!((s.select.group_mode.as_str(), s.select.sorting_mode.as_str()), ("None", "Title"));
        s.apply_game_ini("SongSelectGroupMode = RankedStatus\nSongSelectSortingMode = Difficulty\nShowConvertedBeatmaps = False\n\
            DisplayStarsMaximum = 12\nSongSelectCollectionFilter = \nSongSelectBackgroundBlur = True\n");
        assert_eq!((s.select.group_mode.as_str(), s.select.sorting_mode.as_str()), ("RankedStatus", "Difficulty"));
        assert!(!s.select.show_converted_beatmaps && s.select.background_blur);
        assert_eq!(s.select.display_stars_maximum, 10.1);
        assert!(s.select.collection_filter.is_empty());
    }

    #[test]
    fn beatmap_detail_tab_preserves_the_saved_ranking_scope() {
        for (name, tab) in [
            ("Details", BeatmapDetailTab::Details),
            ("Local", BeatmapDetailTab::Local),
            ("Global", BeatmapDetailTab::Global),
            ("Country", BeatmapDetailTab::Country),
            ("Friends", BeatmapDetailTab::Friends),
            ("Team", BeatmapDetailTab::Team),
        ] {
            let mut settings = Settings::default();
            assert_eq!(settings.beatmap_detail_tab, BeatmapDetailTab::Local);
            settings.apply_game_ini(&format!("BeatmapDetailTab = {name}\nBeatmapDetailTab = Unknown"));
            assert_eq!(settings.beatmap_detail_tab, tab);
        }
    }

    #[test]
    fn mixer_gains_follow_framework_and_game_volumes() {
        let mut s = Settings::default();
        s.apply_game_ini("HitsoundVolume = 0.8
PositionalHitsoundsLevel = 1.5
");
        s.apply_framework_ini("VolumeUniversal = 0.35
VolumeMusic = 0.5
VolumeEffect = 0.75
Locale = zh
");
        assert_eq!(s.positional_hitsounds_level, 1.0);
        assert_eq!((s.volume_music, s.volume_effect), (0.5, 0.75));
        assert_eq!(s.effect_gain(), 1.5);
        assert!((s.hitsound_gain() - 1.2).abs() < 1e-12);
        s.volume_music = 0.0;
        assert_eq!(s.effect_gain(), 1.0);
    }

    #[test]
    fn mania_settings_parse_lazer_values() {
        let mut s = Settings::default();
        s.apply_mania_setting("ScrollSpeed", "23.5");
        s.apply_mania_setting("ScrollDirection", "Up");
        s.apply_mania_setting("TimingBasedNoteColouring", "True");
        assert_eq!((s.scroll_speed, s.scroll_up, s.timing_based_note_colouring), (23.5, true, true));
        s.apply_mania_setting("ScrollSpeed", "99");
        assert_eq!(s.scroll_speed, 40.0);
    }
}
