//! Presentation-only clock for deterministic lockstep. Never drops a tick.

use std::time::Duration;

use super::TICK_TIME;

/// Start/resume with three complete frames (two remain after the first step).
const START_BUFFER: usize = 3;
const MAX_TICKS_PER_FRAME: usize = 2;
const SECOND_TICK_BUDGET: Duration = Duration::from_millis(6);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum PlaybackState {
    #[default]
    Priming,
    Playing,
    NetworkWait,
    FlowWait,
}

impl PlaybackState {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Priming => "buffering",
            Self::Playing => "playing",
            Self::NetworkWait => "network wait",
            Self::FlowWait => "flow wait",
        }
    }
}

#[derive(Default)]
pub(super) struct BufferedClock {
    phase: Duration,
    pub(super) state: PlaybackState,
    pub(super) ready: usize,
    pub(super) network_waits: usize,
    pub(super) flow_waits: usize,
}

impl BufferedClock {
    pub(super) fn alpha(&self) -> f32 {
        (self.phase.as_secs_f32() / TICK_TIME.as_secs_f32()).min(1.0)
    }

    /// The step callback returns its CPU time, or None if the next tick is
    /// blocked on its deterministic flow-field apply barrier.
    pub(super) fn advance(
        &mut self,
        elapsed: Duration,
        ready: usize,
        mut step: impl FnMut() -> Option<Duration>,
    ) {
        self.ready = ready;
        match self.state {
            PlaybackState::Priming | PlaybackState::NetworkWait => {
                if ready < START_BUFFER {
                    return;
                }
                // Do not include time spent waiting in the tick debt.
                self.phase = TICK_TIME;
            }
            PlaybackState::FlowWait => {
                // Retry the same tick, without accumulating catch-up debt.
                self.phase = TICK_TIME;
            }
            PlaybackState::Playing => {
                // The queue naturally oscillates by one frame between arrivals.
                // Include interpolation phase and allow a half-tick dead band.
                // The target is a 2.5-tick usable playout reserve.
                let reserve = ready as f64 + 1.0 - f64::from(self.alpha());
                let error = reserve - 2.5;
                let correction = error.signum() * (error.abs() - 0.5).max(0.0) * 0.05;
                let rate = 1.0 + correction.clamp(-0.1, 0.1);

                // A long rendering hitch must not trigger a simulation burst.
                // Keep the queued frames and catch up gradually instead.
                self.phase = if elapsed >= TICK_TIME * 2 {
                    TICK_TIME
                } else {
                    (self.phase + elapsed.mul_f64(rate)).min(TICK_TIME * 2)
                };
            }
        }

        for _ in 0..MAX_TICKS_PER_FRAME {
            if self.phase < TICK_TIME {
                break;
            }
            if self.ready == 0 {
                if self.state != PlaybackState::NetworkWait {
                    self.network_waits += 1;
                }
                self.state = PlaybackState::NetworkWait;
                self.phase = TICK_TIME;
                return;
            }
            let Some(cost) = step() else {
                if self.state != PlaybackState::FlowWait {
                    self.flow_waits += 1;
                }
                self.state = PlaybackState::FlowWait;
                self.phase = TICK_TIME;
                return;
            };

            self.ready -= 1;
            self.phase -= TICK_TIME;
            self.state = PlaybackState::Playing;

            // Only pay for a second tick on a low-FPS frame if the first
            // was cheap. Never run multiple ticks solely because frames arrived.
            if cost > SECOND_TICK_BUDGET {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: Duration = Duration::from_millis(1);
    const FRAME: Duration = Duration::from_millis(10);

    #[test]
    fn waits_for_a_real_startup_buffer() {
        let mut clock = BufferedClock::default();
        for ready in 0..START_BUFFER {
            clock.advance(TICK_TIME, ready, || panic!("started too early"));
            assert_eq!(clock.alpha(), 0.0);
        }
        let mut steps = 0;
        clock.advance(TICK_TIME, START_BUFFER, || {
            steps += 1;
            Some(FAST)
        });
        assert_eq!(steps, 1);
        assert_eq!(clock.ready, 2);
        assert_eq!(clock.alpha(), 0.0);
        assert_eq!(clock.state, PlaybackState::Playing);
    }

    #[test]
    fn queued_burst_does_not_trigger_extra_steps() {
        let mut clock = BufferedClock::default();
        clock.advance(FRAME, START_BUFFER, || Some(FAST));
        clock.advance(FRAME, 20, || panic!("stepped before tick deadline"));
        assert!(clock.alpha() > 0.0 && clock.alpha() < 1.0);
        clock.advance(Duration::from_secs(2), 20, || Some(FAST));
        assert_eq!(clock.ready, 19);
        assert_eq!(clock.alpha(), 0.0);
    }

    #[test]
    fn jitter_within_reserve_never_stalls_or_skips() {
        let mut clock = BufferedClock::default();
        let mut ready = START_BUFFER;
        let mut stepped = 0;
        clock.advance(Duration::ZERO, ready, || {
            stepped += 1;
            Some(FAST)
        });
        ready = clock.ready;

        // Every second delivery is 30 ms late, followed by a 20 ms gap.
        for ms in (10..=5_000).step_by(10) {
            if ms % 100 == 80 || ms % 100 == 0 {
                ready += 1;
            }
            clock.advance(FRAME, ready, || {
                stepped += 1;
                Some(FAST)
            });
            ready = clock.ready;
        }
        assert_eq!(clock.network_waits, 0);
        assert_eq!(clock.flow_waits, 0);
        assert_eq!(stepped + ready, START_BUFFER + 100);
        assert!((98..=103).contains(&stepped));
    }

    #[test]
    fn underrun_refills_instead_of_draining_each_arrival() {
        let mut clock = BufferedClock::default();
        clock.advance(FRAME, START_BUFFER, || Some(FAST));
        clock.advance(TICK_TIME, 0, || panic!("missing frame"));
        clock.advance(TICK_TIME, 0, || panic!("missing frame"));
        assert_eq!(clock.state, PlaybackState::NetworkWait);
        assert_eq!(clock.alpha(), 1.0);
        assert_eq!(clock.network_waits, 1);
        clock.advance(TICK_TIME, 2, || panic!("refill incomplete"));
        clock.advance(TICK_TIME, 3, || Some(FAST));
        assert_eq!(clock.state, PlaybackState::Playing);
        assert_eq!(clock.ready, 2);
        assert_eq!(clock.alpha(), 0.0);
    }

    #[test]
    fn flow_barrier_keeps_the_tick_and_drops_wall_clock_debt() {
        let mut clock = BufferedClock::default();
        clock.advance(FRAME, START_BUFFER, || None);
        clock.advance(Duration::from_secs(1), 10, || None);
        assert_eq!(clock.state, PlaybackState::FlowWait);
        assert_eq!(clock.ready, 10);
        assert_eq!(clock.flow_waits, 1);
        assert_eq!(clock.network_waits, 0);
        clock.advance(Duration::from_secs(1), 10, || Some(FAST));
        assert_eq!(clock.ready, 9);
        assert_eq!(clock.alpha(), 0.0);
    }

    #[test]
    fn expensive_ticks_do_not_chain_on_one_frame() {
        let mut clock = BufferedClock::default();
        clock.advance(FRAME, START_BUFFER, || Some(FAST));
        clock.advance(TICK_TIME / 2, 10, || panic!("not due"));
        clock.advance(TICK_TIME * 3 / 2, 10, || Some(Duration::from_millis(12)));
        assert_eq!(clock.ready, 9);
    }
}
