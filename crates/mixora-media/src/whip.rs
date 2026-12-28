use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use str0m::change::{SdpAnswer, SdpPendingOffer};
use str0m::format::{Codec, PayloadParams};
use str0m::media::{Direction, MediaKind, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};
use url::Url;

use crate::MediaError;
use crate::audio::caps as audio_caps;
use crate::encode::{live_src, lock, make};
use crate::returns::{Inbox, Listeners, collector};

/// The name of the sink that wants the H.264 of every WHIP session.
pub(crate) const VIDEO: &str = "whip-video";
const AUDIO_BPS: i32 = 160_000;
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const REDIRECTS: usize = 5;
/// A server this quiet has lost the connection.
const SILENCE: Duration = Duration::from_secs(10);
const KEYFRAME_PAUSE: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_millis(5);
const DATAGRAM: usize = 2000;

/// The encoded picture and sound that every WHIP session of a stream sends.
#[derive(Debug, Clone)]
pub(crate) struct Feed {
    listeners: Arc<Listeners>,
    video: gst_app::AppSink,
    asked: Arc<Mutex<Option<Instant>>>,
}

impl Feed {
    /// The video sink still has to be linked to an encoder.
    pub fn new(pipeline: &gst::Pipeline) -> Result<Self, MediaError> {
        let listeners = Arc::new(Listeners::default());
        let video = collector(listeners.clone(), true, || {});
        video.set_property("name", VIDEO);
        video.set_property("async", false);
        video.set_caps(Some(
            &gst::Caps::builder("video/x-h264")
                .field("stream-format", "byte-stream")
                .field("alignment", "au")
                .build(),
        ));
        pipeline
            .add(&video)
            .map_err(|e| MediaError::Encode(e.to_string()))?;
        Ok(Self {
            listeners,
            video,
            asked: Arc::default(),
        })
    }

    pub fn video(&self) -> gst::Element {
        self.video.clone().upcast()
    }

    /// Adds an Opus encoder for the sound pushed into the returned source.
    pub fn sound(&self, pipeline: &gst::Pipeline) -> Result<gst_app::AppSrc, MediaError> {
        let source = live_src(&audio_caps());
        let encoder = make("opusenc")?;
        encoder.set_property("bitrate", AUDIO_BPS);
        let sink = collector(self.listeners.clone(), false, || {});
        sink.set_property("async", false);
        let chain = [
            source.clone().upcast(),
            make("audioconvert")?,
            make("audioresample")?,
            make("queue")?,
            make("audiorate")?,
            encoder,
            sink.upcast(),
        ];
        pipeline
            .add_many(&chain)
            .and_then(|()| gst::Element::link_many(&chain))
            .map_err(|e| MediaError::Encode(e.to_string()))?;
        Ok(source)
    }

    /// False if it is too early: the other outputs share this encoder, so complete pictures stay rare.
    fn ask_complete_picture(&self) -> bool {
        let mut asked = lock(&self.asked);
        let due = asked.is_none_or(|at| at.elapsed() >= KEYFRAME_PAUSE);
        if due {
            *asked = Some(Instant::now());
            let request = gst::Structure::new_empty("GstForceKeyUnit");
            self.video
                .send_event(gst::event::CustomUpstream::new(request));
        }
        due
    }
}

