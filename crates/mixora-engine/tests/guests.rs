#![cfg(feature = "gstreamer")]

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::thread;
use std::time::{Duration, Instant};

use mixora_core::{Action, InputSource, Show, VideoFormat};
use mixora_engine::Engine;
use mixora_media::{GuestHub, JoinError};

const KEY: &str = "abcdefghijklmnop";

#[test]
fn a_link_works_while_its_input_exists() {
    let home = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let hub = GuestHub::start(UdpSocket::bind((home, 0)).unwrap()).unwrap();
    let engine = Engine::spawn(Show::new(VideoFormat::default()).unwrap()).unwrap();
    let controller = engine.controller();
    // A known guest is refused for the offer, not for the link.
    let known = || match hub.join(controller.guests(), KEY, "", None, &[home]) {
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

    let source = InputSource::Guest { key: KEY.into() };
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
