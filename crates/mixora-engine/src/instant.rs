use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::thread::{self, JoinHandle};

use mixora_core::{InputId, InputSource, ReplayCamera};
use mixora_media::{Footage, FootagePlayer, FootageRecorder, MediaError, VideoSpec};
use mixora_render::{PendingFrame, Readback};

use crate::{Engine, LoadError, MAX_PENDING};

type Opened = Result<FootageRecorder, MediaError>;

/// Records cameras for instant replay and shows what was recorded.
#[derive(Debug, Default)]
pub(crate) struct InstantReplay {
    opening: Option<Receiver<Opened>>,
    cameras: Vec<Camera>,
    players: HashMap<InputId, FootagePlayer>,
    finishing: Vec<JoinHandle<Result<(), MediaError>>>,
}

#[derive(Debug, Default)]
struct Camera {
    recorder: Option<FootageRecorder>,
    footage: Option<Footage>,
    readback: Readback,
    pending: VecDeque<(u64, PendingFrame)>,
}

impl Camera {
    /// Hands over the pictures the GPU has finished, or `all` of them, and returns what went wrong.
    fn deliver(&mut self, all: bool) -> Option<String> {
        let recorder = self.recorder.as_ref()?;
        while let Some((_, picture)) = self.pending.front_mut()
            && (all || picture.is_ready())
            && let Some((frame, picture)) = self.pending.pop_front()
        {
            match picture.resolve() {
                Ok(picture) if recorder.has_room() => recorder.push(frame, picture),
                Ok(_) => {}
                Err(e) => return Some(e.to_string()),
            }
        }
        recorder.error()
    }
}

impl InstantReplay {
    /// Opens the files of every camera on another thread.
    pub fn start(&mut self, folder: PathBuf, cameras: Vec<ReplayCamera>, spec: VideoSpec) {
        self.finish();
        self.cameras.clear();
        let (sender, opening) = channel();
        self.opening = Some(opening);
        thread::spawn(move || {
            for (number, camera) in (1..).zip(cameras) {
                let folder = camera.folder.as_ref().unwrap_or(&folder);
                if sender
                    .send(FootageRecorder::create(folder, number, spec))
                    .is_err()
                {
                    break;
                }
            }
        });
    }

    /// Ends the recording. What was recorded can still be shown.
    pub fn finish(&mut self) {
        self.opening = None;
        for camera in &mut self.cameras {
            camera.deliver(true);
            camera.pending.clear();
            let recorder = camera.recorder.take();
            self.finishing.extend(recorder.map(FootageRecorder::finish));
        }
    }

    /// Waits until everything is written.
    pub fn wait(&mut self) {
        for writer in self.finishing.drain(..) {
            let _ = writer.join();
        }
    }

    pub fn forget(&mut self, input: InputId) {
        self.players.remove(&input);
    }
}

impl Engine {
    pub(crate) fn start_instant_replay(&mut self, folder: PathBuf, cameras: Vec<ReplayCamera>) {
        let format = self.show.format();
        let spec = VideoSpec {
            width: format.width,
            height: format.height,
            fps_num: format.frame_rate.num,
            fps_den: format.frame_rate.den,
        };
        self.instant.start(folder, cameras, spec);
        for input in self.show.inputs() {
            if matches!(input.source, InputSource::Replay { .. }) {
                self.renderer.remove_frame(input.id);
            }
        }
    }

    pub(crate) fn record_replay(&mut self) {
        self.instant
            .finishing
            .retain(|writer| !writer.is_finished());
        if !self.show.instant_replay().is_recording() {
            return;
        }
        let mut failures = Vec::new();
        // One camera a frame: the first picture of each needs new buffers, which takes time.
        let opened = self.instant.opening.as_ref();
        if let Some(recorder) = opened.and_then(|opening| opening.try_recv().ok()) {
            let number = self.instant.cameras.len() + 1;
            let recorder = recorder.map_err(|e| failures.push((number, e.to_string())));
            let recorder = recorder.ok();
            self.instant.cameras.push(Camera {
                footage: recorder.as_ref().map(FootageRecorder::footage),
                recorder,
                ..Camera::default()
            });
        }
        let frame = self.show.instant_replay().next();
        let inputs = self.show.instant_replay().cameras().iter();
        for ((number, camera), input) in (1..).zip(&mut self.instant.cameras).zip(inputs) {
            if let Some(error) = camera.deliver(false) {
                let recorder = camera.recorder.take();
                let writer = recorder.map(FootageRecorder::finish);
                self.instant.finishing.extend(writer);
                failures.push((number, error));
            }
            let ready = |recorder: &FootageRecorder| recorder.has_room();
            if camera.recorder.as_ref().is_some_and(ready)
                && camera.pending.len() < MAX_PENDING
                && self.show.input(input.input).is_some()
            {
                let picture = self.show.input_composition(input.input);
                let picture =
                    self.renderer
                        .submit_input(&picture, self.show.inputs(), &camera.readback);
                camera.pending.push_back((frame, picture));
            }
        }
        for (camera, error) in failures {
            let events = self.show.fail_replay_camera(camera, error);
            self.react(&events);
        }
    }

    pub(crate) fn show_replays(&mut self) {
        let format = self.show.format();
        for input in self.show.inputs() {
            let InputSource::Replay { angles } = &input.source else {
                continue;
            };
            let Some(frame) = self.show.replay_frame(input.id) else {
                continue;
            };
            let players = &mut self.instant.players;
            let player = players
                .entry(input.id)
                .or_insert_with(|| FootagePlayer::new(format.width, format.height));
            let footage = |&angle: &usize| self.instant.cameras.get(angle - 1)?.footage.clone();
            player.show(angles.iter().map(footage).collect(), frame);
            let shown = match player.picture() {
                None => continue,
                Some(Err(e)) => Err(LoadError::Playback(e)),
                Some(Ok(picture)) => {
                    let (width, height) = (picture.width, picture.height);
                    self.renderer
                        .set_frame(input.id, width, height, &picture.rgba)
                        .map_err(LoadError::from)
                }
            };
            match shown {
                Ok(()) => {
                    self.load_errors.remove(&input.id);
                    self.loaded.insert(input.id);
                }
                Err(error) => {
                    self.load_errors.insert(input.id, error);
                }
            }
        }
    }
}
