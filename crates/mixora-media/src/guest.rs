use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use str0m::change::SdpOffer;
use str0m::format::{Codec, CodecExtra, PayloadParams};
use str0m::media::{KeyframeRequestKind, MediaData, Mid};
use str0m::net::{Protocol, Receive, Transmit};
use str0m::stats::PeerStats;
use str0m::{Candidate, Event, Input, Output, Rtc, RtcError};

use crate::returns::{Inbox, Listener, Listeners, ReturnVideo};
use crate::{GuestStats, JoinError, MediaError, VideoSpec};

/// Pictures and sound wait this long, so ones the network delayed still arrive in time.
pub(crate) const LATENCY: gst::ClockTime = gst::ClockTime::from_mseconds(150);
/// A guest this quiet has lost the connection.
const SILENCE: Duration = Duration::from_secs(8);
/// How long a guest may stay without an input, which is briefly gone when it reopens.
const HOMELESS: Duration = Duration::from_secs(5);
/// A goodbye is said this often, as the network may lose one.
const GOODBYES: u32 = 5;
const GOODBYE_INTERVAL: Duration = Duration::from_millis(50);
const KEYFRAME_INTERVAL: Duration = Duration::from_secs(1);
const STATS_INTERVAL: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_millis(50);
/// While a guest watches, so what is ready soon leaves.
const BUSY_TICK: Duration = Duration::from_millis(5);
const DATAGRAM: usize = 2000;

/// The guest inputs of a show, by the key in their link.
#[derive(Debug, Clone, Default)]
pub struct Guests {
    doors: Arc<Mutex<HashMap<String, Weak<Door>>>>,
    program: Arc<ReturnVideo>,
    /// Who hears the show, by key.
    ears: Arc<Mutex<HashMap<String, Arc<Listeners>>>>,
    stats: Arc<Mutex<HashMap<String, GuestStats>>>,
}

impl Guests {
    /// How well the guest with this key is connected, while they are.
    pub fn stats(&self, key: &str) -> Option<GuestStats> {
        lock(&self.stats).get(key).copied()
    }

    pub(crate) fn open(&self, key: &str, door: &Arc<Door>) {
        let mut doors = lock(&self.doors);
        doors.retain(|_, door| door.strong_count() > 0);
        doors.insert(key.to_owned(), Arc::downgrade(door));
    }

    fn door(&self, key: &str) -> Option<Arc<Door>> {
        lock(&self.doors).get(key)?.upgrade()
    }

    /// Whether a link with this key works.
    pub fn knows(&self, key: &str) -> bool {
        self.door(key).is_some()
    }

    /// Whether anyone needs [`Guests::show`].
    pub fn are_watching(&self) -> bool {
        !self.program.listeners.is_empty()
    }

    /// Sends the guests a picture of the show. Never blocks.
    pub fn show(
        &self,
        rgba: impl AsRef<[u8]> + Send + 'static,
        spec: VideoSpec,
        captured: Instant,
    ) {
        self.program.show(rgba, spec, captured);
    }

    /// The guest with this key, while they want to hear the show.
    pub fn listener(&self, key: &str) -> Option<Listener> {
        let mut ears = lock(&self.ears);
        ears.retain(|_, listeners| !listeners.is_empty());
        ears.get(key).cloned().map(Listener)
    }
}

/// Where a guest's media enters the player of their input.
pub(crate) struct Door {
    pub pipeline: gst::Pipeline,
    pub video: gst_app::AppSrc,
    pub audio: Option<gst_app::AppSrc>,
    pub codec: Mutex<Option<Codec>>,
    pub on_media: Box<dyn Fn() + Send + Sync>,
    pub on_lost: Box<dyn Fn(&str) + Send + Sync>,
}

impl std::fmt::Debug for Door {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Door").finish_non_exhaustive()
    }
}

impl Door {
    fn accept_codec(&self, codec: Codec) -> bool {
        let mut current = lock(&self.codec);
        if current.is_none() {
            let caps = if codec == Codec::H264 {
                gst::Caps::builder("video/x-h264")
                    .field("stream-format", "byte-stream")
                    .field("alignment", "au")
                    .build()
            } else {
                gst::Caps::new_empty_simple("video/x-vp8")
            };
            self.video.set_caps(Some(&caps));
            *current = Some(codec);
        }
        *current == Some(codec)
    }
}

/// Carries every guest over one UDP port.
#[derive(Debug)]
pub struct GuestHub {
    messages: Sender<Message>,
    port: u16,
    present: Present,
}

/// Who holds each link now.
type Present = Arc<Mutex<HashMap<String, u64>>>;

#[derive(Debug)]
enum Message {
    /// Answers once the guest can be heard.
    Join(Box<Client>, Sender<()>),
    Leave(String, u64),
}

