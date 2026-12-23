//! Pads and faders of MIDI controllers, on every port of this computer.

mod map;

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use mixora_core::Event;
use mixora_engine::{ControlError, Controller};

pub use map::MidiMap;
use map::Move;

const CLIENT: &str = "Mixora";
const SCAN: Duration = Duration::from_secs(2);
const LIGHTS: Duration = Duration::from_millis(30);

/// What the operator needs to know to fill in the map.
#[derive(Debug, Clone, Default)]
pub struct MidiStatus {
    pub devices: Vec<String>,
    /// The last thing that was moved, and what went wrong with it.
    pub last: Option<String>,
}

/// Runs a [`MidiMap`] until dropped. Controllers can be plugged in at any time.
#[derive(Debug)]
pub struct Midi {
    messages: Sender<Message>,
    status: Arc<Mutex<MidiStatus>>,
    thread: Option<JoinHandle<()>>,
}

enum Message {
    Moved(Arc<str>, Vec<u8>),
    Show(Controller, Receiver<Event>),
    Stop,
}

impl Midi {
    pub fn start(map: MidiMap, controller: Controller) -> Result<Self, String> {
        #[cfg(target_os = "macos")]
        watch_ports();
        let unavailable = |e: midir::InitError| format!("MIDI is not available: {e}");
        let (messages, received) = mpsc::channel();
        let status = Arc::new(Mutex::new(MidiStatus::default()));
        let worker = Worker {
            map,
            events: controller.subscribe().map_err(|e| e.to_string())?,
            controller,
            ports: Ports {
                inputs: MidiInput::new(CLIENT).map_err(unavailable)?,
                outputs: MidiOutput::new(CLIENT).map_err(unavailable)?,
                open: Vec::new(),
                lit: Vec::new(),
                messages: messages.clone(),
            },
            status: status.clone(),
        };
        let thread = thread::Builder::new()
            .name("mixora-midi".into())
            .spawn(move || worker.run(&received))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            messages,
            status,
            thread: Some(thread),
        })
    }

    pub fn status(&self) -> MidiStatus {
        let status = self.status.lock();
        status.unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn switch_show(&self, controller: Controller) -> Result<(), ControlError> {
        let events = controller.subscribe()?;
        let message = Message::Show(controller, events);
        self.messages
            .send(message)
            .map_err(|_| ControlError::Stopped)
    }
}

/// macOS reports new ports only to the thread that made the first client, while it runs a loop.
#[cfg(target_os = "macos")]
fn watch_ports() {
    static WATCH: std::sync::Once = std::sync::Once::new();
    WATCH.call_once(|| {
        let (ready, started) = mpsc::channel();
        thread::spawn(move || {
            let _client = MidiInput::new(CLIENT);
            let _ = ready.send(());
            core_foundation::runloop::CFRunLoop::run_current();
        });
        let _ = started.recv();
    });
}

