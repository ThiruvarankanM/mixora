#![cfg(feature = "gstreamer")]
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};
#[test]
fn close_storm() {
    let path = PathBuf::from(std::env::var("CLIP").unwrap());
    let end = Instant::now() + Duration::from_secs(40);
    let n = std::sync::atomic::AtomicUsize::new(0);
    thread::scope(|s| {
        for t in 0..std::env::var("N").unwrap().parse::<u64>().unwrap() {
            let (path, n) = (&path, &n);
            s.spawn(move || {
                let mut i = t;
                while Instant::now() < end {
                    let p = mixora_media::VideoPlayer::open(path, None).unwrap();
                    i = i
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    if i >> 63 == 0 {
                        while p.take_frame().is_none() && p.error().is_none() {
                            thread::yield_now();
                        }
                    }
                    if i >> 62 & 1 == 0 {
                        p.seek(Duration::ZERO);
                    }
                    let (tx, rx) = std::sync::mpsc::channel();
                    thread::spawn(move || {
                        drop(p);
                        let _ = tx.send(());
                    });
                    let done = n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if rx.recv_timeout(Duration::from_secs(5)).is_err() {
                        eprintln!("stuck at {done}");
                    }
                }
            });
        }
    });
    eprintln!("closed {}", n.into_inner());
}