impl GuestHub {
    pub fn start(socket: UdpSocket) -> Result<Self, MediaError> {
        let fail = |e: std::io::Error| MediaError::Guests(e.to_string());
        let port = socket.local_addr().map_err(fail)?.port();
        socket.set_nonblocking(false).map_err(fail)?;
        let (messages, inbox) = mpsc::channel();
        let present = Present::default();
        let holders = present.clone();
        thread::Builder::new()
            .name("mixora-guests".into())
            .spawn(move || run(&socket, &inbox, &holders))
            .map_err(fail)?;
        Ok(Self {
            messages,
            port,
            present,
        })
    }

    /// Answers a browser's offer. `hosts` are the addresses it can reach this computer at,
    /// the one it already used first. Returns the answer and a number to leave with, or to
    /// come back with after a lost connection as `again`, which never pushes out another guest.
    pub fn join(
        &self,
        guests: &Guests,
        key: &str,
        offer: &str,
        again: Option<u64>,
        hosts: &[IpAddr],
    ) -> Result<(String, u64), JoinError> {
        if !guests.knows(key) {
            return Err(JoinError::NoGuest);
        }
        let refused = |e: &dyn std::fmt::Display| JoinError::Offer(e.to_string());
        let offer = SdpOffer::from_sdp_string(offer).map_err(|e| refused(&e))?;
        let now = Instant::now();
        let mut rtc = Rtc::builder()
            .set_ice_lite(true)
            .clear_codecs()
            .enable_opus(true, false)
            .enable_vp8(true)
            .enable_h264(true)
            .set_reordering_size_audio(5)
            .set_stats_interval(Some(STATS_INTERVAL))
            .build(now);
        let hosts: Vec<_> = hosts
            .iter()
            .map(|&ip| SocketAddr::new(ip, self.port))
            .collect();
        for &host in &hosts {
            rtc.add_local_candidate(Candidate::host(host, "udp").map_err(|e| refused(&e))?);
        }
        let local = *hosts.first().ok_or_else(|| refused(&"no address"))?;
        let answer = rtc.sdp_api().accept_offer(offer);
        let answer = answer.map_err(|e| refused(&e))?.to_sdp_string();
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let client = Client {
            id,
            rtc,
            key: key.to_owned(),
            guests: guests.clone(),
            local,
            replaced: false,
            door: Weak::new(),
            housed: now,
            heard: now,
            video: Timeline::default(),
            audio: Timeline::default(),
            keyframe: Keyframe::default(),
            sends: [None; 2],
            inbox: None,
            started: false,
            carried: (now, [0; 2]),
            goodbye: None,
        };
        let mut present = lock(&self.present);
        let holder = present.get(key).copied();
        if again.is_some() && holder.is_some() && holder != again {
            return Err(JoinError::Taken);
        }
        let stopped = "the guest connection has stopped";
        let (ready, heard) = mpsc::channel();
        self.messages
            .send(Message::Join(Box::new(client), ready))
            .map_err(|_| refused(&stopped))?;
        present.insert(key.to_owned(), id);
        drop(present);
        heard.recv().map_err(|_| refused(&stopped))?;
        Ok((answer, id))
    }

