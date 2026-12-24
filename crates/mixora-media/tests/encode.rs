#![cfg(feature = "gstreamer")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use mixora_media::{AudioMixer, BusesOf, Codec, Encoder, VideoPlayer, VideoSpec};

const SPEC: VideoSpec = VideoSpec {
    width: 320,
    height: 180,
    fps_num: 30,
    fps_den: 1,
};

fn out(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_file(&path);
    path
}

fn record(path: &Path, codec: Codec, audio: Option<BusesOf<'_>>) {
    let with_sound = audio.is_some();
    let encoder = Encoder::record(path, SPEC, codec, audio).unwrap();
    let frame = vec![200; (SPEC.width * SPEC.height * 4) as usize];
    for _ in 0..30 {
        encoder.push_frame(frame.clone());
        let (waiting, capacity) = encoder.queue_depth();
        assert!(capacity > 0 && waiting <= capacity);
        thread::sleep(Duration::from_millis(33));
    }
    assert_eq!(encoder.error(), None);
    // Ingress probes run asynchronously. Wait for both timestamps without
    // extending the input sequence or skipping the decoded-stream assertions.
    let deadline = Instant::now() + Duration::from_secs(2);
    let stats = loop {
        let sample = encoder.stats();
        if sample.video_ms.is_some() && (!with_sound || sample.audio_ms.is_some()) {
            break sample;
        }
        assert_eq!(encoder.error(), None);
        assert!(
            Instant::now() < deadline,
            "missing ingress time for {}: {sample:?}",
            path.display()
        );
        thread::sleep(Duration::from_millis(10));
    };
    assert_ne!(stats.video_factory, "");
    assert_eq!(stats.input_format, "RGBA");
    assert_eq!(stats.submitted, 30);
    assert!(stats.video_ms.is_some());
    if with_sound {
        assert!(stats.skew_ms().is_some());
    }
    encoder.finish().join().unwrap().unwrap();
}

/// The media types of the streams in `path`, after decoding it to the end.
fn streams(path: &Path) -> Vec<String> {
    decode(path).0
}

/// The media types in `path` and the timestamp of every decoded video frame.
fn decode(path: &Path) -> (Vec<String>, Vec<gst::ClockTime>) {
    let pipeline = gst::Pipeline::new();
    // Validate the encoded bitstream independently of hardware playback.
    // Headless macOS tests have no NSApplication to service GL decoder setup.
    let decode = gst::ElementFactory::make("uridecodebin")
        .property("force-sw-decoders", true)
        .property("uri", gst::glib::filename_to_uri(path, None).unwrap())
        .build()
        .unwrap();
    pipeline.add(&decode).unwrap();
    let found = Arc::new(Mutex::new(Vec::new()));
    let seen = found.clone();
    let frames = Arc::new(Mutex::new(Vec::new()));
    let decoded = frames.clone();
    let bin = pipeline.downgrade();
    decode.connect_pad_added(move |_, pad| {
        let bin = bin.upgrade().unwrap();
        let caps = pad.current_caps().unwrap();
        if caps.structure(0).unwrap().name() == "video/x-raw" {
            let decoded = decoded.clone();
            pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                decoded
                    .lock()
                    .unwrap()
                    .extend(info.buffer().and_then(|b| b.pts()));
                gst::PadProbeReturn::Ok
            });
        }
        seen.lock().unwrap().push(
            caps.structure(0)
                .unwrap()
                .name()
                .split('/')
                .next()
                .unwrap()
                .to_owned(),
        );
        let sink = gst::ElementFactory::make("fakesink").build().unwrap();
        bin.add(&sink).unwrap();
        sink.sync_state_with_parent().unwrap();
        pad.link(&sink.static_pad("sink").unwrap()).unwrap();
    });
    pipeline.set_state(gst::State::Playing).unwrap();
    let message = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(10),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    assert!(
        matches!(
            message.as_deref().map(gst::MessageRef::view),
            Some(gst::MessageView::Eos(_))
        ),
        "{message:?}"
    );
    let mut found = found.lock().unwrap().clone();
    found.sort();
    let frames = frames.lock().unwrap().clone();
    (found, frames)
}

