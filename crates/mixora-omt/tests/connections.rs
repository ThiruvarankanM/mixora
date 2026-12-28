use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use mixora_omt::{Event, Outgoing, Reach, Receiver, Sender, Tally};

fn until(what: &str, mut there: impl FnMut() -> bool) {
    let start = Instant::now();
    while !there() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn place(sender: &Sender) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], sender.port()))
}

fn receiver(sender: &Sender, sound: bool) -> (Receiver, mpsc::Receiver<Event>) {
    let (events, incoming) = mpsc::channel();
    let receiver = Receiver::connect(&[place(sender)], sound, move |event| {
        let _ = events.send(event);
    });
    (receiver.unwrap(), incoming)
}

fn picture(color: [u8; 4], at: u64) -> Outgoing {
    Outgoing {
        width: 64,
        height: 48,
        rate: (60, 1),
        at: Duration::from_millis(at),
        rgba: Box::new(color.repeat(64 * 48)),
    }
}

#[test]
fn pictures_and_sound_arrive_with_their_times() {
    let sender = Sender::open("Test", Reach::ThisComputer).unwrap();
    assert!(!sender.is_watched());
    let (_receiver, events) = receiver(&sender, true);
    until("the receiver never watched", || sender.is_watched());
    let (mut seen, mut heard) = (false, false);
    let start = Instant::now();
    while !(seen && heard) {
        assert!(start.elapsed() < Duration::from_secs(20), "{seen} {heard}");
        sender.show(picture([200, 40, 90, 255], 1500));
        sender.play(
            Duration::from_millis(1500),
            48_000,
            2,
            &[0.5, -0.5, 0.25, 0.0],
        );
        while let Ok(event) = events.recv_timeout(Duration::from_millis(20)) {
            match event {
                Event::Picture(at, picture) => {
                    assert_eq!(at, Duration::from_millis(1500));
                    assert_eq!((picture.width, picture.height), (64, 48));
                    let middle = &picture.rgba[(24 * 64 + 32) * 4..][..4];
                    for (got, sent) in middle.iter().zip([200_u8, 40, 90, 255]) {
                        assert!(got.abs_diff(sent) < 8, "{middle:?}");
                    }
                    seen = true;
                }
                Event::Sound(at, sound) => {
                    assert_eq!(at, Duration::from_millis(1500));
                    assert_eq!((sound.rate, sound.channels), (48_000, 2));
                    assert_eq!(sound.samples, [0.5, -0.5, 0.25, 0.0]);
                    heard = true;
                }
                Event::Lost(why) => panic!("{why}"),
            }
        }
    }
}

#[test]
fn a_sender_knows_where_it_is_shown() {
    let sender = Sender::open("Test", Reach::ThisComputer).unwrap();
    let (first, _events) = receiver(&sender, false);
    let (second, _others) = receiver(&sender, false);
    let tally = |preview, program| Tally { preview, program };
    first.set_tally(tally(true, false));
    second.set_tally(tally(false, true));
    until("both", || sender.tally() == tally(true, true));
    first.set_tally(tally(false, false));
    until("one", || sender.tally() == tally(false, true));
    drop(second);
    until("none", || sender.tally() == tally(false, false));
    until("left", || sender.traffic().viewers == 1);
}

#[test]
fn both_sides_notice_the_other_leaving() {
    let sender = Sender::open("Test", Reach::ThisComputer).unwrap();
    let (gone, _events) = receiver(&sender, true);
    let (_receiver, events) = receiver(&sender, true);
    until("two", || sender.traffic().viewers == 2);
    drop(gone);
    until("one", || sender.traffic().viewers == 1);
    let place = place(&sender);
    drop(sender);
    let last = events.recv_timeout(Duration::from_secs(20));
    assert!(matches!(last, Ok(Event::Lost(_))), "{last:?}");
    assert!(events.recv_timeout(Duration::from_millis(100)).is_err());
    until("still listening", || TcpStream::connect(place).is_err());
}

#[test]
fn a_receiver_that_does_not_read_holds_up_nobody() {
    let sender = Sender::open("Test", Reach::ThisComputer).unwrap();
    let mut stuck = TcpStream::connect(place(&sender)).unwrap();
    stuck
        .write_all(&words(r#"<OMTSubscribe Video="true" />"#))
        .unwrap();
    until("stuck", || sender.is_watched());
    let (_receiver, events) = receiver(&sender, false);
    until("two", || sender.traffic().viewers == 2);
    // Noise does not get small.
    let mut seed = 1_u32;
    let noise = (0..640 * 480 * 4).map(|_| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        seed.to_be_bytes()[0]
    });
    let noise: Vec<u8> = noise.collect();
    let picture_of_noise = || Outgoing {
        width: 640,
        height: 480,
        rgba: Box::new(noise.clone()),
        ..picture([0; 4], 0)
    };
    until("nothing was missed", || {
        sender.show(picture_of_noise());
        sender.traffic().missed > 5
    });
    while events.try_recv().is_ok() {}
    let last = picture_of_noise();
    let start = Instant::now();
    sender.show(last);
    assert!(start.elapsed() < Duration::from_millis(500));
    let next = events.recv_timeout(Duration::from_secs(10));
    assert!(matches!(next, Ok(Event::Picture(..))), "{next:?}");
}

fn words(text: &str) -> Vec<u8> {
    let mut frame = vec![1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    frame.extend(u32::try_from(text.len() + 1).unwrap().to_le_bytes());
    frame.extend(text.as_bytes());
    frame.push(0);
    frame
}

#[test]
fn someone_with_another_protocol_is_sent_away() {
    let sender = Sender::open("Test", Reach::ThisComputer).unwrap();
    let mut stream = TcpStream::connect(place(&sender)).unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    let mut answer = Vec::new();
    // Windows reports the unread rest of the request as an error.
    let _ = stream.read_to_end(&mut answer);
    assert!(answer.len() < 200);
    until("still there", || {
        sender.traffic() == mixora_omt::Traffic::default()
    });
}

#[test]
#[ignore = "asks the network"]
fn a_source_is_found_by_its_name() {
    let _ = mixora_omt::sources().unwrap();
    let sender = Sender::open("Cam 1.5 é", Reach::Network).unwrap();
    let mut name = String::new();
    until("not found", || {
        let found = mixora_omt::sources().unwrap();
        name = found
            .into_iter()
            .find(|n| n.contains("(Cam 1.5 é)"))
            .unwrap_or_default();
        !name.is_empty()
    });
    println!("found {name}");
    let places = mixora_omt::locate(&format!("omt://{name}")).unwrap();
    println!("at {places:?}");
    let _receiver = Receiver::connect(&places, true, |_| {}).unwrap();
    until("not watched", || sender.is_watched());
    drop(sender);
    until("still listed", || {
        !mixora_omt::sources().unwrap().contains(&name)
    });
}
