use std::time::{Duration, Instant};

use mixora_core::FrameRate;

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
        const SPIN: Duration = Duration::from_millis(1);
        let remaining = deadline.saturating_duration_since(Instant::now());
        if let Some(sleep) = remaining.checked_sub(SPIN) {
            #[cfg(target_os = "macos")]
            {
                // A dispatch deadline uses the monotonic clock. No producer
                // signals this semaphore, so the timeout is the wake-up.
                thread_local! {
                    static TIMER: dispatch2::DispatchRetained<dispatch2::DispatchSemaphore> =
                        dispatch2::DispatchSemaphore::new(0);
                }
                if let Ok(timeout) = dispatch2::DispatchTime::try_from(sleep) {
                    TIMER.with(|timer| {
                        let _ = timer.wait(timeout);
                    });
                } else {
                    std::thread::sleep(sleep);
                }
            }
            #[cfg(not(target_os = "macos"))]
            std::thread::sleep(sleep);
        }
        while Instant::now() < deadline {
            std::hint::spin_loop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_respects_future_and_expired_deadlines() {
        let deadline = Instant::now() + Duration::from_millis(5);
        FrameClock::wait_until(deadline);
        assert!(Instant::now() >= deadline);
        FrameClock::wait_until(deadline);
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
