use eframe::egui;
use mixora_core::{Action, InputId, InputLayer, InputSource, Room, VirtualSet};

use crate::app::drop_down;

const ROOMS: [(&str, Room); 4] = [
    ("News", Room::News),
    ("Daylight", Room::Daylight),
    ("Stage", Room::Stage),
    ("Own pictures", Room::Empty),
];

/// A submenu for a new virtual set.
pub fn new(ui: &mut egui::Ui) -> Option<InputSource> {
    let picked = ui.menu_button("Virtual set", |ui| {
        ROOMS
            .into_iter()
            .find_map(|(name, room)| ui.button(name).clicked().then_some(room))
    });
    let room = picked.inner.flatten()?;
    let set = VirtualSet {
        room,
        desk: room != Room::Empty,
        ..VirtualSet::default()
    };
    Some(InputSource::VirtualSet { set })
}

pub fn controls(ui: &mut egui::Ui, set: &mut VirtualSet) {
    ui.horizontal(|ui| {
        ui.label("Room");
        let picked = ROOMS.iter().find(|(_, room)| *room == set.room);
        let picked = picked.map_or("", |(name, _)| *name);
        drop_down(ui, "room", picked, |ui| {
            for (name, room) in ROOMS {
                ui.selectable_value(&mut set.room, room, name);
            }
        })
        .on_hover_text("Room");
        ui.checkbox(&mut set.desk, "Desk");
        ui.color_edit_button_srgba_unmultiplied(&mut set.color.0)
            .on_hover_text("Lights and trim");
    });
}

/// How far a layer is from the camera.
pub fn distance(ui: &mut egui::Ui, layer: &mut InputLayer) {
    ui.horizontal(|ui| {
        ui.add(
            egui::DragValue::new(&mut layer.distance)
                .speed(0.01)
                .range(0.05..=VirtualSet::MAX_DISTANCE)
                .prefix("Distance "),
        )
        .on_hover_text("People are at 1, the desk at 0.8 and the wall at 2");
        if ui.button("On the wall").clicked() {
            layer.distance = VirtualSet::WALL;
        }
    });
}

pub fn edit(input: InputId, original: &InputSource, draft: &InputSource) -> Option<Action> {
    (draft != original && draft.virtual_set().is_some()).then(|| Action::SetSource {
        input,
        source: draft.clone(),
    })
}
