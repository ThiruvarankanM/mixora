use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui;
use mixora_core::{
    Action, InputId, InputSource, InstantReplay, ReplayCamera, ReplayEvent, ReplayPlayer, Show,
};

const SPEEDS: [f32; 6] = [0.25, 0.5, 1.0, 2.0, -0.5, -1.0];
const LAST: [u32; 3] = [5, 10, 20];

/// The Instant replay window: records cameras, marks moments and plays them.
#[derive(Debug, Default)]
pub struct Panel {
    open: bool,
    pub(crate) folder: Option<PathBuf>,
    /// The chosen cameras, with a folder if one has its own.
    cameras: BTreeMap<InputId, Option<PathBuf>>,
    player: Option<InputId>,
    /// Only moments in this folder are listed.
    shown: Option<String>,
    search: String,
    draft: Option<Draft>,
}

#[derive(Debug)]
struct Draft {
    moment: ReplayEvent,
    tags: String,
}

fn clock(ms: u64) -> String {
    let seconds = ms / 1000;
    let tenth = ms % 1000 / 100;
    format!("{}:{:02}.{tenth}", seconds / 60, seconds % 60)
}

fn speed_name(speed: f32) -> String {
    let percent = (speed.abs() * 100.0).round();
    if speed < 0.0 {
        format!("{percent}% backwards")
    } else {
        format!("{percent}%")
    }
}

fn is_replay(source: &InputSource) -> bool {
    matches!(source, InputSource::Replay { .. })
}

/// A new folder for each recording, so earlier ones stay.
fn session(folder: &Path) -> PathBuf {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    folder.join(format!("replay-{}", time.unwrap_or_default().as_millis()))
}

fn matches(moment: &ReplayEvent, search: &str) -> bool {
    let search = search.trim().to_lowercase();
    let mut texts = moment.tags.iter().chain([&moment.note, &moment.folder]);
    search.is_empty() || texts.any(|text| text.to_lowercase().contains(&search))
}

fn describe(moment: &ReplayEvent) -> String {
    let length = moment.end_ms.saturating_sub(moment.start_ms);
    let mut parts = vec![
        format!("{}  {}", moment.id, clock(moment.start_ms)),
        clock(length),
    ];
    parts.extend(moment.angle.map(|angle| format!("Camera {angle}")));
    #[expect(clippy::float_cmp, reason = "the default is exactly 1")]
    if moment.speed != 1.0 {
        parts.push(speed_name(moment.speed));
    }
    parts.push(moment.note.clone());
    parts.push(moment.tags.join(", "));
    parts.retain(|part| !part.is_empty());
    parts.join(" · ")
}

fn speeds(ui: &mut egui::Ui, id: &str, speed: &mut f32) -> bool {
    let before = *speed;
    crate::app::drop_down(ui, id, &speed_name(before), |ui| {
        for choice in SPEEDS {
            ui.selectable_value(speed, choice, speed_name(choice));
        }
    })
    .on_hover_text("Speed");
    before.to_bits() != speed.to_bits()
}

/// Keeps clicks and typing when something appears above: egui numbers widgets in order.
fn fixed<R>(ui: &mut egui::Ui, name: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let id = egui::Id::unique(("instant-replay", name));
    ui.scope_builder(egui::UiBuilder::new().scope_id(id), add)
        .inner
}

impl Panel {
    pub fn button(&mut self, ui: &mut egui::Ui, show: &Show) {
        let mut label = egui::RichText::new("Instant replay");
        if show.instant_replay().is_recording() {
            label = label.color(crate::app::PROGRAM);
        }
        if ui.button(label).clicked() {
            self.open = !self.open;
        }
    }

