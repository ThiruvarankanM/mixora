use std::collections::{BTreeMap, HashMap};
use std::ops::ControlFlow;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};

use mixora_core::{Action, ActionError, AudioBus, Event, InputId, Role, Script, Show};
use mixora_media::Guests;
use mixora_render::{Output, PendingFrame, ProgramFrame, RenderError};
use thiserror::Error;
use thread_priority::ThreadPriority;

use crate::scopes::{self, Scopes};
use crate::{Engine, FrameStats, Meters, snapshot};

/// Commands handled per frame, so a flood of requests cannot delay rendering.
const COMMANDS_PER_FRAME: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ControlError {
    #[error(transparent)]
    Action(#[from] ActionError),
    #[error("the {0} role may not do this")]
    NotAllowed(Role),
    #[error("the engine has stopped")]
    Stopped,
}

#[derive(Debug, Clone, Default)]
pub struct Diagnostics {
    pub sources: HashMap<InputId, mixora_media::VideoStats>,
    /// The guests who are in the show now.
    pub guests: HashMap<InputId, mixora_media::GuestStats>,
    pub recording: Option<mixora_media::EncoderStats>,
    pub streaming: Option<mixora_media::EncoderStats>,
    pub replay: Option<mixora_media::EncoderStats>,
    pub omt: BTreeMap<mixora_core::Feed, mixora_media::OmtStats>,
    pub frames: FrameStats,
    pub input_errors: HashMap<InputId, String>,
    pub bus_errors: BTreeMap<AudioBus, String>,
    pub recording_queue: Option<(u64, u64)>,
    pub streaming_queue: Option<(u64, u64)>,
}

type Reply = Sender<Result<Vec<Event>, ActionError>>;

/// Macros record what the operator does, not what triggers and scripts do.
#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Operator,
    Trigger,
    /// By its run.
    Script(u64),
}

enum Command {
    OutputConfig(Sender<crate::OutputConfig>),
    Attach(Action, Box<crate::Prepared>, Origin, Reply),
    Apply(Action, Origin, Reply),
    Snapshot(Sender<Show>),
    Subscribe(Sender<Receiver<Event>>),
    Stats(Sender<FrameStats>),
    Diagnostics(Sender<Diagnostics>),
    Meters(Sender<Meters>),
    Sample(Output, Sender<PendingFrame>),
    TriggerFailed(String, String),
    ScriptLogged(u64, String, Reply),
    ScriptEnded(u64, Option<String>, Reply),
    Stop,
}

/// Owns an engine running on its own thread. It stops when [`EngineHandle::stop`]
/// is called or the handle is dropped. Use [`EngineHandle::controller`] to send commands.
#[derive(Debug)]
pub struct EngineHandle {
    commands: Sender<Command>,
    output_lock: Arc<Mutex<()>>,
    guests: Guests,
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
    guests: Guests,
    role: Role,
}

impl Engine {
    /// Starts the engine on a dedicated render thread.
    pub fn spawn(show: Show) -> Result<EngineHandle, RenderError> {
        Ok(Engine::new(show)?.start())
    }

    /// Moves this engine to a dedicated render thread.
    pub fn start(mut self) -> EngineHandle {
        let (commands, inbox) = mpsc::channel();
        let output_lock = Arc::default();
        let guests = self.guests.clone();
        self.controller = Some(Controller {
            commands: commands.clone(),
            output_lock: Arc::clone(&output_lock),
            guests: self.guests.clone(),
            role: Role::Director,
        });
        let thread = thread::Builder::new()
            .name("mixora-engine".into())
            .spawn(move || {
                // Best effort: some Linux users may not raise priorities.
                let _ = ThreadPriority::Max.set_for_current();
                self.run(|_, engine| serve(engine, &inbox))
            })
            .expect("spawning the engine thread");
        EngineHandle {
            commands,
            output_lock,
            guests,
            thread: Some(thread),
        }
    }
}

