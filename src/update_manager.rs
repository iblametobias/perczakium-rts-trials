pub use crate::profiler::{PerformanceStats, Profiler};
use crate::sim_math::TICKS_PER_SECOND;
use std::time::{Duration, Instant};

use macroquad::color::colors;

pub const TICK_TIME: Duration = Duration::from_nanos(1_000_000_000 / TICKS_PER_SECOND as u64);

pub struct UpdateManager {
    profiler: Profiler,

    last_update: Instant,
    accumulator: Duration,
    text_update: Instant,
    text_value: Duration,
}

impl UpdateManager {
    pub fn new() -> Self {
        Self {
            profiler: Profiler::new(),
            last_update: Instant::now(),
            accumulator: Duration::ZERO,
            text_update: Instant::now(),
            text_value: Duration::ZERO,
        }
    }

    /// Consumes one tick if possible
    pub fn update(&mut self, mut update: impl FnMut()) {
        self.accumulator += self.last_update.elapsed();
        self.last_update = Instant::now();

        if self.accumulator < TICK_TIME {
            return;
        }

        self.profiler.measure_tick(|| {
            update();
        });

        self.accumulator -= TICK_TIME;
    }

    /// Like `update`, for ticks that arrive from outside: `ready` are waiting.
    /// Runs extra ticks to catch up when more than a small buffer piles up.
    /// `update` returns false if it could not run a tick yet.
    pub fn update_buffered(&mut self, mut ready: usize, mut update: impl FnMut() -> bool) {
        const BUFFER: usize = 3;
        const MAX_PER_FRAME: usize = 4;

        self.accumulator += self.last_update.elapsed();
        self.last_update = Instant::now();

        for _ in 0..MAX_PER_FRAME {
            if ready == 0 || (self.accumulator < TICK_TIME && ready <= BUFFER) {
                break;
            }
            let start = Instant::now();
            if !update() {
                break;
            }
            self.profiler.record_tick(start.elapsed());
            self.accumulator = self.accumulator.saturating_sub(TICK_TIME);
            ready -= 1;
        }
        // waiting on the network must not turn into a fast-forward later
        self.accumulator = self.accumulator.min(TICK_TIME);
    }

    /// Draws the profiler overlay
    pub fn draw_profiler(&mut self) {
        if self.text_update.elapsed() > Duration::from_millis(200) {
            self.text_update = Instant::now();
            self.text_value = self.profiler.latest();
        }
        macroquad::text::draw_text(
            &format!("{:.2?}", self.text_value),
            12.0,
            22.0,
            20.0,
            colors::RED,
        );
    }

    /// Returns the current profiler and replaces it with a new empty one
    pub fn take_profiler(&mut self) -> Profiler {
        std::mem::replace(&mut self.profiler, Profiler::new())
    }

    /// Resets the update timer and accumulator
    pub fn reset(&mut self) {
        self.last_update = Instant::now();
        self.accumulator = Duration::ZERO;
    }

    pub fn get_alpha(&self) -> f32 {
        (self.accumulator.as_secs_f32() / TICK_TIME.as_secs_f32()).min(1.0)
    }
}

impl Default for UpdateManager {
    fn default() -> Self {
        Self::new()
    }
}
