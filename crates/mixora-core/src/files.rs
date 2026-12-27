use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use crate::{Action, ActionError, DataSource, Event, InputSource, Show, Title, TitleItem};

/// Called with every path; what it leaves behind is kept.
type Change<'a> = &'a mut dyn FnMut(&mut PathBuf);

fn in_text(text: &mut String, change: Change) {
    if text.contains("://") || text.starts_with("data:") {
        return;
    }
    let before = PathBuf::from(&*text);
    let mut path = before.clone();
    change(&mut path);
    if path != before {
        *text = path.to_string_lossy().into_owned();
    }
}

fn in_data(source: &mut DataSource, change: Change) {
    if !source.is_chat() {
        in_text(&mut source.from, change);
    }
}

fn in_title(title: &mut Title, change: Change) {
    for item in &mut title.items {
        if let TitleItem::Image { path, .. } = item {
            change(path);
        }
    }
}

fn in_source(source: &mut InputSource, change: Change) {
    match source {
        InputSource::Image { path }
        | InputSource::Pdf { path, .. }
        | InputSource::Video { path, .. }
        | InputSource::ImageSequence { path, .. }
        | InputSource::Audio { path, .. } => change(path),
        InputSource::Playlist { playlist, .. } => playlist.files.iter_mut().for_each(change),
        InputSource::Title { title } => in_title(title, change),
        InputSource::Graphic { graphic } => in_text(&mut graphic.page, change),
        InputSource::Color { .. }
        | InputSource::TestPattern { .. }
        | InputSource::Browser { .. }
        | InputSource::Stream { .. }
        | InputSource::Camera { .. }
        | InputSource::Screen { .. }
        | InputSource::Window { .. }
        | InputSource::Guest { .. }
        | InputSource::Mix { .. }
        | InputSource::VirtualSet { .. }
        | InputSource::Replay { .. }
        | InputSource::AudioDevice { .. } => {}
    }
}

fn in_action(action: &mut Action, change: Change) {
    match action {
        Action::AddInput { source, .. } | Action::SetSource { source, .. } => {
            in_source(source, change);
        }
        Action::SetTitle { title, .. } => in_title(title, change),
        Action::SetGraphic { graphic, .. } => in_text(&mut graphic.page, change),
        Action::SetPlaylist { files, .. } => files.iter_mut().for_each(change),
        Action::SetDataSource { source } => in_data(source, change),
        Action::SetTrigger { trigger } => {
            for step in &mut trigger.actions {
                in_action(&mut step.action, change);
            }
        }
        Action::SetRundown { items } => {
            for item in items {
                for action in &mut item.actions {
                    in_action(action, change);
                }
            }
        }
        _ => {}
    }
}

impl Action {
    /// Calls `change` with the path of every media file the action adds to the show.
    pub fn each_file(&mut self, change: &mut dyn FnMut(&mut PathBuf)) {
        in_action(self, change);
    }
}

/// Whether a path is whole. Also true for one of another system, such as `C:\clips` on a Mac.
pub fn is_fixed(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let drive = text.as_bytes().get(1) == Some(&b':');
    path.has_root() || drive || text.starts_with('\\')
}

/// The last part of a path that may come from another system.
pub fn file_name(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.rsplit(['/', '\\']).next().unwrap_or("").to_owned()
}

impl Show {
    fn each_file(&mut self, change: Change) {
        for input in &mut self.inputs {
            in_source(&mut input.source, change);
        }
        for data in &mut self.data {
            in_data(&mut data.source, change);
        }
        for trigger in &mut self.triggers {
            for step in &mut trigger.actions {
                in_action(&mut step.action, change);
            }
        }
        for item in &mut self.rundown.items {
            for action in &mut item.actions {
                in_action(action, change);
            }
        }
    }

