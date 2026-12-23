use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

use chrono::{Local, Timelike};
use mixora_core::TimeOfDay;

/// The local time, kept by a thread because looking it up can read the time zone from disk.
#[derive(Debug)]
pub(crate) struct WallClock(Arc<AtomicU32>);

impl WallClock {
    pub(crate) fn new() -> Self {
        let seconds = Arc::new(AtomicU32::new(Local::now().num_seconds_from_midnight()));
        let clock = Arc::downgrade(&seconds);
        thread::Builder::new()
            .name("mixora-clock".into())
            .spawn(move || {
                while let Some(clock) = clock.upgrade() {
                    let now = Local::now();
                    clock.store(now.num_seconds_from_midnight(), Ordering::Relaxed);
                    drop(clock);
                    let into_second = now.nanosecond() % 1_000_000_000;
                    thread::sleep(Duration::from_nanos((1_000_000_000 - into_second).into()));
                }
            })
            .expect("spawning the clock thread");
        Self(seconds)
    }

    pub(crate) fn now(&self) -> TimeOfDay {
        let seconds = self.0.load(Ordering::Relaxed);
        TimeOfDay {
            hour: seconds / 3600,
            minute: seconds / 60 % 60,
            second: seconds % 60,
        }
    }
}
