mod common;

use std::net::UdpSocket;
use std::time::{Duration, Instant};

use common::start;
use mixora_control::{Osc, OscOptions};
use mixora_core::{Action, AudioChannel, InputId, InputSource, Rgba, Show};
use mixora_engine::EngineHandle;
use rosc::{OscBundle, OscMessage, OscPacket, OscTime, OscType};

struct Surface(UdpSocket);

impl Surface {
    fn new(osc: &Osc) -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.connect(osc.address()).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(15)))
            .unwrap();
        Self(socket)
    }

    fn send(&self, packet: &OscPacket) {
        let bytes = rosc::encoder::encode(packet).unwrap();
        self.0.send(&bytes).unwrap();
    }

    fn press(&self, address: &str) {
        self.send(&message(address, 1.0));
    }

    fn next(&self) -> (String, OscType) {
        let mut buffer = [0; 2048];
        let length = self.0.recv(&mut buffer).expect("no answer");
        match rosc::decoder::decode_udp(&buffer[..length]).unwrap().1 {
            OscPacket::Message(mut m) => (m.addr, m.args.remove(0)),
            OscPacket::Bundle(_) => panic!("a bundle"),
        }
    }

    fn hears(&self, address: &str, value: i32) {
        while self.next() != (address.into(), OscType::Int(value)) {}
    }
}

fn message(address: &str, value: f32) -> OscPacket {
    OscPacket::Message(OscMessage {
        addr: address.into(),
        args: vec![OscType::Float(value)],
    })
}

fn until(engine: &EngineHandle, done: impl Fn(&Show) -> bool) {
    let start = Instant::now();
    while !done(&engine.controller().show().unwrap()) {
        assert!(start.elapsed() < Duration::from_secs(15), "nothing changed");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn add_two(engine: &EngineHandle) {
    for name in ["One", "Two"] {
        let source = InputSource::Color { color: Rgba::BLACK };
        let name = name.into();
        let add = Action::AddInput { name, source };
        engine.controller().apply(add).unwrap();
    }
}

fn local() -> OscOptions {
    OscOptions {
        address: "127.0.0.1:0".parse().unwrap(),
        from: Vec::new(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_surface_switches_mixes_and_lights_up() {
    let Some((engine, _)) = start().await else {
        return;
    };
    add_two(&engine);
    let osc = Osc::start(local(), engine.controller()).unwrap();
    let (surface, other) = (Surface::new(&osc), Surface::new(&osc));
    let port = other.0.local_addr().unwrap().port();
    surface.press("/mixora/subscribe");
    surface.press(&format!("/mixora/subscribe/{port}"));
    surface.hears("/mixora/set_program/input/2", 0);
    surface.press("/mixora/set_program/input/2");
    for surface in [&surface, &other] {
        surface.hears("/mixora/set_program/input/2", 1);
    }

    let content = vec![
        message("/mixora/fader/input/1", 0.2),
        message("/mixora/fader/input/1", 1.0),
        message("/mixora/fader/input/2", 0.0),
        message("/mixora/set_preview/input/1", 1.0),
    ];
    let timetag = OscTime {
        seconds: 0,
        fractional: 1,
    };
    surface.send(&OscPacket::Bundle(OscBundle { timetag, content }));
    until(&engine, |show| {
        let gain = |id| show.input(InputId(id)).unwrap().audio.gain_db;
        show.preview() == Some(InputId(1))
            && gain(1).abs() < 0.01
            && (gain(2) - AudioChannel::MIN_GAIN_DB).abs() < 0.01
    });

    surface.press("/mixora/fly_away");
    loop {
        if let (address, OscType::String(text)) = surface.next() {
            assert_eq!(address, "/mixora/error");
            assert!(text.contains("/mixora/fly_away"), "{text}");
            break;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_follows_the_app_to_another_show() {
    let (Some((first, _)), Some((second, _))) = (start().await, start().await) else {
        return;
    };
    add_two(&first);
    add_two(&second);
    let osc = Osc::start(local(), first.controller()).unwrap();
    let surface = Surface::new(&osc);
    surface.press("/mixora/subscribe");
    surface.press("/mixora/set_program/input/1");
    surface.hears("/mixora/set_program/input/1", 1);
    osc.switch_show(second.controller()).unwrap();
    surface.hears("/mixora/set_program/input/1", 0);
    surface.press("/mixora/set_program/input/2");
    surface.hears("/mixora/set_program/input/2", 1);
    let program = first.controller().show().unwrap().program();
    assert_eq!(program, Some(InputId(1)));
}

#[tokio::test(flavor = "multi_thread")]
async fn other_computers_must_be_named() {
    let Some((engine, _)) = start().await else {
        return;
    };
    let mut options = local();
    options.address = "0.0.0.0:0".parse().unwrap();
    assert!(Osc::start(options.clone(), engine.controller()).is_err());
    options.from = vec!["192.0.2.1".parse().unwrap()];
    assert!(Osc::start(options, engine.controller()).is_ok());
}