    pub fn window(&mut self, ctx: &egui::Context, show: &Show) -> Vec<Action> {
        let mut actions = Vec::new();
        let mut open = self.open;
        egui::Window::new("Instant replay")
            .open(&mut open)
            .default_width(620.0)
            .show(ctx, |ui| {
                fixed(ui, "recording", |ui| self.recording(ui, show, &mut actions));
                ui.separator();
                let player = fixed(ui, "player", |ui| self.player(ui, show, &mut actions));
                if show.replay_length_ms() > 0 {
                    ui.separator();
                    // A mark goes at the picture the operator looks at.
                    let at = player
                        .as_ref()
                        .filter(|(_, player)| !player.live)
                        .map(|&(input, _)| input);
                    let input = player.map(|(input, _)| input);
                    fixed(ui, "marks", |ui| marks(ui, show, at, &mut actions));
                    fixed(ui, "moments", |ui| {
                        self.moments(ui, show, input, &mut actions);
                    });
                    fixed(ui, "editor", |ui| self.editor(ui, show, &mut actions));
                }
            });
        self.open = open;
        actions
    }

    fn recording(&mut self, ui: &mut egui::Ui, show: &Show, actions: &mut Vec<Action>) {
        let replay = show.instant_replay();
        if replay.is_recording() {
            ui.horizontal(|ui| {
                let count = replay.cameras().len() - replay.failed().len();
                let length = clock(show.replay_length_ms());
                ui.colored_label(
                    crate::app::PROGRAM,
                    format!("Recording {count} cameras · {length}"),
                );
                if ui.button("Stop recording").clicked() {
                    actions.push(Action::StopInstantReplay);
                }
            });
            for camera in replay.failed() {
                let color = ui.visuals().error_fg_color;
                ui.colored_label(color, format!("Camera {camera} is no longer recorded"));
            }
            return;
        }
        self.cameras.retain(|&input, _| show.input(input).is_some());
        let inputs = show.inputs().iter().filter(|i| !is_replay(&i.source));
        for input in inputs {
            ui.horizontal(|ui| self.camera(ui, input.id, &input.name));
        }
        ui.horizontal(|ui| {
            let label = match &self.folder {
                Some(folder) => format!("Save in {}", folder.display()),
                None => "Choose a folder…".to_owned(),
            };
            if ui.button(label).clicked()
                && let Some(folder) = rfd::FileDialog::new().pick_folder()
            {
                self.folder = Some(folder);
            }
            let ready = self.folder.is_some() && !self.cameras.is_empty();
            let start = ui.add_enabled(ready, egui::Button::new("Start recording"));
            let start = start.on_hover_text("Clears the list of moments. Earlier files stay");
            let start = start.on_disabled_hover_text("Pick cameras and a folder first");
            if start.clicked()
                && let Some(folder) = &self.folder
            {
                let cameras = self.cameras.iter().map(|(&input, own)| ReplayCamera {
                    input,
                    folder: own.as_deref().map(session),
                });
                self.draft = None;
                self.shown = None;
                actions.push(Action::StartInstantReplay {
                    folder: session(folder),
                    cameras: cameras.collect(),
                });
            }
        });
    }

    fn camera(&mut self, ui: &mut egui::Ui, input: InputId, name: &str) {
        let mut on = self.cameras.contains_key(&input);
        let free = on || self.cameras.len() < InstantReplay::MAX_CAMERAS;
        let tick = ui.add_enabled(free, egui::Checkbox::new(&mut on, format!("Record {name}")));
        if tick.changed() {
            if on {
                self.cameras.insert(input, None);
            } else {
                self.cameras.remove(&input);
            }
        }
        let Some(own) = self.cameras.get_mut(&input) else {
            return;
        };
        let label = own.as_ref().map_or("Own folder…".to_owned(), |folder| {
            folder.display().to_string()
        });
        let hint = "Save this camera on another disk";
        if ui.small_button(label).on_hover_text(hint).clicked() {
            *own = rfd::FileDialog::new().pick_folder();
        }
    }

