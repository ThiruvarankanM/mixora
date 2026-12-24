use std::collections::VecDeque;
use std::time::Instant;

use mixora_core::{FrameRate, InputSource, Show};
use mixora_media::{AudioMixer, Guests, Return, VideoSpec};
use mixora_render::{Output, PendingFrame, Renderer};

const MAX_WIDTH: u32 = 960;
const MAX_FPS: u32 = 30;
const MAX_PENDING: usize = 2;

/// Program on its way to the guests. Nothing here makes a frame wait.
#[derive(Debug, Default)]
pub(crate) struct Returns {
    pending: VecDeque<(Instant, VideoSpec, PendingFrame)>,
}

impl Returns {
    /// Sends the guests the frame just rendered, if it is one they get.
    pub fn capture(
        &mut self,
        renderer: &mut Renderer,
        guests: &Guests,
        rate: FrameRate,
        frame: u64,
        captured: Instant,
    ) {
        while let Some((_, _, picture)) = self.pending.front_mut()
            && picture.is_ready()
            && let Some((captured, spec, picture)) = self.pending.pop_front()
        {
            if let Ok(picture) = picture.resolve() {
                guests.show(picture, spec, captured);
            }
        }
        let every = rate.num.div_ceil(rate.den * MAX_FPS);
        if !frame.is_multiple_of(u64::from(every))
            || self.pending.len() == MAX_PENDING
            || !guests.are_watching()
        {
            return;
        }
        let (width, height) = small(renderer.size());
        let spec = VideoSpec {
            width,
            height,
            fps_num: rate.num,
            fps_den: rate.den * every,
        };
        let picture = renderer.submit_small(Output::Program, width, height);
        self.pending.push_back((captured, spec, picture));
    }
}

/// Even, because the encoder halves the size of the colours.
fn small((width, height): (u32, u32)) -> (u32, u32) {
    let small = width.min(MAX_WIDTH);
    let even = |pixels: u32| (pixels & !1).max(2);
    (even(small), even(height * small / width))
}

/// Every guest hears a bus without themselves.
pub(crate) fn mix(show: &Show, guests: &Guests, audio: &AudioMixer) {
    let returns = show.inputs().iter().filter_map(|input| {
        let InputSource::Guest { key, .. } = &input.source else {
            return None;
        };
        Some(Return {
            key: input.id.0,
            bus: input.audio.hears as u32,
            listener: guests.listener(key)?,
        })
    });
    audio.set_returns(returns.collect());
}

#[cfg(test)]
mod tests {
    use super::small;

    #[test]
    fn guests_get_a_smaller_picture_of_the_same_shape() {
        assert_eq!(small((1920, 1080)), (960, 540));
        assert_eq!(small((1080, 1920)), (960, 1706));
        assert_eq!(small((640, 361)), (640, 360));
    }
}
