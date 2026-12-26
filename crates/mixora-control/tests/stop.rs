//! A server that is asked to stop finishes what it was doing.
#![cfg(all(unix, feature = "gstreamer"))]

mod common;

use std::process::Stdio;
use std::time::Duration;

use common::request;
use mixora_core::{FrameRate, Show, VideoFormat};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

#[tokio::test]
async fn a_normal_stop_signal_finishes_the_recording() {
    let folder = std::env::temp_dir().join(format!("mixora-stop-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let small = VideoFormat {
        width: 320,
        height: 180,
        frame_rate: FrameRate::FPS_30,
    };
    let show = folder.join("show.json");
    mixora_control::file::write(&show, &Show::new(small).unwrap()).unwrap();
    let mut server = Command::new(env!("CARGO_BIN_EXE_mixora-server"))
        .args(["--listen", "127.0.0.1:0", "--show"])
        .arg(&show)
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let address = loop {
        let Some(line) = lines.next_line().await.unwrap() else {
            assert!(std::env::var_os("CI").is_none(), "the server did not start");
            eprintln!("skipping: the server did not start");
            return;
        };
        if let Some(rest) = line.strip_prefix("Mixora API on ws://") {
            break rest.trim_end_matches("/api/v1/ws").parse().unwrap();
        }
    };

    let take = folder.join("take.mp4");
    let action = serde_json::json!({"action": "start_recording", "path": take}).to_string();
    let json = "Content-Type: application/json\r\n";
    let (status, _, body) = request(address, "POST /api/v1/actions", json, &action).await;
    assert_eq!(status, 200, "{body}");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!is_finished(&take), "the end is only written by stopping");

    let pid = server.id().unwrap().to_string();
    let asked = Command::new("kill").args(["-TERM", &pid]).status().await;
    assert!(asked.unwrap().success());
    let ended = tokio::time::timeout(Duration::from_secs(30), server.wait()).await;
    assert!(ended.expect("the server goes on").unwrap().success());
    assert!(is_finished(&take), "the recording was cut off");
    std::fs::remove_dir_all(folder).unwrap();
}

/// An MP4 file can be played once its index has been written.
fn is_finished(path: &std::path::Path) -> bool {
    let bytes = std::fs::read(path).unwrap_or_default();
    bytes.windows(4).any(|word| word == b"moov")
}