    /// The controls of the replay input in use, which is returned.
    fn player(
        &mut self,
        ui: &mut egui::Ui,
        show: &Show,
        actions: &mut Vec<Action>,
    ) -> Option<(InputId, ReplayPlayer)> {
        let inputs = show.inputs().iter().filter(|i| is_replay(&i.source));
        let inputs: Vec<_> = inputs.collect();
        let chosen = inputs.iter().find(|input| Some(input.id) == self.player);
        let Some(&input) = chosen.or(inputs.first()) else {
            if ui.button("+ Add replay input").clicked() {
                actions.push(Action::AddInput {
                    name: "Replay".into(),
                    source: InputSource::Replay { angles: vec![1] },
                });
            }
            return None;
        };
        let id = input.id;
        let player = show.replay_player(id)?;
        ui.horizontal(|ui| {
            if inputs.len() > 1 {
                crate::app::drop_down(ui, "replay-player", &input.name, |ui| {
                    for other in &inputs {
                        let label = ui.selectable_label(other.id == id, &other.name);
                        if label.clicked() {
                            self.player = Some(other.id);
                        }
                    }
                })
                .on_hover_text("Replay input");
            }
            angles(ui, show, id, &player.angles, actions);
        });
        if show.replay_length_ms() > 0 {
            transport(ui, show, id, &player, actions);
        }
        Some((id, player))
    }

