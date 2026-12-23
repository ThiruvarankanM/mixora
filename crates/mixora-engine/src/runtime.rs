use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use mixora_core::{Action, ActionError, Event, InputId, Show};
use mixora_render::RenderError;
use thiserror::Error;

use crate::{Engine, FrameStats, Meters};

/// Commands handled per frame, so a flood of requests cannot delay rendering.
const COMMANDS_PER_FRAME: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ControlError {
    #[error(transparent)]
    Action(#[from] ActionError),
    #[error("the engine has stopped")]
    Stopped,
}

#[derive(Debug, Clone, Default)]
pub struct Diagnostics {
    pub sources: HashMap<InputId, mixora_media::VideoStats>,
    pub recording: Option<mixora_media::EncoderStats>,
    pub streaming: Option<mixora_media::EncoderStats>,
    pub frames: FrameStats,
    pub input_errors: HashMap<InputId, String>,
    pub recording_queue: Option<(u64, u64)>,
    pub streaming_queue: Option<(u64, u64)>,
}

type Reply = Sender<Result<Vec<Event>, ActionError>>;

enum Command {
    OutputConfig(Sender<crate::OutputConfig>),
    Attach(Action, Box<crate::Prepared>, Reply),
    Apply(Action, Reply),
    Snapshot(Sender<Show>),
    Subscribe(Sender<Receiver<Event>>),
    Stats(Sender<FrameStats>),
    Diagnostics(Sender<Diagnostics>),
    Meters(Sender<Meters>),
    Stop,
}

/// Owns an engine running on its own thread. It stops when [`EngineHandle::stop`]
/// is called or the handle is dropped. Use [`EngineHandle::controller`] to send commands.
#[derive(Debug)]
pub struct EngineHandle {
    commands: Sender<Command>,
    output_lock: Arc<Mutex<()>>,
    thread: Option<JoinHandle<Result<FrameStats, RenderError>>>,
}

impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Command")
    }
}

/// A cloneable way to send commands to a running engine. Commands are handled
/// between frames. Output setup runs on the calling thread.
#[derive(Debug, Clone)]
pub struct Controller {
    commands: Sender<Command>,
    output_lock: Arc<Mutex<()>>,
}

impl Engine {
    /// Starts the engine on a dedicated render thread.
    pub fn spawn(show: Show) -> Result<EngineHandle, RenderError> {
        Ok(Engine::new(show)?.start())
    }

    /// Moves this engine to a dedicated render thread.
    pub fn start(mut self) -> EngineHandle {
        let (commands, inbox) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("mixora-engine".into())
            .spawn(move || {
                #[cfg(not(target_os = "macos"))]
                let mut run = || self.run(|_, engine| serve(engine, &inbox));
                #[cfg(target_os = "macos")]
                {
                    live_activity(|| self.run(|_, engine| serve(engine, &inbox)))
                }
                #[cfg(not(target_os = "macos"))]
                run()
            })
            .expect("spawning the engine thread");
        EngineHandle {
            commands,
            output_lock: Arc::default(),
            thread: Some(thread),
        }
    }
}

/// Limit the latency request to the engine thread's lifetime. The activity
/// ends synchronously on return and does not prevent idle system sleep.
#[cfg(target_os = "macos")]
fn live_activity<T>(run: impl FnOnce() -> T) -> T {
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
    use std::cell::Cell;
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

    let callback = Cell::new(Some(run));
    let result = Cell::new(None);
    let block = block2::StackBlock::new(|| {
        if let Some(run) = callback.take() {
            // Keep unwinding on the Rust side of the Objective-C call.
            result.set(Some(catch_unwind(AssertUnwindSafe(run))));
        }
    });
    NSProcessInfo::processInfo().performActivityWithOptions_reason_usingBlock(
        NSActivityOptions::UserInitiatedAllowingIdleSystemSleep
            | NSActivityOptions::LatencyCritical,
        &NSString::from_str("Mixora live video composition"),
        &block,
    );
    match result.take().expect("synchronous live activity") {
        Ok(value) => value,
        Err(payload) => resume_unwind(payload),
    }
}

