use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use eframe::egui;
use mixora_core::{Action, Event, Show};
use mixora_engine::{ControlError, Controller, FrameStats, Meters};

/// How often the worker checks for events while idle.
const POLL: Duration = Duration::from_millis(10);
/// How often render health is refreshed.
const HEALTH_EVERY: Duration = Duration::from_millis(500);
/// How often audio meters are refreshed.
const METERS_EVERY: Duration = Duration::from_millis(50);

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub show: Show,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// Media files that were not there at the last look.
    pub missing: Vec<PathBuf>,
    pub health: Health,
    pub diagnostics: mixora_engine::Diagnostics,
    pub meters: Meters,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Health {
    /// Mean render time over the last refresh interval.
    pub render: Duration,
    pub render_max: Duration,
    pub dropped: u64,
}

impl Health {
    fn between(before: FrameStats, now: FrameStats) -> Self {
        let frames =
            u32::try_from(now.rendered.saturating_sub(before.rendered)).unwrap_or(u32::MAX);
        let render = now
            .render_total
            .saturating_sub(before.render_total)
            .checked_div(frames)
            .unwrap_or_default();
        Self {
            render,
            render_max: now.render_max,
            dropped: now.dropped,
        }
    }
}

/// Talks to the engine from a worker thread so the UI never waits on a frame.
#[derive(Debug)]
pub struct Link {
    actions: Sender<Action>,
    state: Arc<Mutex<Snapshot>>,
}

impl Link {
    pub fn start(controller: Controller, ctx: egui::Context) -> Result<Self, ControlError> {
        let events = controller.subscribe()?;
        let state = Arc::new(Mutex::new(Snapshot {
            show: controller.show()?,
            error: None,
            notice: None,
            missing: Vec::new(),
            health: Health::default(),
            diagnostics: controller.diagnostics()?,
            meters: Meters::default(),
        }));
        let mut baseline = controller.stats()?;
        let mut checked = Instant::now();
        let mut metered = Instant::now();
        let (actions, inbox) = mpsc::channel::<Action>();
        let _ = actions.send(Action::FindFiles { folder: None });
        let shared = Arc::clone(&state);
        thread::Builder::new()
            .name("mixora-ui-link".into())
            .spawn(move || {
                loop {
                    let mut changed = false;
                    let mut error = None;
                    let first = match inbox.recv_timeout(POLL) {
                        Ok(action) => Some(action),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    };
                    for action in first.into_iter().chain(inbox.try_iter()) {
                        match controller.apply(action) {
                            Ok(_) => {}
                            Err(ControlError::Stopped) => return,
                            Err(e) => error = Some(e.to_string()),
                        }
                        changed = true;
                    }
                    for event in events.try_iter() {
                        changed = true;
                        if let Event::FilesSearched { missing, .. } = &event {
                            lock(&shared).missing.clone_from(missing);
                        }
                        if let Some(notice) = news(&event) {
                            lock(&shared).notice = Some(notice);
                        }
                        if let Some(failure) = output_failure(event) {
                            error = Some(failure);
                        }
                    }
                    if checked.elapsed() >= HEALTH_EVERY {
                        let Ok(now) = controller.stats() else { return };
                        let Ok(diagnostics) = controller.diagnostics() else {
                            return;
                        };
                        let mut snapshot = lock(&shared);
                        snapshot.health = Health::between(baseline, now);
                        snapshot.diagnostics = diagnostics;
                        (baseline, checked) = (now, Instant::now());
                    }
                    if metered.elapsed() >= METERS_EVERY {
                        let Ok(meters) = controller.meters() else {
                            return;
                        };
                        let mut snapshot = lock(&shared);
                        if snapshot.meters != meters {
                            snapshot.meters = meters;
                            ctx.request_repaint();
                        }
                        metered = Instant::now();
                    }
                    let running = is_moving(&lock(&shared).show);
                    if !changed && !running {
                        continue;
                    }
                    let Ok(show) = controller.show() else { return };
                    let mut snapshot = lock(&shared);
                    snapshot.show = show;
                    if error.is_some() {
                        snapshot.error = error;
                    }
                    drop(snapshot);
                    ctx.request_repaint();
                }
            })
            .expect("spawning the UI link thread");
        Ok(Self { actions, state })
    }

    pub fn send(&self, action: Action) {
        let _ = self.actions.send(action);
    }

    pub fn snapshot(&self) -> Snapshot {
        lock(&self.state).clone()
    }

