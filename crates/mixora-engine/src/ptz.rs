//! Cameras that turn and zoom, in the VISCA protocol.
//!
//! Written from <https://www.sony.jp/remote-camera/download/pdf/BRC-AM7/50660650M.pdf>.

use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use mixora_core::{Event, InputId, PtzCamera, PtzCommand, PtzFocus, PtzMove, PtzProtocol, Show};

const CONNECT: Duration = Duration::from_secs(2);
/// Cameras answer within four pictures.
const UDP_ANSWER: Duration = Duration::from_millis(300);
const TCP_ANSWER: Duration = Duration::from_secs(1);
const UDP_TRIES: u32 = 3;
const BUSY: Duration = Duration::from_millis(50);
const LAST_WORDS: Duration = Duration::from_secs(1);
const MAX_MESSAGE: usize = 64 * 1024;

const PAN_SPEEDS: f32 = 24.0;
/// Some cameras know 23 or 24, but all know 20.
const TILT_SPEEDS: f32 = 20.0;
const ZOOM_SPEEDS: f32 = 7.0;

const END: u8 = 0xff;
const COMMAND: [u8; 2] = [0x01, 0x00];
const REPLY: [u8; 2] = [0x01, 0x11];
const CONTROL: [u8; 2] = [0x02, 0x00];
const CONTROL_REPLY: [u8; 2] = [0x02, 0x01];

type Wanted = (InputId, PtzCommand);

/// Sends commands to cameras in the background, one thread for each camera.
#[derive(Debug)]
pub(crate) struct Cameras {
    workers: Vec<Worker>,
    failed: Sender<Event>,
    failures: Receiver<Event>,
}

#[derive(Debug)]
struct Worker {
    camera: PtzCamera,
    commands: Sender<Wanted>,
    thread: JoinHandle<()>,
}

impl Default for Cameras {
    fn default() -> Self {
        let (failed, failures) = mpsc::channel();
        Self {
            workers: Vec::new(),
            failed,
            failures,
        }
    }
}

impl Cameras {
    pub fn send(&mut self, camera: &PtzCamera, input: InputId, command: PtzCommand) {
        let known = self.workers.iter().position(|w| w.camera == *camera);
        let index = known.unwrap_or_else(|| {
            let (commands, received) = mpsc::channel();
            let (of, failed) = (camera.clone(), self.failed.clone());
            self.workers.push(Worker {
                camera: camera.clone(),
                commands,
                thread: thread::spawn(move || run(of, &received, &failed)),
            });
            self.workers.len() - 1
        });
        let _ = self.workers[index].commands.send((input, command));
    }

    /// Lets go of the cameras that no input uses any more.
    pub fn keep_used(&mut self, show: &Show) {
        let used =
            |camera: &PtzCamera| show.inputs().iter().any(|i| i.ptz.as_ref() == Some(camera));
        self.workers.retain(|worker| used(&worker.camera));
    }

    pub fn failures(&self) -> Vec<Event> {
        self.failures.try_iter().collect()
    }
}

