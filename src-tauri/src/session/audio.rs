//! Session audio on the chart clock. Mixing remains host-specific.

use super::{RenderMode, RenderSession};
use crate::judge::EventInner;
use crate::osu::Beatmap;

/// Skin sample names of `NightcoreSample`, in its order.
const STABLE_NIGHTCORE_SOUNDS: [&str; 4] = ["nightcore-hat", "nightcore-clap", "nightcore-kick", "nightcore-finish"];

impl RenderSession {
    pub fn opening_cues(&self, include_select: bool) -> Vec<crate::intro::Cue> {
        let start = f64::from(self.play_start_ms);
        // Entering play plays the select confirmation sample.
        let confirmation = crate::intro::Cue {
            sample: "menuhit", time_ms: start, fallback_count: false, lazer: false,
        };
        let jump = self.skip.and_then(|skip| skip.jump);
        // Clicking skip plays menuhit (lazer: the skip button's
        // `UI/submit-select`, SkipOverlay.cs); cues inside the cut are
        // never reached.
        let lazer = self.lazer_timing().is_some();
        let skip_click = jump.map(|(click, _)| crate::intro::Cue {
            sample: if lazer { crate::lazer_play::skip_overlay::CONFIRM_SAMPLE } else { "menuhit" },
            time_ms: click, fallback_count: false, lazer,
        });
        (include_select && !self.has_lazer_select()).then_some(confirmation).into_iter()
            .chain(self.opening.countdown.into_iter().flat_map(|countdown| countdown.cues()))
            .filter(|cue| cue.time_ms >= start)
            .filter(|cue| !jump.is_some_and(|(click, land)| cue.time_ms >= click && cue.time_ms < land))
            .chain(skip_click)
            .collect()
    }

    /// The lazer scene's gameplay samples: what each hit and
    /// press plays, and Nightcore's beat, with lazer's mixer gains
    /// relative to the music. Empty outside lazer mode.
    pub fn gameplay_audio(&self) -> crate::lazer_play::samples::GameplayAudio {
        use crate::lazer_play::samples::{
            balance_gains, chart_samples, hit_cues, nightcore_cues, plays_hats, AudioCue, GameplayAudio, Settled,
        };
        if self.render_mode == RenderMode::Stable {
            return self.stable_nightcore_audio();
        }
        let Some(scene) = self.lazer.scene.as_ref().filter(|_| self.render_mode == RenderMode::Lazer) else {
            return GameplayAudio::default();
        };
        let spec = scene.spec();
        let Ok(chart) = Beatmap::parse(&self.lazer.chart_text) else { return GameplayAudio::default() };
        let objects = chart_samples(&chart, &self.lazer.chart_text, &self.columns);
        let sounds: std::collections::HashMap<_, _> = spec.sounds.hit.iter().cloned().collect();

        // How the judge settled each object, and which presses judged.
        let keys = self.notes.keys;
        let first = f64::from(self.first_hit_ms());
        let mut settled = vec![Settled::default(); objects.len()];
        let mut judged = vec![Vec::new(); keys];
        for ev in self.judgement_events() {
            let Some(row) = ev.object_row else { continue };
            let id = self.notes.object_id(row, ev.column);
            let t = f64::from(ev.time) + first;
            match ev.inner {
                EventInner::Hit { missed, .. } | EventInner::Hold { missed, .. } => {
                    judged[ev.column].push(t);
                    if matches!(ev.inner, EventInner::Hit { .. }) {
                        settled[id].judged_at = Some(t);
                    }
                    if !missed {
                        settled[id].hit_at = Some(t);
                    }
                }
                EventInner::Release { .. } => settled[id].judged_at = Some(t),
                _ => {}
            }
        }
        let mut presses = vec![Vec::new(); keys];
        let mut last = 0u16;
        for &(t, mask) in &self.key_events {
            for (k, column) in presses.iter_mut().enumerate() {
                if (mask >> k) & 1 == 1 && (last >> k) & 1 == 0 {
                    column.push(t as f64);
                }
            }
            last = mask;
        }
        let settings = &spec.settings;
        let hits = hit_cues(
            &objects, &settled, &presses, &judged, f64::from(self.judge.miss_window()),
            settings.positional_hitsounds_level, &|key| sounds.get(key).copied(),
        );
        let gain = settings.hitsound_gain();
        let mut cues: Vec<AudioCue> = hits.into_iter().map(|c| AudioCue {
            time: c.time, sound: c.sound, gain: balance_gains(c.balance).map(|g| (g * c.volume * gain) as f32), rate: 1.0,
        }).collect();
        if self.lazer_rate_mod().is_some_and(|m| m.acronym == "NC") {
            let points = crate::lazer_play::timing::ControlPoints::from_chart(&chart);
            let jump = self.skip.and_then(|skip| skip.jump);
            let beats = nightcore_cues(
                &points, plays_hats(&self.lazer.chart_text), f64::from(self.play_start_ms), f64::from(self.duration_ms()), jump,
            );
            cues.extend(beats.into_iter().filter_map(|(time, sample)| Some(AudioCue {
                time, sound: spec.sounds.nightcore[sample as usize]?, gain: [gain as f32; 2], rate: 1.0,
            })));
        }
        cues.sort_by(|a, b| a.time.total_cmp(&b.time));
        GameplayAudio { sounds: spec.sounds.files.clone(), cues }
    }

