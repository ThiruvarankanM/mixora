use std::collections::VecDeque;
use std::time::Instant;

use mixora_core::{Action, Event, InputId};
use mixora_media::Encoder;
use mixora_render::{PendingFrame, Readback};

use crate::{Engine, Finalizer, MAX_PENDING, Prepared};

/// Records one input to a file of its own. Nothing here makes a frame wait.
#[derive(Debug)]
pub(crate) struct InputRecorder {
    recording_id: u64,
    encoder: Encoder,
    readback: Readback,
    pending: VecDeque<(Instant, PendingFrame)>,
}

impl InputRecorder {
    /// Hands over the frames the GPU has finished, or `all` of them, and returns what went wrong.
    fn deliver(&mut self, all: bool) -> Option<String> {
        while let Some((_, frame)) = self.pending.front_mut()
            && (all || frame.is_ready())
            && let Some((captured, frame)) = self.pending.pop_front()
        {
            match frame.resolve() {
                Ok(frame) => self.encoder.push_captured_frame(frame, captured),
                Err(e) => return Some(e.to_string()),
            }
        }
        self.encoder.error()
    }
}

impl Engine {
    pub(crate) fn attach_input_recording(
        &mut self,
        mut events: Vec<Event>,
        (input, recording_id): (InputId, u64),
        prepared: Prepared,
    ) -> Vec<Event> {
        match prepared {
            Ok(encoder) => {
                let recorder = InputRecorder {
                    recording_id,
                    encoder,
                    readback: Readback::default(),
                    pending: VecDeque::new(),
                };
                self.input_recordings.insert(input, recorder);
            }
            Err(error) => {
                let error = error.to_string();
                events.extend(self.fail_input_recording(input, &error));
                events.extend(self.show.finish_recording(recording_id, Some(error)));
            }
        }
        self.publish(&events);
        events
    }

    pub(crate) fn record_inputs(&mut self, captured: Instant) {
        let mut failures = Vec::new();
        for (&input, recorder) in &mut self.input_recordings {
            if let Some(error) = recorder.deliver(false) {
                failures.push((input, error));
            } else if recorder.pending.len() < MAX_PENDING {
                let picture = self.show.input_composition(input);
                let inputs = self.show.inputs();
                let frame = self
                    .renderer
                    .submit_input(&picture, inputs, &recorder.readback);
                recorder.pending.push_back((captured, frame));
            }
        }
        for (input, error) in failures {
            let events = self.fail_input_recording(input, &error);
            self.publish(&events);
        }
    }

    fn fail_input_recording(&mut self, input: InputId, reason: &str) -> Vec<Event> {
        let stop = Action::StopInputRecording { input };
        let mut events = self.show.apply(stop).unwrap_or_default();
        for event in &mut events {
            if let Event::InputRecordingStopped { error, .. } = event {
                *error = Some(reason.to_owned());
            }
        }
        self.finish_input_recording(input, Some(reason.to_owned()));
        events
    }

    pub(crate) fn finish_input_recording(&mut self, input: InputId, failure: Option<String>) {
        if let Some(mut recorder) = self.input_recordings.remove(&input) {
            let lost = recorder.deliver(true);
            self.finishing.push(Finalizer {
                recording_id: Some(recorder.recording_id),
                failure: failure.or(lost),
                worker: recorder.encoder.finish(),
            });
        }
    }
}
