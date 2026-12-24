use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mixora_core::Event;
use mixora_render::{PendingFrame, ProgramFrame, RenderError, Renderer};

// Each one holds a full frame until its file is written.
const MAX_WRITING: usize = 8;

/// Program stills on their way to disk. Nothing here makes a frame wait.
#[derive(Debug, Default)]
pub(crate) struct Snapshots {
    requested: Vec<PathBuf>,
    refused: Vec<Event>,
    writing: Vec<(Vec<PathBuf>, JoinHandle<Vec<Event>>)>,
}

impl Snapshots {
    pub fn request(&mut self, path: PathBuf) {
        if !self.requested.contains(&path) {
            self.requested.push(path);
        }
    }

    /// Saves the frame just rendered for every snapshot asked for since the last one.
    pub fn capture(&mut self, renderer: &Renderer) {
        if self.requested.is_empty() {
            return;
        }
        let paths = std::mem::take(&mut self.requested);
        if self.writing.len() == MAX_WRITING {
            self.refused
                .extend(failed(paths, "too many snapshots are still being saved"));
            return;
        }
        let size = renderer.size();
        let frame = renderer.capture_program();
        let work = paths.clone();
        let worker = std::thread::Builder::new()
            .name("mixora-snapshot".into())
            .spawn(move || save(work, frame, size));
        match worker {
            Ok(worker) => self.writing.push((paths, worker)),
            Err(e) => self.refused.extend(failed(paths, &e.to_string())),
        }
    }

    /// What became of earlier snapshots. `wait` stays until every one is written.
    pub fn finished(&mut self, wait: bool) -> Vec<Event> {
        let mut events = std::mem::take(&mut self.refused);
        for (paths, worker) in self
            .writing
            .extract_if(.., |(_, worker)| wait || worker.is_finished())
        {
            events.extend(
                worker
                    .join()
                    .unwrap_or_else(|_| failed(paths, "the snapshot worker panicked")),
            );
        }
        events
    }
}

fn failed(paths: Vec<PathBuf>, error: &str) -> Vec<Event> {
    paths
        .into_iter()
        .map(|path| Event::SnapshotFailed {
            path,
            error: error.to_owned(),
        })
        .collect()
}

/// Waits for a frame by polling, because waiting on the GPU could block the render thread.
pub(crate) fn finish(mut frame: PendingFrame) -> Result<ProgramFrame, RenderError> {
    let asked = Instant::now();
    while !frame.is_ready() && asked.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(1));
    }
    frame.resolve()
}

fn save(paths: Vec<PathBuf>, frame: PendingFrame, (width, height): (u32, u32)) -> Vec<Event> {
    let pixels = match finish(frame) {
        Ok(pixels) => pixels,
        Err(e) => return failed(paths, &e.to_string()),
    };
    paths
        .into_iter()
        .map(
            |path| match mixora_media::save_image(&path, width, height, pixels.as_ref()) {
                Ok(()) => Event::SnapshotSaved { path },
                Err(e) => Event::SnapshotFailed {
                    path,
                    error: e.to_string(),
                },
            },
        )
        .collect()
}
