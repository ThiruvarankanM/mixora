use std::path::{Path, PathBuf};

use eframe::egui;
use mixora_core::{Action, InputId, InputSource, Playback, Playlist};

use crate::app::{AUDIO, IMAGES, VIDEOS};

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn pick() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .add_filter("Media", &[VIDEOS, AUDIO, IMAGES].concat())
        .pick_files()
        .unwrap_or_default()
}

/// Asks for the files of a new playlist.
pub fn new() -> Option<(String, InputSource)> {
    let files = pick();
    (!files.is_empty()).then(|| {
        let source = InputSource::Playlist {
            playlist: Playlist::new(files),
            playback: Playback::default(),
        };
        ("Playlist".to_owned(), source)
    })
}

/// Shows which file is on and moves to another one.
pub fn items(ui: &mut egui::Ui, input: InputId, playlist: &Playlist) -> Option<Action> {
    let mut action = None;
    ui.horizontal(|ui| {
        if ui
            .small_button("⏪")
            .on_hover_text("Previous file")
            .clicked()
        {
            action = Some(Action::PreviousItem { input });
        }
        let label = format!("{} / {}", playlist.item, playlist.files.len());
        let menu = ui.menu_button(label, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (item, file) in (1..).zip(&playlist.files) {
                    let label = format!("{item}  {}", file_name(file));
                    if ui.selectable_label(item == playlist.item, label).clicked() {
                        action = Some(Action::SetItem { input, item });
                        ui.close();
                    }
                }
            });
        });
        if let Some(file) = playlist.current() {
            menu.response.on_hover_text(file_name(file));
        }
        if ui.small_button("⏩").on_hover_text("Next file").clicked() {
            action = Some(Action::NextItem { input });
        }
    });
    action
}

/// Shows which page of a PDF is on and turns to another one.
pub fn pages(ui: &mut egui::Ui, input: InputId, page: usize, pages: usize) -> Option<Action> {
    let mut action = None;
    ui.horizontal(|ui| {
        let previous = ui.add_enabled(page > 1, egui::Button::new("⏪").small());
        if previous.on_hover_text("Previous page").clicked() {
            action = Some(Action::PreviousItem { input });
        }
        let mut item = page;
        let field = egui::DragValue::new(&mut item)
            .range(1..=pages.max(1))
            .update_while_editing(false)
            .suffix(format!(" / {pages}"));
        let field = ui.add_enabled(pages > 1, field);
        if field.on_hover_text("Page").changed() {
            action = Some(Action::SetItem { input, item });
        }
        let next = ui.add_enabled(page < pages, egui::Button::new("⏩").small());
        if next.on_hover_text("Next page").clicked() {
            action = Some(Action::NextItem { input });
        }
    });
    action
}

enum Change {
    Up(usize),
    Down(usize),
    Remove(usize),
}

pub fn controls(ui: &mut egui::Ui, playlist: &mut Playlist) {
    let files = &mut playlist.files;
    let mut change = None;
    ui.label("Files");
    egui::ScrollArea::vertical()
        .id_salt("playlist-files")
        .max_height(200.0)
        .show(ui, |ui| {
            egui::Grid::new("playlist-files").show(ui, |ui| {
                for (index, file) in files.iter().enumerate() {
                    ui.label(format!("{}", index + 1));
                    let up = egui::Button::new("⬆");
                    if ui.add_enabled(index > 0, up).clicked() {
                        change = Some(Change::Up(index));
                    }
                    let down = egui::Button::new("⬇");
                    if ui.add_enabled(index + 1 < files.len(), down).clicked() {
                        change = Some(Change::Down(index));
                    }
                    let remove = egui::Button::new("✖");
                    if ui.add_enabled(files.len() > 1, remove).clicked() {
                        change = Some(Change::Remove(index));
                    }
                    ui.label(file_name(file))
                        .on_hover_text(file.display().to_string());
                    ui.end_row();
                }
            });
        });
    match change {
        Some(Change::Up(index)) => files.swap(index, index - 1),
        Some(Change::Down(index)) => files.swap(index, index + 1),
        Some(Change::Remove(index)) => {
            files.remove(index);
        }
        None => {}
    }
    if ui.button("Add files…").clicked() {
        files.extend(pick());
        files.truncate(Playlist::MAX_FILES);
    }
    ui.checkbox(&mut playlist.shuffle, "Shuffle");
    let mut seconds = f64::from(playlist.still_ms) / 1000.0;
    let range =
        f64::from(Playlist::MIN_STILL_MS) / 1000.0..=f64::from(Playlist::MAX_STILL_MS) / 1000.0;
    let field = egui::DragValue::new(&mut seconds)
        .range(range)
        .speed(0.1)
        .prefix("Pictures stay ")
        .suffix(" s");
    if ui.add(field).changed() {
        let time = std::time::Duration::from_secs_f64(seconds);
        playlist.still_ms = u32::try_from(time.as_millis()).unwrap_or(Playlist::MAX_STILL_MS);
    }
}

/// Leaves out which file is on, as that changes while the editor is open.
pub fn edit(input: InputId, original: &InputSource, draft: &InputSource) -> Option<Action> {
    let (InputSource::Playlist { playlist: old, .. }, InputSource::Playlist { playlist: new, .. }) =
        (original, draft)
    else {
        return None;
    };
    let changed =
        (&old.files, old.shuffle, old.still_ms) != (&new.files, new.shuffle, new.still_ms);
    changed.then(|| Action::SetPlaylist {
        input,
        files: new.files.clone(),
        shuffle: new.shuffle,
        still_ms: new.still_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(playlist: Playlist) -> InputSource {
        InputSource::Playlist {
            playlist,
            playback: Playback::default(),
        }
    }

    #[test]
    fn only_what_the_editor_changes_is_sent() {
        let old = Playlist::new(vec!["a.mp4".into(), "b.png".into()]);
        let mut new = old.clone();
        new.item = 2;
        let edited = |new: &Playlist| edit(InputId(1), &source(old.clone()), &source(new.clone()));
        assert_eq!(edited(&new), None);
        new.shuffle = true;
        assert_eq!(
            edited(&new),
            Some(Action::SetPlaylist {
                input: InputId(1),
                files: new.files.clone(),
                shuffle: true,
                still_ms: Playlist::STILL_MS,
            })
        );
    }
}
