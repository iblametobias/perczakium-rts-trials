use std::{
    collections::VecDeque,
    fmt::Display,
    time::{Duration, Instant},
};

const MAX_SAMPLES: usize = 8192;

pub struct Profiler {
    tick_times: VecDeque<Duration>,
}

impl Profiler {
    pub fn new() -> Self {
        Self {
            tick_times: VecDeque::new(),
        }
    }

    pub fn sample_count(&self) -> usize {
        self.tick_times.len()
    }

    pub fn latest(&self) -> Duration {
        self.tick_times.back().copied().unwrap_or_default()
    }

    pub fn record_tick(&mut self, time: Duration) {
        if self.tick_times.len() == MAX_SAMPLES {
            self.tick_times.pop_front();
        }
        self.tick_times.push_back(time);
    }

    pub fn measure_tick(&mut self, mut tick: impl FnMut()) {
        let t = Instant::now();
        tick();
        self.record_tick(t.elapsed());
    }

    pub fn get_stats(self) -> PerformanceStats {
        let mut stats = PerformanceStats::default();
        let mut t: Vec<_> = self.tick_times.into();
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_only_the_latest_samples() {
        let mut profiler = Profiler::new();
        for n in 0..MAX_SAMPLES + 3 {
            profiler.record_tick(Duration::from_nanos(n as u64));
        }
        assert_eq!(profiler.sample_count(), MAX_SAMPLES);
        assert_eq!(
            profiler.latest(),
            Duration::from_nanos((MAX_SAMPLES + 2) as u64)
        );
        assert_eq!(
            profiler.get_stats().max,
            Duration::from_nanos((MAX_SAMPLES + 2) as u64)
        );
    }
}