    /// Every media file the show uses, once. One may hold a data field, such as `logos/{Team}.png`.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        self.clone().each_file(&mut |path| {
            if !path.as_os_str().is_empty() && !files.contains(path) {
                files.push(path.clone());
            }
        });
        files
    }

    /// Looks for files that are named without a folder in `folder`, where the show file is.
    pub fn use_folder(&mut self, folder: &Path) {
        self.each_file(&mut |path| {
            let field = path.to_string_lossy().starts_with('{');
            if !path.as_os_str().is_empty() && !field && !is_fixed(path) {
                *path = folder.join(&*path);
            }
        });
    }

    /// The show for a file in `folder`. Media in there is named from it, so both can move together.
    #[must_use]
    pub fn for_folder(&self, folder: &Path) -> Self {
        let mut show = self.clone();
        show.each_file(&mut |path| {
            let Ok(inside) = path.strip_prefix(folder) else {
                return;
            };
            let parts = inside.components().map(|part| match part {
                Component::Normal(name) => name.to_str(),
                _ => None,
            });
            // Slashes work on every system.
            if let Some(parts) = parts.collect::<Option<Vec<_>>>().filter(|p| !p.is_empty()) {
                *path = parts.join("/").into();
            }
        });
        show
    }

    fn replace(&mut self, files: &BTreeMap<PathBuf, PathBuf>) -> usize {
        let mut count = 0;
        self.each_file(&mut |path| {
            if let Some(to) = files.get(path).filter(|to| *to != path) {
                path.clone_from(to);
                count += 1;
            }
        });
        count
    }

    /// The show with other files in place of the ones named.
    #[must_use]
    pub fn with_files(&self, files: &BTreeMap<PathBuf, PathBuf>) -> Self {
        let mut show = self.clone();
        show.replace(files);
        show
    }

    pub(crate) fn relink(
        &mut self,
        files: &BTreeMap<PathBuf, PathBuf>,
    ) -> Result<Vec<Event>, ActionError> {
        if files.values().any(|to| to.as_os_str().is_empty()) {
            return Err(ActionError::InvalidFile);
        }
        let mut next = self.clone();
        let count = next.replace(files);
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut events = vec![Event::FilesRelinked { files: count }];
        for (old, new) in self.inputs.iter().zip(&next.inputs) {
            if old.source != new.source {
                if self.cover_input() == Some(old.id) {
                    return Err(ActionError::InputInUse(old.id));
                }
                events.push(Event::SourceChanged { input: old.id });
            }
        }
        for (old, new) in self.data.iter().zip(&mut next.data) {
            if old.source != new.source {
                let source = std::mem::replace(&mut new.source, old.source.clone());
                new.set_source(source);
                let name = old.source.name.clone();
                events.push(Event::DataSourceSaved { name });
            }
        }
        *self = next;
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        DataSource, Graphic, InputId, Playback, Playlist, RundownItem, Trigger, VideoFormat,
    };

    fn video(path: &str) -> InputSource {
        InputSource::Video {
            path: path.into(),
            playback: Playback::default(),
        }
    }

    fn show(folder: &Path) -> Show {
        let at = |name: &str| folder.join(name);
        let text = |name: &str| at(name).to_string_lossy().into_owned();
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let title: Title = serde_json::from_value(serde_json::json!({ "items": [
            {"type": "image", "path": at("logo.png"), "x": 0, "y": 0, "width": 1, "height": 1},
            {"type": "image", "path": "{teams.Logo}", "x": 0, "y": 0, "width": 1, "height": 1},
        ] }))
        .unwrap();
        let sources = [
            video(&text("clips/opening.mp4")),
            InputSource::Title { title },
            InputSource::Graphic {
                graphic: Graphic {
                    page: text("name.html"),
                    ..Graphic::default()
                },
            },
            InputSource::Playlist {
                playlist: Playlist::new(vec![at("clips/opening.mp4"), at("b.wav")]),
                playback: Playback::default(),
            },
            InputSource::Browser {
                url: "https://example.com".into(),
            },
        ];
        for source in sources {
            let name = "Input".into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        for (name, from) in [("teams", text("teams.csv")), ("web", "https://a/b".into())] {
            let source = DataSource {
                name: name.into(),
                from,
                ..DataSource::default()
            };
            show.apply(Action::SetDataSource { source }).unwrap();
        }
        let action = |name: &str| Action::SetSource {
            input: InputId(1),
            source: video(&text(name)),
        };
        let trigger = Trigger {
            name: "Swap".into(),
            when: serde_json::Map::new(),
            cancel_when: serde_json::Map::new(),
            delay_ms: 0,
            only_if: Vec::new(),
            actions: vec![action("trigger.mp4").into()],
        };
        show.apply(Action::SetTrigger { trigger }).unwrap();
        let items = vec![RundownItem {
            name: "Part".into(),
            duration_ms: 0,
            auto_next: false,
            actions: vec![action("part.mp4")],
        }];
        show.apply(Action::SetRundown { items }).unwrap();
        show
    }

    fn home() -> PathBuf {
        std::env::temp_dir().join("My show")
    }

    #[test]
    fn every_file_is_found_once() {
        let files = show(&home()).files();
        let names: Vec<_> = files.iter().map(|file| file_name(file)).collect();
        let expected = "opening.mp4 logo.png {teams.Logo} name.html b.wav teams.csv \
                        trigger.mp4 part.mp4";
        assert_eq!(names.join(" "), expected);
    }

    #[test]
    fn a_show_and_its_media_can_move_together() {
        let saved = show(&home()).for_folder(&home());
        assert_eq!(saved.files()[0], Path::new("clips/opening.mp4"));
        assert!(!saved.to_show_file().contains("My show"));
        let mut opened = Show::from_show_file(&saved.to_show_file()).unwrap();
        let elsewhere = std::env::temp_dir().join("Elsewhere");
        opened.use_folder(&elsewhere);
        assert_eq!(opened.files(), show(&elsewhere).files());
    }

    #[test]
    fn files_outside_the_folder_and_of_other_systems_keep_their_place() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for path in [r"C:\clips\a.mp4", r"\\server\b.mp4", "/clips/c.mp4"] {
            let name = "Clip".into();
            let source = video(path);
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        let before = show.clone();
        assert_eq!(show.for_folder(&home()), before);
        show.use_folder(&home());
        assert_eq!(show, before);
        let names = show
            .files()
            .iter()
            .map(|f| file_name(f))
            .collect::<Vec<_>>();
        assert_eq!(names, ["a.mp4", "b.mp4", "c.mp4"]);
    }

    #[test]
    fn a_file_is_relinked_wherever_it_is_used() {
        let mut show = show(&home());
        let to = PathBuf::from("/new/opening.mp4");
        let files = BTreeMap::from([
            (home().join("clips/opening.mp4"), to.clone()),
            (home().join("teams.csv"), "/new/teams.csv".into()),
            (home().join("not used"), "/new/x".into()),
        ]);
        let events = show.apply(Action::RelinkFiles {
            files: files.clone(),
        });
        let expected = vec![
            Event::FilesRelinked { files: 3 },
            Event::SourceChanged { input: InputId(1) },
            Event::SourceChanged { input: InputId(4) },
            Event::DataSourceSaved {
                name: "teams".into(),
            },
        ];
        assert_eq!(events, Ok(expected));
        assert_eq!(show.files()[0], to);
        assert_eq!(show.apply(Action::RelinkFiles { files }), Ok(vec![]));
        let files = BTreeMap::from([(to, PathBuf::new())]);
        assert_eq!(
            show.apply(Action::RelinkFiles { files }),
            Err(ActionError::InvalidFile)
        );
    }
}
