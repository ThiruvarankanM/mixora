use std::collections::{HashMap, VecDeque};
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use mixora_core::{Action, ActionError, Event, Script};
use mixora_engine::{ControlError, Controller};
use mixora_script::Host;
use serde_json::Value;

use crate::Message;

const POLL: Duration = Duration::from_millis(20);
const STACK: usize = 8 * 1024 * 1024;
/// Kept for a script that does not read them; older ones are lost.
const EVENTS: usize = 1000;

/// Runs the scripts of a show until dropped.
#[derive(Debug)]
pub struct ScriptRunner {
    /// Closing it stops the thread.
    shows: Option<Sender<Source>>,
    thread: Option<JoinHandle<()>>,
}

type Source = (Controller, Receiver<Event>);

impl ScriptRunner {
    pub fn start(controller: Controller) -> io::Result<Self> {
        let events = controller.subscribe().map_err(io::Error::other)?;
        let (shows, received) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("mixora-scripts".into())
            .spawn(move || serve((controller, events), &received))?;
        Ok(Self {
            shows: Some(shows),
            thread: Some(thread),
        })
    }

    /// Stops the scripts of the show before.
    pub fn switch_show(&self, controller: Controller) -> Result<(), ControlError> {
        let events = controller.subscribe()?;
        let sent = self.shows.as_ref().map(|s| s.send((controller, events)));
        sent.and_then(Result::ok).ok_or(ControlError::Stopped)
    }
}

impl Drop for ScriptRunner {
    fn drop(&mut self) {
        self.shows = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(mut source: Source, shows: &Receiver<Source>) {
    let mut runs = Runs::default();
    loop {
        match shows.try_recv() {
            Ok(next) => {
                runs = Runs::default();
                source = next;
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return,
        }
        match source.1.recv_timeout(POLL) {
            Ok(event) => runs.receive(&source.0, &event),
            Err(RecvTimeoutError::Timeout) => {}
            // The engine stopped. Another show may follow.
            Err(RecvTimeoutError::Disconnected) => {
                runs = Runs::default();
                thread::sleep(POLL);
            }
        }
    }
}

/// The running scripts by name.
#[derive(Default)]
struct Runs(HashMap<String, Arc<Inbox>>);

impl Runs {
    fn receive(&mut self, controller: &Controller, event: &Event) {
        match event {
            Event::ScriptStarted { name, run } => self.start(controller, name, *run),
            Event::ScriptStopped { name, .. } => {
                if let Some(inbox) = self.0.remove(name) {
                    inbox.stop();
                }
            }
            // A script that logs its events would never come to an end.
            Event::ScriptLogged { .. } => return,
            _ => {}
        }
        for inbox in self.0.values() {
            inbox.push(event.clone());
        }
    }

    fn start(&mut self, controller: &Controller, name: &str, run: u64) {
        let Ok(show) = controller.show() else { return };
        let Some(script) = show.scripts().iter().find(|s| s.name == name).cloned() else {
            return;
        };
        let inbox = Arc::new(Inbox::default());
        let link = Link {
            controller: controller.clone(),
            run,
            inbox: Arc::clone(&inbox),
        };
        let thread = thread::Builder::new()
            .name("mixora-script".into())
            .stack_size(STACK);
        // Not waited for: a script can take a while to notice that it was stopped.
        match thread.spawn(move || execute(&script, link)) {
            Ok(_) => {
                self.0.insert(name.to_owned(), inbox);
            }
            Err(e) => {
                let _ = controller.finish_script(run, Some(e.to_string()));
            }
        }
    }
}

impl Drop for Runs {
    fn drop(&mut self) {
        for inbox in self.0.values() {
            inbox.stop();
        }
    }
}

fn execute(script: &Script, link: Link) {
    let (controller, run) = (link.controller.clone(), link.run);
    let ended = panic::catch_unwind(AssertUnwindSafe(|| {
        mixora_script::run(script.language, &script.code, Rc::new(link))
    }));
    let ended = ended.unwrap_or_else(|_| Err("this script cannot be run".into()));
    // Refused when it was stopped, which is known already.
    let _ = controller.finish_script(run, ended.err());
}

/// What a script waits for.
#[derive(Default)]
struct Inbox {
    state: Mutex<InboxState>,
    changed: Condvar,
}

#[derive(Default)]
struct InboxState {
    events: VecDeque<Event>,
    stopped: bool,
}

impl Inbox {
    fn lock(&self) -> MutexGuard<'_, InboxState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn push(&self, event: Event) {
        let mut state = self.lock();
        if state.events.len() == EVENTS {
            state.events.pop_front();
        }
        state.events.push_back(event);
        self.changed.notify_all();
    }

    fn stop(&self) {
        self.lock().stopped = true;
        self.changed.notify_all();
    }

    /// Waits until the script is stopped or there is an event.
    fn next(&self, limit: Option<Duration>) -> Option<Event> {
        let nothing = |state: &mut InboxState| !state.stopped && state.events.is_empty();
        let mut state = if let Some(limit) = limit {
            let waited = self.changed.wait_timeout_while(self.lock(), limit, nothing);
            waited.unwrap_or_else(PoisonError::into_inner).0
        } else {
            let waited = self.changed.wait_while(self.lock(), nothing);
            waited.unwrap_or_else(PoisonError::into_inner)
        };
        state.events.pop_front()
    }
}

struct Link {
    controller: Controller,
    run: u64,
    inbox: Arc<Inbox>,
}

impl Link {
    fn failed(&self, error: &ControlError) -> String {
        let stopped = ControlError::Action(ActionError::ScriptStopped);
        if *error == stopped || *error == ControlError::Stopped {
            self.inbox.stop();
        }
        error.to_string()
    }
}

impl Host for Link {
    fn apply(&self, action: Value) -> Result<Value, String> {
        let action: Action = serde_json::from_value(action).map_err(|e| e.to_string())?;
        let applied = self.controller.apply_script(self.run, action);
        let events = applied.map_err(|e| self.failed(&e))?;
        serde_json::to_value(events).map_err(|e| e.to_string())
    }

    fn state(&self) -> Result<Value, String> {
        let show = self.controller.show().map_err(|e| self.failed(&e))?;
        let mut state = serde_json::to_value(Message::state(&show)).map_err(|e| e.to_string())?;
        Ok(state["show"].take())
    }

    fn next_event(&self, limit: Option<Duration>) -> Option<Value> {
        serde_json::to_value(self.inbox.next(limit)?).ok()
    }

    fn sleep(&self, time: Duration) {
        let state = self.inbox.lock();
        let asleep = |state: &mut InboxState| !state.stopped;
        let _ = self.inbox.changed.wait_timeout_while(state, time, asleep);
    }

    fn log(&self, text: String) {
        if let Err(e) = self.controller.log_script(self.run, text) {
            self.failed(&e);
        }
    }

    fn stopped(&self) -> bool {
        self.inbox.lock().stopped
    }
}
