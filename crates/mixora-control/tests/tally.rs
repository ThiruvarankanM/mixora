mod common;

use std::net::UdpSocket;
use std::time::{Duration, Instant};

use common::start;
use mixora_control::{TallyLights, TallyOptions, TslVersion};
use mixora_core::{Action, InputId, InputSource, Rgba, TransitionKind};
use mixora_engine::EngineHandle;

const OFF: u8 = 0x30;
const PREVIEW: u8 = 0x31;
const PROGRAM: u8 = 0x32;

struct Lamps(UdpSocket);

impl Lamps {
    fn new() -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let wait = Some(Duration::from_secs(15));
        socket.set_read_timeout(wait).unwrap();
        Self(socket)
    }

    fn light(&self, engine: &EngineHandle) -> TallyLights {
        let options = TallyOptions {
            to: vec![self.0.local_addr().unwrap()],
            version: TslVersion::V3,
        };
        TallyLights::start(options, engine.controller()).unwrap()
    }

    /// The display's number, its lamps and its name.
    fn next(&self) -> (u8, u8, String) {
        let mut packet = [0; 64];
        let length = self.0.recv(&mut packet).expect("no tally");
        assert_eq!(length, 18);
        let name = String::from_utf8_lossy(&packet[2..18]);
        (packet[0] - 0x80, packet[1], name.trim_end().into())
    }

    fn shows(&self, number: u8, lamps: u8, name: &str) {
        let start = Instant::now();
        while self.next() != (number, lamps, name.into()) {
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "{number} {lamps:#x} {name}"
            );
        }
    }
}

fn apply(engine: &EngineHandle, action: Action) {
    engine.controller().apply(action).unwrap();
}

fn add(engine: &EngineHandle, name: &str) {
    let source = InputSource::Color { color: Rgba::BLACK };
    let name = name.into();
    apply(engine, Action::AddInput { name, source });
}

#[tokio::test(flavor = "multi_thread")]
async fn lights_follow_the_show() {
    let Some((engine, _)) = start().await else {
        return;
    };
    let lamps = Lamps::new();
    let lights = lamps.light(&engine);
    add(&engine, "One");
    add(&engine, "Two");
    lamps.shows(2, OFF, "Two");

    let (one, two) = (InputId(1), InputId(2));
    apply(&engine, Action::SetProgram { input: one });
    apply(&engine, Action::SetPreview { input: two });
    lamps.shows(1, PROGRAM, "One");
    lamps.shows(2, PREVIEW, "Two");

    // Both are on air while one fades into the other.
    let kind = TransitionKind::Fade;
    let position = 0.5;
    apply(&engine, Action::SetTransitionPosition { kind, position });
    lamps.shows(2, PROGRAM, "Two");
    lamps.shows(1, PROGRAM, "One");

    let position = 1.0;
    apply(&engine, Action::SetTransitionPosition { kind, position });
    lamps.shows(1, PREVIEW, "One");

    // Sent again and again, as messages can be lost.
    lamps.shows(2, PROGRAM, "Two");
    lamps.shows(2, PROGRAM, "Two");

    drop(lights);
    lamps.shows(2, OFF, "");
}

#[tokio::test(flavor = "multi_thread")]
async fn lights_follow_the_next_show_and_leave_none_lit() {
    let (Some((first, _)), Some((second, _))) = (start().await, start().await) else {
        return;
    };
    let lamps = Lamps::new();
    let lights = lamps.light(&first);
    add(&first, "One");
    add(&first, "Two");
    apply(&first, Action::SetProgram { input: InputId(2) });
    lamps.shows(2, PROGRAM, "Two");

    add(&second, "Other");
    lights.switch_show(second.controller()).unwrap();
    lamps.shows(1, OFF, "Other");
    lamps.shows(2, OFF, "");
}
