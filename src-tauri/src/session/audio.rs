//! Session audio on the chart clock. Mixing remains host-specific.

use super::{RenderMode, RenderSession};
use crate::judge::EventInner;
use crate::lazer_play::samples::{Cue, ObjectSamples, SampleKey};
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

    /// Gameplay sounds on the chart clock. Stable hosts resolve sample
    /// keys against the beatmap and skin; lazer has its scene's file IDs.
    pub fn gameplay_audio(&self) -> crate::lazer_play::samples::GameplayAudio {
        use crate::lazer_play::samples::{
            balance_gains, chart_samples_for, nightcore_cues, plays_hats, AudioCue, GameplayAudio,
        };
        let spec = match self.render_mode {
            RenderMode::Stable => None,
            RenderMode::Lazer => {
                let Some(scene) = &self.lazer.scene else { return GameplayAudio::default() };
                Some(scene.spec())
            }
        };
        // Preview caches these tables. Keep the temporary stable chart
        // only for the query, including Nightcore's control points.
        let parsed;
        let chart = if let Some(chart) = &self.lazer.chart {
            chart
        } else {
            let Ok(chart) = Beatmap::parse(&self.lazer.chart_text) else { return GameplayAudio::default() };
            parsed = chart;
            &parsed
        };
        let objects = chart_samples_for(chart, &self.lazer.chart_text, &self.columns, spec.is_none());
        let nc = self.rate_mod.is_some_and(|m| m.acronym == "NC");
        let (mut files, gain, hits) = if let Some(spec) = spec {
            let sounds: std::collections::HashMap<_, _> = spec.sounds.hit.iter().map(|(k, id)| (k, *id)).collect();
            let hits = self.sample_hits(&objects, spec.settings.positional_hitsounds_level, |key| sounds.get(key).copied());
            (spec.sounds.files.clone(), spec.settings.hitsound_gain(), hits)
        } else {
            let mut files = if nc { STABLE_NIGHTCORE_SOUNDS.map(String::from).to_vec() } else { Vec::new() };
            let mut sounds = std::collections::HashMap::new();
            // Approximate stable panning with the lazer default. Send
            // only keys actually played to the stable sample loader.
            let hits = self.sample_hits(&objects, 0.2, |key| {
                if let Some(&id) = sounds.get(key) {
                    return Some(id);
                }
                let id = files.len();
                files.push(format!("hit:{}", serde_json::to_string(key).unwrap()));
                sounds.insert(key.clone(), id);
                Some(id)
            });
            (files, 1.0, hits)
        };
        let mut cues: Vec<AudioCue> = hits.into_iter().map(|c| AudioCue {
            time: c.time, sound: c.sound, gain: balance_gains(c.balance).map(|g| (g * c.volume * gain) as f32), rate: 1.0,
        }).collect();
        if nc {
            // Stable approximates the beat with lazer 源码
            // osu.Game/Rulesets/Mods/ModNightcore.cs.
            let points = crate::lazer_play::timing::ControlPoints::from_chart(chart);
            let jump = self.skip.and_then(|skip| skip.jump);
            let beats = nightcore_cues(
                &points, plays_hats(&self.lazer.chart_text), f64::from(self.play_start_ms), f64::from(self.duration_ms()), jump,
            );
            cues.extend(beats.into_iter().filter_map(|(time, sample)| {
                let id = sample as usize;
                let sound = if let Some(spec) = spec { spec.sounds.nightcore[id]? } else { id };
                Some(AudioCue { time, sound, gain: [gain as f32; 2], rate: 1.0 })
            }));
        }
        // A storyboard sample plays on the chart clock regardless of key
        // presses. Reuse its file slot, never merge simultaneous events.
        let mut slots = std::collections::HashMap::new();
        let hp = |time: f64| self.score_at(time as f32).hp;
        // lazer 源码: osu.Game/Storyboards/Drawables/DrawableStoryboardSample.cs
        // and osu.Game/Rulesets/Mods/ModRateAdjust.cs. Sample frequency uses
        // SpeedChange even on a pitch-preserved track. Approximate stable
        // the same way. Auto has no rate mod.
        let sample_rate = self.rate_mod.map_or(1.0, |m| m.speed as f32);
        for (time, path, volume) in crate::lazer_play::storyboard::embedded_samples(&self.lazer.chart_text, hp) {
            let sound = *slots.entry(path).or_insert_with_key(|path| {
                files.push(format!("sample:{path}"));
                files.len() - 1
            });
            cues.push(AudioCue { time, sound, gain: [volume; 2], rate: sample_rate });
        }
        if nc || !slots.is_empty() {
            cues.sort_by(|a, b| a.time.total_cmp(&b.time));
        }
        GameplayAudio { sounds: files, cues }
    }

    fn sample_hits(
        &self, objects: &[ObjectSamples], level: f64, sound_of: impl FnMut(&SampleKey) -> Option<usize>,
    ) -> Vec<Cue> {
        use crate::lazer_play::samples::{hit_cues, Settled};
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
                // Regrabbing an early head is still a consumed press.
                EventInner::RegrabHold if self.render_mode == RenderMode::Stable => judged[ev.column].push(t),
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
        hit_cues(objects, &settled, &presses, &judged, f64::from(self.judge.miss_window()), level, sound_of)
    }

    /// lazer's UI samples on the chart clock: song select's from
    /// its opening, the results screen's from the push.
    pub fn ui_audio(&self) -> Vec<crate::lazer_play::samples::AudioCue> {
        use crate::lazer_play::{samples::{balance_gains, AudioCue}, select::{sounds, timeline}};
        let Some(select) = self.lazer_select() else { return Vec::new() };
        let rate = f64::from(self.rate);
        let to_chart = |base: f64, c: sounds::UiCue| AudioCue {
            time: base + c.time * rate,
            sound: c.sound,
            gain: balance_gains(c.balance).map(|g| (g * c.volume) as f32),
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

    fn stable_session(notes: &str, rate: f32) -> RenderSession {
        let text = format!("osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n\
                            [TimingPoints]\n0,500,4,2,3,80,1,0\n2005,-100,4,3,1,2,0,0\n[HitObjects]\n{notes}");
        RenderSession::from_auto(&text, Default::default(), rate, "").unwrap()
    }

    #[test]
    fn event_samples_share_slots_but_play_independently_of_judgements_and_hit_volume() {
        let mut text = String::from(r#"osu file format v14
[General]
Mode:3
[Difficulty]
CircleSize:4
HPDrainRate:10
[Variables]
$folder=audio
[Events]
Sample,4000,1,"fail.wav",50
Sample,4000,Pass,"pass.wav"
5,500,0,"$folder\bell, low.ogg",25
Sample,500,Foreground,"$folder\bell, low.ogg"
Sample,625.5,3,"quiet.wav",0
Sample,800,Fail,"fail.wav"
Sample,800,2,"pass.wav",35
[HitObjects]
"#);
        for i in 0..12 {
            text.push_str(&format!("64,192,{},1,0\n", 1000 + i * 200));
        }
        let mut session = RenderSession::from_auto(&text, Default::default(), 1.5, "").unwrap();
        session.key_events.clear();
        session.set_score_mode("v2").unwrap();
        assert!(session.score_at(4000.0).hp < 0.5);
        let stable = session.gameplay_audio();
        assert_eq!(stable.sounds.len(), 4);
        let events: Vec<_> = stable.cues.iter()
            .map(|c| (c.time, stable.sounds[c.sound].as_str(), c.gain, c.rate)).collect();
        assert_eq!(events, [
            (500.0, r"sample:audio\bell, low.ogg", [0.25; 2], 1.0),
            (500.0, r"sample:audio\bell, low.ogg", [1.0; 2], 1.0),
            (625.5, "sample:quiet.wav", [0.0; 2], 1.0),
            (800.0, "sample:pass.wav", [0.35; 2], 1.0),
            (4000.0, "sample:fail.wav", [0.5; 2], 1.0),
        ]);
        session.set_render_mode(RenderMode::Lazer);
        let mut spec = SceneSpec::new(StageSpec::unskinned(4), Default::default());
        spec.settings.hitsound_volume = 0.0;
        spec.sounds.files.push("other.wav".into());
        session.set_lazer_scene(spec).unwrap();
        let lazer = session.gameplay_audio();
        assert_eq!(lazer.sounds[1..], stable.sounds);
        assert_eq!(lazer.cues.len(), stable.cues.len());
        for (a, b) in lazer.cues.iter().zip(&stable.cues) {
            assert_eq!((a.time, a.gain, a.sound), (b.time, b.gain, b.sound + 1));
        }
    }

    #[test]
    fn rate_mod_changes_storyboard_frequency_without_retuning_key_hits() {
        use crate::osr::RateMod;
        let text = "osu file format v14\n[General]\nMode:3\n[Difficulty]\nCircleSize:4\n\
                    [Events]\nSample,1000,0,\"event.wav\",75\n[HitObjects]\n64,192,1000,1,0";
        for (acronym, speed) in [("DT", 1.5), ("HT", 0.75), ("NC", 1.2), ("DC", 0.7)] {
            let mut session = RenderSession::from_auto(text, Default::default(), speed as f32, "").unwrap();
            session.rate_mod = Some(RateMod { acronym, speed, adjust_pitch: false });
            for mode in [RenderMode::Stable, RenderMode::Lazer] {
                session.set_render_mode(mode);
                if mode == RenderMode::Lazer {
                    let mut spec = SceneSpec::new(StageSpec::unskinned(4), Default::default());
                    let objects = chart_samples(&Beatmap::parse(text).unwrap(), text, &[0, 1, 2, 3]);
                    spec.sounds.files.push("key.wav".into());
                    spec.sounds.hit.push((objects[0].samples[0].key.clone(), 0));
                    session.set_lazer_scene(spec).unwrap();
                }
                let audio = session.gameplay_audio();
                let event = audio.cues.iter().find(|c| audio.sounds[c.sound] == "sample:event.wav").unwrap();
                assert_eq!((event.time, event.rate), (1000.0, speed as f32));
                let hit = audio.cues.iter().find(|c| {
                    let name = &audio.sounds[c.sound];
                    name.starts_with("hit:") || name == "key.wav"
                }).unwrap();
                assert_eq!((hit.time, hit.rate), (1000.0, 1.0));
            }
        }
    }

    #[test]
    fn stable_uses_explicit_layers_and_exclusive_keysounds() {
        let session = stable_session("64,192,1000,1,0\n64,192,1200,1,0,0:0:0:50:\n\
                                      192,192,1400,1,8,1:3:4:60:\n320,192,1600,1,3,1:0:0:0:\n\
                                      448,192,1800,1,15,3:2:4:40:piano.wav", 1.0);
        let audio = session.gameplay_audio();
        assert_eq!(audio.sounds.len(), 5);
        assert_eq!(audio.cues.len(), 6);
        let key = |i: usize| -> SampleKey {
            serde_json::from_str(audio.sounds[audio.cues[i].sound].strip_prefix("hit:").unwrap()).unwrap()
        };
        assert_eq!(audio.cues[0].sound, audio.cues[1].sound);
        assert_eq!((key(0).name.as_str(), key(0).bank.as_str(), key(0).custom_bank), ("hitnormal", "soft", 3));
        assert_eq!(audio.cues[0].gain, [0.8, 0.64]);
        assert_eq!(audio.cues[1].gain, [0.5, 0.4]);
        assert_eq!((key(2).name.as_str(), key(2).bank.as_str(), key(2).custom_bank), ("hitclap", "drum", 4));
        assert_eq!((key(3).name.as_str(), key(4).name.as_str(), key(4).bank.as_str()), ("hitnormal", "hitwhistle", "normal"));
        assert_eq!(key(5).filename.as_deref(), Some("piano.wav"));
        assert_eq!(audio.cues[5].gain, [0.36, 0.4]);
    }

    #[test]
    fn stable_uses_chart_press_times_and_only_the_hold_head() {
        for rate in [0.75, 1.0, 1.5] {
            let mut session = stable_session("64,192,1000,128,0,2000:0:0:0:0:\n448,192,3200,1,0", rate);
            // Empty press, late hold head, drop and regrab. The last note times out.
            session.key_events = vec![(200, 1), (240, 0), (1020, 1), (1300, 0), (1500, 1), (2000, 0)];
            session.set_score_mode("v2").unwrap();
            let audio = session.gameplay_audio();
            assert_eq!(audio.cues.iter().map(|c| c.time).collect::<Vec<_>>(), [200.0, 1020.0]);
            assert_eq!(audio.cues[0].gain, [0.05; 2]);
            assert_eq!(audio.cues[1].gain, [0.05, 0.04]);
            assert!(audio.cues.iter().all(|c| c.rate == 1.0));
            assert_eq!(audio.cues[0].sound, audio.cues[1].sound);
            assert!(audio.sounds[audio.cues[1].sound].contains("\"drum\""));
        }
    }

    #[test]
    fn stacked_notes_play_the_sample_of_the_judged_object() {
        // The preceding spinner is not a mania object. At the shared
        // timestamp lazer accepts the last tap, then misses the first.
        let text = "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n\
                    [HitObjects]\n64,192,900,8,0,950\n64,192,1000,1,0,0:0:0:0:a.wav\n64,192,1000,1,0,0:0:0:0:b.wav";
        let mut session = RenderSession::from_auto(text, Default::default(), 1.0, "").unwrap();
        let stable = session.gameplay_audio();
        assert_eq!(stable.sounds.len(), 1);
        assert!(stable.sounds[0].contains("a.wav"));
        session.set_score_mode("lazer").unwrap();
        let stable = session.gameplay_audio();
        assert_eq!(stable.sounds.len(), 1);
        assert!(stable.sounds[0].contains("b.wav"));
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
