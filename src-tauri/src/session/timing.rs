//! Chart, playback and results boundaries shared by preview and export.

use super::{RenderMode, RenderSession, SceneFrame};

/// Padding after the last visible note, capped by the song's end.
const PLAY_EDGE_MS: f32 = 1_000.0;

impl SceneFrame {
    /// Subtract the scene origin before narrowing to the renderer's f32.
    /// Rounding an absolute timestamp first can even pick the wrong scene.
    pub(crate) fn at(chart_ms: f64, start: f64, end: f64) -> Self {
        if chart_ms < start {
            Self::Select((chart_ms - start) as f32)
        } else if chart_ms < end {
            Self::Play(chart_ms as f32)
        } else {
            Self::Results((chart_ms - end) as f32)
        }
    }
}

impl RenderSession {
    /// Absolute chart time, including any negative lead-in. The transport
    /// has already applied any skip when seeking on the video timeline.
    pub fn scene_at(&self, chart_ms: f64) -> SceneFrame {
        SceneFrame::at(chart_ms, f64::from(self.play_start_ms()), f64::from(self.duration_ms()))
    }

    /// The intro's length (chart ms before play start): song select, plus
    /// lazer's PlayerLoader (real ms, at the track's rate) after it.
    pub fn intro_ms(&self) -> f32 {
        let select = crate::gpu::songselect_draw::c::CONFIRM_MS;
        let loader = self.lazer_select().and_then(|spec| spec.loader.as_ref());
        select + loader.map_or(0.0, |loader| (loader.push() * f64::from(self.rate)) as f32)
    }

    pub fn first_hit_ms(&self) -> f32 { self.first_hit_ms }
    pub fn last_hit_ms(&self) -> f32 { self.last_hit_ms }
    pub fn play_start_ms(&self) -> f32 { self.play_start_ms }
    /// The play segment's end: lazer's push to its results screen, else
    /// stable's window (the notes gone, capped by the song).
    pub fn duration_ms(&self) -> f32 { self.lazer_results_push().unwrap_or(self.duration_ms) }

    /// Share the V1 prepass with the 60 fps visibility probe. No interactive
    /// cursor, HUD animations or leaderboard survive this pass.
    pub(super) fn fit_play_window(&mut self) {
        let mut pre = self.new_processor(self.judge.clone());
        pre.track_event_gates();
        self.processor = Some(pre);
        const STEP_MS: f32 = 1000.0 / 60.0;
        let last = self.last_hit_ms;
        let fade_end = self.tail_fade_end_ms();
        let mut gone = last;
        let mut t = (last - PLAY_EDGE_MS).max(self.first_hit_ms);
        while t <= fade_end + STEP_MS {
            if self.notes_on_screen(t) {
                gone = t + STEP_MS;
            }
            t += STEP_MS;
        }
        let mut pre = self.processor.take().unwrap();
        pre.process_entire();
        let params = self.score.params;
        self.score = super::ScoreState::new(crate::hub::HubParams::from_events(
            &self.judge, &pre.events, self.notes.keys, params.drain_rate, params.mod_multiplier,
        ));
        self.history = super::history::History::from_processor(pre);
        self.notes_end_ms = gone;
        self.duration_ms = gone + PLAY_EDGE_MS;
    }

    /// Trim the padding to the song, keeping every visible note even if
    /// the audio runs out first. In that case the rest plays in silence.
    pub fn set_song_ms(&mut self, song_ms: f32) -> f32 {
        if song_ms.is_finite() {
            self.duration_ms = (self.notes_end_ms + PLAY_EDGE_MS)
                .min(song_ms)
                .max(self.notes_end_ms);
        }
        self.duration_ms()
    }

    /// lazer's push to its results screen, when the session shows
    /// them: `Player.progressToResults` waits `RESULTS_DISPLAY_DELAY` after
    /// the score completes, then the score's preparation (started by that
    /// first run, done well within the 50 ms repeat) holds it one repeat.
    pub(super) fn lazer_results_push(&self) -> Option<f32> {
        self.lazer_select()?.results.as_ref()?;
        let completed = self.lazer.completed_at?;
        let wait = crate::lazer_play::select::results::RESULTS_DISPLAY_DELAY + crate::lazer_play::select::results::PREPARE_REPEAT;
        Some((completed + wait * f64::from(self.rate)) as f32)
    }

    /// Whether the results segment is lazer's results screen.
    pub fn lazer_results(&self) -> bool {
        self.lazer_results_push().is_some()
    }

    /// The results segment's length (chart ms): stable's 6500, or 6500
    /// real ms of lazer's results screen.
    pub fn outro_ms(&self) -> f32 {
        let segment = crate::gpu::results_draw::c::SEGMENT_MS;
        if self.lazer_results() { segment * self.rate } else { segment }
    }

    pub fn set_skip_mode(&mut self, mode: crate::intro::SkipMode) {
        self.skip_mode = mode;
        self.apply_play_timing();
    }

    /// lazer's play clock, once lazer mode has its scene.
    pub(super) fn lazer_timing(&self) -> Option<crate::lazer_play::skip::PlayTiming> {
        (self.render_mode == RenderMode::Lazer).then_some(())?;
        self.lazer.scene.as_ref().map(|scene| scene.timing())
    }

    /// The play start and skip of the active render mode: lazer's clock
    /// start and skip rules (stable's recorded click for `Follow`), else
    /// stable's.
    pub(super) fn apply_play_timing(&mut self) {
        let rate = f64::from(self.rate);
        match self.lazer_timing() {
            Some(timing) => {
                self.play_start_ms = timing.start as f32;
                let recorded = self.opening.recorded
                    .and_then(|(_, jump)| jump)
                    .map(|(click, _)| click)
                    .filter(|_| !self.lazer.lazer_replay);
                self.skip = timing.skip(self.skip_mode, recorded, rate);
            }
            None => {
                self.play_start_ms = self.opening.start;
                self.skip = self.opening.skip(self.skip_mode, rate);
            }
        }
    }

    pub fn skip(&self) -> Option<crate::intro::Skip> { self.skip }

    /// Video time since the start of gameplay, excluding the skipped cut.
    pub(super) fn video_elapsed_ms(&self, now_ms: f32) -> f32 {
        crate::intro::Skip::video_elapsed(
            self.skip, f64::from(now_ms), f64::from(self.play_start_ms), f64::from(self.rate),
        ) as f32
    }
}
