pub use crate::profiler::{PerformanceStats, Profiler};
use crate::sim_math::TICKS_PER_SECOND;
use std::time::{Duration, Instant};

use macroquad::color::colors;

mod buffered;
use buffered::BufferedClock;

pub const TICK_TIME: Duration = Duration::from_nanos(1_000_000_000 / TICKS_PER_SECOND as u64);

pub struct UpdateManager {
    profiler: Profiler,

    last_update: Instant,
    accumulator: Duration,
    buffered: Option<BufferedClock>,
    text_update: Instant,
    text_value: Duration,
}

impl UpdateManager {
    pub fn new() -> Self {
        Self {
            profiler: Profiler::new(),
            last_update: Instant::now(),
            accumulator: Duration::ZERO,
            buffered: None,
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

    /// Play externally supplied ticks through a presentation-only jitter buffer.
    pub fn update_buffered(&mut self, ready: usize, mut update: impl FnMut() -> bool) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_update);
        self.last_update = now;

        let profiler = &mut self.profiler;
        self.buffered.get_or_insert_with(BufferedClock::default).advance(
            elapsed,
            ready,
            || {
                let start = Instant::now();
                update().then(|| {
                    let cost = start.elapsed();
                    profiler.record_tick(cost);
                    cost
                })
            },
        );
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
        if let Some(clock) = &self.buffered {
            macroquad::text::draw_text(
                &format!(
                    "Net: {} queued | {} | network waits {} | flow waits {}",
                    clock.ready,
                    clock.state.label(),
                    clock.network_waits,
                    clock.flow_waits,
                ),
                12.0,
                42.0,
                18.0,
                colors::WHITE,
            );
        }
    }

    /// Returns the current profiler and replaces it with a new empty one
    pub fn take_profiler(&mut self) -> Profiler {
        std::mem::replace(&mut self.profiler, Profiler::new())
    }

    /// Resets the update timer and accumulator
    pub fn reset(&mut self) {
        self.last_update = Instant::now();
        self.accumulator = Duration::ZERO;
        self.buffered = None;
    }

    pub fn get_alpha(&self) -> f32 {
        self.buffered.as_ref().map_or_else(
            || (self.accumulator.as_secs_f32() / TICK_TIME.as_secs_f32()).min(1.0),
            BufferedClock::alpha,
        )
    }
}

impl Default for UpdateManager {
    fn default() -> Self {
        Self::new()
    }
}
