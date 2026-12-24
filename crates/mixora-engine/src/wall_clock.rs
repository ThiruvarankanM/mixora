use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::thread;
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDateTime, Timelike};
use mixora_core::{Action, Event, TimeOfDay};

/// The local time, kept by a thread because looking it up can read the time zone from disk.
#[derive(Debug)]
pub(crate) struct WallClock(Arc<AtomicI64>);

impl WallClock {
    pub(crate) fn new() -> Self {
        let seconds = Arc::new(AtomicI64::new(local_seconds(&Local::now())));
        let clock = Arc::downgrade(&seconds);
        thread::Builder::new()
            .name("mixora-clock".into())
            .spawn(move || {
                while let Some(clock) = clock.upgrade() {
                    let now = Local::now();
                    clock.store(local_seconds(&now), Ordering::Relaxed);
                    drop(clock);
                    let into_second = now.nanosecond() % 1_000_000_000;
                    thread::sleep(Duration::from_nanos((1_000_000_000 - into_second).into()));
                }
            })
            .expect("spawning the clock thread");
        Self(seconds)
    }

    pub(crate) fn now(&self) -> NaiveDateTime {
        DateTime::from_timestamp(self.0.load(Ordering::Relaxed), 0)
            .unwrap_or_default()
            .naive_utc()
    }
}

/// What a clock on the wall shows, counted in seconds since 1970.
fn local_seconds(now: &DateTime<Local>) -> i64 {
    now.naive_local().and_utc().timestamp()
}

pub(crate) fn time_of_day(now: NaiveDateTime) -> TimeOfDay {
    TimeOfDay {
        hour: now.hour(),
        minute: now.minute(),
        second: now.second(),
    }
}

pub(crate) fn minute_started(now: NaiveDateTime) -> Event {
    Event::MinuteStarted {
        time: time_of_day(now).to_string(),
        date: now.format("%Y-%m-%d").to_string(),
        weekday: now.format("%A").to_string().to_lowercase(),
    }
}

/// Puts the date and time in the file names of a trigger, so each run makes a new file.
pub(crate) fn dated(mut action: Action, now: NaiveDateTime) -> Action {
    if let Action::StartRecording { path, .. }
    | Action::StartInputRecording { path, .. }
    | Action::Snapshot { path }
    | Action::SaveClip { path, .. }
    | Action::ExportReplayEvents { path, .. } = &mut action
        && let Some(name) = path.file_name().and_then(|name| name.to_str())
    {
        let name = name
            .replace("{date}", &now.format("%Y-%m-%d").to_string())
            .replace("{time}", &now.format("%H-%M-%S").to_string());
        path.set_file_name(name);
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_day_and_dates_file_names() {
        let now = DateTime::from_timestamp(1_798_745_405, 0)
            .unwrap()
            .naive_utc();
        assert_eq!(
            minute_started(now),
            Event::MinuteStarted {
                time: "19:30".into(),
                date: "2026-12-31".into(),
                weekday: "thursday".into(),
            }
        );
        let snapshot = |path: &str| Action::Snapshot { path: path.into() };
        assert_eq!(
            dated(snapshot("/{date}/Show {date} {time}.png"), now),
            snapshot("/{date}/Show 2026-12-31 19-30-05.png")
        );
        assert_eq!(dated(Action::Cut, now), Action::Cut);
    }
}
