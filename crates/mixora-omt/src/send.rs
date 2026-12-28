use std::{
    fmt,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, SyncSender},
    },
    thread,
    time::Duration,
};

use socket2::{Domain, Socket, Type};

use crate::{
    Announcement, Tally,
    vmx::{Encoder, Look, Quality, Space},
    wire::{self, HEADER, Header, VideoHeader, Wish},
};

/// The ports the protocol uses.
const PORTS: std::ops::RangeInclusive<u16> = 6400..=6600;
/// Frames waiting for one receiver before it misses some.
const WAITING: usize = 4;
const LOOK_UP: Duration = Duration::from_millis(20);
const MOST_RECEIVERS: usize = 64;

/// Who may receive a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reach {
    /// Everyone on the network, who also see its name.
    #[default]
    Network,
    /// Only programs on this computer that know the port.
    ThisComputer,
}

/// A picture on its way out, as opaque RGBA.
pub struct Outgoing {
    pub width: usize,
    pub height: usize,
    /// Pictures per second as a fraction.
    pub rate: (u32, u32),
    pub at: Duration,
    pub rgba: Box<dyn AsRef<[u8]> + Send>,
}

impl fmt::Debug for Outgoing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Outgoing")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, Default)]
#[expect(clippy::struct_excessive_bools, reason = "each is asked for by itself")]
struct Wishes {
    video: bool,
    audio: bool,
    metadata: bool,
    preview: bool,
    quality: Option<Quality>,
    tally: Tally,
}

#[derive(Debug)]
struct Connection {
    stream: TcpStream,
    frames: SyncSender<Arc<Vec<u8>>>,
    wishes: Mutex<Wishes>,
    over: AtomicBool,
}