    pub fn clear_notice(&self) {
        lock(&self.state).notice = None;
    }

    pub fn clear_error(&self) {
        lock(&self.state).error = None;
    }
}

fn is_moving(show: &Show) -> bool {
    let mut mixes = show.inputs().iter().filter_map(|i| i.source.mix());
    show.transition().is_some() || mixes.any(|mix| mix.transition.is_some())
}

fn news(event: &Event) -> Option<String> {
    match event {
        Event::BundleSaved { folder, missing } => {
            let folder = folder.display();
            Some(if missing.is_empty() {
                format!("Saved the show and its files in {folder}")
            } else {
                let count = missing.len();
                format!("Saved the show in {folder}, without {count} missing files")
            })
        }
        Event::TitleSaved { path, missing, .. } => {
            let path = path.display();
            Some(if missing.is_empty() {
                format!("Saved {path}")
            } else {
                let count = missing.len();
                format!("Saved {path}, without {count} missing pictures")
            })
        }
        Event::ReplayExported { path } => Some(format!("Exported {}", path.display())),
        Event::FilesSearched { found: 1.., .. } => Some("Found missing files".into()),
        _ => None,
    }
}

fn output_failure(event: Event) -> Option<String> {
    match event {
        Event::RecordingStopped { error: Some(e), .. } => Some(format!("Recording stopped: {e}")),
        Event::InputRecordingStopped {
            input,
            error: Some(e),
            ..
        } => Some(format!("Recording {input} stopped: {e}")),
        Event::RecordingFinalized { result } => result.error.map(|error| {
            format!(
                "Failed saving #{} · {}: {error}",
                result.recording_id,
                result.path.display()
            )
        }),
        Event::SnapshotFailed { error, .. } => Some(format!("Snapshot failed: {error}")),
        Event::TitleFileFailed { error, .. } => Some(format!("Title file: {error}")),
        Event::BundleFailed { error, .. } => Some(format!("Bundle failed: {error}")),
        Event::FilesSearched { error: Some(e), .. } => {
            Some(format!("Could not use the files found: {e}"))
        }
        Event::ClipFailed { error, .. } => Some(format!("Clip failed: {error}")),
        Event::InstantReplayStopped { error: Some(e) } => {
            Some(format!("Instant replay stopped: {e}"))
        }
        Event::ReplayExportStopped { error: Some(e), .. } => Some(format!("Export failed: {e}")),
        Event::ReplayCameraFailed { camera, error } => Some(format!(
            "Replay camera {camera} is no longer recorded: {error}"
        )),
        Event::ReplayChanged { error: Some(e), .. } => Some(format!("Replay stopped: {e}")),
        Event::StreamingStopped { error: Some(e) } => Some(format!("Stream stopped: {e}")),
        Event::OmtOutputChanged { error: Some(e), .. } => {
            Some(format!("An OMT output stopped: {e}"))
        }
        Event::StreamDestinationLost { destination, error } => Some(format!(
            "Destination {} disconnected: {error}",
            destination + 1
        )),
        Event::BackupTookOver { input, backup } => {
            Some(format!("{input} failed; its backup {backup} is on air"))
        }
        Event::CustomTransitionFailed { slot, error } => Some(format!(
            "Custom transition {slot} does not work, so it fades: {error}"
        )),
        Event::EffectFailed { input, error } => Some(format!(
            "The effect of {input} does not work, so it is left out: {error}"
        )),
        Event::PtzFailed { input, error } => Some(format!("{input}: {error}")),
        Event::TriggerFailed { name, error } => Some(format!("Trigger {name} failed: {error}")),
        Event::ScriptStopped {
            name,
            error: Some(e),
        } => Some(format!("Script {name} failed: {e}")),
        _ => None,
    }
}

fn lock(state: &Mutex<Snapshot>) -> std::sync::MutexGuard<'_, Snapshot> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_averages_the_latest_interval() {
        let before = FrameStats {
            rendered: 10,
            dropped: 1,
            render_total: Duration::from_millis(100),
            render_max: Duration::from_millis(20),
            ..FrameStats::default()
        };
        let now = FrameStats {
            rendered: 14,
            dropped: 2,
            render_total: Duration::from_millis(108),
            render_max: Duration::from_millis(20),
            ..FrameStats::default()
        };
        let health = Health::between(before, now);
        assert_eq!(health.render, Duration::from_millis(2));
        assert_eq!(health.dropped, 2);
        assert_eq!(Health::between(now, now).render, Duration::ZERO);
    }
}
