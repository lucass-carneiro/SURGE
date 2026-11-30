/// Accumulates frame times and summarises them once per reporting window.
pub struct FrameStats {
    window: f32,
    elapsed: f32,
    frames: u32,
    worst: f32,
    warmed_up: bool,
}

impl FrameStats {
    pub fn new(window: f32) -> Self {
        Self {
            window,
            elapsed: 0.0,
            frames: 0,
            worst: 0.0,
            warmed_up: false,
        }
    }

    /// Records one frame of `dt` seconds. Returns a summary line when a window closes. The first
    /// window is discarded, because it contains startup and the texture upload.
    pub fn record(&mut self, dt: f32, sprites: u32) -> Option<String> {
        self.elapsed += dt;
        self.frames += 1;
        self.worst = self.worst.max(dt);

        if self.elapsed < self.window {
            return None;
        }

        let summary = self.warmed_up.then(|| {
            let mean = self.elapsed / self.frames as f32;
            format!(
                "{sprites} sprites: {:.1} fps, mean {:.2} ms, worst {:.2} ms over {} frames",
                1.0 / mean,
                mean * 1000.0,
                self.worst * 1000.0,
                self.frames
            )
        });

        self.warmed_up = true;
        self.elapsed = 0.0;
        self.frames = 0;
        self.worst = 0.0;
        summary
    }
}

#[cfg(test)]
#[path = "frame_stats_tests.rs"]
mod tests;
