use serde::{Deserialize, Serialize};

/// Exact frame rate as a ratio, so 59.94 fps is `60000/1001` without rounding drift.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRate {
    pub num: u32,
    pub den: u32,
}

impl FrameRate {
    pub const FPS_23_976: Self = Self::new(24_000, 1001);
    pub const FPS_24: Self = Self::new(24, 1);
    pub const FPS_25: Self = Self::new(25, 1);
    pub const FPS_29_97: Self = Self::new(30_000, 1001);
    pub const FPS_30: Self = Self::new(30, 1);
    pub const FPS_50: Self = Self::new(50, 1);
    pub const FPS_59_94: Self = Self::new(60_000, 1001);
    pub const FPS_60: Self = Self::new(60, 1);

    pub const fn new(num: u32, den: u32) -> Self {
        Self { num, den }
    }

    pub fn as_f64(self) -> f64 {
        f64::from(self.num) / f64::from(self.den)
    }

    /// Duration of frame `n` from the start, in nanoseconds, computed without accumulating error.
    pub fn frame_start_nanos(self, frame: u64) -> u128 {
        u128::from(frame) * u128::from(self.den) * 1_000_000_000 / u128::from(self.num)
    }

    /// Number of whole frames covering `millis`, rounded up, at least 1.
    pub fn frames_for_millis(self, millis: u32) -> u32 {
        let frames = (u64::from(millis) * u64::from(self.num)).div_ceil(1000 * u64::from(self.den));
        u32::try_from(frames.max(1)).unwrap_or(u32::MAX)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFormat {
    pub width: u32,
    pub height: u32,
    pub frame_rate: FrameRate,
}

impl VideoFormat {
    pub const HD_1080P60: Self = Self {
        width: 1920,
        height: 1080,
        frame_rate: FrameRate::FPS_60,
    };

    pub const fn is_valid(&self) -> bool {
        self.width > 0 && self.height > 0 && self.frame_rate.num > 0 && self.frame_rate.den > 0
    }
}

impl Default for VideoFormat {
    fn default() -> Self {
        Self::HD_1080P60
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntsc_frame_times_do_not_drift() {
        let rate = FrameRate::FPS_59_94;
        assert_eq!(rate.frame_start_nanos(60_000), 1001 * 1_000_000_000);
    }

    #[test]
    fn frames_for_millis_rounds_up_and_is_never_zero() {
        assert_eq!(FrameRate::FPS_60.frames_for_millis(500), 30);
        assert_eq!(FrameRate::FPS_60.frames_for_millis(10), 1);
        assert_eq!(FrameRate::FPS_60.frames_for_millis(0), 1);
        assert_eq!(FrameRate::FPS_59_94.frames_for_millis(1000), 60);
    }
}
