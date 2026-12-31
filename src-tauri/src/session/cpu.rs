//! The preview's CPU fallback, including deferred lighting and lazer tiles.

use super::{RenderMode, RenderSession};

impl RenderSession {
    /// Render the CPU frame into the canvas owned by the stage renderer.
    pub fn frame_prepare(&mut self, now_ms: f32) {
        self.prepare_cpu(now_ms, false);
    }

    /// Only stable gameplay can defer additive lights. All other frames stay complete.
    pub(crate) fn frame_prepare_split(&mut self, now_ms: f32) -> Vec<f64> {
        let split = (self.play_start_ms..self.duration_ms).contains(&now_ms);
        self.prepare_cpu(now_ms, split);
        self.renderer.light_commands(None)
    }

    pub(crate) fn frame_prepare_lazer(&mut self, now_ms: f32, limit: usize) -> Vec<u32> {
        if self.render_mode != RenderMode::Lazer {
            self.frame_prepare(now_ms);
            return Vec::new();
        }
        let end = self.duration_ms();
        self.score.selecting = now_ms < self.play_start_ms;
        let gameplay = (self.play_start_ms..end).contains(&now_ms);
        self.lazer.cancel_tiles();
        self.gpu_draw_list.clear();
        self.lazer.drawn = false;
        let mut params = self.collect_lazer_play_frame(now_ms.clamp(self.play_start_ms, end), true);
        [params.canvas_w, params.canvas_h] = self.render_size();
        let scale = self.render_scale();
        let lazer = &mut self.lazer;
        if scale != 1.0 {
            // Apply the GPU's pixel widths before partitioning so workers and
            // the frame owner paint from exactly the same commands.
            for layer in &mut lazer.blur_layers {
                layer.apply_render_scale(scale);
            }
            let children = lazer.blur_layers.iter_mut().flat_map(|layer| &mut layer.quads);
            for quad in lazer.quads.iter_mut().chain(children) {
                *quad = quad.at_render_scale(scale);
            }
        }
        if gameplay && limit >= 2 {
            lazer.pending = crate::render::lazer_cpu::tiles::Plan::new(
                [params.canvas_w as usize, params.canvas_h as usize],
                &self.gpu_skin,
                &lazer.quads,
                &lazer.blur_layers,
                lazer.stage.clone(),
                limit,
            );
        }
        // Render either the complete frame, or just the background under
        // the stage. The pending plan borrows no frame pixels across JS calls.
        let prefix = lazer.pending.as_ref().map_or(lazer.quads.len(), |_| lazer.stage.start);
        self.renderer.render_lazer_cpu(
            &params,
            &self.gpu_skin,
            &lazer.quads[..prefix],
            &lazer.blur_layers,
        );
        lazer.pending.as_ref().map_or_else(Vec::new, |plan| plan.worker_rects())
    }

    pub(crate) fn lazer_tile(&self, index: usize) -> Vec<u8> {
        let (Some(plan), Some(frame)) = (&self.lazer.pending, self.renderer.cpu_frame()) else {
            return Vec::new();
        };
        plan.pack(index, frame, &self.gpu_skin, &self.lazer.quads)
    }

    pub(crate) fn draw_lazer_tile(&mut self, index: usize) {
        if let (Some(plan), Some(frame)) = (&mut self.lazer.pending, self.renderer.cpu_frame_mut()) {
            plan.draw(index, frame, &self.gpu_skin, &self.lazer.quads);
        }
    }

    pub(crate) fn finish_lazer_frame(&mut self) -> bool {
        let (Some(plan), Some(frame)) = (self.lazer.pending.take(), self.renderer.cpu_frame_mut()) else {
            return false;
        };
        plan.finish(frame, &self.gpu_skin, &self.lazer.quads);
        true
    }

    pub(crate) fn cpu_light_band(&self, start: usize, end: usize) -> Vec<f64> {
        self.renderer.light_commands(Some((start, end)))
    }

    pub(crate) fn blend_cpu_rows(&mut self, start: usize, end: usize) {
        self.renderer.blend_cpu_rows(start, end);
    }

    fn prepare_cpu(&mut self, now_ms: f32, split: bool) {
        // Freeze song select and results at the active mode's gameplay boundaries.
        if self.render_mode == RenderMode::Lazer {
            self.frame_prepare_lazer(now_ms, 1);
            return;
        }
        self.lazer.cancel_tiles();
        self.score.selecting = now_ms < self.play_start_ms;
        let mut params = self.advance(now_ms.clamp(self.play_start_ms, self.duration_ms));
        // CPU geometry maps skin units directly to the physical canvas.
        [params.canvas_w, params.canvas_h] = self.render_size();
        let visible = &self.visible;
        self.renderer.render_cpu(
            &self.notes,
            &visible.hidden,
            &visible.held,
            &visible.reheld,
            &visible.dropped,
            &visible.missed,
            &params,
            split,
        );
    }

    pub(crate) fn cpu_frame(&self) -> Option<&tiny_skia::Pixmap> {
        self.renderer.cpu_frame()
    }
}