    /// Nightcore's beat in the stable style: the skin's `nightcore-*`
    /// sounds (`sounds` holds skin sample names; a skin without them is
    /// silent — stable's own fallback samples are not shipped). The beat
    /// pattern is lazer's `NightcoreBeatContainer` (lazer 源码
    /// `osu.Game/Rulesets/Mods/ModNightcore.cs`), an approximation of
    /// stable's that has not been checked against it.
    fn stable_nightcore_audio(&self) -> crate::lazer_play::samples::GameplayAudio {
        use crate::lazer_play::samples::{nightcore_cues, plays_hats, AudioCue, GameplayAudio};
        if self.stable_pitch_mod() != Some("NC") {
            return GameplayAudio::default();
        }
        let Ok(chart) = Beatmap::parse(&self.lazer.chart_text) else { return GameplayAudio::default() };
        let points = crate::lazer_play::timing::ControlPoints::from_chart(&chart);
        let jump = self.skip.and_then(|skip| skip.jump);
        let beats = nightcore_cues(
            &points, plays_hats(&self.lazer.chart_text), f64::from(self.play_start_ms), f64::from(self.duration_ms()), jump,
        );
        GameplayAudio {
            sounds: STABLE_NIGHTCORE_SOUNDS.map(String::from).to_vec(),
            cues: beats.into_iter()
                .map(|(time, sample)| AudioCue { time, sound: sample as usize, gain: [1.0; 2], rate: 1.0 })
                .collect(),
        }
    }

    /// lazer's UI samples on the chart clock: song select's from
    /// its opening, the results screen's from the push.
    pub fn ui_audio(&self) -> Vec<crate::lazer_play::samples::AudioCue> {
        use crate::lazer_play::{samples::{balance_gains, AudioCue}, select::{sounds, timeline}};
        let Some(select) = self.lazer_select() else { return Vec::new() };
        let rate = f64::from(self.rate);
        let gain = self.lazer.scene.as_ref().map_or(1.0, |scene| scene.spec().settings.effect_gain());
        let to_chart = |base: f64, c: sounds::UiCue| AudioCue {
            time: base + c.time * rate,
            sound: c.sound,
            gain: balance_gains(c.balance).map(|g| (g * c.volume * gain) as f32),
            rate: c.rate as f32,
        };
        let opening = f64::from(self.play_start_ms) - f64::from(self.intro_ms());
        let changes = timeline::changes(&select.carousel, &self.lazer.select_actions, rate);
        let size = crate::lazer_play::hud::HudViewport::new(self.lazer.hud_canvas).size;
        let mut cues: Vec<AudioCue> = sounds::select_cues(select, &select.sounds, &changes, timeline::confirm(rate), size)
            .into_iter().map(|c| to_chart(opening, c)).collect();
        if let Some(push) = self.lazer_results_push() {
            let update_hz = select.carousel.update_hz;
            let (layout, has_mods) = select.results.as_ref().map(|r| (r.layout, !r.mods.is_empty())).unwrap_or_default();
            let silver = self.mods.has(crate::mods::bits::HIDDEN | crate::mods::bits::FLASHLIGHT | crate::mods::bits::FADE_IN);
            let fin = self.lazer_final();
            cues.extend(sounds::results_cues(&select.sounds, &fin, silver, update_hz, layout, has_mods)
                .into_iter().map(|c| to_chart(f64::from(push), c)));
        }
        cues.sort_by(|a, b| a.time.total_cmp(&b.time));
        cues
    }

