//! Mixora real-time engine: owns the show and drives one rendered frame per clock tick.

mod clock;
mod stats;

use std::collections::HashMap;
use std::time::{Duration, Instant};

use mixora_core::{Action, ActionError, Event, InputId, InputSource, Show};
use mixora_media::MediaError;
use mixora_render::{RenderError, Renderer};
use thiserror::Error;

pub use clock::FrameClock;
pub use stats::FrameStats;

/// Why an input's media could not be shown. The input stays in the show and is drawn as nothing.
#[derive(Debug, Error)]
pub enum LoadError {
    #[error(transparent)]
    Media(#[from] MediaError),
    #[error(transparent)]
    Render(#[from] RenderError),
}

#[derive(Debug)]
pub struct Engine {
    show: Show,
    renderer: Renderer,
    load_errors: HashMap<InputId, LoadError>,
}

impl Engine {
    /// Opens the GPU at the show's output size.
    pub fn new(show: Show) -> Result<Self, RenderError> {
        let format = show.format();
        let renderer = Renderer::new(format.width, format.height)?;
        let mut engine = Self {
            show,
            renderer,
            load_errors: HashMap::new(),
        };
        let ids: Vec<InputId> = engine.show.inputs().iter().map(|i| i.id).collect();
        for id in ids {
            engine.load_media(id);
        }
        Ok(engine)
    }

    pub fn show(&self) -> &Show {
        &self.show
    }

    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    /// The last media load failure for `input`, if any.
    pub fn load_error(&self, input: InputId) -> Option<&LoadError> {
        self.load_errors.get(&input)
    }

    /// Applies an action, then loads or frees media for added or removed inputs.
    /// Media failures do not fail the action; see [`Engine::load_error`].
    pub fn apply(&mut self, action: Action) -> Result<Vec<Event>, ActionError> {
        let events = self.show.apply(action)?;
        for event in &events {
            match *event {
                Event::InputAdded { input } => self.load_media(input),
                Event::InputRemoved { input } => {
                    self.renderer.remove_frame(input);
                    self.load_errors.remove(&input);
                }
                _ => {}
            }
        }
        Ok(events)
    }

    fn load_media(&mut self, id: InputId) {
        let Some(InputSource::Image { path }) = self.show.input(id).map(|i| &i.source) else {
            return;
        };
        let result = mixora_media::load_image(path)
            .map_err(LoadError::from)
            .and_then(|frame| {
                self.renderer
                    .set_frame(id, frame.width, frame.height, &frame.rgba)
                    .map_err(LoadError::from)
            });
        match result {
            Ok(()) => self.load_errors.remove(&id),
            Err(e) => self.load_errors.insert(id, e),
        };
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
