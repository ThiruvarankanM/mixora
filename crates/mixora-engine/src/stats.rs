use std::fmt;
use std::time::Duration;

/// Timing for a run of the engine loop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub rendered: u64,
    /// Frames whose time slot passed before they could be rendered.
    pub dropped: u64,
    pub wake_misses: u64,
    pub command_misses: u64,
    pub media_misses: u64,
    pub render_misses: u64,
    pub media_total: Duration,
    pub media_max: Duration,
    pub render_total: Duration,
    pub render_max: Duration,
}

impl FrameStats {
    /// Split the skipped interval [first, next) at phase boundaries.
    pub(crate) fn record_misses(
        &mut self,
        first: u64,
        awake: u64,
        captured: u64,
        began: u64,
        next: u64,
    ) {
        let wake = awake.clamp(first, next);
        let commands = captured.clamp(wake, next);
        let media = began.clamp(commands, next);
        self.wake_misses += wake - first;
        self.command_misses += commands - wake;
        self.media_misses += media - commands;
        self.render_misses += next - media;
        self.dropped += next - first;
    }

    pub fn record(&mut self, render_time: Duration) {
        self.rendered += 1;
        self.render_total += render_time;
        self.render_max = self.render_max.max(render_time);
    }

    pub fn media_mean(&self) -> Duration {
        u32::try_from(self.rendered)
            .ok()
            .filter(|&n| n > 0)
            .map_or(Duration::ZERO, |n| self.media_total / n)
    }

    pub fn render_mean(&self) -> Duration {
        u32::try_from(self.rendered)
            .ok()
            .filter(|&n| n > 0)
            .map_or(Duration::ZERO, |n| self.render_total / n)
    }
}

impl fmt::Display for FrameStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "rendered {} frames, dropped {}, render mean {:.2?}, max {:.2?}",
            self.rendered,
            self.dropped,
            self.render_mean(),
            self.render_max
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partitions_skips_and_caps_at_run_end() {
        let mut stats = FrameStats::default();
        stats.record_misses(1, 0, 0, 0, 1);
        assert_eq!(stats, FrameStats::default());
        stats.record_misses(2, 4, 5, 7, 10);
        stats.record_misses(11, 10, 14, 15, 12);
        assert_eq!(stats.wake_misses, 2);
        assert_eq!(stats.command_misses, 2);
        assert_eq!(stats.media_misses, 2);
        assert_eq!(stats.render_misses, 3);
        assert_eq!(stats.dropped, 9);
    }

    #[test]
    fn tracks_mean_and_max() {
        let mut stats = FrameStats::default();
        assert_eq!(stats.render_mean(), Duration::ZERO);
        stats.record(Duration::from_millis(2));
        stats.record(Duration::from_millis(4));
        assert_eq!(stats.rendered, 2);
        assert_eq!(stats.render_mean(), Duration::from_millis(3));
        assert_eq!(stats.render_max, Duration::from_millis(4));
    }
}