    /// The gain of lazer's UI samples (the skip's confirm) relative to the
    /// music; 1 outside lazer mode.
    pub fn lazer_effect_gain(&self) -> f64 {
        self.lazer.scene.as_ref()
            .filter(|_| self.render_mode == RenderMode::Lazer)
            .map_or(1.0, |scene| scene.spec().settings.effect_gain())
    }

    /// NC or DC in the stable style.
    fn stable_pitch_mod(&self) -> Option<&'static str> {
        self.rate_mod.map(|m| m.acronym)
            .filter(|a| self.render_mode == RenderMode::Stable && matches!(*a, "NC" | "DC"))
    }

    /// The rate mod of a replay played in lazer's style, `None` otherwise.
    pub fn lazer_rate_mod(&self) -> Option<crate::osr::RateMod> {
        self.rate_mod.filter(|_| self.render_mode == RenderMode::Lazer)
    }

    /// The part of the music's speed played by resampling (pitch follows).
    /// lazer 源码: osu.Game/Rulesets/Mods/{RateAdjustModHelper,
    /// ModNightcore,ModDaycore}.cs: "adjust pitch" moves DT/HT's speed
    /// from tempo to frequency; NC and DC take the default speed as
    /// frequency and the rest as tempo. Stable style stretches only,
    /// except NC/DC — osu 官方 wiki: Nightcore is DT with a higher pitch,
    /// Daycore HT with a lower one — whose whole rate resamples.
    pub fn music_frequency(&self) -> f64 {
        if self.render_mode == RenderMode::Stable {
            return if self.stable_pitch_mod().is_some() { f64::from(self.rate) } else { 1.0 };
        }
        match self.lazer_rate_mod() {
            Some(m) if matches!(m.acronym, "NC") => 1.5,
            Some(m) if matches!(m.acronym, "DC") => 0.75,
            Some(m) if m.adjust_pitch => m.speed,
            _ => 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lazer_play::{SceneSpec, samples::{chart_samples, sample_keys}, spec::StageSpec};

    #[test]
    fn stacked_notes_play_the_sample_of_the_judged_object() {
        // The preceding spinner is not a mania object. At the shared
        // timestamp lazer accepts the last tap, then misses the first.
        let text = "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n\
                    [HitObjects]\n64,192,900,8,0,950\n64,192,1000,1,0,0:0:0:0:a.wav\n64,192,1000,1,0,0:0:0:0:b.wav";
        let mut session = RenderSession::from_auto(text, Default::default(), 1.0, "").unwrap();
        session.set_score_mode("lazer").unwrap();
        session.set_render_mode(RenderMode::Lazer);
        let mut spec = SceneSpec::new(StageSpec::unskinned(4), Default::default());
        let samples = chart_samples(&Beatmap::parse(text).unwrap(), text, &[0, 1, 2, 3]);
        spec.sounds.hit = sample_keys(&samples).into_iter().enumerate().map(|(i, k)| (k, i)).collect();
        assert_eq!(spec.sounds.hit[1].0.filename.as_deref(), Some("b.wav"));
        session.set_lazer_scene(spec).unwrap();
        let cues = session.gameplay_audio().cues;
        assert_eq!(cues.len(), 1);
        assert_eq!((cues[0].time, cues[0].sound), (1000.0, 1));
        session.set_score_mode("v1").unwrap();
        let cues = session.gameplay_audio().cues;
        assert_eq!(cues.len(), 1);
        assert_eq!((cues[0].time, cues[0].sound), (1000.0, 0));
    }
}
