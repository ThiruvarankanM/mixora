//! Tally for lights and displays over UDP, in the TSL UMD protocol.
//!
//! Written from <https://tslproducts.com/wp-content/uploads/TSL-UMD-protocol.pdf>.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::str::FromStr;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use mixora_core::{Event, Show, Tally};
use mixora_engine::{ControlError, Controller};

const POLL: Duration = Duration::from_millis(20);
/// UDP can lose messages, and lights may be turned on later.
const REPEAT: Duration = Duration::from_secs(1);
const FULL_BRIGHTNESS: u8 = 3;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TslVersion {
    #[default]
    V3,
    V5,
}

impl FromStr for TslVersion {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "3.1" => Ok(Self::V3),
            "5" | "5.0" => Ok(Self::V5),
            _ => Err("use 3.1 or 5"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct TallyOptions {
    pub to: Vec<SocketAddr>,
    pub version: TslVersion,
}

/// Sends tally until dropped, then turns the lights off.
#[derive(Debug)]
pub struct TallyLights {
    /// Closing it stops the thread. There is none without a light to send to.
    shows: Option<Sender<Source>>,
    thread: Option<JoinHandle<()>>,
}

type Source = (Controller, Receiver<Event>);

impl TallyLights {
    pub fn start(options: TallyOptions, controller: Controller) -> io::Result<Self> {
        if options.to.is_empty() {
            return Ok(Self {
                shows: None,
                thread: None,
            });
        }
        let lights = Lights::open(options)?;
        let events = controller.subscribe().map_err(io::Error::other)?;
        let (shows, received) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("mixora-tally".into())
            .spawn(move || run(lights, (controller, events), &received))?;
        Ok(Self {
            shows: Some(shows),
            thread: Some(thread),
        })
    }

    pub fn switch_show(&self, controller: Controller) -> Result<(), ControlError> {
        let Some(shows) = &self.shows else {
            return Ok(());
        };
        let events = controller.subscribe()?;
        let sent = shows.send((controller, events));
        sent.map_err(|_| ControlError::Stopped)
    }
}

impl Drop for TallyLights {
    fn drop(&mut self) {
        self.shows = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(mut lights: Lights, mut source: Source, shows: &Receiver<Source>) {
    let mut stale = true;
    let mut repeat_at = Instant::now();
    loop {
        match shows.recv_timeout(POLL) {
            Ok(next) => {
                source = next;
                stale = true;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        stale |= source.1.try_iter().count() > 0;
        if stale && let Ok(show) = source.0.show() {
            stale = false;
            if lights.set(displays(&show)) {
                repeat_at = Instant::now();
            }
        }
        if Instant::now() >= repeat_at {
            lights.send();
            repeat_at = Instant::now() + REPEAT;
        }
    }
    lights.set(Vec::new());
    lights.send();
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Display {
    name: String,
    tally: Option<Tally>,
}

/// One per input, in order.
fn displays(show: &Show) -> Vec<Display> {
    let tallies = show.tallies();
    let inputs = show.inputs().iter();
    inputs
        .map(|i| Display {
            name: i.name.clone(),
            tally: tallies.of(i.id),
        })
        .collect()
}

struct Lights {
    /// For IPv4 and IPv6 addresses.
    sockets: Vec<UdpSocket>,
    options: TallyOptions,
    displays: Vec<Display>,
}

impl Lights {
    fn open(options: TallyOptions) -> io::Result<Self> {
        let mut sockets = Vec::new();
        if options.to.iter().any(SocketAddr::is_ipv4) {
            let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
            socket.set_broadcast(true)?;
            sockets.push(socket);
        }
        if options.to.iter().any(SocketAddr::is_ipv6) {
            sockets.push(UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0))?);
        }
        for socket in &sockets {
            socket.set_nonblocking(true)?;
        }
        Ok(Self {
            sockets,
            options,
            displays: Vec::new(),
        })
    }

    /// Whether anything changed. Displays of removed inputs go dark rather than keep their last state.
    fn set(&mut self, mut displays: Vec<Display>) -> bool {
        if displays.len() < self.displays.len() {
            displays.resize(self.displays.len(), Display::default());
        }
        let changed = self.displays != displays;
        self.displays = displays;
        changed
    }

    fn send(&self) {
        for (display, number) in self.displays.iter().zip(1..) {
            let packet = match self.options.version {
                TslVersion::V3 => version_3(number, display),
                TslVersion::V5 => Some(version_5(number, display)),
            };
            let Some(packet) = packet else { break };
            for to in &self.options.to {
                let socket = self
                    .sockets
                    .iter()
                    .find(|s| s.local_addr().is_ok_and(|a| a.is_ipv4() == to.is_ipv4()));
                if let Some(socket) = socket {
                    // Sent again soon, so one that is lost does not matter.
                    let _ = socket.send_to(&packet, to);
                }
            }
        }
    }
}

/// Lamp 1 is preview and lamp 2 program, as most switchers send it. Addresses end at 126.
fn version_3(number: u16, display: &Display) -> Option<Vec<u8>> {
    let address = u8::try_from(number).ok().filter(|n| *n <= 126)?;
    let lamps = match display.tally {
        Some(Tally::Preview) => 0b01,
        Some(Tally::Program) => 0b10,
        None => 0,
    };
    let mut packet = vec![0x80 + address, FULL_BRIGHTNESS << 4 | lamps];
    let printable = |c| {
        let byte = u8::try_from(c).ok();
        byte.filter(|b| (0x20..=0x7E).contains(b)).unwrap_or(b'?')
    };
    let name = display.name.chars().map(printable);
    packet.extend(name.chain(std::iter::repeat(b' ')).take(16));
    Some(packet)
}

/// All lamps have the same colour, so a light may use any of them.
fn version_5(number: u16, display: &Display) -> Vec<u8> {
    let color: u16 = match display.tally {
        Some(Tally::Program) => 1,
        Some(Tally::Preview) => 2,
        None => 0,
    };
    let control = u16::from(FULL_BRIGHTNESS) << 6 | color << 4 | color << 2 | color;
    let name: String = display.name.chars().take(64).collect();
    let utf_16 = !name.is_ascii();
    let text = if utf_16 {
        name.encode_utf16().flat_map(u16::to_le_bytes).collect()
    } else {
        name.into_bytes()
    };
    let length = u16::try_from(text.len()).expect("at most 256 bytes");
    let screen = 0_u16;
    // What follows the count: version, flags, screen, number, control, length and text.
    let count = 10 + length;
    let mut packet = count.to_le_bytes().to_vec();
    packet.extend([0, u8::from(utf_16)]);
    packet.extend(
        [screen, number, control, length]
            .map(u16::to_le_bytes)
            .concat(),
    );
    packet.extend(text);
    packet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(name: &str, tally: Option<Tally>) -> Display {
        let name = name.into();
        Display { name, tally }
    }

    #[test]
    fn version_3_has_18_bytes() {
        let packet = version_3(1, &display("Cam 1", Some(Tally::Program))).unwrap();
        assert_eq!(packet, b"\x81\x32Cam 1           ");
        let packet = version_3(126, &display("A name that is too l\u{f6}ng", None)).unwrap();
        assert_eq!(packet, b"\xfe\x30A name that is t");
        let packet = version_3(2, &display("B\u{fc}hne", Some(Tally::Preview))).unwrap();
        assert_eq!(packet, b"\x82\x31B?hne           ");
        assert_eq!(version_3(127, &display("", None)), None);
    }

    #[test]
    fn version_5_counts_its_bytes_and_sends_any_name() {
        let packet = version_5(300, &display("Cam", Some(Tally::Program)));
        let expected = b"\x0d\0\0\0\0\0\x2c\x01\xd5\0\x03\0Cam";
        assert_eq!(packet, expected);
        let packet = version_5(1, &display("\u{fc}", Some(Tally::Preview)));
        assert_eq!(packet, b"\x0c\0\0\x01\0\0\x01\0\xea\0\x02\0\xfc\0");
    }
}