    pub fn leave(&self, key: &str, id: u64) {
        let _ = self.messages.send(Message::Leave(key.to_owned(), id));
    }
}

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn run(socket: &UdpSocket, inbox: &Receiver<Message>, present: &Present) {
    let mut clients: Vec<Client> = Vec::new();
    let mut datagram = vec![0; DATAGRAM];
    loop {
        let message = if clients.is_empty() {
            inbox.recv().map_err(|_| TryRecvError::Disconnected)
        } else {
            inbox.try_recv()
        };
        match message {
            Ok(Message::Join(client, ready)) => {
                for earlier in clients.iter_mut().filter(|c| c.key == client.key) {
                    let _ = earlier.close();
                    earlier.door = Weak::new();
                    earlier.replaced = true;
                    earlier.inbox = None;
                }
                lock(&client.guests.stats).remove(&client.key);
                clients.push(*client);
                let _ = ready.send(());
            }
            Ok(Message::Leave(key, id)) => {
                for client in &mut clients {
                    if client.id == id && client.key == key {
                        let _ = client.close();
                    }
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return,
        }

        let now = Instant::now();
        let watched = clients.iter().any(|client| client.inbox.is_some());
        let mut wake = now + if watched { BUSY_TICK } else { TICK };
        clients.retain_mut(|client| {
            if let Some(next) = client.poll(socket, now) {
                wake = wake.min(next);
                return true;
            }
            let mut present = lock(present);
            if present.get(&client.key) == Some(&client.id) {
                present.remove(&client.key);
            }
            if !client.replaced {
                lock(&client.guests.stats).remove(&client.key);
            }
            if let Some(door) = client.door.upgrade() {
                (door.on_lost)("the guest left");
            }
            false
        });

        let wait = wake.saturating_duration_since(Instant::now());
        let _ = socket.set_read_timeout(Some(wait.max(Duration::from_millis(1))));
        // Windows reports a guest's closed port as an error of the next read.
        if let Ok((length, source)) = socket.recv_from(&mut datagram) {
            for client in &mut clients {
                if client.receive(source, &datagram[..length]) {
                    break;
                }
            }
        }
    }
}

#[derive(Debug)]
struct Client {
    id: u64,
    rtc: Rtc,
    key: String,
    guests: Guests,
    local: SocketAddr,
    replaced: bool,
    door: Weak<Door>,
    /// When there last was an input for this guest.
    housed: Instant,
    heard: Instant,
    video: Timeline,
    audio: Timeline,
    keyframe: Keyframe,
    /// The video and the audio track this guest receives.
    sends: [Option<Mid>; 2],
    inbox: Option<Arc<Inbox>>,
    /// Whether they have a complete picture to build on.
    started: bool,
    /// The bytes received and sent up to a moment.
    carried: (Instant, [u64; 2]),
    goodbye: Option<Goodbye>,
}

/// The last packets of a connection we ended.
#[derive(Debug)]
struct Goodbye {
    packets: Vec<Transmit>,
    said: u32,
    next: Instant,
}

/// Pictures build on earlier ones, so after a gap only a complete one helps.
#[derive(Debug, Default)]
struct Keyframe {
    track: Option<Mid>,
    seen: bool,
    asked: Option<Instant>,
}

impl Client {
    fn receive(&mut self, source: SocketAddr, datagram: &[u8]) -> bool {
        let Ok(contents) = datagram.try_into() else {
            return false;
        };
        let now = Instant::now();
        let input = Input::Receive(
            now,
            Receive {
                proto: Protocol::Udp,
                source,
                destination: self.local,
                contents,
            },
        );
        if !self.rtc.is_alive() || !self.rtc.accepts(&input) {
            return false;
        }
        self.heard = now;
        if self.rtc.handle_input(input).is_err() {
            self.rtc.disconnect();
        }
        true
    }

    fn close(&mut self) -> Result<(), RtcError> {
        self.goodbye.get_or_insert_with(|| Goodbye {
            packets: Vec::new(),
            said: 1,
            next: Instant::now() + GOODBYE_INTERVAL,
        });
        self.rtc.close()
    }

    fn repeat_goodbye(&mut self, socket: &UdpSocket, now: Instant) -> Option<Instant> {
        let goodbye = self.goodbye.as_mut()?;
        if goodbye.packets.is_empty() || goodbye.said >= GOODBYES {
            return None;
        }
        if now >= goodbye.next {
            for packet in &goodbye.packets {
                let _ = socket.send_to(&packet.contents, packet.destination);
            }
            goodbye.said += 1;
            goodbye.next = now + GOODBYE_INTERVAL;
        }
        Some(goodbye.next)
    }

    /// Sends and delivers what is due. Returns when to call again, or `None` once the guest is gone.
    fn poll(&mut self, socket: &UdpSocket, now: Instant) -> Option<Instant> {
        if !self.replaced {
            self.find_door(now);
        }
        if now.duration_since(self.heard) > SILENCE {
            return None;
        }
        if now.duration_since(self.housed) > HOMELESS {
            self.close().ok()?;
        }
        // The connection must be emptied after each change before it takes the next.
        let mut ticked = false;
        while self.rtc.is_alive() {
            match self.rtc.poll_output().ok()? {
                Output::Timeout(_) if !ticked => {
                    ticked = true;
                    self.rtc.handle_input(Input::Timeout(now)).ok()?;
                }
                Output::Timeout(next) => {
                    if !self.ask_for_keyframe(now) && !self.send_next() {
                        return Some(next);
                    }
                }
                Output::Transmit(data) => {
                    let _ = socket.send_to(&data.contents, data.destination);
                    if let Some(goodbye) = &mut self.goodbye {
                        goodbye.packets.push(data);
                    }
                }
                Output::Event(event) => self.react(event),
            }
        }
        self.repeat_goodbye(socket, now)
    }

    fn react(&mut self, event: Event) {
        match event {
            Event::MediaData(data) => self.deliver(&data),
            // Announced once connected.
            Event::MediaAdded(media) if media.direction.is_sending() && !self.replaced => {
                let audio = media.kind.is_audio();
                self.sends[usize::from(audio)] = Some(media.mid);
                let inbox = self.inbox.get_or_insert_default();
                if audio {
                    let mut ears = lock(&self.guests.ears);
                    ears.entry(self.key.clone()).or_default().add(inbox);
                } else {
                    self.guests.program.listeners.add(inbox);
                    self.guests.program.wanted.store(true, Ordering::Relaxed);
                }
            }
            Event::PeerStats(stats) if !self.replaced && self.rtc.is_connected() => {
                self.measure(&stats);
            }
            Event::KeyframeRequest(_) => self.guests.program.wanted.store(true, Ordering::Relaxed),
            _ => {}
        }
    }

    fn measure(&mut self, stats: &PeerStats) {
        let bytes = [stats.peer_bytes_rx, stats.peer_bytes_tx];
        let (since, before) = std::mem::replace(&mut self.carried, (stats.timestamp, bytes));
        let millis = stats.timestamp.saturating_duration_since(since).as_millis();
        let millis = u64::try_from(millis).unwrap_or(u64::MAX).max(1);
        let rate = |at: usize| bytes[at].saturating_sub(before[at]) * 8 * 1000 / millis;
        let path = stats.selected_candidate_pair.as_ref();
        let measured = GuestStats {
            round_trip: stats
                .rtt
                .or_else(|| path.and_then(|path| path.current_round_trip_time)),
            receiving: rate(0),
            sending: rate(1),
            lost_receiving: stats.ingress_loss_fraction,
            lost_sending: stats.egress_loss_fraction,
        };
        lock(&self.guests.stats).insert(self.key.clone(), measured);
    }

    /// Sends one waiting packet of the show; the connection must be emptied before the next.
    fn send_next(&mut self) -> bool {
        let Some(packet) = self.inbox.as_ref().and_then(|inbox| inbox.pop()) else {
            return false;
        };
        if packet.video {
            self.started |= packet.complete;
            if !self.started {
                return true;
            }
        }
        let codec = if packet.video {
            Codec::Vp8
        } else {
            Codec::Opus
        };
        if let Some(mid) = self.sends[usize::from(!packet.video)]
            && let Some(writer) = self.rtc.writer(mid)
        {
            let format = writer
                .payload_params()
                .find(|p| p.spec().codec == codec)
                .map(PayloadParams::pt);
            if let Some(pt) = format {
                let _ = writer.write(pt, packet.at, packet.time.into(), packet.data);
            }
        }
        true
    }

    /// An input that reopens starts from zero, with a decoder that has seen nothing.
    fn find_door(&mut self, now: Instant) {
        let door = self.guests.door(&self.key);
        if door.is_some() {
            self.housed = now;
        }
        let door = door.as_ref().map_or_else(Weak::new, Arc::downgrade);
        if !Weak::ptr_eq(&door, &self.door) {
            self.door = door;
            self.video = Timeline::default();
            self.audio = Timeline::default();
            self.keyframe.seen = false;
        }
    }

    fn ask_for_keyframe(&mut self, now: Instant) -> bool {
        let recent = |at: Instant| now.duration_since(at) < KEYFRAME_INTERVAL;
        if self.keyframe.seen || self.keyframe.asked.is_some_and(recent) {
            return false;
        }
        let Some(mut writer) = self.keyframe.track.and_then(|mid| self.rtc.writer(mid)) else {
            return false;
        };
        let _ = writer
            .request_keyframe(None, KeyframeRequestKind::Pli)
            .or_else(|_| writer.request_keyframe(None, KeyframeRequestKind::Fir));
        self.keyframe.asked = Some(now);
        true
    }

    fn deliver(&mut self, data: &MediaData) {
        let Some(door) = self.door.upgrade() else {
            return;
        };
        let Some(arrived) = door
            .pipeline
            .current_running_time()
            .and_then(|now| Duration::from(now).checked_sub(data.network_time.elapsed()))
        else {
            return;
        };
        let codec = data.params.spec().codec;
        if codec.is_audio() {
            if let Some(audio) = &door.audio {
                let stamp = self.audio.stamp(data.time.into(), arrived);
                let _ = audio.push_buffer(buffer(data, stamp));
            }
            (door.on_media)();
            return;
        }
        self.keyframe.track = Some(data.mid);
        let complete = match data.codec_extra {
            CodecExtra::Vp8(extra) => extra.is_keyframe,
            CodecExtra::H264(extra) => extra.is_keyframe,
            _ => false,
        };
        self.keyframe.seen = complete || (self.keyframe.seen && data.contiguous);
        let stamp = self.video.stamp(data.time.into(), arrived);
        if !self.keyframe.seen {
            return;
        }
        if !door.accept_codec(codec) {
            (door.on_lost)("the guest changed to another video format");
            return;
        }
        let mut buffer = buffer(data, stamp);
        if !complete && let Some(buffer) = buffer.get_mut() {
            buffer.set_flags(gst::BufferFlags::DELTA_UNIT);
        }
        let _ = door.video.push_buffer(buffer);
        (door.on_media)();
    }
}

fn buffer(data: &MediaData, stamp: Duration) -> gst::Buffer {
    let mut buffer = gst::Buffer::from_slice(data.data.clone());
    if let Some(buffer) = buffer.get_mut() {
        buffer.set_pts(gst::ClockTime::try_from(stamp).ok());
    }
    buffer
}

/// Turns a guest's own clock into ours: whatever arrived fastest was not delayed.
#[derive(Debug, Default)]
pub(crate) struct Timeline {
    since: Option<Duration>,
    /// The smallest difference between the clocks in this stretch and the one before.
    offsets: [Option<i128>; 2],
}

/// Clocks drift apart, so old differences are forgotten.
const STRETCH: Duration = Duration::from_secs(10);

impl Timeline {
    pub fn stamp(&mut self, media: Duration, arrived: Duration) -> Duration {
        let nanos = |time: Duration| i128::try_from(time.as_nanos()).unwrap_or(i128::MAX);
        let since = *self.since.get_or_insert(arrived);
        if arrived.saturating_sub(since) >= STRETCH {
            self.since = Some(arrived);
            self.offsets = [None, self.offsets[0]];
        }
        let offset = nanos(arrived) - nanos(media);
        let current = self.offsets[0].map_or(offset, |least| least.min(offset));
        self.offsets[0] = Some(current);
        let least = self.offsets[1].map_or(current, |before| before.min(current));
        Duration::from_nanos(u64::try_from(nanos(media) + least).unwrap_or(0))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU64};

    use str0m::change::SdpAnswer;
    use str0m::media::{Direction, MediaKind};

    use super::*;
    use crate::{AudioMixer, Return, VideoPlayer};

    const KEY: &str = "abcdefghijklmnop";
    const OTHER: &str = "ponmlkjihgfedcba";
    const HOME: IpAddr = IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);

    fn hub() -> GuestHub {
        GuestHub::start(UdpSocket::bind((HOME, 0)).unwrap()).unwrap()
    }

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < end, "waited too long for {what}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Stands in for the guest's browser, until dropped.
    struct Browser {
        id: u64,
        stop: Arc<AtomicBool>,
        thread: Option<thread::JoinHandle<()>>,
        received: Arc<Mutex<Received>>,
    }

    /// A network that loses one in so many packets of a connected guest.
    struct Line {
        socket: UdpSocket,
        loses: Option<u64>,
        sent: AtomicU64,
        loses_goodbye: AtomicBool,
    }

    impl Line {
        fn new(loses: Option<u64>) -> Self {
            Self {
                socket: UdpSocket::bind((HOME, 0)).unwrap(),
                loses,
                sent: AtomicU64::new(0),
                loses_goodbye: AtomicBool::new(false),
            }
        }

        fn send(&self, data: &str0m::net::Transmit, connected: bool) {
            let sent = self.sent.fetch_add(1, Ordering::Relaxed);
            if connected && self.loses.is_some_and(|every| sent.is_multiple_of(every)) {
                return;
            }
            let _ = self.socket.send_to(&data.contents, data.destination);
        }
    }

    #[derive(Default)]
    struct Received {
        pictures: Vec<Vec<u8>>,
        sound: Vec<Vec<u8>>,
    }

    impl Browser {
        fn join(hub: &GuestHub, guests: &Guests, pattern: &str) -> Self {
            Self::join_as(hub, guests, KEY, pattern)
        }

        fn join_as(hub: &GuestHub, guests: &Guests, key: &str, pattern: &str) -> Self {
            Self::join_over(Line::new(None), hub, guests, key, pattern)
        }

        fn join_over(
            line: Line,
            hub: &GuestHub,
            guests: &Guests,
            key: &str,
            pattern: &str,
        ) -> Self {
            let local = line.socket.local_addr().unwrap();
            let mut rtc = Rtc::builder().build(Instant::now());
            rtc.add_local_candidate(Candidate::host(local, "udp").unwrap());
            let mut api = rtc.sdp_api();
            let mids = [MediaKind::Video, MediaKind::Audio]
                .map(|kind| api.add_media(kind, Direction::SendRecv, None, None, None));
            let (offer, pending) = api.apply().unwrap();
            let (answer, id) = hub
                .join(guests, key, &offer.to_sdp_string(), None, &[HOME])
                .unwrap();
            let answer = SdpAnswer::from_sdp_string(&answer).unwrap();
            rtc.sdp_api().accept_answer(pending, answer).unwrap();

            let stop = Arc::new(AtomicBool::new(false));
            let (stopped, pattern) = (stop.clone(), pattern.to_owned());
            let received = Arc::new(Mutex::new(Received::default()));
            let arrived = received.clone();
            let thread = thread::spawn(move || {
                send(rtc, &line, local, mids, &pattern, &stopped, &arrived);
            });
            Self {
                id,
                stop,
                thread: Some(thread),
                received,
            }
        }

        fn is_told(&self) -> bool {
            self.thread
                .as_ref()
                .is_some_and(thread::JoinHandle::is_finished)
        }
    }

    impl Drop for Browser {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            let result = self.thread.take().unwrap().join();
            assert!(thread::panicking() || result.is_ok());
        }
    }

    fn offer() -> String {
        let mut rtc = Rtc::builder().build(Instant::now());
        let mut api = rtc.sdp_api();
        api.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
        api.apply().unwrap().0.to_sdp_string()
    }

    fn send(
        mut rtc: Rtc,
        line: &Line,
        local: SocketAddr,
        mids: [Mid; 2],
        pattern: &str,
        stop: &AtomicBool,
        received: &Mutex<Received>,
    ) {
        let pipeline = gst::parse::launch(&format!(
            "videotestsrc is-live=true pattern={pattern} ! video/x-raw,width=320,height=240,framerate=30/1
               ! vp8enc deadline=1 keyframe-max-dist=1000 ! appsink name=video sync=false
             audiotestsrc is-live=true ! audio/x-raw,rate=48000,channels=2
               ! opusenc ! appsink name=audio sync=false"
        ))
        .unwrap()
        .downcast::<gst::Pipeline>()
        .unwrap();
        let sinks = ["video", "audio"].map(|name| {
            let sink = pipeline.by_name(name).unwrap();
            sink.downcast::<gst_app::AppSink>().unwrap()
        });
        let mut connected = false;
        let mut datagram = vec![0; DATAGRAM];
        while !stop.load(Ordering::Relaxed) && rtc.is_alive() {
            rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
            drain(&mut rtc, line, &pipeline, &mut connected, received);
            if connected {
                pipeline.set_state(gst::State::Playing).unwrap();
            }
            for (mid, sink) in mids.into_iter().zip(&sinks) {
                while let Some(sample) = sink.try_pull_sample(gst::ClockTime::ZERO) {
                    let buffer = sample.buffer().unwrap();
                    let time = Duration::from(buffer.pts().unwrap());
                    let writer = rtc.writer(mid).unwrap();
                    let pt = writer
                        .payload_params()
                        .map(PayloadParams::pt)
                        .next()
                        .unwrap();
                    let data = buffer.map_readable().unwrap().to_vec();
                    writer.write(pt, Instant::now(), time.into(), data).unwrap();
                    drain(&mut rtc, line, &pipeline, &mut connected, received);
                }
            }
            line.socket
                .set_read_timeout(Some(Duration::from_millis(5)))
                .unwrap();
            if let Ok((length, source)) = line.socket.recv_from(&mut datagram) {
                // Once connected, DTLS only says goodbye.
                let goodbye = connected && (20..64).contains(&datagram[0]);
                if goodbye && line.loses_goodbye.swap(false, Ordering::Relaxed) {
                    continue;
                }
                let input = Receive {
                    proto: Protocol::Udp,
                    source,
                    destination: local,
                    contents: datagram[..length].try_into().unwrap(),
                };
                let _ = rtc.handle_input(Input::Receive(Instant::now(), input));
                drain(&mut rtc, line, &pipeline, &mut connected, received);
            }
        }
        pipeline.set_state(gst::State::Null).unwrap();
    }

    fn drain(
        rtc: &mut Rtc,
        line: &Line,
        pipeline: &gst::Pipeline,
        connected: &mut bool,
        received: &Mutex<Received>,
    ) {
        while rtc.is_alive() {
            match rtc.poll_output().unwrap() {
                Output::Timeout(_) => return,
                Output::Transmit(data) => line.send(&data, *connected),
                Output::Event(Event::Connected) => *connected = true,
                Output::Event(Event::KeyframeRequest(_)) => {
                    let request = gst::Structure::new_empty("GstForceKeyUnit");
                    let sink = pipeline.by_name("video").unwrap();
                    sink.send_event(gst::event::CustomUpstream::new(request));
                }
                Output::Event(Event::MediaData(data)) => {
                    let mut received = lock(received);
                    if data.params.spec().codec == Codec::Vp8 {
                        received.pictures.push(data.data.to_vec());
                    } else {
                        received.sound.push(data.data.to_vec());
                    }
                }
                Output::Event(_) => {}
            }
        }
    }

    /// The loudest sample in the last half second a browser received.
    fn heard(browser: &Browser) -> f32 {
        let packets = lock(&browser.received).sound.clone();
        let pipeline = gst::parse::launch(
            "appsrc name=in format=time caps=audio/x-opus,rate=48000,channels=2,channel-mapping-family=0
               ! opusdec ! audioconvert ! audio/x-raw,format=F32LE ! appsink name=out sync=false",
        )
        .unwrap()
        .downcast::<gst::Pipeline>()
        .unwrap();
        let source = pipeline.by_name("in").unwrap();
        let source = source.downcast::<gst_app::AppSrc>().unwrap();
        let sink = pipeline.by_name("out").unwrap();
        let sink = sink.downcast::<gst_app::AppSink>().unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        for packet in &packets[packets.len().saturating_sub(25)..] {
            let buffer = gst::Buffer::from_slice(packet.clone());
            source.push_buffer(buffer).unwrap();
        }
        source.end_of_stream().unwrap();
        let mut loudest = 0.0_f32;
        while let Ok(sample) = sink.pull_sample() {
            let data = sample.buffer().unwrap().map_readable().unwrap();
            for bytes in data.as_chunks::<4>().0 {
                loudest = loudest.max(f32::from_le_bytes(*bytes).abs());
            }
        }
        pipeline.set_state(gst::State::Null).unwrap();
        loudest
    }

    fn shows(player: &VideoPlayer, colour: [u8; 3]) -> bool {
        player.take_frame().is_some_and(|frame| {
            frame.rgba[..3]
                .iter()
                .zip(colour)
                .all(|(&is, wanted)| is.abs_diff(wanted) < 30)
        })
    }

    #[test]
    fn a_guest_is_seen_and_heard_and_can_come_back() {
        let mixer = AudioMixer::new(false).unwrap();
        let guests = Guests::default();
        let hub = hub();
        let player = VideoPlayer::guest(&guests, KEY, Some(mixer.add(1).unwrap())).unwrap();
        assert!(!player.is_delivering());

        let browser = Browser::join(&hub, &guests, "red");
        wait_for("the picture", || shows(&player, [255, 0, 0]));
        wait_for("the sound", || mixer.level(1).peak_db > -30.0);
        assert!(player.is_delivering());
        assert_eq!(player.error(), None);

        hub.leave(KEY, browser.id);
        wait_for("the guest to leave", || player.error().is_some());
        drop(browser);

        // The engine reopens an input that failed.
        drop(player);
        let player = VideoPlayer::guest(&guests, KEY, Some(mixer.add(1).unwrap())).unwrap();
        let _browser = Browser::join(&hub, &guests, "blue");
        wait_for("the new picture", || shows(&player, [0, 0, 255]));
        assert_eq!(player.error(), None);
    }

    #[test]
    fn a_guest_sees_the_show_and_hears_everyone_else() {
        let mixer = AudioMixer::new(false).unwrap();
        let guests = Guests::default();
        let hub = hub();
        let player = VideoPlayer::guest(&guests, KEY, Some(mixer.add(1).unwrap())).unwrap();
        assert!(!guests.are_watching());
        assert!(guests.listener(KEY).is_none());

        let browser = Browser::join(&hub, &guests, "red");
        wait_for("the guest to listen", || guests.listener(KEY).is_some());
        assert!(guests.are_watching());
        let listener = guests.listener(KEY).unwrap();
        mixer.set_returns(vec![Return {
            key: 1,
            bus: 0,
            listener,
        }]);
        let spec = VideoSpec {
            width: 320,
            height: 180,
            fps_num: 30,
            fps_den: 1,
        };
        wait_for("pictures of the show", || {
            guests.show(vec![200; 320 * 180 * 4], spec, Instant::now());
            thread::sleep(Duration::from_millis(20));
            lock(&browser.received).pictures.len() > 10
        });
        // The lowest bit of a VP8 picture is clear when it is complete.
        assert_eq!(lock(&browser.received).pictures[0][0] & 1, 0);

        wait_for("the connection to be measured", || {
            guests.show(vec![200; 320 * 180 * 4], spec, Instant::now());
            thread::sleep(Duration::from_millis(20));
            guests.stats(KEY).is_some_and(|stats| {
                stats.round_trip.is_some_and(|time| time < SILENCE)
                    && stats.receiving > 10_000
                    && stats.sending > 10_000
                    && stats.lost_receiving.is_some()
                    && stats.lost_sending.is_some()
            })
        });
        assert_eq!(player.stats().size, Some((320, 240)));
        assert_eq!(guests.stats(OTHER), None);

        wait_for("the guest's own sound", || mixer.level(1).peak_db > -30.0);
        wait_for("sound", || lock(&browser.received).sound.len() > 50);
        assert!(heard(&browser) < 0.001, "a guest must not hear themselves");

        let other = VideoPlayer::guest(&guests, OTHER, Some(mixer.add(2).unwrap())).unwrap();
        let _second = Browser::join_as(&hub, &guests, OTHER, "blue");
        wait_for("the other guest", || mixer.level(2).peak_db > -30.0);
        wait_for("the other guest's sound", || heard(&browser) > 0.1);

        drop(browser);
        wait_for("the guest to be gone", || guests.listener(KEY).is_none());
        wait_for("no more numbers", || guests.stats(KEY).is_none());
        drop((player, other));
    }

    #[test]
    fn a_poor_connection_is_noticed() {
        let guests = Guests::default();
        let hub = hub();
        let _player = VideoPlayer::guest(&guests, KEY, None).unwrap();
        let line = Line::new(Some(5));
        let _browser = Browser::join_over(line, &hub, &guests, KEY, "ball");
        wait_for("the loss", || {
            let lost = guests.stats(KEY).and_then(|stats| stats.lost_receiving);
            lost.is_some_and(|lost| (0.1..0.3).contains(&lost))
        });
    }

    #[test]
    fn many_guests_are_in_the_show_together() {
        let guests = Guests::default();
        let hub = hub();
        let keys: Vec<_> = (0..12).map(|n| format!("{KEY}{n}")).collect();
        let join = |key: &String| {
            let player = VideoPlayer::guest(&guests, key, None).unwrap();
            let browser = Browser::join_as(&hub, &guests, key, "red");
            (player, browser)
        };
        let joined: Vec<_> = keys.iter().map(join).collect();
        let spec = VideoSpec {
            width: 320,
            height: 180,
            fps_num: 30,
            fps_den: 1,
        };
        for (player, browser) in &joined {
            wait_for("every guest", || {
                guests.show(vec![200; 320 * 180 * 4], spec, Instant::now());
                thread::sleep(Duration::from_millis(20));
                player.stats().received > 30 && lock(&browser.received).pictures.len() > 30
            });
            assert_eq!(player.error(), None);
        }
        assert!(keys.iter().all(|key| guests.stats(key).is_some()));
    }

    #[test]
    fn a_reopened_input_keeps_its_guest() {
        let guests = Guests::default();
        let hub = hub();
        let player = VideoPlayer::guest(&guests, KEY, None).unwrap();
        let _browser = Browser::join(&hub, &guests, "red");
        wait_for("the picture", || shows(&player, [255, 0, 0]));
        drop(player);
        let player = VideoPlayer::guest(&guests, KEY, None).unwrap();
        wait_for("the picture again", || shows(&player, [255, 0, 0]));
    }

    #[test]
    fn the_same_link_again_replaces_the_guest() {
        let guests = Guests::default();
        let hub = hub();
        let player = VideoPlayer::guest(&guests, KEY, None).unwrap();
        let first = Browser::join(&hub, &guests, "red");
        wait_for("the first guest", || shows(&player, [255, 0, 0]));
        let _second = Browser::join(&hub, &guests, "blue");
        let replaced = Instant::now();
        wait_for("the first guest to be told", || first.is_told());
        assert!(replaced.elapsed() < Duration::from_secs(3));
        wait_for("the second guest", || shows(&player, [0, 0, 255]));
        hub.leave(KEY, first.id);
        thread::sleep(Duration::from_millis(300));
        assert_eq!(player.error(), None, "only the first guest left");
        let again = hub.join(&guests, KEY, &offer(), Some(first.id), &[HOME]);
        assert!(matches!(again, Err(JoinError::Taken)));
    }

    #[test]
    fn a_guest_is_told_when_their_input_is_gone() {
        let guests = Guests::default();
        let hub = hub();
        let player = VideoPlayer::guest(&guests, KEY, None).unwrap();
        let line = Line::new(None);
        line.loses_goodbye.store(true, Ordering::Relaxed);
        let browser = Browser::join_over(line, &hub, &guests, KEY, "red");
        wait_for("the picture", || shows(&player, [255, 0, 0]));
        drop(player);
        let closed = Instant::now();
        wait_for("the guest to be told", || browser.is_told());
        assert!(closed.elapsed() < HOMELESS + Duration::from_secs(3));
    }

    #[test]
    fn an_unknown_link_or_a_broken_offer_is_refused() {
        let guests = Guests::default();
        let hub = hub();
        let join = |offer| hub.join(&guests, KEY, offer, None, &[HOME]);
        assert!(matches!(join(""), Err(JoinError::NoGuest)));
        let player = VideoPlayer::guest(&guests, KEY, None).unwrap();
        assert!(matches!(join("hello"), Err(JoinError::Offer(_))));
        drop(player);
        assert!(matches!(join("hello"), Err(JoinError::NoGuest)));
    }

    #[test]
    fn late_media_keeps_its_place() {
        let ms = Duration::from_millis;
        let mut timeline = Timeline::default();
        assert_eq!(timeline.stamp(ms(0), ms(500)), ms(500));
        assert_eq!(timeline.stamp(ms(20), ms(590)), ms(520));
        assert_eq!(timeline.stamp(ms(40), ms(530)), ms(530));
        assert_eq!(timeline.stamp(ms(60), ms(600)), ms(550));
    }

    #[test]
    fn a_slow_clock_is_followed() {
        let mut timeline = Timeline::default();
        let mut lag = Duration::ZERO;
        for tick in 0..3000 {
            let arrived = Duration::from_millis(tick * 20);
            let media = arrived.mul_f64(0.999);
            lag = arrived.saturating_sub(timeline.stamp(media, arrived));
        }
        assert!(lag < Duration::from_millis(25), "{lag:?}");
    }
}
