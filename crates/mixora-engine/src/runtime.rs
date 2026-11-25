use std::ops::ControlFlow;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use mixora_core::{Action, ActionError, Event, Show};
use mixora_render::RenderError;
use thiserror::Error;

use crate::{Engine, FrameStats};

/// Commands handled per frame, so a flood of requests cannot delay rendering.
const COMMANDS_PER_FRAME: usize = 256;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ControlError {
    #[error(transparent)]
    Action(#[from] ActionError),
    #[error("the engine has stopped")]
    Stopped,
}

enum Command {
    Apply(Action, Sender<Result<Vec<Event>, ActionError>>),
    Snapshot(Sender<Show>),
    Subscribe(Sender<Receiver<Event>>),
    Stop,
}

/// Owns an engine running on its own thread. It stops when [`EngineHandle::stop`]
/// is called or the handle is dropped. Use [`EngineHandle::controller`] to send commands.
#[derive(Debug)]
pub struct EngineHandle {
    commands: Sender<Command>,
    thread: Option<JoinHandle<Result<FrameStats, RenderError>>>,
}

impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Command")
    }
}

/// A cloneable way to send commands to a running engine. Commands are handled
/// between frames, so a call waits at most about one frame.
#[derive(Debug, Clone)]
pub struct Controller {
    commands: Sender<Command>,
}

impl Engine {
    /// Starts the engine on a dedicated render thread.
    pub fn spawn(show: Show) -> Result<EngineHandle, RenderError> {
        let (commands, inbox) = mpsc::channel();
        let (ready, started) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("mixora-engine".into())
            .spawn(move || {
                let mut engine = match Engine::new(show) {
                    Ok(engine) => {
                        let _ = ready.send(Ok(()));
                        engine
                    }
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return Ok(FrameStats::default());
                    }
                };
                engine.run(|_, engine| serve(engine, &inbox))
            })
            .expect("spawning the engine thread");
        started.recv().expect("engine thread reports startup")?;
        Ok(EngineHandle {
            commands,
            thread: Some(thread),
        })
    }
}

fn serve(engine: &mut Engine, inbox: &Receiver<Command>) -> ControlFlow<()> {
    for command in inbox.try_iter().take(COMMANDS_PER_FRAME) {
        match command {
            Command::Apply(action, reply) => {
                let _ = reply.send(engine.apply(action));
            }
            Command::Snapshot(reply) => {
                let _ = reply.send(engine.show().clone());
            }
            Command::Subscribe(reply) => {
                let _ = reply.send(engine.subscribe());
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
        Ok(self.ask(|reply| Command::Apply(action, reply))??)
    }

    /// A copy of the current show state.
    pub fn show(&self) -> Result<Show, ControlError> {
        self.ask(Command::Snapshot)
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