#[test]
fn a_saturated_encoder_reports_every_frame_missing_from_the_file() {
    let path = out("saturated.mov");
    let encoder = Encoder::record(&path, SPEC, Codec::H264, None).unwrap();
    let frame = vec![128_u8; (SPEC.width * SPEC.height * 4) as usize];
    let paced = |count| {
        for _ in 0..count {
            encoder.push_frame(frame.clone());
            thread::sleep(Duration::from_millis(33));
        }
    };
    paced(10);
    assert_eq!(encoder.stats().skipped, 0);
    thread::sleep(Duration::from_secs(1));
    let start = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
    for index in 0..200 {
        encoder.push_captured_frame(frame.clone(), start + index * Duration::from_millis(5));
    }
    thread::sleep(Duration::from_millis(500));
    paced(10);
    thread::sleep(Duration::from_millis(500));
    let stats = encoder.stats();
    assert_eq!(encoder.error(), None);
    encoder.finish().join().unwrap().unwrap();

    assert_eq!(stats.submitted, 220);
    assert!(stats.skipped > 0, "{stats:?}");
    let (_, frames) = decode(&path);
    assert_eq!(frames.len() as u64, stats.submitted - stats.skipped);
    assert!(frames.is_sorted_by(|a, b| a < b), "{frames:?}");
}

#[test]
fn records_program_and_mix_to_each_h264_container() {
    for name in ["program.mp4", "h264.mov", "with-audio.mkv"] {
        let mixer = AudioMixer::new(false).unwrap();
        let path = out(name);
        record(&path, Codec::H264, Some((&mixer, vec![AudioMixer::MASTER])));
        assert_eq!(streams(&path), ["audio", "video"], "{name}");
    }
}

#[test]
fn records_video_only_to_matroska() {
    let path = out("program.mkv");
    record(&path, Codec::H264, None);
    assert_eq!(streams(&path), ["video"]);
}

#[test]
fn unknown_containers_are_refused() {
    assert!(Encoder::record(&out("program.avi"), SPEC, Codec::H264, None).is_err());
}

#[test]
fn records_prores_and_pcm_to_mov() {
    let mixer = AudioMixer::new(false).unwrap();
    let path = out("program.mov");
    record(
        &path,
        Codec::ProRes,
        Some((&mixer, vec![AudioMixer::MASTER])),
    );
    assert_eq!(streams(&path), ["audio", "video"]);
    let bytes = std::fs::read(&path).unwrap();
    // ProRes sample entries are tagged apcn, apch, apcs, apco or ap4h.
    assert!(bytes.windows(3).any(|w| w == b"apc" || w == b"ap4"));
}

#[test]
fn prores_needs_mov() {
    assert!(Encoder::record(&out("prores.mp4"), SPEC, Codec::ProRes, None).is_err());
}

#[test]
fn unreachable_stream_servers_report_an_error() {
    let encoder = Encoder::stream(&["rtmp://127.0.0.1:9/live/key".into()], SPEC, None).unwrap();
    let frame = vec![0; (SPEC.width * SPEC.height * 4) as usize];
    let mut error = None;
    for _ in 0..150 {
        encoder.push_frame(frame.clone());
        let (waiting, capacity) = encoder.queue_depth();
        assert!(capacity > 0 && waiting <= capacity);
        error = encoder.error();
        if error.is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(33));
    }
    assert!(error.is_some());
    assert!(encoder.finish().join().unwrap().is_err());
}

#[test]
fn a_failed_destination_leaves_the_others_streaming() {
    // Accepts the connection and never answers, so that destination stays up.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let destinations = [
        format!("rtmp://127.0.0.1:{port}/live/key"),
        "rtmp://127.0.0.1:9/live/key".into(),
    ];
    let encoder = Encoder::stream(&destinations, SPEC, None).unwrap();
    let frame = vec![0; (SPEC.width * SPEC.height * 4) as usize];
    let mut lost = Vec::new();
    for _ in 0..150 {
        encoder.push_frame(frame.clone());
        let (waiting, capacity) = encoder.queue_depth();
        assert!(capacity > 0 && waiting <= capacity);
        lost.extend(encoder.lost_destinations());
        if !lost.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(33));
    }
    assert_eq!(lost.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [1]);
    for _ in 0..30 {
        encoder.push_frame(frame.clone());
        let (waiting, capacity) = encoder.queue_depth();
        assert!(capacity > 0 && waiting <= capacity);
        thread::sleep(Duration::from_millis(33));
    }
    assert_eq!(encoder.error(), None);
    assert_eq!(encoder.lost_destinations(), []);
}