    fn moments(
        &mut self,
        ui: &mut egui::Ui,
        show: &Show,
        input: Option<InputId>,
        actions: &mut Vec<Action>,
    ) {
        let all = show.instant_replay().events();
        let mut folders: Vec<_> = all.iter().map(|moment| moment.folder.as_str()).collect();
        folders.sort_unstable();
        folders.dedup();
        folders.retain(|folder| !folder.is_empty());
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(self.shown.is_none(), "All moments")
                .clicked()
            {
                self.shown = None;
            }
            for folder in folders {
                let tab = ui.selectable_label(self.shown.as_deref() == Some(folder), folder);
                if tab.clicked() {
                    self.shown = Some(folder.to_owned());
                }
                let dropped = tab.dnd_release_payload::<u32>();
                if let Some(moment) = dropped.and_then(|id| all.iter().find(|m| m.id == *id)) {
                    let folder = folder.to_owned();
                    let event = ReplayEvent {
                        folder,
                        ..moment.clone()
                    };
                    actions.push(Action::SetReplayEvent { event });
                }
            }
            let search = egui::TextEdit::singleline(&mut self.search);
            let search = search.id(egui::Id::unique("find-moments"));
            ui.add(search.hint_text("Find a tag or note").desired_width(140.0));
        });
        let listed = |moment: &&ReplayEvent| {
            let here = self.shown.as_ref().is_none_or(|f| *f == moment.folder);
            here && matches(moment, &self.search)
        };
        let listed: Vec<_> = all.iter().filter(listed).collect();
        let area = egui::ScrollArea::vertical().max_height(260.0);
        area.show(ui, |ui| {
            for moment in &listed {
                let row = format!("moment {}", moment.id);
                fixed(ui, &row, |ui| self.moment(ui, show, moment, input, actions));
            }
        });
        let events: Vec<_> = listed.iter().map(|moment| moment.id).collect();
        ui.horizontal(|ui| {
            if let Some(input) = input
                && events.len() > 1
                && ui.button("Play these in order").clicked()
            {
                actions.push(Action::PlayReplayEvents {
                    input,
                    events: events.clone(),
                });
            }
            if let Some(export) = show.instant_replay().export() {
                if ui.button("Stop export").clicked() {
                    actions.push(Action::StopReplayExport);
                }
                let name = export.path.file_name().unwrap_or_default();
                let name = name.to_string_lossy();
                ui.label(format!("Exporting {name} · {}%", export.percent));
            } else if !events.is_empty()
                && ui.button("Export these…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("Video", &["mp4", "mov", "mkv"])
                    .set_file_name("highlights.mp4")
                    .save_file()
            {
                actions.push(Action::ExportReplayEvents {
                    path,
                    events,
                    input,
                });
            }
        });
    }

    fn moment(
        &mut self,
        ui: &mut egui::Ui,
        show: &Show,
        moment: &ReplayEvent,
        input: Option<InputId>,
        actions: &mut Vec<Action>,
    ) {
        let id = moment.id;
        let row = ui.horizontal(|ui| {
            if let Some(input) = input
                && ui.button(format!("Play {id}")).clicked()
            {
                let events = vec![id];
                actions.push(Action::PlayReplayEvents { input, events });
            }
            if ui.button(format!("Edit {id}")).clicked() {
                let tags = moment.tags.join(", ");
                let moment = moment.clone();
                self.draft = Some(Draft { moment, tags });
            }
            if ui.button(format!("Remove {id}")).clicked() {
                actions.push(Action::RemoveReplayEvent { id });
            }
            let playing = input.and_then(|input| show.replay_player(input)?.event);
            let text = egui::RichText::new(describe(moment));
            let text = if playing == Some(id) {
                text.strong()
            } else {
                text
            };
            ui.dnd_drag_source(egui::Id::unique(("moment", id)), id, |ui| ui.label(text))
                .response
                .on_hover_text("Drag to another place or onto a folder");
        });
        let Some(dropped) = row.response.dnd_release_payload::<u32>() else {
            return;
        };
        let mut all = show.instant_replay().events().iter();
        if let Some(place) = all.position(|other| other.id == id) {
            let (id, place) = (*dropped, place + 1);
            actions.push(Action::MoveReplayEvent { id, place });
        }
    }

    fn editor(&mut self, ui: &mut egui::Ui, show: &Show, actions: &mut Vec<Action>) {
        let known = |id| show.instant_replay().events().iter().any(|m| m.id == id);
        let Some(draft) = self.draft.as_mut().filter(|draft| known(draft.moment.id)) else {
            return;
        };
        ui.separator();
        let moment = &mut draft.moment;
        let length = show.replay_length_ms();
        egui::Grid::new("moment").num_columns(2).show(ui, |ui| {
            let (start, end) = (&mut moment.start_ms, &mut moment.end_ms);
            for (name, time) in [("Begins", start), ("Ends", end)] {
                let label = ui.label(name).id;
                let field = egui::DragValue::new(time).range(0..=length).speed(20);
                ui.add(field.suffix(" ms")).labelled_by(label);
                ui.end_row();
            }
            let texts = [
                ("Note", &mut moment.note),
                ("Folder", &mut moment.folder),
                ("Tags, with commas", &mut draft.tags),
            ];
            for (name, text) in texts {
                let label = ui.label(name).id;
                let field = egui::TextEdit::singleline(text);
                ui.add(field.min_size(egui::vec2(260.0, 0.0)))
                    .labelled_by(label);
                ui.end_row();
            }
            ui.label("Shows");
            ui.horizontal(|ui| {
                let picked = moment.angle.map(|angle| format!("Camera {angle}"));
                let picked = picked.unwrap_or_else(|| "The angles in use".to_owned());
                crate::app::drop_down(ui, "moment-angle", &picked, |ui| {
                    ui.selectable_value(&mut moment.angle, None, "The angles in use");
                    for angle in 1..=show.instant_replay().cameras().len() {
                        let label = format!("Camera {angle}");
                        ui.selectable_value(&mut moment.angle, Some(angle), label);
                    }
                })
                .on_hover_text("Camera of the moment");
                speeds(ui, "moment-speed", &mut moment.speed);
            });
            ui.end_row();
        });
        let mut done = false;
        ui.horizontal(|ui| {
            let ready = moment.start_ms < moment.end_ms;
            let save = ui.add_enabled(ready, egui::Button::new("Save moment"));
            let saved = save.on_disabled_hover_text("It must end after it begins");
            if saved.clicked() {
                let tags = draft.tags.split(',').map(|tag| tag.trim().to_owned());
                let event = ReplayEvent {
                    tags: tags.filter(|tag| !tag.is_empty()).collect(),
                    folder: moment.folder.trim().to_owned(),
                    ..moment.clone()
                };
                actions.push(Action::SetReplayEvent { event });
            }
            done = ui.button("Close").clicked() || saved.clicked();
        });
        if done {
            self.draft = None;
        }
    }
}

