use std::fmt;
use std::time::Duration;

/// Timing for a run of the engine loop.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub rendered: u64,
    /// Frames whose time slot passed before they could be rendered.
    pub dropped: u64,
    pub media_total: Duration,
    pub media_max: Duration,
    pub render_total: Duration,
    pub render_max: Duration,
}

impl FrameStats {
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