impl Connection {
    fn close(&self) {
        self.over.store(true, Ordering::Release);
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

#[derive(Debug, Default)]
struct Shared {
    over: AtomicBool,
    connections: Mutex<Vec<Arc<Connection>>>,
    next: Mutex<Option<Outgoing>>,
    ready: Condvar,
    sent: AtomicU64,
    missed: AtomicU64,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn wishes(&self) -> Vec<Wishes> {
        let connections = lock(&self.connections);
        connections.iter().map(|c| *lock(&c.wishes)).collect()
    }

    fn send(&self, frame: &Arc<Vec<u8>>, wanted: impl Fn(&Wishes) -> bool) {
        for connection in lock(&self.connections).iter() {
            if wanted(&lock(&connection.wishes)) {
                let went = connection.frames.try_send(frame.clone()).is_ok();
                let count = if went { &self.sent } else { &self.missed };
                count.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    fn tally(&self) -> Tally {
        self.wishes().iter().fold(Tally::default(), |all, w| Tally {
            preview: all.preview || w.tally.preview,
            program: all.program || w.tally.program,
        })
    }

    // Every receiver hears where all of them together show the source.
    fn pass_on_tally(&self) {
        let frame = Arc::new(wire::metadata(self.tally().text()));
        self.send(&frame, |wishes| wishes.metadata);
    }
}

/// How a source is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Traffic {
    /// Connections that take pictures.
    pub viewers: usize,
    pub sent: u64,
    /// Frames that a receiver was too slow for.
    pub missed: u64,
}

/// Offers one source until dropped. Nothing here waits for the network.
#[derive(Debug)]
pub struct Sender {
    shared: Arc<Shared>,
    port: u16,
    _announcement: Option<Announcement>,
}

impl Sender {
    pub fn open(name: &str, reach: Reach) -> io::Result<Self> {
        let listener = listen(reach)?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let shared = Arc::new(Shared::default());
        let here = shared.clone();
        thread::Builder::new()
            .name("mixora-omt-door".into())
            .spawn(move || accept(&listener, &here))?;
        let here = shared.clone();
        thread::Builder::new()
            .name("mixora-omt-out".into())
            .spawn(move || encode(&here))?;
        let announcement = match reach {
            Reach::Network => Some(Announcement::new(name, port).map_err(io::Error::other)?),
            Reach::ThisComputer => None,
        };
        Ok(Self {
            shared,
            port,
            _announcement: announcement,
        })
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Whether anyone takes pictures right now.
    #[must_use]
    pub fn is_watched(&self) -> bool {
        self.shared.wishes().iter().any(|w| w.video)
    }

    #[must_use]
    pub fn traffic(&self) -> Traffic {
        Traffic {
            viewers: self.shared.wishes().iter().filter(|w| w.video).count(),
            sent: self.shared.sent.load(Ordering::Relaxed),
            missed: self.shared.missed.load(Ordering::Relaxed),
        }
    }

    /// Where the receivers together show this source.
    #[must_use]
    pub fn tally(&self) -> Tally {
        self.shared.tally()
    }

    /// Replaces a picture that is still waiting to be coded.
    pub fn show(&self, picture: Outgoing) {
        *lock(&self.shared.next) = Some(picture);
        self.shared.ready.notify_one();
    }

    /// `samples` holds one value of each channel in turn, 32 channels at most.
    pub fn play(&self, at: Duration, rate: u32, channels: usize, samples: &[f32]) {
        let wanted = self.shared.wishes().iter().any(|w| w.audio);
        if wanted && (1..=32).contains(&channels) {
            let frame = Arc::new(wire::audio(at, rate, channels, samples));
            self.shared.send(&frame, |wishes| wishes.audio);
        }
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        // Under the lock, so the coding thread cannot miss it before it starts to wait.
        let next = lock(&self.shared.next);
        self.shared.over.store(true, Ordering::Release);
        drop(next);
        self.shared.ready.notify_one();
        for connection in lock(&self.shared.connections).drain(..) {
            connection.close();
        }
    }
}

fn listen(reach: Reach) -> io::Result<TcpListener> {
    let mut problem = io::Error::other("no port is free");
    for port in PORTS {
        let listener = match reach {
            Reach::ThisComputer => TcpListener::bind((Ipv4Addr::LOCALHOST, port)),
            Reach::Network => {
                both(port).or_else(|_| TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)))
            }
        };
        match listener {
            Ok(listener) => return Ok(listener),
            Err(e) => problem = e,
        }
    }
    Err(problem)
}

// Listens for both kinds of Internet address.
fn both(port: u16) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::IPV6, Type::STREAM, None)?;
    socket.set_only_v6(false)?;
    #[cfg(unix)]
    socket.set_reuse_address(true)?;
    socket.bind(&SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port).into())?;
    socket.listen(16)?;
    Ok(socket.into())
}

fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    while !shared.over.load(Ordering::Acquire) {
        lock(&shared.connections).retain(|c| !c.over.load(Ordering::Acquire));
        match listener.accept() {
            Ok((stream, _)) => {
                if lock(&shared.connections).len() < MOST_RECEIVERS {
                    let _ = welcome(stream, shared);
                }
            }
            Err(_) => thread::sleep(LOOK_UP),
        }
    }
}