fn serve(engine: &mut Engine, inbox: &Receiver<Command>) -> ControlFlow<()> {
    for command in inbox.try_iter().take(COMMANDS_PER_FRAME) {
        match command {
            Command::OutputConfig(reply) => {
                let _ = reply.send(engine.output_config());
            }
            Command::Attach(action, prepared, origin, reply) => {
                let result = check(engine, origin)
                    .and_then(|()| engine.show.apply(action.clone()))
                    .map(|events| engine.attach_output(events, *prepared));
                if result.is_ok() && origin == Origin::Operator {
                    engine.show.record_action(&action);
                }
                let _ = reply.send(result);
            }
            Command::Apply(action, origin, reply) => {
                let result = check(engine, origin).and_then(|()| engine.apply(action.clone()));
                if result.is_ok() && origin == Origin::Operator {
                    engine.show.record_action(&action);
                }
                let _ = reply.send(result);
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
                    bus_errors: engine.bus_errors(),
                    frames: engine.stats(),
                    sources: engine
                        .players
                        .iter()
                        .map(|(&id, player)| (id, player.stats()))
                        .collect(),
                    guests: engine.guest_stats(),
                    recording: engine.recorder.as_ref().map(mixora_media::Encoder::stats),
                    streaming: engine.streamer.as_ref().map(mixora_media::Encoder::stats),
                    replay: engine.replay.as_ref().map(mixora_media::Encoder::stats),
                    omt: engine.omt.stats(),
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
            Command::Sample(output, reply) => {
                let _ = reply.send(scopes::sample(&mut engine.renderer, output));
            }
            Command::TriggerFailed(name, error) => engine.trigger_failed(name, error),
            Command::ScriptLogged(run, text, reply) => {
                let _ = reply.send(engine.log_script(run, text));
            }
            Command::ScriptEnded(run, error, reply) => {
                let _ = reply.send(engine.finish_script(run, error));
            }
            Command::Stop => return ControlFlow::Break(()),
        }
    }
    ControlFlow::Continue(())
}

/// A stopped script may still be on its way with an action.
fn check(engine: &mut Engine, origin: Origin) -> Result<(), ActionError> {
    match origin {
        Origin::Script(run) => engine.show.check_script_runs(run),
        Origin::Operator | Origin::Trigger => Ok(()),
    }
}

impl Controller {
    fn ask<T>(&self, command: impl FnOnce(Sender<T>) -> Command) -> Result<T, ControlError> {
        let (reply, answer) = mpsc::channel();
        self.commands
            .send(command(reply))
            .map_err(|_| ControlError::Stopped)?;
        answer.recv().map_err(|_| ControlError::Stopped)
    }

    /// Where people with a guest link come in.
    pub fn guests(&self) -> &Guests {
        &self.guests
    }

    /// The same show for someone who may change only a part of it.
    #[must_use]
    pub fn with_role(&self, role: Role) -> Self {
        let mut limited = self.clone();
        limited.role = role;
        limited
    }

    pub fn apply(&self, action: Action) -> Result<Vec<Event>, ControlError> {
        if !self.role.allows(&action) {
            return Err(ControlError::NotAllowed(self.role));
        }
        self.apply_from(Origin::Operator, action)
    }

    fn apply_from(&self, origin: Origin, action: Action) -> Result<Vec<Event>, ControlError> {
        // Serialize output changes across controllers, without taking a lock on the
        // render thread. Validate before touching the destination file or network.
        let _guard = crate::changes_output(&action).then(|| {
            self.output_lock
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        });
        if crate::opens_output(&action) {
            let mut show = self.show()?;
            if show.apply(action.clone())?.is_empty() {
                return Ok(Vec::new());
            }
            let action = crate::with_destinations(action, &show);
            let config = self.ask(Command::OutputConfig)?;
            let prepared = Box::new(config.open(&action));
            return Ok(self.ask(|reply| Command::Attach(action, prepared, origin, reply))??);
        }
        Ok(self.ask(|reply| Command::Apply(action, origin, reply))??)
    }

    /// Applies a trigger's recording and streaming actions in order, in the background.
    pub(crate) fn run_outputs(self, name: String, actions: Vec<Action>) {
        thread::spawn(move || {
            for action in actions {
                if let Err(e) = self.apply_from(Origin::Trigger, action) {
                    let failed = Command::TriggerFailed(name.clone(), e.to_string());
                    let _ = self.commands.send(failed);
                }
            }
        });
    }

    /// Applies an action of a script, unless this run of it was stopped.
    pub fn apply_script(&self, run: u64, action: Action) -> Result<Vec<Event>, ControlError> {
        Script::may_do(&action)?;
        self.apply_from(Origin::Script(run), action)
    }

    pub fn log_script(&self, run: u64, text: String) -> Result<Vec<Event>, ControlError> {
        Ok(self.ask(|reply| Command::ScriptLogged(run, text, reply))??)
    }

    /// Tells that a script came to its end, or why it failed.
    pub fn finish_script(
        &self,
        run: u64,
        error: Option<String>,
    ) -> Result<Vec<Event>, ControlError> {
        Ok(self.ask(|reply| Command::ScriptEnded(run, error, reply))??)
    }

    pub fn role(&self) -> Role {
        self.role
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

    /// Measures the last frame of `output`. The work happens on the calling thread.
    pub fn scopes(&self, output: Output) -> Result<Scopes, ControlError> {
        Ok(Scopes::of_sample(self.sample(output)?.as_ref()))
    }

    /// A small JPEG picture of what `output` shows now.
    pub fn picture(&self, output: Output) -> Result<Vec<u8>, ControlError> {
        let (width, height) = scopes::SIZE;
        let pixels = self.sample(output)?;
        Ok(mixora_media::jpeg(width, height, pixels.as_ref()))
    }

    fn sample(&self, output: Output) -> Result<ProgramFrame, ControlError> {
        let frame = self.ask(|reply| Command::Sample(output, reply))?;
        snapshot::finish(frame).map_err(|_| ControlError::Stopped)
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
            guests: self.guests.clone(),
            role: Role::Director,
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