fn serve(engine: &mut Engine, inbox: &Receiver<Command>) -> ControlFlow<()> {
    for command in inbox.try_iter().take(COMMANDS_PER_FRAME) {
        match command {
            Command::OutputConfig(reply) => {
                let _ = reply.send(engine.output_config());
            }
            Command::Attach(action, prepared, reply) => {
                let result = engine
                    .show
                    .apply(action)
                    .map(|events| engine.attach_output(events, *prepared));
                let _ = reply.send(result);
            }
            Command::Apply(action, reply) => {
                let _ = reply.send(engine.apply(action));
            }
            Command::Snapshot(reply) => {
                let _ = reply.send(engine.show().clone());
            }
            Command::Subscribe(reply) => {
                let _ = reply.send(engine.subscribe());
            }
            Command::Diagnostics(reply) => {
                let errors = engine
                    .load_errors
                    .iter()
                    .map(|(&id, error)| (id, error.to_string()))
                    .collect();
                let _ = reply.send(Diagnostics {
                    input_errors: errors,
                    frames: engine.stats(),
                    sources: engine
                        .players
                        .iter()
                        .map(|(&id, player)| (id, player.stats()))
                        .collect(),
                    recording: engine.recorder.as_ref().map(mixora_media::Encoder::stats),
                    streaming: engine.streamer.as_ref().map(mixora_media::Encoder::stats),
                    recording_queue: engine
                        .recorder
                        .as_ref()
                        .map(mixora_media::Encoder::queue_depth),
                    streaming_queue: engine
                        .streamer
                        .as_ref()
                        .map(mixora_media::Encoder::queue_depth),
                });
            }
            Command::Stats(reply) => {
                let _ = reply.send(engine.stats());
            }
            Command::Meters(reply) => {
                let _ = reply.send(engine.meters());
            }
            Command::Stop => return ControlFlow::Break(()),
        }
    }
    ControlFlow::Continue(())
}

impl Controller {
    fn ask<T>(&self, command: impl FnOnce(Sender<T>) -> Command) -> Result<T, ControlError> {
        let (reply, answer) = mpsc::channel();
        self.commands
            .send(command(reply))
            .map_err(|_| ControlError::Stopped)?;
        answer.recv().map_err(|_| ControlError::Stopped)
    }

    pub fn apply(&self, action: Action) -> Result<Vec<Event>, ControlError> {
        // Serialize output changes across controllers, without taking a lock on the
        // render thread. Validate before touching the destination file or network.
        let _guard = match action {
            Action::StartRecording { .. }
            | Action::StartStreaming { .. }
            | Action::StopRecording
            | Action::StopStreaming => Some(
                self.output_lock
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
            ),
            _ => None,
        };
        if matches!(
            action,
            Action::StartRecording { .. } | Action::StartStreaming { .. }
        ) {
            self.show()?.apply(action.clone())?;
            let config = self.ask(Command::OutputConfig)?;
            let prepared = Box::new(config.open(&action));
            return Ok(self.ask(|reply| Command::Attach(action, prepared, reply))??);
        }
        Ok(self.ask(|reply| Command::Apply(action, reply))??)
    }

    /// A copy of the current show state.
    pub fn show(&self) -> Result<Show, ControlError> {
        self.ask(Command::Snapshot)
    }

    /// Render timing since the engine started.
    pub fn stats(&self) -> Result<FrameStats, ControlError> {
        self.ask(Command::Stats)
    }

    /// Input failures and active encoder queue depths.
    pub fn diagnostics(&self) -> Result<Diagnostics, ControlError> {
        self.ask(Command::Diagnostics)
    }

    /// Current audio levels.
    pub fn meters(&self) -> Result<Meters, ControlError> {
        self.ask(Command::Meters)
    }

    /// Receives every event from now on, including ones caused by other controllers.
    pub fn subscribe(&self) -> Result<Receiver<Event>, ControlError> {
        self.ask(Command::Subscribe)
    }
}

impl EngineHandle {
    pub fn controller(&self) -> Controller {
        Controller {
            commands: self.commands.clone(),
            output_lock: self.output_lock.clone(),
        }
    }

    /// Stops the render loop and returns its frame statistics.
    pub fn stop(mut self) -> Result<FrameStats, RenderError> {
        self.shutdown()
    }

    fn shutdown(&mut self) -> Result<FrameStats, RenderError> {
        let _ = self.commands.send(Command::Stop);
        match self.thread.take() {
            Some(thread) => thread.join().expect("engine thread panicked"),
            None => Ok(FrameStats::default()),
        }
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}