fn welcome(stream: TcpStream, shared: &Arc<Shared>) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_nodelay(true)?;
    let (mut reader, mut writer) = (stream.try_clone()?, stream.try_clone()?);
    let (frames, queue) = mpsc::sync_channel::<Arc<Vec<u8>>>(WAITING);
    let version = env!("CARGO_PKG_VERSION");
    let hello =
        format!(r#"<OMTInfo ProductName="Mixora" Manufacturer="Mixora" Version="{version}" />"#);
    let _ = frames.try_send(Arc::new(wire::metadata(&hello)));
    let connection = Arc::new(Connection {
        stream,
        frames,
        wishes: Mutex::default(),
        over: AtomicBool::new(false),
    });
    {
        let mut connections = lock(&shared.connections);
        // Closing went through the list already.
        if shared.over.load(Ordering::Acquire) {
            return Ok(());
        }
        connections.push(connection.clone());
    }
    let theirs = Arc::downgrade(&connection);
    let writing = thread::Builder::new()
        .name("mixora-omt-write".into())
        .spawn(move || {
            for frame in queue {
                if writer.write_all(&frame).is_err() {
                    break;
                }
            }
            if let Some(connection) = theirs.upgrade() {
                connection.close();
            }
        });
    let shared = Arc::downgrade(shared);
    let theirs = connection.clone();
    let reading = thread::Builder::new()
        .name("mixora-omt-read".into())
        .spawn(move || {
            while let Ok(wish) = next_wish(&mut reader) {
                let Some(shared) = shared.upgrade() else {
                    break;
                };
                let told = matches!(wish, Some(Wish::Tally(_) | Wish::Metadata));
                if let Some(wish) = wish {
                    note(&mut lock(&theirs.wishes), &wish);
                }
                if told {
                    shared.pass_on_tally();
                }
            }
            theirs.close();
            if let Some(shared) = shared.upgrade() {
                lock(&shared.connections).retain(|c| !Arc::ptr_eq(c, &theirs));
                shared.pass_on_tally();
            }
        });
    if writing.is_err() || reading.is_err() {
        connection.close();
    }
    Ok(())
}

// An error at the end of the connection, `None` for words that change nothing.
fn next_wish(reader: &mut TcpStream) -> Result<Option<Wish>, ()> {
    let mut head = [0; HEADER];
    reader.read_exact(&mut head).map_err(drop)?;
    let header = Header::read(&head)
        .filter(|h| h.kind == wire::METADATA)
        .ok_or(())?;
    let mut body = vec![0; header.length];
    reader.read_exact(&mut body).map_err(drop)?;
    Ok(wire::read_metadata(&body).and_then(Wish::from_text))
}

fn note(wishes: &mut Wishes, wish: &Wish) {
    match *wish {
        Wish::Video => wishes.video = true,
        Wish::Audio => wishes.audio = true,
        Wish::Metadata => wishes.metadata = true,
        Wish::Preview(on) => wishes.preview = on,
        Wish::Quality(quality) => wishes.quality = Some(quality),
        Wish::Tally(tally) => wishes.tally = tally,
    }
}

fn encode(shared: &Shared) {
    let mut encoder: Option<(Quality, Encoder)> = None;
    let mut coded = Vec::new();
    loop {
        let picture = {
            let mut next = lock(&shared.next);
            loop {
                if shared.over.load(Ordering::Acquire) {
                    return;
                }
                if let Some(picture) = next.take() {
                    break picture;
                }
                next = shared
                    .ready
                    .wait(next)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        };
        let viewers: Vec<_> = shared.wishes().into_iter().filter(|w| w.video).collect();
        if viewers.is_empty() {
            continue;
        }
        let quality = viewers.iter().filter_map(|w| w.quality).max();
        let quality = quality.unwrap_or_default();
        let look = Look {
            width: picture.width,
            height: picture.height,
            space: Space::usual(picture.height),
            alpha: false,
        };
        if !matches!(&encoder, Some((q, e)) if *q == quality && e.look() == look) {
            encoder = Encoder::new(look, quality).ok().map(|e| (quality, e));
        }
        let Some((_, encoder)) = &mut encoder else {
            continue;
        };
        if encoder
            .encode((*picture.rgba).as_ref(), &mut coded)
            .is_err()
        {
            continue;
        }
        let header = VideoHeader {
            look,
            rate: picture.rate,
            premultiplied: false,
        };
        let frame = |preview: bool| {
            let coded = if preview {
                &coded[..encoder.preview()]
            } else {
                &coded[..]
            };
            Arc::new(wire::video(picture.at, &header, preview, coded))
        };
        for preview in [false, true] {
            if viewers.iter().any(|w| w.preview == preview) {
                shared.send(&frame(preview), |w| w.video && w.preview == preview);
            }
        }
    }
}