/// A stream to one WHIP server (RFC 9725), on its own thread.
#[derive(Debug)]
pub(crate) struct Whip {
    stop: Arc<AtomicBool>,
    sending: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Whip {
    /// `destination` is the server's address and, after a space, the token it asks for.
    pub fn start(
        destination: &str,
        feed: Feed,
        on_lost: impl FnOnce(String) + Send + 'static,
    ) -> Result<Self, MediaError> {
        let (stop, sending) = (Arc::<AtomicBool>::default(), Arc::<AtomicBool>::default());
        let (stopped, sent) = (stop.clone(), sending.clone());
        let destination = destination.to_owned();
        let thread = thread::Builder::new()
            .name("mixora-whip".into())
            .spawn(move || {
                if let Err(e) = run(&destination, feed, &stopped, &sent) {
                    sent.store(false, Ordering::Relaxed);
                    on_lost(e);
                }
            })
            .map_err(|e| MediaError::Encode(e.to_string()))?;
        Ok(Self {
            stop,
            sending,
            thread: Some(thread),
        })
    }

    pub fn is_sending(&self) -> bool {
        self.sending.load(Ordering::Relaxed)
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Waits until the server has been told.
    pub fn finish(mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Whip {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(
    destination: &str,
    feed: Feed,
    stop: &AtomicBool,
    sending: &AtomicBool,
) -> Result<(), String> {
    let (address, token) = destination
        .trim()
        .split_once(char::is_whitespace)
        .unwrap_or((destination.trim(), ""));
    let address = Url::parse(address).map_err(|_| "the address is not valid")?;
    let (socket, local) = open_socket(&address).ok_or(UNREACHABLE)?;
    let now = Instant::now();
    let mut rtc = Rtc::builder()
        .clear_codecs()
        .enable_opus(true, false)
        .enable_h264(true)
        .build(now);
    let candidate = Candidate::host(local, "udp").map_err(|e| e.to_string())?;
    rtc.add_local_candidate(candidate);
    let mut api = rtc.sdp_api();
    let [video, audio] = [MediaKind::Video, MediaKind::Audio].map(|kind| {
        let stream = Some("mixora".into());
        api.add_media(kind, Direction::SendOnly, stream, None, None)
    });
    let (offer, pending) = api.apply().ok_or("there is nothing to send")?;
    let server = Server::new(token.trim());
    let (answer, session) = server.open(address, &offer.to_sdp_string())?;
    let mut call = Call {
        rtc,
        socket,
        local,
        feed,
        video,
        audio,
        inbox: Arc::default(),
        connected: false,
        started: false,
        incomplete: false,
        heard: Instant::now(),
    };
    let result = call
        .accept(&answer, pending)
        .and_then(|()| call.carry(stop, sending));
    if let Some(session) = session {
        server.close(&session);
    }
    result
}

const UNREACHABLE: &str = "the server could not be reached";

/// A socket for any network, and the address this computer has on the way to the server.
fn open_socket(server: &Url) -> Option<(UdpSocket, SocketAddr)> {
    let addresses = server.socket_addrs(|| None).ok()?;
    let server = addresses
        .iter()
        .find(|address| address.is_ipv4())
        .or(addresses.first())?;
    let any: IpAddr = if server.is_ipv4() {
        Ipv4Addr::UNSPECIFIED.into()
    } else {
        Ipv6Addr::UNSPECIFIED.into()
    };
    let route = UdpSocket::bind((any, 0)).ok()?;
    route.connect(server).ok()?;
    let socket = UdpSocket::bind((any, 0)).ok()?;
    let port = socket.local_addr().ok()?.port();
    Some((socket, SocketAddr::new(route.local_addr().ok()?.ip(), port)))
}

/// The HTTP side. Its errors never show the address or the token.
struct Server {
    agent: ureq::Agent,
    authorization: Option<String>,
}

impl Server {
    fn new(token: &str) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(HTTP_TIMEOUT))
            .user_agent("mixora")
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            agent,
            authorization: (!token.is_empty()).then(|| format!("Bearer {token}")),
        }
    }

    /// Returns the server's answer and the address that ends the session.
    fn open(&self, mut address: Url, offer: &str) -> Result<(String, Option<Url>), String> {
        for _ in 0..REDIRECTS {
            let mut request = self
                .agent
                .post(address.as_str())
                .header("Content-Type", "application/sdp")
                .header("Accept", "application/sdp");
            if let Some(authorization) = &self.authorization {
                request = request.header("Authorization", authorization);
            }
            let mut response = request.send(offer).map_err(|e| match e {
                ureq::Error::Http(_) | ureq::Error::BadUri(_) => "the address is not valid",
                _ => UNREACHABLE,
            })?;
            let next = response
                .headers()
                .get("location")
                .and_then(|location| follow(&address, location.to_str().ok()?));
            match response.status().as_u16() {
                200..=299 => {
                    let answer = response.body_mut().read_to_string();
                    return Ok((answer.unwrap_or_default(), next));
                }
                307 | 308 => address = next.ok_or("the server moved to an unusable address")?,
                401 | 403 => return Err("the server refused the token".into()),
                404 => return Err("the server knows no such stream".into()),
                status => return Err(format!("the server answered with error {status}")),
            }
        }
        Err("the server keeps moving".into())
    }

    fn close(&self, session: &Url) {
        let mut request = self.agent.delete(session.as_str());
        if let Some(authorization) = &self.authorization {
            request = request.header("Authorization", authorization);
        }
        let _ = request.call();
    }
}

/// Never from an encrypted address to an open one, as the token goes along.
fn follow(from: &Url, location: &str) -> Option<Url> {
    let to = from.join(location).ok()?;
    let safe = to.scheme() == "https" || (to.scheme() == "http" && from.scheme() == "http");
    safe.then_some(to)
}

struct Call {
    rtc: Rtc,
    socket: UdpSocket,
    local: SocketAddr,
    feed: Feed,
    video: Mid,
    audio: Mid,
    inbox: Arc<Inbox>,
    connected: bool,
    /// Whether the server has a complete picture to build on.
    started: bool,
    /// Whether the server still waits for a complete picture it asked for.
    incomplete: bool,
    heard: Instant,
}

impl Call {
    fn accept(&mut self, answer: &str, pending: SdpPendingOffer) -> Result<(), String> {
        let unusable = "the server's answer cannot be used";
        let answer = SdpAnswer::from_sdp_string(answer).map_err(|_| unusable)?;
        let accepted = self.rtc.sdp_api().accept_answer(pending, answer);
        accepted.map_err(|_| unusable.into())
    }

    fn carry(&mut self, stop: &AtomicBool, sending: &AtomicBool) -> Result<(), String> {
        let mut datagram = vec![0; DATAGRAM];
        loop {
            // Read first, so what was encoded before the stop still leaves.
            let stopped = stop.load(Ordering::Relaxed);
            let now = Instant::now();
            let next = self.poll(now, sending)?;
            if stopped {
                let _ = self.rtc.close();
                let _ = self.poll(now, sending);
                return Ok(());
            }
            if now.duration_since(self.heard) > SILENCE {
                let lost = "the connection was lost";
                return Err(if self.connected { lost } else { UNREACHABLE }.into());
            }
            let wait = next.min(now + TICK).saturating_duration_since(now);
            let _ = self
                .socket
                .set_read_timeout(Some(wait.max(Duration::from_millis(1))));
            if let Ok((length, source)) = self.socket.recv_from(&mut datagram) {
                self.receive(source, &datagram[..length]);
            }
        }
    }

    fn receive(&mut self, source: SocketAddr, datagram: &[u8]) {
        let Ok(contents) = datagram.try_into() else {
            return;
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
        if self.rtc.accepts(&input) {
            self.heard = now;
            if self.rtc.handle_input(input).is_err() {
                self.rtc.disconnect();
            }
        }
    }

    /// Sends what is due and returns when to call again.
    fn poll(&mut self, now: Instant, sending: &AtomicBool) -> Result<Instant, String> {
        let failed = |_| "the connection failed".to_owned();
        // The connection must be emptied after each change before it takes the next.
        let mut ticked = false;
        if self.incomplete && self.feed.ask_complete_picture() {
            self.incomplete = false;
        }
        while self.rtc.is_alive() {
            match self.rtc.poll_output().map_err(failed)? {
                Output::Timeout(_) if !ticked => {
                    ticked = true;
                    self.rtc.handle_input(Input::Timeout(now)).map_err(failed)?;
                }
                Output::Timeout(next) => {
                    if !self.send_next(sending) {
                        return Ok(next);
                    }
                }
                Output::Transmit(data) => {
                    let _ = self.socket.send_to(&data.contents, data.destination);
                }
                Output::Event(Event::Connected) => {
                    if self.format(self.video, Codec::H264).is_none() {
                        return Err("the server does not take H.264 video".into());
                    }
                    self.connected = true;
                    self.feed.listeners.add(&self.inbox);
                    self.incomplete = true;
                }
                Output::Event(Event::KeyframeRequest(_)) => self.incomplete = true,
                Output::Event(_) => {}
            }
        }
        Err("the server ended the stream".into())
    }

    fn format(&mut self, track: Mid, codec: Codec) -> Option<Pt> {
        let writer = self.rtc.writer(track)?;
        let formats = writer.payload_params().filter(|p| p.spec().codec == codec);
        // Pictures larger than a packet need packetization mode 1.
        formats
            .max_by_key(|p| p.spec().format.packetization_mode)
            .map(PayloadParams::pt)
    }

    /// Sends one waiting packet; the connection must be emptied before the next.
    fn send_next(&mut self, sending: &AtomicBool) -> bool {
        let Some(packet) = self.inbox.pop() else {
            return false;
        };
        self.started |= packet.video && packet.complete;
        let (track, codec) = if packet.video {
            (self.video, Codec::H264)
        } else {
            (self.audio, Codec::Opus)
        };
        if (self.started || !packet.video)
            && let Some(format) = self.format(track, codec)
            && let Some(writer) = self.rtc.writer(track)
        {
            let sent = writer.write(format, packet.at, packet.time.into(), packet.data);
            if packet.video && sent.is_ok() {
                sending.store(true, Ordering::Relaxed);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_never_leaves_an_encrypted_address_for_an_open_one() {
        let from = |url| Url::parse(url).unwrap();
        let secure = from("https://a.test/live/whip");
        let at = |location| follow(&secure, location).map(String::from);
        assert_eq!(at("/s/1").as_deref(), Some("https://a.test/s/1"));
        assert_eq!(at("s/1").as_deref(), Some("https://a.test/live/s/1"));
        assert_eq!(at("https://b.test/s").as_deref(), Some("https://b.test/s"));
        assert_eq!(at("http://a.test/s"), None);
        assert_eq!(at("file:///etc"), None);
        assert!(follow(&from("http://a.test/w"), "s").is_some());
    }
}
