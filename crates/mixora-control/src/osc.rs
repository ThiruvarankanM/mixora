//! Open Sound Control over UDP, for touch surfaces, show control and lighting desks.

use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use mixora_core::{Action, Event, Show};
use mixora_engine::{ControlError, Controller};
use rosc::{OscMessage, OscPacket, OscType};
use serde_json::{Map, Value};

use crate::fader::{Fader, Target};

const PREFIX: &str = "/mixora/";
const LIGHTS: Duration = Duration::from_millis(30);
/// The largest message there is, over UDP.
const PACKET: usize = 65_536;
const MAX_BATCH: usize = 256;
const MAX_LISTENERS: usize = 16;

/// OSC has no password, so other computers are let in by their address.
#[derive(Debug, Clone)]
pub struct OscOptions {
    pub address: SocketAddr,
    pub from: Vec<IpAddr>,
}

/// Answers OSC messages until dropped.
#[derive(Debug)]
pub struct Osc {
    address: SocketAddr,
    /// Closing it stops the thread.
    shows: Option<Sender<(Controller, Receiver<Event>)>>,
    thread: Option<JoinHandle<()>>,
}

impl Osc {
    pub fn start(options: OscOptions, controller: Controller) -> io::Result<Self> {
        if !options.address.ip().is_loopback() && options.from.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "OSC has no password; name the devices that may use it with --osc-from",
            ));
        }
        let socket = UdpSocket::bind(options.address)?;
        socket.set_read_timeout(Some(LIGHTS))?;
        let address = socket.local_addr()?;
        let events = controller.subscribe().map_err(io::Error::other)?;
        let (shows, received) = mpsc::channel();
        let worker = Worker {
            socket,
            from: options.from,
            controller,
            events,
            faders: BTreeMap::new(),
            listeners: Vec::new(),
        };
        let thread = thread::Builder::new()
            .name("mixora-osc".into())
            .spawn(move || worker.run(&received))?;
        Ok(Self {
            address,
            shows: Some(shows),
            thread: Some(thread),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn switch_show(&self, controller: Controller) -> Result<(), ControlError> {
        let events = controller.subscribe()?;
        let shows = self.shows.as_ref().ok_or(ControlError::Stopped)?;
        let sent = shows.send((controller, events));
        sent.map_err(|_| ControlError::Stopped)
    }
}

impl Drop for Osc {
    fn drop(&mut self) {
        self.shows = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

type Lights = BTreeMap<String, i32>;

struct Worker {
    socket: UdpSocket,
    from: Vec<IpAddr>,
    controller: Controller,
    events: Receiver<Event>,
    /// By address, as every device has its own T-bar but they move the same one.
    faders: BTreeMap<String, Fader>,
    listeners: Vec<(SocketAddr, Lights)>,
}

impl Worker {
    fn run(mut self, shows: &Receiver<(Controller, Receiver<Event>)>) {
        let mut buffer = vec![0; PACKET];
        let mut stale = false;
        loop {
            match shows.try_recv() {
                Ok((controller, events)) => {
                    (self.controller, self.events) = (controller, events);
                    self.faders.clear();
                    stale = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return,
            }
            for (from, message) in self.receive(&mut buffer) {
                stale = true;
                if let Err(error) = self.act(from, &message) {
                    let error = format!("{}: {error}", message.addr);
                    self.send(from, "/mixora/error", OscType::String(error));
                }
            }
            stale |= self.events.try_iter().count() > 0;
            if stale
                && !self.listeners.is_empty()
                && let Ok(show) = self.controller.show()
            {
                self.light(&lights(&show));
                stale = false;
            }
        }
    }

    /// Everything that has arrived, with only the newest level of each fader.
    fn receive(&self, buffer: &mut [u8]) -> Vec<(SocketAddr, OscMessage)> {
        let mut messages = Vec::<(SocketAddr, OscMessage)>::new();
        for i in 0..MAX_BATCH {
            if i == 1 && self.socket.set_nonblocking(true).is_err() {
                break;
            }
            let (length, from) = match self.socket.recv_from(buffer) {
                Ok(packet) => packet,
                // Windows reports here that a listener has gone away.
                Err(e) if e.kind() == io::ErrorKind::ConnectionReset => continue,
                Err(e) => {
                    let waited = [io::ErrorKind::WouldBlock, io::ErrorKind::TimedOut];
                    if i == 0 && !waited.contains(&e.kind()) {
                        thread::sleep(LIGHTS);
                    }
                    break;
                }
            };
            let ip = from.ip().to_canonical();
            if !ip.is_loopback() && !self.from.contains(&ip) {
                continue;
            }
            let Ok((_, packet)) = rosc::decoder::decode_udp(&buffer[..length]) else {
                continue;
            };
            let mut heard = Vec::new();
            flatten(packet, &mut heard);
            for message in heard {
                if is_level(&message) {
                    messages.retain(|(_, m)| m.addr != message.addr);
                }
                messages.push((from, message));
            }
        }
        let _ = self.socket.set_nonblocking(false);
        messages
    }

    fn act(&mut self, from: SocketAddr, message: &OscMessage) -> Result<(), String> {
        let action = match command(message)? {
            Command::Released => return Ok(()),
            Command::Listen(port) => {
                let to = SocketAddr::new(from.ip(), port.unwrap_or(from.port()));
                self.listeners.retain(|(address, _)| *address != to);
                if self.listeners.len() == MAX_LISTENERS {
                    self.listeners.remove(0);
                }
                self.listeners.push((to, Lights::new()));
                return Ok(());
            }
            Command::Fader(target, level) => {
                let show = self.controller.show().map_err(|e| e.to_string())?;
                let fader = self.faders.entry(message.addr.clone());
                let fader = fader.or_insert_with(|| Fader::new(target));
                let action = fader.action(level, &show);
                action.ok_or("there is no such input")?
            }
            Command::Action(action) => *action,
        };
        let done = self.controller.apply(action);
        done.map(|_| ()).map_err(|e| e.to_string())
    }

    fn light(&mut self, lights: &Lights) {
        let mut listeners = std::mem::take(&mut self.listeners);
        for (to, sent) in &mut listeners {
            for (address, &on) in lights {
                if sent.get(address) != Some(&on) {
                    self.send(*to, address, OscType::Int(on));
                }
            }
            sent.clone_from(lights);
        }
        self.listeners = listeners;
    }

    fn send(&self, to: SocketAddr, address: &str, value: OscType) {
        let packet = OscPacket::Message(OscMessage {
            addr: address.into(),
            args: vec![value],
        });
        if let Ok(bytes) = rosc::encoder::encode(&packet) {
            let _ = self.socket.send_to(&bytes, to);
        }
    }
}

fn flatten(packet: OscPacket, messages: &mut Vec<OscMessage>) {
    match packet {
        OscPacket::Message(message) => messages.push(message),
        OscPacket::Bundle(bundle) => {
            for packet in bundle.content {
                flatten(packet, messages);
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum Command {
    /// A button that is let go.
    Released,
    Listen(Option<u16>),
    Fader(Target, f32),
    Action(Box<Action>),
}

fn command(message: &OscMessage) -> Result<Command, String> {
    let path = message.addr.strip_prefix(PREFIX);
    let path = path.ok_or("addresses start with /mixora/")?;
    let mut parts = path.split('/');
    let name = parts.next().unwrap_or_default();
    let parts: Vec<_> = parts.collect();
    let value = message.args.first();
    let action = match (name, &parts[..]) {
        ("fader", [kind, which]) => {
            let target = Value::Object(Map::from_iter([((*kind).into(), word(which))]));
            let target = serde_json::from_value(target).map_err(|e| e.to_string())?;
            let level = value.and_then(level).ok_or("needs a level from 0 to 1")?;
            return Ok(Command::Fader(target, level.clamp(0.0, 1.0)));
        }
        ("apply", []) => {
            let Some(OscType::String(text)) = value else {
                return Err("needs an action as JSON text".into());
            };
            serde_json::from_str(text)
        }
        _ if parts.len() % 2 == 0 && value.is_some_and(is_off) => return Ok(Command::Released),
        ("subscribe", []) => return Ok(Command::Listen(None)),
        ("subscribe", [port, ..]) => {
            let port = port.parse().map_err(|_| "needs a port number")?;
            return Ok(Command::Listen(Some(port)));
        }
        _ => {
            let mut fields = Map::from_iter([("action".into(), name.into())]);
            for pair in parts.chunks(2) {
                let field = match pair {
                    [_, value] => word(value),
                    _ => value.and_then(json).ok_or("needs a value")?,
                };
                fields.insert(pair[0].into(), field);
            }
            serde_json::from_value(Value::Object(fields))
        }
    };
    let action = action.map_err(|e| e.to_string())?;
    Ok(Command::Action(Box::new(action)))
}

fn word(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| text.into())
}

fn level(value: &OscType) -> Option<f32> {
    #[expect(clippy::cast_possible_truncation, reason = "a level needs no more")]
    let level = json(value)?.as_f64()? as f32;
    Some(level)
}

fn json(value: &OscType) -> Option<Value> {
    Some(match value {
        OscType::Int(n) => (*n).into(),
        OscType::Long(n) => (*n).into(),
        OscType::Float(n) => number(f64::from(*n))?,
        OscType::Double(n) => number(*n)?,
        OscType::String(text) => text.as_str().into(),
        OscType::Bool(on) => (*on).into(),
        _ => return None,
    })
}

/// Touch surfaces send every number as a float, also those of inputs.
fn number(n: f64) -> Option<Value> {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "checked to be small and whole"
    )]
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return Some((n as i64).into());
    }
    serde_json::Number::from_f64(n).map(Value::Number)
}

fn is_off(value: &OscType) -> bool {
    match value {
        OscType::Bool(on) => !on,
        _ => level(value) == Some(0.0),
    }
}

/// Whether a newer message for the same address makes this one pointless.
fn is_level(message: &OscMessage) -> bool {
    let path = message.addr.strip_prefix(PREFIX).unwrap_or_default();
    let is_number = message.args.first().and_then(level).is_some();
    is_number && (path.starts_with("fader/") || path.split('/').count().is_multiple_of(2))
}

/// What is on air, at the addresses that put it there.
fn lights(show: &Show) -> Lights {
    let mut lights = Lights::new();
    for id in show.inputs().iter().map(|input| input.id) {
        for (name, on) in [
            ("set_program", show.program()),
            ("set_preview", show.preview()),
        ] {
            let address = format!("{PREFIX}{name}/input/{}", id.0);
            lights.insert(address, (on == Some(id)).into());
        }
        for (overlay, channel) in show.overlays().iter().zip(1..) {
            let address = format!("{PREFIX}set_overlay/channel/{channel}/input/{}", id.0);
            lights.insert(address, (*overlay == Some(id)).into());
        }
    }
    let outputs = show.outputs();
    for (name, on) in [
        ("recording", outputs.recording.is_some()),
        ("streaming", !outputs.streaming.is_empty()),
    ] {
        lights.insert(format!("{PREFIX}{name}"), on.into());
    }
    lights
}

#[cfg(test)]
mod tests {
    use mixora_core::{InputId, TransitionKind};

    use super::*;

    fn read(address: &str, value: impl Into<Option<OscType>>) -> Result<Command, String> {
        command(&OscMessage {
            addr: address.into(),
            args: value.into().into_iter().collect(),
        })
    }

    #[expect(clippy::unnecessary_wraps, reason = "compared with results")]
    fn action(action: Action) -> Result<Command, String> {
        Ok(Command::Action(Box::new(action)))
    }

    #[test]
    fn buttons_act_when_pressed_but_not_when_released() {
        let take = "/mixora/set_program/input/2";
        let two = Action::SetProgram { input: InputId(2) };
        for pressed in [None, Some(OscType::Float(1.0)), Some(OscType::Bool(true))] {
            assert_eq!(read(take, pressed), action(two.clone()));
        }
        for released in [OscType::Float(0.0), OscType::Int(0), OscType::Bool(false)] {
            assert_eq!(read(take, released), Ok(Command::Released));
        }
        assert_eq!(read("/mixora/cut", OscType::Int(1)), action(Action::Cut));
        let fade = Action::Transition {
            kind: TransitionKind::Fade,
            duration_ms: 500,
        };
        let address = "/mixora/transition/kind/fade/duration_ms/500";
        assert_eq!(read(address, None), action(fade));
    }

    #[test]
    fn a_value_fills_in_the_last_field() {
        let two = Action::SetProgram { input: InputId(2) };
        let take = "/mixora/set_program/input";
        assert_eq!(read(take, OscType::Float(2.0)), action(two));
        let name = "Opening titles".to_owned();
        let recall = read("/mixora/recall_scene/name", OscType::String(name.clone()));
        assert_eq!(recall, action(Action::RecallScene { name }));
        let bar = "/mixora/set_transition_position/kind/fade/position";
        let position = |position| {
            let kind = TransitionKind::Fade;
            action(Action::SetTransitionPosition { kind, position })
        };
        assert_eq!(read(bar, OscType::Float(0.7)), position(0.7));
        assert_eq!(read(bar, OscType::Float(0.0)), position(0.0));
    }

    #[test]
    fn an_overlay_is_taken_off_with_null() {
        let off = Action::SetOverlay {
            channel: 1,
            input: None,
        };
        let address = "/mixora/set_overlay/channel/1/input/null";
        assert_eq!(read(address, None), action(off));
    }

    #[test]
    fn json_reaches_every_action() {
        let text = OscType::String(r#"{"action": "stop_recording"}"#.into());
        assert_eq!(read("/mixora/apply", text), action(Action::StopRecording));
    }

    #[test]
    fn wrong_messages_are_refused() {
        for (address, value) in [
            ("/other/cut", None),
            ("/mixora/", None),
            ("/mixora/explode", None),
            ("/mixora/set_program", None),
            ("/mixora/set_program/input", None),
            ("/mixora/set_program/input", Some(OscType::Float(1.5))),
            ("/mixora/set_program/input", Some(OscType::Float(f32::NAN))),
            ("/mixora/fader/input/1", None),
            ("/mixora/fader/input/1", Some(OscType::Float(f32::NAN))),
            ("/mixora/fader/knob/1", Some(OscType::Float(0.5))),
            ("/mixora/subscribe/x", None),
        ] {
            assert!(read(address, value.clone()).is_err(), "{address} {value:?}");
        }
    }

    #[test]
    fn only_levels_replace_each_other() {
        for (address, expected) in [
            ("/mixora/fader/input/1", true),
            ("/mixora/set_transition_position/kind/fade/position", true),
            ("/mixora/set_program/input/1", false),
            ("/mixora/cut", false),
        ] {
            let message = OscMessage {
                addr: address.into(),
                args: vec![OscType::Float(0.5)],
            };
            assert_eq!(is_level(&message), expected, "{address}");
        }
    }
}