#[test]
fn closing_one_recording_keeps_master_audio_flowing_to_the_other() {
    let mixer = AudioMixer::new(false).unwrap();
    let first = out("overlap-first.mp4");
    let second = out("overlap-second.mp4");
    let a = Encoder::record(
        &first,
        SPEC,
        Codec::H264,
        Some((&mixer, vec![AudioMixer::MASTER])),
    )
    .unwrap();
    let b = Encoder::record(
        &second,
        SPEC,
        Codec::H264,
        Some((&mixer, vec![AudioMixer::MASTER])),
    )
    .unwrap();
    let frame = vec![128_u8; (SPEC.width * SPEC.height * 4) as usize];
    for _ in 0..30 {
        a.push_frame(frame.clone());
        b.push_frame(frame.clone());
        thread::sleep(Duration::from_millis(33));
    }
    assert!(a.stats().audio_ms.is_some());
    let before = b.stats().audio_ms.unwrap();
    let closing = a.finish();
    for _ in 0..20 {
        b.push_frame(frame.clone());
        thread::sleep(Duration::from_millis(33));
    }
    assert!(b.stats().audio_ms.unwrap() > before);
    b.finish().join().unwrap().unwrap();
    closing.join().unwrap().unwrap();
    for path in [first, second] {
        assert_eq!(streams(&path), ["audio", "video"]);
    }
}

#[test]
fn nv12_h264_decodes_and_prores_rejects_subsampled_input() {
    let path = out("nv12.mp4");
    let encoder = Encoder::record_with_input(&path, SPEC, Codec::H264, None, true).unwrap();
    let area = (SPEC.width * SPEC.height) as usize;
    let size = if encoder.uses_nv12() {
        area + area / 2
    } else {
        assert_eq!(encoder.stats().video_factory, "vtenc_h264");
        area * 4
    };
    let mut frame = vec![128; size];
    frame[..area].fill(100);
    for _ in 0..8 {
        encoder.push_frame(frame.clone());
        thread::sleep(Duration::from_millis(33));
    }
    encoder.finish().join().unwrap().unwrap();
    assert_eq!(streams(&path), ["video"]);
    assert!(
        Encoder::record_with_input(&out("bad-input.mov"), SPEC, Codec::ProRes, None, true).is_err()
    );
}

#[test]
fn a_recording_takes_the_sound_of_its_own_bus() {
    let mixer = AudioMixer::new(false).unwrap();
    let _player = tone(&mixer);
    mixer.set_buses(1, 1 << 1);
    while mixer.bus_level(1).peak_db < -30.0 {
        thread::sleep(Duration::from_millis(20));
    }
    let paths = [out("bus-master.mkv"), out("bus-a.mkv")];
    let encoders = [0, 1].map(|bus| {
        Encoder::record(
            &paths[bus as usize],
            SPEC,
            Codec::H264,
            Some((&mixer, vec![bus])),
        )
        .unwrap()
    });
    let frame = vec![128_u8; (SPEC.width * SPEC.height * 4) as usize];
    for _ in 0..60 {
        for encoder in &encoders {
            encoder.push_frame(frame.clone());
        }
        thread::sleep(Duration::from_millis(33));
    }
    for encoder in encoders {
        encoder.finish().join().unwrap().unwrap();
    }
    let [master, a] = paths.map(|path| {
        let mixer = AudioMixer::new(false).unwrap();
        let player = VideoPlayer::open(&path, Some(mixer.add(1).unwrap())).unwrap();
        player.set_playing(true);
        (0..100)
            .map(|_| {
                thread::sleep(Duration::from_millis(20));
                mixer.level(1).peak_db
            })
            .fold(f32::MIN, f32::max)
    });
    assert!(master < -60.0 && a > -30.0, "{master} {a}");
}

