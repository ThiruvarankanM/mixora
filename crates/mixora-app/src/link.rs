use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use eframe::egui;
use mixora_core::{Action, Show};
use mixora_engine::{ControlError, Controller};

/// How often the worker checks for events while idle.
const POLL: Duration = Duration::from_millis(10);

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub show: Show,
    pub error: Option<String>,
}

/// Talks to the engine from a worker thread so the UI never waits on a frame.
#[derive(Debug)]
pub struct Link {
    actions: Sender<Action>,
    state: Arc<Mutex<Snapshot>>,
}

impl Link {
    pub fn start(controller: Controller, ctx: egui::Context) -> Result<Self, ControlError> {
        let events = controller.subscribe()?;
        let state = Arc::new(Mutex::new(Snapshot {
            show: controller.show()?,
            error: None,
        }));
        let (actions, inbox) = mpsc::channel::<Action>();
        let shared = Arc::clone(&state);
        thread::Builder::new()
            .name("mixora-ui-link".into())
            .spawn(move || {
                loop {
                    let mut changed = false;
                    let mut error = None;
                    let first = match inbox.recv_timeout(POLL) {
                        Ok(action) => Some(action),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    };
                    for action in first.into_iter().chain(inbox.try_iter()) {
                        match controller.apply(action) {
                            Ok(_) => {}
                            Err(ControlError::Stopped) => return,
                            Err(e) => error = Some(e.to_string()),
                        }
                        changed = true;
                    }
                    changed |= events.try_iter().count() > 0;
                    let running = lock(&shared).show.transition().is_some();
                    if !changed && !running {
                        continue;
                    }
                    let Ok(show) = controller.show() else { return };
                    let mut snapshot = lock(&shared);
                    snapshot.show = show;
                    if error.is_some() {
                        snapshot.error = error;
                    }
                    drop(snapshot);
                    ctx.request_repaint();
                }
            })
            .expect("spawning the UI link thread");
        Ok(Self { actions, state })
    }

    pub fn send(&self, action: Action) {
        let _ = self.actions.send(action);
    }

    pub fn snapshot(&self) -> Snapshot {
        lock(&self.state).clone()
    }

    pub fn clear_error(&self) {
        lock(&self.state).error = None;
    }
}

fn lock(state: &Mutex<Snapshot>) -> std::sync::MutexGuard<'_, Snapshot> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}
