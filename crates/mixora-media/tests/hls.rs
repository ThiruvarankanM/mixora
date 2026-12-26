//! Streams to HLS files and plays them back.
#![cfg(feature = "gstreamer")]

mod files;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use files::{SPEC, decode, out};
use mixora_media::{AudioMixer, Encoder, Sound};

fn folder(name: &str) -> PathBuf {
    let folder = out(name);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn stream_until(encoder: &Encoder, what: &str, done: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(40);
    while !done() {
        assert!(Instant::now() < end, "{what}: {:?}", encoder.error());
        encoder.push_frame(vec![90; 320 * 180 * 4]);
        std::thread::sleep(Duration::from_millis(33));
    }
}

fn segments(folder: &Path) -> Vec<String> {
    let playlist = std::fs::read_to_string(folder.join("My show.m3u8")).unwrap_or_default();
    let lines = playlist.lines().filter(|line| !line.starts_with('#'));
    lines.map(str::to_owned).collect()
}

#[test]
fn a_stream_is_written_as_hls_files() {
    let folder = folder("hls 100%d");
    for earlier in ["My show.m3u8", "My-show-1700000000-00003.ts", "keep.ts"] {
        std::fs::write(folder.join(earlier), "earlier").unwrap();
    }
    let playlist = folder.join("My show.m3u8");
    let mixer = AudioMixer::new(false).unwrap();
    let encoder = Encoder::stream(
        &[playlist.to_string_lossy().into_owned()],
        SPEC,
        Some((&mixer, vec![Sound::Bus(0)])),
    )
    .unwrap();
    assert!(!playlist.exists() && !folder.join("My-show-1700000000-00003.ts").exists());
    assert!(!encoder.sending(0));
    stream_until(&encoder, "two segments", || segments(&folder).len() >= 2);
    assert!(encoder.sending(0));
    assert_eq!(encoder.error(), None);
    encoder.finish().join().unwrap().unwrap();

    let text = std::fs::read_to_string(&playlist).unwrap();
    assert!(text.trim_end().ends_with("#EXT-X-ENDLIST"), "{text}");
    assert!(folder.join("keep.ts").exists());
    // The last one may be too short to play by itself.
    for segment in &segments(&folder)[..2] {
        let (tracks, frames) = decode(&folder.join(segment));
        assert_eq!(tracks, ["audio", "video"], "{segment}");
        // Without its tables in front, a segment loses the pictures up to its next key frame.
        let shown = *frames.last().unwrap() - frames[0];
        let (before, _) = text.split_once(segment.as_str()).unwrap();
        let (_, length) = before.rsplit_once("#EXTINF:").unwrap();
        let length: f64 = length.trim_end_matches([',', '\n']).parse().unwrap();
        assert!(
            shown.seconds_f64() > length - 0.5,
            "{segment}: {shown} of {length} s"
        );
    }
}

#[test]
fn a_folder_that_cannot_be_written_leaves_the_other_running() {
    let folder = folder("hls-lost");
    let place = |path: PathBuf| path.to_string_lossy().into_owned();
    let destinations = [
        place(folder.join("missing/live.m3u8")),
        place(folder.join("My show.m3u8")),
    ];
    let mixer = AudioMixer::new(false).unwrap();
    let sound = Some((&mixer, vec![Sound::Bus(0)]));
    let encoder = Encoder::stream(&destinations, SPEC, sound).unwrap();
    let lost = std::cell::RefCell::new(Vec::new());
    stream_until(&encoder, "a segment and a loss", || {
        lost.borrow_mut().extend(encoder.lost_destinations());
        !lost.borrow().is_empty() && segments(&folder).len() >= 2
    });
    let lost = lost.into_inner();
    assert!(lost.len() == 1 && lost[0].0 == 0, "{lost:?}");
    assert!(encoder.sending(1) && !encoder.sending(0));
    assert_eq!(encoder.error(), None);
    encoder.finish().join().unwrap().unwrap();
}

#[test]
fn a_stream_with_nowhere_to_write_fails() {
    let path = folder("hls-nowhere").join("missing/live.m3u8");
    let encoder = Encoder::stream(&[path.to_string_lossy().into_owned()], SPEC, None).unwrap();
    stream_until(&encoder, "an error", || encoder.error().is_some());
    let error = encoder.error().unwrap();
    assert!(error.contains("the files could not be written"), "{error}");
}
