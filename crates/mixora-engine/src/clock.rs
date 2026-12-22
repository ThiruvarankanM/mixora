use std::time::{Duration, Instant};

use mixora_core::FrameRate;

const SPIN: Duration = Duration::from_millis(1);

/// Compensate for recent timer overshoot without extending the busy spin.
pub(crate) struct Pacer {
    guard: Duration,
}

impl Pacer {
    pub(crate) fn new() -> Self {
        Self { guard: SPIN }
    }

    fn observe(&mut self, overshoot: Duration) {
        // Respond immediately to late timers, then decay over successive frames.
        let decayed = self.guard.saturating_sub(Duration::from_micros(125));
        self.guard = overshoot.max(decayed).clamp(SPIN, Duration::from_millis(6));
    }

    pub(crate) fn wait(&mut self, deadline: Instant) {
        let now = Instant::now();
        let remaining = deadline.saturating_duration_since(now);
        if remaining > self.guard {
            let sleep = remaining - self.guard;
            std::thread::sleep(sleep);
            self.observe(now.elapsed().saturating_sub(sleep));
        } else {
            self.observe(Duration::ZERO);
        }
        while deadline.saturating_duration_since(Instant::now()) > SPIN {
            std::thread::yield_now();
        }
        while Instant::now() < deadline {
            std::hint::spin_loop();
        }
    }
}

/// Maps frame numbers to wall-clock deadlines from a fixed start, so timing never drifts.
#[derive(Debug, Clone, Copy)]
pub struct FrameClock {
    rate: FrameRate,
    start: Instant,
}

impl FrameClock {
    pub fn new(rate: FrameRate, start: Instant) -> Self {
        Self { rate, start }
    }

    /// When frame `frame` should start, rounded up to the first nanosecond of its slot.
    pub fn deadline(&self, frame: u64) -> Instant {
        let nanos = (u128::from(frame) * u128::from(self.rate.den) * 1_000_000_000)
            .div_ceil(u128::from(self.rate.num));
        self.start + Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
    }

    /// The frame whose time slot contains `at`.
    pub fn frame_at(&self, at: Instant) -> u64 {
        let nanos = at.saturating_duration_since(self.start).as_nanos();
        let frame = nanos * u128::from(self.rate.num) / (u128::from(self.rate.den) * 1_000_000_000);
        u64::try_from(frame).unwrap_or(u64::MAX)
    }

    /// Sleeps most of the way, then spins for the last stretch for sub-millisecond accuracy.
    pub fn wait_until(deadline: Instant) {
        Pacer::new().wait(deadline);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_timer_compensation_is_bounded_and_decays() {
        let mut pacer = Pacer::new();
        pacer.observe(Duration::from_millis(30));
        assert_eq!(pacer.guard, Duration::from_millis(6));
        pacer.observe(Duration::ZERO);
        assert_eq!(pacer.guard, Duration::from_micros(5875));
        for _ in 0..50 {
            pacer.observe(Duration::ZERO);
        }
        assert_eq!(pacer.guard, SPIN);
    }

    #[test]
    fn deadlines_follow_exact_rate() {
        let start = Instant::now();
        let clock = FrameClock::new(FrameRate::FPS_59_94, start);
        assert_eq!(clock.deadline(0), start);
        assert_eq!(clock.deadline(60_000) - start, Duration::from_secs(1001));
    }

    #[test]
    fn frame_at_is_inverse_of_deadline() {
        let start = Instant::now();
        let clock = FrameClock::new(FrameRate::FPS_29_97, start);
        for frame in [0, 1, 29, 30, 1799, 107_892] {
            assert_eq!(clock.frame_at(clock.deadline(frame)), frame);
            let just_before = clock
                .deadline(frame + 1)
                .checked_sub(Duration::from_nanos(1))
                .unwrap();
            assert_eq!(clock.frame_at(just_before), frame);
        }
    }

    #[test]
    fn times_before_start_are_frame_zero() {
        let start = Instant::now() + Duration::from_secs(5);
        let clock = FrameClock::new(FrameRate::FPS_60, start);
        assert_eq!(clock.frame_at(Instant::now()), 0);
    }
}
