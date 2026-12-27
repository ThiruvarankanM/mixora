use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    Tally, vmx,
    wire::{self, HEADER, Header, Sound},
};

const CONNECT: Duration = Duration::from_secs(2);
const LOOK_UP: Duration = Duration::from_millis(100);
/// A sender silent for this long is gone.
const SILENCE: Duration = Duration::from_secs(8);

/// A picture as RGBA with straight alpha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// Something from a sender. Times are by the sender's clock.
#[derive(Debug)]
pub enum Event {
    Picture(Duration, Picture),
    Sound(Duration, Sound),
    /// The last event there is.
    Lost(String),
}

type Listener = Arc<dyn Fn(Event) + Send + Sync>;

#[derive(Debug)]
struct Life {
    over: AtomicBool,
    heard: Mutex<Instant>,
    tally: Mutex<Tally>,
}

/// Receives one source until dropped.
#[derive(Debug)]
pub struct Receiver {
    life: Arc<Life>,
    /// Pictures and sound come over connections of their own, so neither holds up the other.
    video: TcpStream,
    audio: Option<TcpStream>,
}

impl Receiver {
    /// Connects to the first of `places` that answers. `on_event` is called on other threads.
    pub fn connect(
        places: &[SocketAddr],
        sound: bool,
        on_event: impl Fn(Event) + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let (place, video) = first(places)?;
        ask(&video, &[wire::WANT_VIDEO, wire::WANT_METADATA])?;
        let audio = sound.then(|| TcpStream::connect_timeout(&place, CONNECT));
        let audio = audio.transpose()?;
        if let Some(audio) = &audio {
            ask(audio, &[wire::WANT_AUDIO])?;
        }
        let life = Arc::new(Life {
            over: AtomicBool::new(false),
            heard: Mutex::new(Instant::now()),
            tally: Mutex::default(),
        });
        let listener: Listener = Arc::new(on_event);
        for (stream, tells) in [(Some(&video), true), (audio.as_ref(), false)] {
            let Some(stream) = stream else {
                continue;
            };
            stream.set_read_timeout(Some(LOOK_UP))?;
            let (stream, life, listener) = (stream.try_clone()?, life.clone(), listener.clone());
            thread::Builder::new()
                .name("mixora-omt-in".into())
                .spawn(move || {
                    let mut inward = Line {
                        stream,
                        life: &life,
                        told: tells.then(Tally::default),
                    };
                    let why = receive(&mut inward, &*listener);
                    if !life.over.swap(true, Ordering::AcqRel) {
                        listener(Event::Lost(why));
                    }
                })?;
        }
        Ok(Self { life, video, audio })
    }

    /// Tells the sender where its pictures are shown, a moment later.
    pub fn set_tally(&self, tally: Tally) {
        *lock(&self.life.tally) = tally;
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.life.over.store(true, Ordering::Release);
        for stream in [Some(&self.video), self.audio.as_ref()]
            .into_iter()
            .flatten()
        {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

fn first(places: &[SocketAddr]) -> io::Result<(SocketAddr, TcpStream)> {
    let mut problem = io::Error::other("no address is known");
    for place in places {
        match TcpStream::connect_timeout(place, CONNECT) {
            Ok(stream) => {
                stream.set_nodelay(true)?;
                stream.set_write_timeout(Some(LOOK_UP))?;
                return Ok((*place, stream));
            }
            Err(e) => problem = e,
        }
    }
    Err(problem)
}

fn ask(mut stream: &TcpStream, wishes: &[&str]) -> io::Result<()> {
    let frames: Vec<u8> = wishes.iter().flat_map(|w| wire::metadata(w)).collect();
    stream.write_all(&frames)
}

struct Line<'a> {
    stream: TcpStream,
    life: &'a Life,
    /// The last tally sent, if this connection is the one for it.
    told: Option<Tally>,
}

impl Line<'_> {
    // Reads all of `out`, or says why that is not possible.
    fn fill(&mut self, out: &mut [u8]) -> Result<(), String> {
        let mut done = 0;
        while done < out.len() {
            if self.life.over.load(Ordering::Acquire) {
                return Err("closed".into());
            }
            self.tell();
            match self.stream.read(&mut out[done..]) {
                Ok(0) => return Err("the sender closed the connection".into()),
                Ok(count) => {
                    done += count;
                    *lock(&self.life.heard) = Instant::now();
                }
                Err(e) => match e.kind() {
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
                        if lock(&self.life.heard).elapsed() > SILENCE {
                            let seconds = SILENCE.as_secs();
                            return Err(format!("nothing received for {seconds} seconds"));
                        }
                    }
                    io::ErrorKind::Interrupted => {}
                    _ => return Err(e.to_string()),
                },
            }
        }
        Ok(())
    }

    fn tell(&mut self) {
        let tally = *lock(&self.life.tally);
        if self.told.is_some_and(|told| told != tally) {
            self.told = Some(tally);
            // A broken connection is noticed when reading.
            let _ = ask(&self.stream, &[tally.text()]);
        }
    }
}

fn receive(line: &mut Line<'_>, on_event: &(dyn Fn(Event) + Send + Sync)) -> String {
    let broken = || "the sender does not speak this protocol".to_owned();
    let mut body = Vec::new();
    loop {
        let mut head = [0; HEADER];
        if let Err(why) = line.fill(&mut head) {
            return why;
        }
        let Some(header) = Header::read(&head) else {
            return broken();
        };
        body.resize(header.length, 0);
        if let Err(why) = line.fill(&mut body) {
            return why;
        }
        match header.kind {
            wire::VIDEO => {
                let (video, coded) = match wire::read_video(&body) {
                    Some(Ok(video)) => video,
                    Some(Err(codec)) => return format!("the video format {codec} is not known"),
                    None => return broken(),
                };
                let coded = &coded[..coded.len().saturating_sub(header.metadata)];
                let mut rgba = Vec::new();
                // One damaged picture is no reason to stop.
                if vmx::decode(coded, &video.look, &mut rgba).is_ok() {
                    if video.look.alpha && video.premultiplied {
                        straighten(&mut rgba);
                    }
                    let picture = Picture {
                        width: video.look.width,
                        height: video.look.height,
                        rgba,
                    };
                    on_event(Event::Picture(header.stamp, picture));
                }
            }
            wire::AUDIO => {
                let end = body.len().saturating_sub(header.metadata);
                if let Some(sound) = wire::read_audio(&body[..end]) {
                    on_event(Event::Sound(header.stamp, sound));
                }
            }
            _ => {}
        }
    }
}

fn straighten(rgba: &mut [u8]) {
    for [r, g, b, a] in rgba.as_chunks_mut().0 {
        if (1..255).contains(a) {
            for color in [r, g, b] {
                let straight = (u16::from(*color) * 255 + u16::from(*a) / 2) / u16::from(*a);
                *color = u8::try_from(straight).unwrap_or(255);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn colors_lose_the_transparency_mixed_into_them() {
        let mut rgba = [64, 128, 200, 128, 9, 9, 9, 255, 0, 0, 0, 0];
        super::straighten(&mut rgba);
        assert_eq!(rgba, [128, 255, 255, 128, 9, 9, 9, 255, 0, 0, 0, 0]);
    }
}
