#![cfg(feature = "gstreamer")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use mixora_media::{AudioMixer, Encoder, Sound, VideoSpec};
use str0m::change::SdpOffer;
use str0m::format::{Codec, CodecExtra};
use str0m::media::KeyframeRequestKind;
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

const TOKEN: &str = "a-secret-token";
/// Unasked, a complete picture comes every 60.
const SPEC: VideoSpec = VideoSpec {
    width: 320,
    height: 180,
    fps_num: 30,
    fps_den: 1,
};

#[derive(Debug, Default)]
struct Seen {
    /// The method and path of each request, and whether it carried the token.
    requests: Vec<(String, bool)>,
    pictures: usize,
    /// The places of the complete pictures.
    complete: Vec<usize>,
    first: Vec<u8>,
    sound: usize,
    ended: bool,
}

/// A WHIP server for one stream, which first sends the caller to another address.
fn server(h264: bool) -> (u16, Arc<Mutex<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let shared = seen.clone();
    thread::spawn(move || {
        for connection in listener.incoming() {
            let mut connection = connection.unwrap();
            let (request, authorized, body) = read(&connection);
            shared
                .lock()
                .unwrap()
                .requests
                .push((request.clone(), authorized));
            let (head, body) = match request.as_str() {
                "POST /live" => ("307 Moved\r\nLocation: /moved/live", String::new()),
                "POST /moved/live" => {
                    let head = "201 Created\r\nContent-Type: application/sdp\r\nLocation: s/1";
                    (head, answer(&body, h264, shared.clone()))
                }
                "DELETE /moved/s/1" => ("200 OK", String::new()),
                "POST /closed" => ("401 Unauthorized", String::new()),
                _ => ("404 Not Found", String::new()),
            };
            let length = body.len();
            write!(
                connection,
                "HTTP/1.1 {head}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            )
            .unwrap();
        }
    });
    (port, seen)
}

fn read(connection: impl Read) -> (String, bool, String) {
    let mut reader = BufReader::new(connection);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let request = line.rsplit_once(' ').unwrap().0.to_owned();
    let (mut authorized, mut length) = (false, 0);
    loop {
        line.clear();
        reader.read_line(&mut line).unwrap();
        let Some((name, value)) = line.trim().split_once(": ") else {
            break;
        };
        match name.to_ascii_lowercase().as_str() {
            "authorization" => authorized = value == format!("Bearer {TOKEN}"),
            "content-length" => length = value.parse().unwrap(),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (request, authorized, String::from_utf8(body).unwrap())
}

fn answer(offer: &str, h264: bool, seen: Arc<Mutex<Seen>>) -> String {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let local = socket.local_addr().unwrap();
    let mut rtc = Rtc::builder()
        .clear_codecs()
        .enable_opus(true, false)
        .enable_h264(h264)
        .enable_vp8(!h264)
        .build(Instant::now());
    rtc.add_local_candidate(Candidate::host(local, "udp").unwrap());
    let offer = SdpOffer::from_sdp_string(offer).unwrap();
    let answer = rtc.sdp_api().accept_offer(offer).unwrap().to_sdp_string();
    thread::spawn(move || receive(rtc, &socket, local, &seen));
    answer
}

fn receive(mut rtc: Rtc, socket: &UdpSocket, local: SocketAddr, seen: &Mutex<Seen>) {
    let mut datagram = vec![0; 2000];
    let mut asked = false;
    while rtc.is_alive() {
        let next = match rtc.poll_output().unwrap() {
            Output::Timeout(next) => next,
            Output::Transmit(data) => {
                socket.send_to(&data.contents, data.destination).unwrap();
                continue;
            }
            Output::Event(Event::MediaData(data)) => {
                let mut seen = seen.lock().unwrap();
                if data.params.spec().codec == Codec::Opus {
                    seen.sound += 1;
                } else {
                    if seen.pictures == 0 {
                        seen.first = data.data.to_vec();
                    }
                    seen.pictures += 1;
                    let CodecExtra::H264(extra) = data.codec_extra else {
                        panic!("not H.264");
                    };
                    if extra.is_keyframe {
                        let place = seen.pictures;
                        seen.complete.push(place);
                    }
                    let since = seen.complete.last().map(|at| seen.pictures - at);
                    // The initial connection requests a keyframe. At 30 fps,
                    // frame 30 can still fall inside its one-second cooldown.
                    if since == Some(38) && !asked {
                        asked = true;
                        let mut writer = rtc.writer(data.mid).unwrap();
                        writer
                            .request_keyframe(None, KeyframeRequestKind::Pli)
                            .unwrap();
                    }
                }
                continue;
            }
            Output::Event(_) => continue,
        };
        let wait = next.saturating_duration_since(Instant::now());
        let wait = wait.clamp(Duration::from_millis(1), Duration::from_millis(50));
        socket.set_read_timeout(Some(wait)).unwrap();
        if let Ok((length, source)) = socket.recv_from(&mut datagram) {
            let received = Receive {
                proto: Protocol::Udp,
                source,
                destination: local,
                contents: datagram[..length].try_into().unwrap(),
            };
            rtc.handle_input(Input::Receive(Instant::now(), received))
                .unwrap();
        } else {
            rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
        }
    }
    seen.lock().unwrap().ended = true;
}

fn push_until(encoder: &Encoder, what: &str, mut done: impl FnMut() -> bool) {
    let frame = vec![200; (SPEC.width * SPEC.height * 4) as usize];
    let end = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < end, "waited too long for {what}");
        encoder.push_frame(frame.clone());
        thread::sleep(Duration::from_millis(33));
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < end, "waited too long for {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_whip_server_gets_picture_and_sound_until_the_stream_ends() {
    let (port, seen) = server(true);
    let mixer = AudioMixer::new(false).unwrap();
    let sound = Some((&mixer, vec![Sound::Bus(0)]));
    let url = format!("http://127.0.0.1:{port}/live {TOKEN}");
    let encoder = Encoder::stream(&[url], SPEC, sound).unwrap();
    assert!(!encoder.sending(0));
    push_until(&encoder, "sound and a picture on request", || {
        let seen = seen.lock().unwrap();
        let early = seen.complete.windows(2).any(|w| w[1] - w[0] < 55);
        seen.sound > 20 && early
    });
    assert!(encoder.sending(0));
    assert_eq!(encoder.error(), None);
    encoder.finish().join().unwrap().unwrap();
    wait_for("the goodbye", || seen.lock().unwrap().ended);

    let seen = seen.lock().unwrap();
    let requests = ["POST /live", "POST /moved/live", "DELETE /moved/s/1"];
    assert_eq!(seen.requests, requests.map(|r| (r.to_owned(), true)));
    // A receiver needs the sequence parameters before the first picture.
    assert!(
        seen.first
            .windows(4)
            .any(|w| w[..3] == [0, 0, 1] && w[3] & 31 == 7)
    );
}

#[test]
fn a_refused_whip_stream_says_why_without_its_token() {
    let (port, _) = server(true);
    for (path, reason) in [
        ("closed", "the server refused the token"),
        ("nothing", "the server knows no such stream"),
    ] {
        let url = format!("http://127.0.0.1:{port}/{path} {TOKEN}");
        let encoder = Encoder::stream(&[url], SPEC, None).unwrap();
        push_until(&encoder, "an error", || encoder.error().is_some());
        assert_eq!(encoder.lost_destinations(), [(0, reason.to_owned())]);
        let error = encoder.error().unwrap();
        assert_eq!(error, format!("the stream could not be sent: {reason}"));
        assert!(encoder.finish().join().unwrap().is_err());
    }
}

#[test]
fn a_whip_server_without_h264_is_lost_and_told_while_the_others_stream_on() {
    let (port, seen) = server(false);
    // Accepts the connection and never answers, so that destination stays up.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let rtmp = silent.local_addr().unwrap().port();
    let destinations = [
        format!("rtmp://127.0.0.1:{rtmp}/live/key"),
        format!("http://127.0.0.1:{port}/live"),
    ];
    let encoder = Encoder::stream(&destinations, SPEC, None).unwrap();
    let mut lost = Vec::new();
    push_until(&encoder, "the loss", || {
        lost.extend(encoder.lost_destinations());
        !lost.is_empty()
    });
    assert_eq!(lost[0].0, 1);
    assert_eq!(encoder.error(), None);
    let goodbye = seen.lock().unwrap().requests.last().cloned();
    assert_eq!(goodbye, Some(("DELETE /moved/s/1".into(), false)));
}
