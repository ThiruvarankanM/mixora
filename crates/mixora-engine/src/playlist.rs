use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use mixora_core::{InputId, InputSource, Playlist};
use mixora_media::VideoPlayer;

use crate::Engine;
use crate::loader::Request;

const PICTURES: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

#[derive(Debug, Default)]
pub(crate) struct Playlists {
    // Files still being opened. Only the newest one is wanted.
    opening: HashMap<InputId, u32>,
    // Frames until a picture's time is up.
    pictures: HashMap<InputId, u32>,
    // Files that failed in a row.
    broken: HashMap<InputId, usize>,
}

impl Playlists {
    pub(crate) fn remove(&mut self, id: InputId) {
        self.opening.remove(&id);
        self.pictures.remove(&id);
        self.broken.remove(&id);
    }

    pub(crate) fn forgive(&mut self, id: InputId) {
        self.broken.remove(&id);
    }

    /// Counts a file that finished opening. False if another one was asked for since.
    pub(crate) fn opened(&mut self, id: InputId) -> bool {
        let Some(left) = self.opening.get_mut(&id) else {
            return true;
        };
        *left -= 1;
        let newest = *left == 0;
        if newest {
            self.opening.remove(&id);
        }
        newest
    }
}

fn is_picture(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| PICTURES.iter().any(|p| ext.eq_ignore_ascii_case(p)))
}

impl Engine {
    fn playlist(&self, id: InputId) -> Option<(&Playlist, bool)> {
        match &self.show.input(id)?.source {
            InputSource::Playlist { playlist, playback } => Some((playlist, playback.playing)),
            _ => None,
        }
    }

    pub(crate) fn is_playlist(&self, id: InputId) -> bool {
        self.playlist(id).is_some()
    }

    pub(crate) fn open_item(&mut self, id: InputId) -> Option<Request> {
        let path = self.playlist(id)?.0.current()?.clone();
        *self.playlists.opening.entry(id).or_default() += 1;
        Some(if is_picture(&path) {
            Request::Image(path)
        } else {
            Request::Video(path, self.strip(id))
        })
    }

    pub(crate) fn change_item(&mut self, id: InputId) {
        self.pending_seek.remove(&id);
        self.playlists.pictures.remove(&id);
        self.release_source(id);
        self.load_media(id);
    }

    /// Gives a picture its full time from now.
    pub(crate) fn time_picture(&mut self, id: InputId) {
        if let Some((playlist, _)) = self.playlist(id) {
            let rate = self.show.format().frame_rate;
            let frames = rate.frames_for_millis(playlist.still_ms);
            self.playlists.pictures.insert(id, frames);
        }
    }

    pub(crate) fn restart_picture(&mut self, id: InputId) {
        if self.playlists.pictures.contains_key(&id) {
            self.time_picture(id);
        }
    }

    /// Replaces the last file's picture at once, also when a sound file has none.
    pub(crate) fn show_first_frame(&mut self, id: InputId, player: &VideoPlayer) {
        let shown = player.with_latest_frame(Instant::now(), |width, height, rgba| {
            self.renderer.set_frame(id, width, height, rgba)
        });
        if !matches!(shown, Some(Ok(()))) {
            self.renderer.remove_frame(id);
        }
    }

    pub(crate) fn count_pictures(&mut self) {
        for (id, frames) in &mut self.playlists.pictures {
            if let Some(InputSource::Playlist { playback, .. }) =
                self.show.input(*id).map(|input| &input.source)
                && playback.playing
            {
                *frames = frames.saturating_sub(1);
            }
        }
    }

    /// Moves lists on whose file has ended, or cannot be played.
    pub(crate) fn advance_playlists(&mut self) {
        let mut due = Vec::new();
        for input in self.show.inputs() {
            let id = input.id;
            let Some((playlist, true)) = self.playlist(id) else {
                continue;
            };
            let files = playlist.files.len();
            if self.playlists.opening.contains_key(&id) {
                continue;
            }
            if self.load_errors.contains_key(&id) {
                let broken = self.playlists.broken.entry(id).or_default();
                if *broken < files {
                    *broken += 1;
                    due.push(id);
                }
            } else if self.playlists.pictures.get(&id) == Some(&0)
                || self.players.get(&id).is_some_and(VideoPlayer::finished)
            {
                self.playlists.broken.remove(&id);
                due.push(id);
            }
        }
        for id in due {
            if let Ok(events) = self.show.finish_item(id) {
                self.react(&events);
            }
        }
    }
}
