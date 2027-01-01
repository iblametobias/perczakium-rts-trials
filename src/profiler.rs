use std::{
    fmt::Display,
    time::{Duration, Instant},
};

pub struct Profiler {
    tick_times: Vec<Duration>,
}

impl Profiler {
    pub fn new() -> Self {
        Self {
            tick_times: Vec::new(),
        }
    }

    pub fn sample_count(&self) -> usize {
        self.tick_times.len()
    }

    pub fn latest(&self) -> Duration {
        self.tick_times.last().copied().unwrap_or_default()
    }

    pub fn record_tick(&mut self, time: Duration) {
        self.tick_times.push(time);
    }

    pub fn measure_tick(&mut self, mut tick: impl FnMut()) {
        let t = Instant::now();
        tick();
        self.tick_times.push(t.elapsed());
    }

    pub fn get_stats(self) -> PerformanceStats {
        let mut stats = PerformanceStats::default();
        let mut t = self.tick_times;
        if t.is_empty() {
            return stats;
        }

        t.sort_unstable();

        let n = t.len();
        stats.avg = t.iter().sum::<Duration>() / n as u32;
        stats.med = t[n / 2];
        stats.p99 = t[n * 99 / 100];
        stats.max = t[n - 1];

        stats
    }
}

#[derive(Default)]
pub struct PerformanceStats {
    pub avg: Duration,
    pub med: Duration,
    pub p99: Duration,
    pub max: Duration,
}

impl Display for PerformanceStats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Average: {:.2?}, Median: {:.2?}, Worst 1%: {:.2?}",
            self.avg, self.med, self.p99
        )
    }
}