/// The loudest sample of every audio track, in file order.
fn track_peaks(path: &Path) -> Vec<f32> {
    gst::init().unwrap();
    let pipeline = gst::Pipeline::new();
    let decode = gst::ElementFactory::make("uridecodebin")
        .property("caps", gst::Caps::new_empty_simple("audio/x-raw"))
        .property("expose-all-streams", false)
        .property("uri", gst::glib::filename_to_uri(path, None).unwrap())
        .build()
        .unwrap();
    pipeline.add(&decode).unwrap();
    let peaks = Arc::new(Mutex::new(std::collections::BTreeMap::new()));
    let (found, bin) = (peaks.clone(), pipeline.downgrade());
    decode.connect_pad_added(move |_, pad| {
        let bin = bin.upgrade().unwrap();
        let track = gst::parse::bin_from_description(
            "audioconvert ! audio/x-raw,format=S16LE ! fakesink name=out",
            true,
        )
        .unwrap();
        bin.add(&track).unwrap();
        track.sync_state_with_parent().unwrap();
        let id = pad.stream_id().unwrap().to_string();
        found.lock().unwrap().insert(id.clone(), 0.0_f32);
        let found = found.clone();
        let out = track.by_name("out").unwrap().static_pad("sink").unwrap();
        out.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            let samples = info.buffer().unwrap().map_readable().unwrap();
            let (samples, _) = samples.as_chunks::<2>();
            let loudest = samples
                .iter()
                .map(|&s| f32::from(i16::from_le_bytes(s)).abs());
            let loudest = loudest.fold(0.0, f32::max) / 32768.0;
            let mut found = found.lock().unwrap();
            let peak = found.get_mut(&id).unwrap();
            *peak = peak.max(loudest);
            gst::PadProbeReturn::Ok
        });
        pad.link(&track.static_pad("sink").unwrap()).unwrap();
    });
    pipeline.set_state(gst::State::Playing).unwrap();
    let done = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(10),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    pipeline.set_state(gst::State::Null).unwrap();
    assert!(
        matches!(
            done.as_deref().map(gst::MessageRef::view),
            Some(gst::MessageView::Eos(_))
        ),
        "{done:?}"
    );
    peaks.lock().unwrap().values().copied().collect()
}

/// Whether a player plays each track of an MP4 or MOV, the picture first.
fn switched_on(path: &Path) -> Vec<bool> {
    let file = std::fs::read(path).unwrap();
    let index = file.windows(4).rposition(|w| w == b"moov").unwrap();
    let headers = file[index..].windows(8).filter(|w| w.starts_with(b"tkhd"));
    headers.map(|w| w[7] & 1 == 1).collect()
}

#[test]
fn every_bus_becomes_a_track_of_its_own() {
    let mixer = AudioMixer::new(false).unwrap();
    let _tone = tone(&mixer);
    mixer.set_buses(1, 1 << 1);
    while mixer.bus_level(1).peak_db < -30.0 {
        thread::sleep(Duration::from_millis(20));
    }
    let mut files = Vec::new();
    for name in ["tracks.mp4", "tracks.mkv"] {
        let path = out(name);
        record(&path, Codec::H264, Some((&mixer, vec![0, 1, 2])));
        files.push(path);
    }
    let path = out("tracks.mov");
    record(&path, Codec::ProRes, Some((&mixer, vec![0, 1, 2])));
    files.push(path);
    let sound = Some((&mixer, vec![0, 1, 2]));
    let encoder = Encoder::replay(Duration::from_secs(10), SPEC, sound, false).unwrap();
    let frame = vec![200; (SPEC.width * SPEC.height * 4) as usize];
    for _ in 0..60 {
        encoder.push_frame(frame.clone());
        thread::sleep(Duration::from_millis(33));
    }
    let path = out("tracks-clip.mp4");
    let saved = encoder.save_clip(&path, Duration::from_secs(5));
    saved.join().unwrap().unwrap();
    files.push(path);
    for path in files {
        if path.extension().unwrap() != "mkv" {
            assert_eq!(switched_on(&path), [true, true, false, false]);
        }
        let peaks = track_peaks(&path);
        let [master, a, b] = peaks[..] else {
            panic!("{}: {peaks:?}", path.display());
        };
        assert!(
            master < 0.001 && a > 0.1 && b < 0.001,
            "{}: {peaks:?}",
            path.display()
        );
    }
}

/// Loops a tone on the mixer's first strip.
fn tone(mixer: &AudioMixer) -> VideoPlayer {
    let path = out("encode-tone.wav");
    gst::init().unwrap();
    let pipeline = gst::parse::launch(&format!(
        "audiotestsrc num-buffers=100 ! wavenc ! filesink location=\"{}\"",
        path.display().to_string().replace('\\', "/")
    ))
    .unwrap();
    pipeline.set_state(gst::State::Playing).unwrap();
    let done = pipeline.bus().unwrap().timed_pop_filtered(
        gst::ClockTime::from_seconds(10),
        &[gst::MessageType::Eos, gst::MessageType::Error],
    );
    assert!(matches!(done.unwrap().view(), gst::MessageView::Eos(_)));
    pipeline.set_state(gst::State::Null).unwrap();
    let player = VideoPlayer::open(&path, Some(mixer.add(1).unwrap())).unwrap();
    player.set_looping(true);
    player.set_playing(true);
    player
}

