use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use mixora_core::{CustomTransition, Event};
use mixora_render::{Blender, Compiler, Renderer};

struct Job {
    slot: usize,
    change: u64,
    code: String,
}

type Made = (usize, u64, Result<Blender, String>);

#[derive(Debug)]
struct Worker {
    jobs: Sender<Job>,
    made: Receiver<Made>,
    thread: JoinHandle<()>,
}

/// Prepares custom transitions for the GPU, away from the render thread.
#[derive(Debug, Default)]
pub(crate) struct Blenders {
    worker: Option<Worker>,
    waiting: usize,
    /// How often each slot changed, so an outdated result is not used.
    changes: [u64; CustomTransition::COUNT],
}

impl Blenders {
    /// The slot keeps its old shader until the new one is ready.
    pub fn prepare(&mut self, slot: usize, code: Option<&str>, renderer: &mut Renderer) {
        self.changes[slot - 1] += 1;
        let Some(code) = code else {
            renderer.set_blender(number(slot), None);
            return;
        };
        let worker = self
            .worker
            .get_or_insert_with(|| Worker::new(renderer.compiler()));
        let (change, code) = (self.changes[slot - 1], code.to_owned());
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
            if change != self.changes[slot - 1] {
                continue;
            }
            let (blender, error) = match blender {
                Ok(blender) => (Some(blender), None),
                Err(error) => (None, Some(error)),
            };
            renderer.set_blender(number(slot), blender);
            events.extend(error.map(|error| Event::CustomTransitionFailed { slot, error }));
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
                if done.send((slot, change, compiler.compile(&code))).is_err() {
                    break;
                }
            }
        });
        Self { jobs, made, thread }
    }
}

fn number(slot: usize) -> u8 {
    u8::try_from(slot).expect("there are 8 slots")
}