impl Drop for Cameras {
    /// Gives moving cameras a moment to be stopped.
    fn drop(&mut self) {
        let threads: Vec<_> = self.workers.drain(..).map(|w| w.thread).collect();
        let until = Instant::now() + LAST_WORDS;
        while threads.iter().any(|t| !t.is_finished()) && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn run(camera: PtzCamera, commands: &Receiver<Wanted>, failed: &Sender<Event>) {
    let mut remote = Remote { camera, link: None };
    let mut queue = VecDeque::new();
    let mut moving = false;
    while let Some(next) = queue.pop_front().or_else(|| commands.recv().ok()) {
        queue.push_front(next);
        for wanted in commands.try_iter() {
            add(&mut queue, wanted);
        }
        let Some((input, command)) = queue.pop_front() else {
            continue;
        };
        if let PtzCommand::Move(to) = command {
            moving = to != PtzMove::default();
        }
        let mut result = Ok(());
        for message in messages(command) {
            let sent = remote.send(&message);
            let lost = matches!(sent, Err(Failure::Lost(_)));
            result = result.and(sent);
            if lost {
                // Old commands would surprise when the camera is back, but it must still stop.
                queue.retain(|(_, command)| is_stop(*command));
                break;
            }
        }
        if let Err(failure) = result {
            let error = failure.to_string();
            let _ = failed.send(Event::PtzFailed { input, error });
        }
    }
    if moving {
        for message in messages(PtzCommand::Move(PtzMove::default())) {
            let _ = remote.send(&message);
        }
    }
}

fn is_stop(command: PtzCommand) -> bool {
    command == PtzCommand::Move(PtzMove::default()) || command == PtzCommand::Focus(PtzFocus::Stop)
}

/// A slow camera skips to the latest of several moves.
fn add(queue: &mut VecDeque<Wanted>, wanted: Wanted) {
    let is_move = |(_, command): &Wanted| matches!(command, PtzCommand::Move(_));
    if is_move(&wanted) && queue.back().is_some_and(is_move) {
        queue.pop_back();
    }
    queue.push_back(wanted);
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "speeds are from -1 to 1"
)]
fn step(speed: f32, steps: f32) -> u8 {
    (speed.abs() * steps).round() as u8
}

fn messages(command: PtzCommand) -> Vec<Vec<u8>> {
    let bodies: Vec<Vec<u8>> = match command {
        PtzCommand::Move(PtzMove { pan, tilt, zoom }) => {
            let way = |speed: f32, less, more| match speed {
                0.0 => 3,
                s if s < 0.0 => less,
                _ => more,
            };
            let zoom_way = way(zoom, 0x30, 0x20);
            let zoom_step = step(zoom, ZOOM_SPEEDS);
            vec![
                vec![
                    0x06,
                    0x01,
                    step(pan, PAN_SPEEDS).max(1),
                    step(tilt, TILT_SPEEDS).max(1),
                    way(pan, 1, 2),
                    way(tilt, 2, 1),
                ],
                vec![
                    0x04,
                    0x07,
                    if zoom == 0.0 { 0 } else { zoom_way | zoom_step },
                ],
            ]
        }
        PtzCommand::Home => vec![vec![0x06, 0x04]],
        PtzCommand::Focus(focus) => {
            let manual = vec![0x04, 0x38, 0x03];
            match focus {
                PtzFocus::Auto => vec![vec![0x04, 0x38, 0x02]],
                PtzFocus::Manual => vec![manual],
                PtzFocus::Far => vec![manual, vec![0x04, 0x08, 0x02]],
                PtzFocus::Near => vec![manual, vec![0x04, 0x08, 0x03]],
                PtzFocus::Stop => vec![vec![0x04, 0x08, 0x00]],
            }
        }
        PtzCommand::SavePreset(preset) => vec![vec![0x04, 0x3f, 0x01, preset.saturating_sub(1)]],
        PtzCommand::RecallPreset(preset) => vec![vec![0x04, 0x3f, 0x02, preset.saturating_sub(1)]],
    };
    let message = |body: Vec<u8>| [&[0x81, 0x01], &body[..], &[END]].concat();
    bodies.into_iter().map(message).collect()
}

#[derive(Debug, thiserror::Error)]
enum Failure {
    /// Nothing else will get through either.
    #[error("the camera cannot be reached: {0}")]
    Lost(#[from] io::Error),
    #[error("{0}")]
    Refused(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Accepted,
    Done,
    Refused(u8),
    WrongNumber,
    Reset,
}

struct Remote {
    camera: PtzCamera,
    link: Option<Link>,
}

impl Remote {
    fn send(&mut self, message: &[u8]) -> Result<(), Failure> {
        if let Some(mut link) = self.link.take() {
            match link.send(message) {
                // Cameras close connections that were quiet for long.
                Err(Failure::Lost(e)) if link.is_tcp() && e.kind() != ErrorKind::TimedOut => {}
                Err(Failure::Lost(e)) => return Err(e.into()),
                result => {
                    self.link = Some(link);
                    return result;
                }
            }
        }
        let mut link = Link::open(&self.camera)?;
        let result = link.send(message);
        if !matches!(result, Err(Failure::Lost(_))) {
            self.link = Some(link);
        }
        result
    }
}

enum Socket {
    Udp(UdpSocket),
    Tcp(TcpStream),
}

struct Link {
    socket: Socket,
    /// Sony's messages have a header with a number.
    numbered: bool,
    number: u32,
    received: Vec<u8>,
}

impl Link {
    fn open(camera: &PtzCamera) -> io::Result<Self> {
        let target = camera.target().ok_or(ErrorKind::InvalidInput)?;
        let mut addresses: Vec<_> = target.to_socket_addrs()?.collect();
        addresses.sort_by_key(SocketAddr::is_ipv6);
        let tcp = camera.protocol == PtzProtocol::ViscaTcp;
        let mut result = Err(io::Error::from(ErrorKind::AddrNotAvailable));
        for address in addresses {
            result = connect(address, tcp);
            if result.is_ok() {
                break;
            }
        }
        let mut link = Self {
            socket: result?,
            numbered: camera.protocol == PtzProtocol::ViscaIp,
            number: 0,
            received: Vec::new(),
        };
        if link.numbered {
            link.reset()?;
        }
        Ok(link)
    }

    fn is_tcp(&self) -> bool {
        matches!(self.socket, Socket::Tcp(_))
    }

    /// Starts counting messages from the beginning. Not every camera answers this.
    fn reset(&mut self) -> io::Result<()> {
        self.number = 0;
        self.write(CONTROL, &[0x01])?;
        let until = Instant::now() + UDP_ANSWER;
        while let Some(answer) = self.answer(until)? {
            if answer == Answer::Reset {
                break;
            }
        }
        Ok(())
    }

    fn send(&mut self, message: &[u8]) -> Result<(), Failure> {
        self.number = self.number.wrapping_add(1);
        let (tries, patience) = if self.is_tcp() {
            (1, TCP_ANSWER)
        } else {
            (UDP_TRIES, UDP_ANSWER)
        };
        let mut sent = 0;
        let mut busy = 0;
        while sent < tries {
            self.write(COMMAND, message)?;
            sent += 1;
            let until = Instant::now() + patience;
            let mut heard = false;
            loop {
                match self.answer(until)? {
                    // Without numbers this may be about an earlier command.
                    Some(Answer::Done) if !self.numbered => heard = true,
                    Some(Answer::Accepted | Answer::Done) => return Ok(()),
                    Some(Answer::Refused(0x03)) if busy < 10 => {
                        busy += 1;
                        sent -= 1;
                        thread::sleep(BUSY);
                        self.number = self.number.wrapping_add(1);
                        break;
                    }
                    // An earlier command was cancelled.
                    Some(Answer::Refused(0x04) | Answer::Reset) => {}
                    Some(Answer::Refused(code)) => return Err(Failure::Refused(reason(code))),
                    // The first try did arrive.
                    Some(Answer::WrongNumber) if sent > 1 => return Ok(()),
                    Some(Answer::WrongNumber) => {
                        self.reset()?;
                        self.number = 1;
                        break;
                    }
                    None if heard => return Ok(()),
                    None => break,
                }
            }
        }
        Err(io::Error::new(ErrorKind::TimedOut, "no answer").into())
    }

    fn write(&mut self, kind: [u8; 2], message: &[u8]) -> io::Result<()> {
        let mut bytes = Vec::new();
        if self.numbered {
            bytes.extend(kind);
            bytes.extend([0, u8::try_from(message.len()).unwrap_or(u8::MAX)]);
            bytes.extend(self.number.to_be_bytes());
        }
        bytes.extend(message);
        match &mut self.socket {
            Socket::Udp(socket) => socket.send(&bytes).map(|_| ()),
            Socket::Tcp(stream) => stream.write_all(&bytes),
        }
    }

    fn answer(&mut self, until: Instant) -> io::Result<Option<Answer>> {
        loop {
            if self.numbered {
                let packet = std::mem::take(&mut self.received);
                if let Some(answer) = numbered_answer(&packet, self.number) {
                    return Ok(Some(answer));
                }
            } else {
                while let Some(end) = self.received.iter().position(|b| *b == END) {
                    let message: Vec<u8> = self.received.drain(..=end).collect();
                    if let Some(answer) = plain_answer(&message) {
                        return Ok(Some(answer));
                    }
                }
            }
            if !self.read(until)? {
                return Ok(None);
            }
        }
    }

    /// False if nothing came in time.
    fn read(&mut self, until: Instant) -> io::Result<bool> {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        let mut bytes = [0; 1500];
        let result = match &mut self.socket {
            Socket::Udp(socket) => {
                socket.set_read_timeout(Some(left))?;
                socket.recv(&mut bytes)
            }
            Socket::Tcp(stream) => {
                stream.set_read_timeout(Some(left))?;
                match stream.read(&mut bytes) {
                    Ok(0) => Err(ErrorKind::UnexpectedEof.into()),
                    result => result,
                }
            }
        };
        match result {
            Ok(_) if self.received.len() > MAX_MESSAGE => Err(ErrorKind::InvalidData.into()),
            Ok(count) => {
                self.received.extend(&bytes[..count]);
                Ok(true)
            }
            Err(e) if [ErrorKind::WouldBlock, ErrorKind::TimedOut].contains(&e.kind()) => Ok(false),
            Err(e) if e.kind() == ErrorKind::Interrupted => Ok(true),
            Err(e) => Err(e),
        }
    }
}

fn connect(address: SocketAddr, tcp: bool) -> io::Result<Socket> {
    if tcp {
        let stream = TcpStream::connect_timeout(&address, CONNECT)?;
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(TCP_ANSWER))?;
        return Ok(Socket::Tcp(stream));
    }
    let socket = if address.is_ipv4() {
        UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?
    } else {
        UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0))?
    };
    socket.connect(address)?;
    Ok(Socket::Udp(socket))
}

