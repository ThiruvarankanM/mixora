//! Minimal network cameras sending live solid red 64x36 video.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;

/// Answers every connection to a new local port with `talk` and returns the port.
fn listen(talk: fn(TcpStream) -> std::io::Result<()>) -> u16 {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in server.incoming().flatten() {
            // Players hang up when they are done, which ends in an error here.
            thread::spawn(move || talk(stream));
        }
    });
    port
}

/// Hands each buffer of a live H.264 feed to `send` until it fails.
fn film(pack: &str, mut send: impl FnMut(&[u8]) -> std::io::Result<()>) -> std::io::Result<()> {
    gst::init().unwrap();
    let pipeline = gst::parse::launch(&format!(
        "videotestsrc is-live=true pattern=solid-color foreground-color=0xffff0000 \
         ! video/x-raw,width=64,height=36,framerate=10/1 ! videoconvert \
         ! x264enc tune=zerolatency key-int-max=5 ! h264parse ! {pack}"
    ))
    .unwrap()
    .downcast::<gst::Pipeline>()
    .unwrap();
    let out = pipeline.by_name("out").unwrap();
    let out = out.downcast::<gst_app::AppSink>().unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let mut result = Ok(());
    while let (true, Ok(sample)) = (result.is_ok(), out.pull_sample()) {
        result = send(&sample.buffer().unwrap().map_readable().unwrap());
    }
    pipeline.set_state(gst::State::Null).unwrap();
    result
}

pub fn rtsp() -> String {
    format!("rtsp://127.0.0.1:{}/camera", listen(talk_rtsp))
}

fn talk_rtsp(mut stream: TcpStream) -> std::io::Result<()> {
    let mut requests = BufReader::new(stream.try_clone()?).lines();
    loop {
        let mut request = Vec::new();
        for line in requests.by_ref() {
            match line? {
                line if line.is_empty() => break,
                line => request.push(line),
            }
        }
        let Some(method) = request.first().and_then(|l| l.split(' ').next()) else {
            return Ok(());
        };
        let sequence = request
            .iter()
            .find(|l| l.to_ascii_lowercase().starts_with("cseq:"))
            .map_or("", String::as_str);
        let over_tcp = request.iter().any(|l| l.contains("RTP/AVP/TCP"));
        let (status, headers, body) = match method {
            "OPTIONS" => ("200 OK", "Public: DESCRIBE, SETUP, PLAY, TEARDOWN\r\n", ""),
            "DESCRIBE" => (
                "200 OK",
                "Content-Type: application/sdp\r\n",
                "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=Camera\r\nc=IN IP4 0.0.0.0\r\nt=0 0\r\n\
                 m=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\n\
                 a=fmtp:96 packetization-mode=1\r\na=control:video\r\n",
            ),
            "SETUP" if !over_tcp => ("461 Unsupported Transport", "", ""),
            "SETUP" => (
                "200 OK",
                "Transport: RTP/AVP/TCP;unicast;interleaved=0-1\r\nSession: 1\r\n",
                "",
            ),
            _ => ("200 OK", "Session: 1\r\n", ""),
        };
        write!(
            stream,
            "RTSP/1.0 {status}\r\n{sequence}\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )?;
        if method == "PLAY" {
            let pack = "rtph264pay config-interval=-1 pt=96 ! appsink name=out sync=false";
            return film(pack, |packet| {
                let length = u16::try_from(packet.len()).unwrap().to_be_bytes();
                stream.write_all(&[&[b'$', 0], &length[..], packet].concat())
            });
        }
    }
}

pub fn rtmp() -> String {
    format!("rtmp://127.0.0.1:{}/live/key", listen(talk_rtmp))
}

fn talk_rtmp(mut stream: TcpStream) -> std::io::Result<()> {
    let mut hello = [0; 1537];
    stream.read_exact(&mut hello)?;
    stream.write_all(&[&hello[..], &hello[1..]].concat())?;
    stream.read_exact(&mut hello[1..])?;
    // One chunk per message.
    send_rtmp(&mut stream, 1, 0, 0, &0x00ff_ffff_u32.to_be_bytes())?;

    let connect = wait_for_command(&mut stream, "connect")?;
    let info = [
        &[3][..],
        &field("level", "status"),
        &field("code", "NetConnection.Connect.Success"),
        &[0, 0, 9],
    ]
    .concat();
    let reply = [&text("_result"), &connect[..], &[5], &info].concat();
    send_rtmp(&mut stream, 20, 0, 0, &reply)?;

    let create = wait_for_command(&mut stream, "createStream")?;
    let reply = [&text("_result"), &create[..], &[5], &number(1.0)].concat();
    send_rtmp(&mut stream, 20, 0, 0, &reply)?;

    wait_for_command(&mut stream, "play")?;
    let info = [
        &[3][..],
        &field("level", "status"),
        &field("code", "NetStream.Play.Start"),
        &[0, 0, 9],
    ]
    .concat();
    let reply = [&text("onStatus"), &number(0.0)[..], &[5], &info].concat();
    send_rtmp(&mut stream, 20, 1, 0, &reply)?;

    let mut flv = Vec::new();
    let mut at = 13;
    let pack = "flvmux name=mux streamable=true ! appsink name=out sync=false \
        audiotestsrc is-live=true ! audio/x-raw,format=S16LE,rate=44100,channels=1 ! mux.";
    film(pack, |bytes| {
        flv.extend_from_slice(bytes);
        while let Some(&[kind, a, b, c, t1, t2, t3, t0, ..]) = flv.get(at..at + 11) {
            let length = u32::from_be_bytes([0, a, b, c]) as usize;
            let Some(body) = flv.get(at + 11..at + 11 + length) else {
                break;
            };
            let time = u32::from_be_bytes([t0, t1, t2, t3]);
            send_rtmp(&mut stream, kind, 1, time, body)?;
            at += 11 + length + 4;
        }
        Ok(())
    })
}

fn send_rtmp(
    stream: &mut TcpStream,
    kind: u8,
    channel: u8,
    time: u32,
    body: &[u8],
) -> std::io::Result<()> {
    let length = u32::try_from(body.len()).unwrap();
    let header = [
        &[if kind == 1 { 2 } else { 3 }][..],
        &time.to_be_bytes()[1..],
        &length.to_be_bytes()[1..],
        &[kind, channel, 0, 0, 0],
    ];
    stream.write_all(&[&header.concat()[..], body].concat())
}

/// Reads until the client sends the command `name` and returns its transaction number, encoded.
fn wait_for_command(stream: &mut TcpStream, name: &str) -> std::io::Result<[u8; 9]> {
    let name = text(name);
    let mut last = Vec::new();
    while !last.ends_with(&name) {
        let mut byte = [0];
        stream.read_exact(&mut byte)?;
        last.push(byte[0]);
    }
    let mut transaction = [0; 9];
    stream.read_exact(&mut transaction)?;
    Ok(transaction)
}

fn key(name: &str) -> Vec<u8> {
    let length = u16::try_from(name.len()).unwrap().to_be_bytes();
    [&length[..], name.as_bytes()].concat()
}

fn text(value: &str) -> Vec<u8> {
    [&[2][..], &key(value)].concat()
}

fn number(value: f64) -> [u8; 9] {
    let mut bytes = [0; 9];
    bytes[1..].copy_from_slice(&value.to_be_bytes());
    bytes
}

fn field(name: &str, value: &str) -> Vec<u8> {
    [key(name), text(value)].concat()
}
