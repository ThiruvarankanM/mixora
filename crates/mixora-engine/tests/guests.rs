#![cfg(feature = "gstreamer")]

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::thread;
use std::time::{Duration, Instant};

use mixora_core::{Action, InputSource, Show, VideoFormat};
use mixora_engine::Engine;
use mixora_media::{AudioMixer, GuestHub, Guests, JoinError};
use str0m::change::SdpAnswer;
use str0m::format::Codec;
use str0m::media::{Direction, KeyframeRequestKind, MediaKind};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

const KEY: &str = "abcdefghijklmnop";
const HOME: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

fn guest(waiting: bool) -> InputSource {
    let key = KEY.into();
    InputSource::Guest { key, waiting }
}

#[test]
fn a_link_works_while_its_input_exists() {
    let hub = GuestHub::start(UdpSocket::bind((HOME, 0)).unwrap()).unwrap();
    let engine = Engine::spawn(Show::new(VideoFormat::default()).unwrap()).unwrap();
    let controller = engine.controller();
    // A known guest is refused for the offer, not for the link.
    let known = || match hub.join(controller.guests(), KEY, "", None, &[HOME]) {
        Err(JoinError::NoGuest) => false,
        Err(JoinError::Offer(_)) => true,
        other => panic!("{other:?}"),
    };
    let becomes = |wanted: bool| {
        let end = Instant::now() + Duration::from_secs(10);
        while known() != wanted {
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(10));
        }
    };
    assert!(!known());

    let source = guest(false);
    let events = controller.apply(Action::AddInput {
        name: "Guest".into(),
        source,
    });
    events.unwrap();
    becomes(true);

    let input = controller.show().unwrap().inputs().last().unwrap().id;
    controller.apply(Action::RemoveInput { input }).unwrap();
    becomes(false);
}

/// Joins without a camera. Returns the size of the first picture once sound has come too.
fn watch(hub: &GuestHub, guests: &Guests) -> (u16, u16) {
    let socket = UdpSocket::bind((HOME, 0)).unwrap();
    let local = socket.local_addr().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_millis(5)))
        .unwrap();
    let mut rtc = Rtc::builder().build(Instant::now());
    rtc.add_local_candidate(Candidate::host(local, "udp").unwrap());
    let mut api = rtc.sdp_api();
    for kind in [MediaKind::Video, MediaKind::Audio] {
        api.add_media(kind, Direction::RecvOnly, None, None, None);
    }
    let (offer, pending) = api.apply().unwrap();
    let joined = hub.join(guests, KEY, &offer.to_sdp_string(), None, &[HOME]);
    let answer = SdpAnswer::from_sdp_string(&joined.unwrap().0).unwrap();
    rtc.sdp_api().accept_answer(pending, answer).unwrap();

    let (mut size, mut sound) = (None, 0);
    let mut datagram = vec![0; 2000];
    let end = Instant::now() + Duration::from_secs(20);
    while size.is_none() || sound < 10 {
        assert!(Instant::now() < end, "picture {size:?}, sound {sound}");
        rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
        loop {
            match rtc.poll_output().unwrap() {
                Output::Timeout(_) => break,
                Output::Transmit(data) => {
                    socket.send_to(&data.contents, data.destination).unwrap();
                }
                Output::Event(Event::MediaData(data)) => {
                    if data.params.spec().codec != Codec::Vp8 {
                        sound += 1;
                    } else if data.data[0] & 1 != 0 {
                        // Packets of the complete picture were lost; browsers ask again too.
                        let mut video = rtc.writer(data.mid).unwrap();
                        let again = video.request_keyframe(None, KeyframeRequestKind::Pli);
                        again.unwrap();
                    } else if size.is_none() {
                        assert_eq!(data.data[3..6], [0x9d, 0x01, 0x2a]);
                        let pixels = |at| u16::from_le_bytes([data.data[at], data.data[at + 1]]);
                        size = Some((pixels(6), pixels(8)));
                    }
                }
                Output::Event(_) => {}
            }
        }
        if let Ok((length, source)) = socket.recv_from(&mut datagram) {
            let input = Receive {
                proto: Protocol::Udp,
                source,
                destination: local,
                contents: datagram[..length].try_into().unwrap(),
            };
            rtc.handle_input(Input::Receive(Instant::now(), input))
                .unwrap();
        }
    }
    size.unwrap()
}

#[test]
fn a_guest_receives_the_show() {
    let hub = GuestHub::start(UdpSocket::bind((HOME, 0)).unwrap()).unwrap();
    let show = Show::new(VideoFormat::default()).unwrap();
    let mixer = AudioMixer::new(false).unwrap();
    let engine = Engine::with_audio(show, Some(mixer)).unwrap().start();
    let controller = engine.controller();
    let source = guest(false);
    let added = controller.apply(Action::AddInput {
        name: "Guest".into(),
        source,
    });
    added.unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while matches!(
        hub.join(controller.guests(), KEY, "", None, &[HOME]),
        Err(JoinError::NoGuest)
    ) {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(controller.diagnostics().unwrap().guests.is_empty());
    assert_eq!(watch(&hub, controller.guests()), (960, 540));
    let input = controller.show().unwrap().inputs().last().unwrap().id;
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let guests = controller.diagnostics().unwrap().guests;
        if guests.get(&input).is_some_and(|stats| stats.sending > 0) {
            break;
        }
        assert!(Instant::now() < end, "{guests:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn taking_a_guest_to_air_lets_them_in() {
    let engine = Engine::spawn(Show::new(VideoFormat::default()).unwrap()).unwrap();
    let controller = engine.controller();
    let add = Action::AddInput {
        name: "Guest".into(),
        source: guest(true),
    };
    controller.apply(add).unwrap();
    let show = controller.show().unwrap();
    let input = show.inputs()[0].id;
    assert_eq!(show.inputs()[0].source, guest(true));

    controller.apply(Action::SetProgram { input }).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while controller.show().unwrap().inputs()[0].source != guest(false) {
        assert!(Instant::now() < end);
        thread::sleep(Duration::from_millis(10));
    }
}