fn plain_answer(message: &[u8]) -> Option<Answer> {
    let [_, kind, rest @ ..] = message else {
        return None;
    };
    match kind >> 4 {
        4 => Some(Answer::Accepted),
        5 => Some(Answer::Done),
        6 => rest.first().map(|code| Answer::Refused(*code)),
        _ => None,
    }
}

/// The answer in a packet, unless it is about another message.
fn numbered_answer(packet: &[u8], number: u32) -> Option<Answer> {
    let (header, payload) = packet.split_at_checked(8)?;
    let kind = [header[0], header[1]];
    if kind == CONTROL_REPLY {
        return match payload {
            [0x01, ..] => Some(Answer::Reset),
            [0x0f, 0x01, ..] => Some(Answer::WrongNumber),
            _ => None,
        };
    }
    (kind == REPLY && header[4..] == number.to_be_bytes())
        .then(|| plain_answer(payload))
        .flatten()
}

fn reason(code: u8) -> &'static str {
    match code {
        0x01 | 0x02 => "the camera does not know this command",
        0x03 => "the camera is busy",
        0x41 => "the camera cannot do this now",
        _ => "the camera refused this",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(command: PtzCommand) -> Vec<String> {
        let line = |m: Vec<u8>| m.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>();
        messages(command)
            .into_iter()
            .map(|m| line(m).join(" "))
            .collect()
    }

    #[test]
    fn commands_are_written_as_in_the_document() {
        let go = |pan, tilt, zoom| hex(PtzCommand::Move(PtzMove { pan, tilt, zoom }));
        assert_eq!(
            go(0.0, 0.0, 0.0),
            ["81 01 06 01 01 01 03 03 ff", "81 01 04 07 00 ff"]
        );
        assert_eq!(
            go(-1.0, 1.0, 1.0),
            ["81 01 06 01 18 14 01 01 ff", "81 01 04 07 27 ff"]
        );
        assert_eq!(
            go(0.5, -0.01, -0.01),
            ["81 01 06 01 0c 01 02 02 ff", "81 01 04 07 30 ff"]
        );
        assert_eq!(hex(PtzCommand::Home), ["81 01 06 04 ff"]);
        assert_eq!(hex(PtzCommand::SavePreset(1)), ["81 01 04 3f 01 00 ff"]);
        assert_eq!(hex(PtzCommand::RecallPreset(255)), ["81 01 04 3f 02 fe ff"]);
        let focus = |focus| hex(PtzCommand::Focus(focus));
        assert_eq!(focus(PtzFocus::Auto), ["81 01 04 38 02 ff"]);
        assert_eq!(
            focus(PtzFocus::Near),
            ["81 01 04 38 03 ff", "81 01 04 08 03 ff"]
        );
        assert_eq!(
            focus(PtzFocus::Far),
            ["81 01 04 38 03 ff", "81 01 04 08 02 ff"]
        );
        assert_eq!(focus(PtzFocus::Stop), ["81 01 04 08 00 ff"]);
    }

    #[test]
    fn answers_about_other_messages_are_skipped() {
        let accepted = [1, 0x11, 0, 3, 0, 0, 0, 7, 0x90, 0x41, 0xff];
        assert_eq!(numbered_answer(&accepted, 7), Some(Answer::Accepted));
        assert_eq!(numbered_answer(&accepted, 8), None);
        assert_eq!(numbered_answer(&accepted[..5], 7), None);
        let wrong = [2, 1, 0, 2, 0, 0, 0, 0, 0x0f, 0x01];
        assert_eq!(numbered_answer(&wrong, 7), Some(Answer::WrongNumber));
        let refused = [0x90, 0x60, 0x02, 0xff];
        assert_eq!(plain_answer(&refused), Some(Answer::Refused(2)));
    }

    #[test]
    fn waiting_moves_are_replaced_by_the_latest() {
        let go = |pan| {
            (
                InputId(1),
                PtzCommand::Move(PtzMove {
                    pan,
                    ..PtzMove::default()
                }),
            )
        };
        let home = (InputId(1), PtzCommand::Home);
        let mut queue = VecDeque::new();
        for wanted in [go(0.1), go(0.2), home, go(0.3), go(0.0)] {
            add(&mut queue, wanted);
        }
        assert_eq!(queue, [go(0.2), home, go(0.0)]);
    }
}
