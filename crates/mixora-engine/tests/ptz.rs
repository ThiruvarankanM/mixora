use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use mixora_core::{
    Action, Event, InputId, PtzCamera, PtzCommand, PtzFocus, PtzMove, PtzProtocol, Show, Template,
    VideoFormat,
};
use mixora_engine::Engine;
use mixora_render::RenderError;

const CAMERA: InputId = InputId(1);
const ACCEPTED: [u8; 3] = [0x90, 0x41, 0xff];
const DONE: [u8; 3] = [0x90, 0x51, 0xff];
const NOT_NOW: [u8; 4] = [0x90, 0x61, 0x41, 0xff];
const HOME: &[u8] = &[0x81, 1, 6, 4, 0xff];
const PAN_STOP: &[u8] = &[0x81, 1, 6, 1, 1, 1, 3, 3, 0xff];
const ZOOM_STOP: &[u8] = &[0x81, 1, 4, 7, 0, 0xff];

fn engine(address: SocketAddr, protocol: PtzProtocol) -> Option<Engine> {
    let mut show = Show::new(VideoFormat::default()).unwrap();
    let template = Template::Basic;
    show.apply(Action::UseTemplate { template }).unwrap();
    show.apply(Action::SetPtz {
        input: CAMERA,
        camera: Some(PtzCamera {
            address: address.to_string(),
            protocol,
        }),
    })
    .unwrap();
    match Engine::new(show) {
        Ok(engine) => Some(engine),
        Err(RenderError::NoAdapter(e)) => {
            assert!(
                std::env::var_os("CI").is_none(),
                "tests must not be skipped in CI"
            );
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn send(engine: &mut Engine, command: PtzCommand) {
    let input = CAMERA;
    engine.apply(Action::Ptz { input, command }).unwrap();
}

fn pan(pan: f32) -> PtzCommand {
    PtzCommand::Move(PtzMove {
        pan,
        ..PtzMove::default()
    })
}

fn failure(engine: &mut Engine, events: &Receiver<Event>) -> String {
    for _ in 0..500 {
        thread::sleep(Duration::from_millis(20));
        engine
            .run_for(Duration::from_millis(20), |_, _| {})
            .unwrap();
        for event in events.try_iter() {
            if let Event::PtzFailed { input, error } = event {
                assert_eq!(input, CAMERA);
                return error;
            }
        }
    }
    panic!("no failure was announced");
}

fn next(commands: &Receiver<Vec<u8>>) -> Vec<u8> {
    commands.recv_timeout(Duration::from_secs(10)).unwrap()
}

/// Tells of each command it carries out, once. Its first answer to each gets lost.
fn sony_camera() -> (SocketAddr, Receiver<Vec<u8>>) {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    let (heard, commands) = mpsc::channel();
    thread::spawn(move || {
        let mut last = None;
        let mut bytes = [0; 64];
        while let Ok((count, from)) = socket.recv_from(&mut bytes) {
            let (header, payload) = bytes[..count].split_at(8);
            assert_eq!(usize::from(header[3]), payload.len());
            let number = u32::from_be_bytes(header[4..].try_into().unwrap());
            let answer = |kind: [u8; 2], payload: &[u8]| {
                let length = u8::try_from(payload.len()).unwrap();
                let header = [&kind[..], &[0, length], &number.to_be_bytes()].concat();
                let _ = socket.send_to(&[&header, payload].concat(), from);
            };
            if header[..2] == [2, 0] {
                assert_eq!(payload, [1]);
                last = Some(0);
                answer([2, 1], &[1]);
            } else if last.is_some_and(|last| number == last + 1) {
                last = Some(number);
                if heard.send(payload.to_vec()).is_err() {
                    return;
                }
            } else {
                answer([2, 1], &[0x0f, 1]);
            }
        }
    });
    (address, commands)
}

#[test]
fn a_command_whose_answer_is_lost_is_carried_out_once() {
    let (address, commands) = sony_camera();
    let Some(mut engine) = engine(address, PtzProtocol::ViscaIp) else {
        return;
    };
    let events = engine.subscribe();
    send(&mut engine, PtzCommand::Home);
    send(&mut engine, PtzCommand::RecallPreset(3));
    assert_eq!(next(&commands), HOME);
    assert_eq!(next(&commands), [0x81, 1, 4, 0x3f, 2, 2, 0xff]);
    engine
        .run_for(Duration::from_millis(500), |_, _| {})
        .unwrap();
    assert!(commands.try_recv().is_err());
    assert!(
        !events
            .try_iter()
            .any(|e| matches!(e, Event::PtzFailed { .. }))
    );
}

#[test]
fn a_moving_camera_is_stopped_when_the_show_ends() {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let Some(mut engine) = engine(socket.local_addr().unwrap(), PtzProtocol::ViscaUdp) else {
        return;
    };
    let (heard, commands) = mpsc::channel();
    thread::spawn(move || {
        let mut bytes = [0; 64];
        while let Ok((count, from)) = socket.recv_from(&mut bytes) {
            let _ = socket.send_to(&ACCEPTED, from);
            let _ = socket.send_to(&DONE, from);
            if heard.send(bytes[..count].to_vec()).is_err() {
                return;
            }
        }
    });
    send(&mut engine, pan(1.0));
    assert_eq!(next(&commands), [0x81, 1, 6, 1, 24, 1, 2, 3, 0xff]);
    assert_eq!(next(&commands), ZOOM_STOP);
    drop(engine);
    assert_eq!(next(&commands), PAN_STOP);
    assert_eq!(next(&commands), ZOOM_STOP);
}

#[test]
fn a_camera_that_hung_up_is_called_again_and_a_refusal_is_told() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let Some(mut engine) = engine(listener.local_addr().unwrap(), PtzProtocol::ViscaTcp) else {
        return;
    };
    let events = engine.subscribe();
    let (heard, commands) = mpsc::channel();
    let camera = thread::spawn(move || {
        // One command for each connection.
        for answer in [&ACCEPTED[..], &NOT_NOW] {
            let (mut stream, _) = listener.accept().unwrap();
            let mut bytes = [0; 64];
            let count = stream.read(&mut bytes).unwrap();
            heard.send(bytes[..count].to_vec()).unwrap();
            stream.write_all(answer).unwrap();
        }
    });
    send(&mut engine, PtzCommand::Home);
    assert_eq!(next(&commands), HOME);
    send(&mut engine, PtzCommand::Focus(PtzFocus::Stop));
    assert_eq!(next(&commands), [0x81, 1, 4, 8, 0, 0xff]);
    assert_eq!(
        failure(&mut engine, &events),
        "the camera cannot do this now"
    );
    camera.join().unwrap();
}

#[test]
fn a_camera_that_is_off_is_told_and_does_not_hold_up_the_show() {
    // Never answers.
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let Some(mut engine) = engine(socket.local_addr().unwrap(), PtzProtocol::ViscaIp) else {
        return;
    };
    let events = engine.subscribe();
    let started = std::time::Instant::now();
    send(&mut engine, PtzCommand::Home);
    assert!(started.elapsed() < Duration::from_millis(100));
    let error = failure(&mut engine, &events);
    assert_eq!(error, "the camera cannot be reached: no answer");
}
