use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use mixora_core::{Event, InputId};
use mixora_render::{Blender, Compiler, Renderer};

/// What a shader is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Slot {
    Transition(u8),
    Effect(InputId),
}

impl Slot {
    fn fill(self, blender: Option<Blender>, renderer: &mut Renderer) {
        match self {
            Self::Transition(slot) => renderer.set_blender(slot, blender),
            Self::Effect(input) => renderer.set_effect(input, blender),
        }
    }

    fn failed(self, error: String) -> Event {
        match self {
            Self::Transition(slot) => Event::CustomTransitionFailed {
                slot: slot.into(),
                error,
            },
            Self::Effect(input) => Event::EffectFailed { input, error },
        }
    }
}

struct Job {
    slot: Slot,
    change: u64,
    code: String,
}

type Made = (Slot, u64, Result<Blender, String>);

#[derive(Debug)]
struct Worker {
    jobs: Sender<Job>,
    made: Receiver<Made>,
    thread: JoinHandle<()>,
}

/// Prepares custom transitions and effects for the GPU, away from the render thread.
#[derive(Debug, Default)]
pub(crate) struct Blenders {
    worker: Option<Worker>,
    waiting: usize,
    /// How often each slot changed, so an outdated result is not used.
    changes: HashMap<Slot, u64>,
}

impl Blenders {
    /// The slot keeps its old shader until the new one is ready.
    pub fn prepare(&mut self, slot: Slot, code: Option<&str>, renderer: &mut Renderer) {
        let change = self.changes.entry(slot).or_default();
        *change += 1;
        let change = *change;
        let Some(code) = code else {
            slot.fill(None, renderer);
            return;
        };
        let worker = self
            .worker
            .get_or_insert_with(|| Worker::new(renderer.compiler()));
        let code = code.to_owned();
        if worker.jobs.send(Job { slot, change, code }).is_ok() {
            self.waiting += 1;
        }
    }

    /// Hands over what is ready. `wait` stays until everything is.
    pub fn finished(&mut self, wait: bool, renderer: &mut Renderer) -> Vec<Event> {
        let mut events = Vec::new();
        while self.waiting > 0
            && let Some(worker) = &self.worker
        {
            let made = if wait {
                worker.made.recv().ok()
            } else {
                worker.made.try_recv().ok()
            };
            let Some((slot, change, blender)) = made else {
                break;
            };
            self.waiting -= 1;
            if self.changes.get(&slot) != Some(&change) {
                continue;
            }
            let (blender, error) = match blender {
                Ok(blender) => (Some(blender), None),
                Err(error) => (None, Some(error)),
            };
            slot.fill(blender, renderer);
            events.extend(error.map(|error| slot.failed(error)));
        }
        events
    }
}

impl Drop for Blenders {
    fn drop(&mut self) {
        if let Some(Worker { jobs, made, thread }) = self.worker.take() {
            drop((jobs, made));
            let _ = thread.join();
        }
    }
}

impl Worker {
    fn new(compiler: Compiler) -> Self {
        let (jobs, asked) = channel::<Job>();
        let (done, made) = channel();
        let thread = std::thread::spawn(move || {
            for Job { slot, change, code } in asked {
                let made = match slot {
                    Slot::Transition(_) => compiler.transition(&code),
                    Slot::Effect(_) => compiler.effect(&code),
                };
                if done.send((slot, change, made)).is_err() {
                    break;
                }
            }
        });
        Self { jobs, made, thread }
    }
}