fn angles(
    ui: &mut egui::Ui,
    show: &Show,
    input: InputId,
    current: &[usize],
    actions: &mut Vec<Action>,
) {
    let cameras = show.instant_replay().cameras();
    let mut choices: Vec<_> = (1..)
        .zip(cameras)
        .map(|(number, camera)| {
            let name = show.input(camera.input).map_or("", |i| i.name.as_str());
            (format!("Angle {number} {name}"), vec![number])
        })
        .collect();
    let groups: &[(&str, &[usize])] = &[
        ("1 + 2", &[1, 2]),
        ("Quad 1–4", &[1, 2, 3, 4]),
        ("Quad 5–8", &[5, 6, 7, 8]),
    ];
    for (name, group) in groups {
        let there = group.iter().filter(|&&angle| angle <= cameras.len());
        let there: Vec<_> = there.copied().collect();
        if there.len() > 2 || there == [1, 2] && group.len() == 2 {
            choices.push(((*name).to_owned(), there));
        }
    }
    ui.horizontal_wrapped(|ui| {
        for (label, angles) in choices {
            if ui.selectable_label(current == angles, label).clicked() {
                actions.push(Action::SetReplayAngles { input, angles });
            }
        }
    });
}

fn transport(
    ui: &mut egui::Ui,
    show: &Show,
    input: InputId,
    player: &ReplayPlayer,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        let label = ui.label(clock(player.position_ms)).id;
        let mut position_ms = player.position_ms;
        ui.spacing_mut().slider_width = ui.available_width().max(100.0);
        let slider = egui::Slider::new(&mut position_ms, 0..=show.replay_length_ms());
        let slider = ui.add(slider.show_value(false)).labelled_by(label);
        if slider.changed() {
            actions.push(Action::Seek { input, position_ms });
        }
    });
    ui.horizontal(|ui| {
        for (label, frames) in [("Frame back", -1), ("Frame on", 1)] {
            if ui.button(label).clicked() {
                actions.push(Action::StepReplay { input, frames });
            }
        }
        let playing = player.playing && !player.live;
        let label = if playing { "Pause" } else { "Play" };
        let play = ui.add_enabled(!player.live, egui::Button::new(label));
        if play.clicked() {
            let playing = !playing;
            actions.push(Action::SetReplayPlaying { input, playing });
        }
        let mut speed = player.speed;
        if speeds(ui, "replay-speed", &mut speed) {
            actions.push(Action::SetReplaySpeed { input, speed });
        }
        if ui.selectable_label(player.live, "Follow live").clicked() {
            actions.push(Action::FollowReplay { input });
        }
    });
}

fn marks(ui: &mut egui::Ui, show: &Show, input: Option<InputId>, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        if ui.button("Mark in").clicked() {
            actions.push(Action::MarkReplayIn { input });
        }
        let marked = show.replay_marked_ms();
        let out = ui.add_enabled(marked.is_some(), egui::Button::new("Mark out"));
        if out.clicked() {
            actions.push(Action::MarkReplayOut { input });
        }
        for seconds in LAST {
            if ui.button(format!("Last {seconds} s")).clicked() {
                actions.push(Action::AddReplayEvent { seconds, input });
            }
        }
        if let Some(marked) = marked {
            ui.label(format!("From {}", clock(marked)));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_are_described_and_found() {
        let moment = ReplayEvent {
            id: 3,
            start_ms: 61_500,
            end_ms: 66_500,
            angle: Some(2),
            speed: -0.5,
            folder: "Goals".into(),
            tags: vec!["home".into(), "header".into()],
            note: "First".into(),
        };
        assert_eq!(
            describe(&moment),
            "3  1:01.5 · 0:05.0 · Camera 2 · 50% backwards · First · home, header"
        );
        for found in ["", "goal", " HEADER ", "first"] {
            assert!(matches(&moment, found), "{found}");
        }
        assert!(!matches(&moment, "away"));
    }
}