impl Drop for Midi {
    fn drop(&mut self) {
        let _ = self.messages.send(Message::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Worker {
    map: MidiMap,
    controller: Controller,
    events: Receiver<Event>,
    ports: Ports,
    status: Arc<Mutex<MidiStatus>>,
}

impl Worker {
    fn run(mut self, received: &Receiver<Message>) {
        let mut scanned = None::<Instant>;
        let mut stale = true;
        loop {
            if scanned.is_none_or(|t| t.elapsed() >= SCAN) {
                scanned = Some(Instant::now());
                if self.ports.scan() {
                    stale = true;
                    self.tell(|status, ports| status.devices = ports.devices());
                }
            }
            let first = match received.recv_timeout(LIGHTS) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let mut heard = Vec::new();
            for message in first.into_iter().chain(received.try_iter()) {
                match message {
                    Message::Moved(device, bytes) => heard.push((device, bytes)),
                    Message::Show(controller, events) => {
                        (self.controller, self.events) = (controller, events);
                        stale = true;
                    }
                    Message::Stop => return self.ports.darken(),
                }
            }
            if !heard.is_empty() {
                self.act(&heard);
                stale = true;
            }
            stale |= self.events.try_iter().count() > 0;
            if stale && let Ok(show) = self.controller.show() {
                self.ports.light(&self.map, &show);
                stale = false;
            }
        }
    }

    fn act(&mut self, heard: &[(Arc<str>, Vec<u8>)]) {
        let mut moves = Vec::<(usize, Move)>::new();
        for (device, message) in heard {
            for (entry, change) in self.map.moves(device, message) {
                // A fader sends many levels at once; only the newest counts.
                if let Move::Level(_) = change {
                    moves.retain(|(other, _)| *other != entry);
                }
                moves.push((entry, change));
            }
            // Many pads turn their own light off when released, so send it again.
            if let [0x80..0xA0, ..] = message[..] {
                self.ports.forget(device);
            }
        }
        let error = moves
            .into_iter()
            .filter_map(|(entry, change)| self.apply(entry, change).err())
            .last();
        let last = heard
            .iter()
            .rev()
            .find_map(|(device, bytes)| Some(format!("{device}: {}", map::describe(bytes)?)));
        if let Some(mut last) = last {
            if let Some(error) = error {
                last = format!("{last} ({error})");
            }
            self.tell(|status, _| status.last = Some(last));
        }
    }

    fn apply(&mut self, entry: usize, change: Move) -> Result<(), String> {
        let show = self.controller.show().map_err(|e| e.to_string())?;
        let action = self.map.action(entry, change, &show);
        let action = action.ok_or("there is no such input")?;
        let done = self.controller.apply(action);
        done.map(|_| ()).map_err(|e| e.to_string())
    }

    fn tell(&self, change: impl FnOnce(&mut MidiStatus, &Ports)) {
        let mut status = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        change(&mut status, &self.ports);
    }
}

struct Ports {
    inputs: MidiInput,
    outputs: MidiOutput,
    open: Vec<(String, Arc<str>, MidiInputConnection<()>)>,
    lit: Vec<Lights>,
    messages: Sender<Message>,
}

struct Lights {
    id: String,
    device: Arc<str>,
    port: MidiOutputConnection,
    sent: Vec<[u8; 3]>,
}

impl Ports {
    /// Opens new ports and closes missing ones. Says whether anything changed.
    fn scan(&mut self) -> bool {
        let mut changed = false;
        let found = self.inputs.ports();
        self.open.retain(|(id, ..)| {
            let there = found.iter().any(|p| p.id() == *id);
            changed |= !there;
            there
        });
        for port in found {
            let id = port.id();
            if self.open.iter().any(|(open, ..)| *open == id) {
                continue;
            }
            let Some(name) = self.inputs.port_name(&port).ok().and_then(|n| device(&n)) else {
                continue;
            };
            let Ok(mut client) = MidiInput::new(CLIENT) else {
                continue;
            };
            client.ignore(Ignore::All);
            let (messages, from) = (self.messages.clone(), name.clone());
            let receive = move |_, bytes: &[u8], (): &mut ()| {
                let _ = messages.send(Message::Moved(from.clone(), bytes.to_vec()));
            };
            if let Ok(connection) = client.connect(&port, "input", receive, ()) {
                self.open.push((id, name, connection));
                changed = true;
            }
        }
        self.scan_lights() || changed
    }

    /// Only devices that also send are lit, so that synthesizers stay silent.
    fn scan_lights(&mut self) -> bool {
        let mut changed = false;
        let found = self.outputs.ports();
        self.lit.retain(|l| found.iter().any(|p| p.id() == l.id));
        for port in found {
            let id = port.id();
            if self.lit.iter().any(|l| l.id == id) {
                continue;
            }
            let name = self.outputs.port_name(&port).ok().and_then(|n| device(&n));
            let Some(device) = name.filter(|n| self.open.iter().any(|(_, open, _)| open == n))
            else {
                continue;
            };
            let client = MidiOutput::new(CLIENT);
            if let Some(port) = client.ok().and_then(|c| c.connect(&port, "lights").ok()) {
                let sent = Vec::new();
                self.lit.push(Lights {
                    id,
                    device,
                    port,
                    sent,
                });
                changed = true;
            }
        }
        changed
    }

    fn devices(&self) -> Vec<String> {
        self.open
            .iter()
            .map(|(_, name, _)| name.to_string())
            .collect()
    }

    fn forget(&mut self, device: &str) {
        for lights in self.lit.iter_mut().filter(|l| &*l.device == device) {
            lights.sent.clear();
        }
    }

    fn light(&mut self, map: &MidiMap, show: &mixora_core::Show) {
        for Lights {
            device, port, sent, ..
        } in &mut self.lit
        {
            let lights = map.lights(device, show);
            for message in lights.iter().filter(|m| !sent.contains(m)) {
                let _ = port.send(message);
            }
            *sent = lights;
        }
    }

    fn darken(mut self) {
        for lights in &mut self.lit {
            for [status, number, _] in std::mem::take(&mut lights.sent) {
                let _ = lights.port.send(&[status, number, 0]);
            }
        }
    }
}

/// The device's name, or `None` for ports that only lead back to this computer.
fn device(port: &str) -> Option<Arc<str>> {
    if port.starts_with(CLIENT) || port.starts_with("Midi Through") {
        return None;
    }
    // Linux adds numbers that differ between the ports of one device.
    let name = match port.rsplit_once(' ') {
        Some((name, end)) if end.split(':').all(is_number) && end.contains(':') => name,
        _ => port,
    };
    Some(name.into())
}

fn is_number(text: &str) -> bool {
    text.parse::<u32>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_are_named_after_their_device() {
        let named = |port: &str| device(port);
        let pad = Some("Launchpad:Launchpad MIDI 1".into());
        assert_eq!(named("Launchpad:Launchpad MIDI 1 20:0"), pad);
        assert_eq!(named("Pad 16"), Some("Pad 16".into()));
        assert_eq!(named("Midi Through:Midi Through Port-0 14:0"), None);
        assert_eq!(named("Mixora:lights 130:0"), None);
    }
}
