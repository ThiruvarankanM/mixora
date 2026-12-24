#![cfg(feature = "gstreamer")]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use mixora_media::{Footage, FootagePlayer, FootageRecorder, Frame, VideoSpec};

const SPEC: VideoSpec = VideoSpec {
    width: 160,
    height: 90,
    fps_num: 60,
    fps_den: 1,
};
const RED: [u8; 4] = [220, 20, 20, 255];
const GREEN: [u8; 4] = [20, 200, 40, 255];
const BLUE: [u8; 4] = [30, 30, 210, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mixora-footage-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    folder
}

/// Records one picture of a single colour for each frame number.
fn record(folder: &std::path::Path, camera: usize, pictures: &[(u64, [u8; 4])]) -> Footage {
    let recorder = FootageRecorder::create(folder, camera, SPEC).unwrap();
    for &(frame, color) in pictures {
        while !recorder.has_room() {
            std::thread::sleep(Duration::from_millis(1));
        }
        recorder.push(frame, color.repeat((SPEC.width * SPEC.height) as usize));
    }
    let footage = recorder.footage();
    recorder.finish().join().unwrap().unwrap();
    footage
}

fn shown(player: &FootagePlayer) -> Result<Frame, String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(picture) = player.picture() {
            return picture;
        }
        assert!(Instant::now() < deadline, "no picture");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn assert_color(picture: &Frame, (x, y): (u32, u32), expected: [u8; 4]) {
    let at = ((y * picture.width + x) * 4) as usize;
    let found = &picture.rgba[at..at + 4];
    let near = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= 4;
    let right = found.iter().zip(&expected).all(near);
    assert!(right, "{found:?} instead of {expected:?} at {x},{y}");
}

#[test]
fn every_picture_can_be_shown_in_any_order() {
    let folder = folder("order");
    let footage = record(&folder, 1, &[(0, RED), (1, GREEN), (5, BLUE), (6, BLACK)]);
    let player = FootagePlayer::new(SPEC.width, SPEC.height);
    for (frame, color) in [(6, BLACK), (5, BLUE), (3, GREEN), (0, RED), (900, BLACK)] {
        player.show(vec![Some(footage.clone())], frame);
        let picture = shown(&player).unwrap();
        assert_eq!((picture.width, picture.height), (SPEC.width, SPEC.height));
        assert_color(&picture, (80, 45), color);
    }
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn up_to_four_cameras_share_the_picture() {
    let folder = folder("angles");
    let cameras: Vec<_> = (1..)
        .zip([RED, GREEN, BLUE])
        .map(|(camera, color)| Some(record(&folder, camera, &[(0, color)])))
        .collect();
    let player = FootagePlayer::new(SPEC.width, SPEC.height);

    let mut four = cameras.clone();
    four.push(None);
    player.show(four, 0);
    let picture = shown(&player).unwrap();
    for (at, color) in [
        ((40, 22), RED),
        ((120, 22), GREEN),
        ((40, 67), BLUE),
        ((120, 67), BLACK),
    ] {
        assert_color(&picture, at, color);
    }

    player.show(cameras[..2].to_vec(), 0);
    let picture = shown(&player).unwrap();
    for (at, color) in [
        ((40, 45), RED),
        ((120, 45), GREEN),
        ((80, 5), BLACK),
        ((80, 85), BLACK),
    ] {
        assert_color(&picture, at, color);
    }
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn earlier_footage_is_never_replaced() {
    let folder = folder("again");
    record(&folder, 1, &[(0, RED)]);
    let before = std::fs::read(folder.join("camera-1.mjpeg")).unwrap();
    assert!(FootageRecorder::create(&folder, 1, SPEC).is_err());
    assert_eq!(
        std::fs::read(folder.join("camera-1.mjpeg")).unwrap(),
        before
    );
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn unreadable_footage_says_why() {
    let folder = folder("lost");
    let footage = record(&folder, 1, &[(0, RED)]);
    std::fs::remove_dir_all(&folder).unwrap();
    let player = FootagePlayer::new(SPEC.width, SPEC.height);
    player.show(vec![Some(footage)], 0);
    assert!(shown(&player).unwrap_err().contains("camera-1.mjpeg"));
}
