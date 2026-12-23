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
        // Long relative sleeps can overshoot by several frame periods on
        // macOS. Recheck the original deadline after each short interval.
        // Never accumulate relative delays or extend the busy-spin window.
        while let Some(sleep) = sleep_interval(
            deadline.saturating_duration_since(Instant::now()),
            SPIN,
            cfg!(target_os = "macos"),
        ) {
            std::thread::sleep(sleep);
        }
        while Instant::now() < deadline {
            std::hint::spin_loop();
        }
    }
}

fn sleep_interval(remaining: Duration, spin: Duration, sliced: bool) -> Option<Duration> {
    let delay = remaining.checked_sub(spin)?;
    if delay.is_zero() {
        return None;
    }
    Some(if sliced {
        delay.min(Duration::from_millis(2))
    } else {
        delay
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_intervals_preserve_the_final_spin_window() {
        let ms = Duration::from_millis;
        assert_eq!(sleep_interval(ms(16), ms(1), true), Some(ms(2)));
        assert_eq!(sleep_interval(ms(16), ms(1), false), Some(ms(15)));
        for sliced in [false, true] {
            assert_eq!(sleep_interval(ms(2), ms(1), sliced), Some(ms(1)));
            assert_eq!(sleep_interval(ms(1), ms(1), sliced), None);
            assert_eq!(sleep_interval(Duration::ZERO, ms(1), sliced), None);
        }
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
