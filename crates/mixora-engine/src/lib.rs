//! Mixora real-time engine: owns the show and drives one rendered frame per clock tick.

mod clock;
mod stats;

use std::time::{Duration, Instant};

use mixora_core::{Action, ActionError, Event, Show};
use mixora_render::{RenderError, Renderer};

pub use clock::FrameClock;
pub use stats::FrameStats;

#[derive(Debug)]
pub struct Engine {
    show: Show,
    renderer: Renderer,
}

impl Engine {
    /// Opens the GPU at the show's output size.
    pub fn new(show: Show) -> Result<Self, RenderError> {
        let format = show.format();
        let renderer = Renderer::new(format.width, format.height)?;
        Ok(Self { show, renderer })
    }

    pub fn show(&self) -> &Show {
        &self.show
    }

    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    pub fn apply(&mut self, action: Action) -> Result<Vec<Event>, ActionError> {
        self.show.apply(action)
    }

    /// Renders program output in real time for `duration`.
    ///
    /// `tick` runs before each frame with the frame number, and is where callers
    /// inject actions. Frames that miss their slot are counted as dropped, and the
    /// show still advances for them so transitions keep wall-clock timing.
    pub fn run_for(
        &mut self,
        duration: Duration,
        mut tick: impl FnMut(u64, &mut Show),
    ) -> Result<FrameStats, RenderError> {
        let start = Instant::now();
        let clock = FrameClock::new(self.show.format().frame_rate, start);
        let total = clock.frame_at(start + duration);
        let mut stats = FrameStats::default();
        let mut frame = 0;
        while frame < total {
            FrameClock::wait_until(clock.deadline(frame));
            tick(frame, &mut self.show);

            let began = Instant::now();
            self.renderer
                .render(&self.show.program_composition(), self.show.inputs())?;
            self.renderer.wait()?;
            stats.record(began.elapsed());
            self.show.advance_frame();

            let next = (frame + 1).max(clock.frame_at(Instant::now())).min(total);
            for _ in frame + 1..next {
                self.show.advance_frame();
                stats.dropped += 1;
            }
            frame = next;
        }
        Ok(stats)
    }
}