/// Plays `url` until it shows a picture and has sound.
fn receive(url: String) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mixer = AudioMixer::new(false).unwrap();
        let player = VideoPlayer::stream(&url, Some(mixer.add(1).unwrap())).unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        let mut picture = false;
        while !picture || mixer.master_level().peak_db < -30.0 {
            assert_eq!(player.error(), None);
            assert!(Instant::now() < end, "picture: {picture}");
            if let Some(frame) = player.take_frame() {
                assert_eq!((frame.width, frame.height), (SPEC.width, SPEC.height));
                assert!(frame.rgba[0] > 180, "{:?}", &frame.rgba[..4]);
                picture = true;
            }
            thread::sleep(Duration::from_millis(10));
        }
    })
}

#[test]
fn srt_streams_arrive_with_picture_and_sound() {
    let mixer = AudioMixer::new(false).unwrap();
    let _tone = tone(&mixer);
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let rtmp = format!(
        "rtmp://127.0.0.1:{}/live/key",
        silent.local_addr().unwrap().port()
    );
    let port = std::net::UdpSocket::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let receiver = receive(format!("srt://127.0.0.1:{port}?mode=listener"));
    thread::sleep(Duration::from_millis(500));
    let destinations = [rtmp, format!("srt://127.0.0.1:{port}")];
    // SRT carries both buses, RTMP only the first.
    let sound = Some((&mixer, vec![AudioMixer::MASTER, 1]));
    let encoder = Encoder::stream(&destinations, SPEC, sound).unwrap();
    let frame = vec![200; (SPEC.width * SPEC.height * 4) as usize];
    while !receiver.is_finished() {
        encoder.push_frame(frame.clone());
        thread::sleep(Duration::from_millis(33));
    }
    receiver.join().unwrap();
    assert_eq!(encoder.error(), None);
    assert!(encoder.sending(1));
}

#[test]
fn a_dead_srt_receiver_is_reported() {
    let encoder = Encoder::stream(&["srt://127.0.0.1:9".into()], SPEC, None).unwrap();
    let frame = vec![0; (SPEC.width * SPEC.height * 4) as usize];
    let end = Instant::now() + Duration::from_secs(15);
    while encoder.error().is_none() {
        assert!(Instant::now() < end, "no error");
        assert!(!encoder.sending(0));
        encoder.push_frame(frame.clone());
        thread::sleep(Duration::from_millis(33));
    }
}

#[test]
fn a_clip_holds_the_end_of_what_was_kept() {
    let mixer = AudioMixer::new(false).unwrap();
    let encoder = Encoder::replay(
        Duration::from_secs(4),
        SPEC,
        Some((&mixer, vec![AudioMixer::MASTER])),
        false,
    )
    .unwrap();
    let early = out("clip-early.mp4");
    let nothing = encoder.save_clip(&early, Duration::from_secs(1));
    assert!(nothing.join().unwrap().is_err());
    assert!(!early.exists());

    let frame = vec![200; (SPEC.width * SPEC.height * 4) as usize];
    let started = Instant::now();
    for index in 1..=270 {
        let due = started + Duration::from_secs(1) / 30 * index;
        thread::sleep(due.saturating_duration_since(Instant::now()));
        // Decoders skip pictures that share a time, as they would when a busy machine wakes late.
        encoder.push_captured_frame(frame.clone(), due);
    }
    assert_eq!(encoder.error(), None);
    // A busy machine skips frames, which must not shorten the clip.
    let skipped = encoder.stats().skipped;
    for (name, seconds, kept) in [("clip.mp4", 1, 1), ("clip.mov", 3, 3), ("clip.mkv", 60, 4)] {
        let path = out(name);
        let saved = encoder.save_clip(&path, Duration::from_secs(seconds));
        saved.join().unwrap().unwrap();
        let (mut kinds, times) = decode(&path);
        kinds.sort();
        assert_eq!(kinds, ["audio", "video"], "{name}");
        let length = (times[times.len() - 1] - times[0]).mseconds();
        let count = times.len() as u64;
        let report = format!("{name}: {length} ms, {count} frames, {skipped} skipped");
        // Key frames are 60 frames apart, so a clip can start up to that much early.
        let early = (60 + skipped) * 1000 / 30;
        let wanted = kept * 1000;
        assert!(
            (wanted - 200..=wanted + early + 200).contains(&length),
            "{report}"
        );
        assert!(count + skipped + 10 >= kept * 30, "{report}");
        assert!(
            times[0] < gst::ClockTime::from_mseconds(200),
            "{name}: {}",
            times[0]
        );
    }
}
