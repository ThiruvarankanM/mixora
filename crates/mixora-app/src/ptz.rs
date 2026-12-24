use eframe::egui::{self, Sense, Stroke, vec2};
use mixora_core::{
    Action, Input, InputId, InputSource, PtzCamera, PtzCommand, PtzFocus, PtzMove, PtzProtocol,
};

use crate::app::{drop_down, form_menu};

const PAD: egui::Vec2 = vec2(160.0, 160.0);
const PROTOCOLS: [(PtzProtocol, &str); 3] = [
    (PtzProtocol::ViscaIp, "VISCA over IP (Sony)"),
    (PtzProtocol::ViscaUdp, "VISCA over UDP"),
    (PtzProtocol::ViscaTcp, "VISCA over TCP"),
];

/// Turns the camera behind an input.
#[derive(Debug)]
pub struct Panel {
    /// What is typed for an input whose camera is not changed yet.
    draft: Option<(InputId, PtzCamera)>,
    preset: u8,
    /// Goes on until the mouse button is let go.
    held: Option<(InputId, PtzCommand)>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            draft: None,
            preset: 1,
            held: None,
        }
    }
}

impl Panel {
    pub fn menu(&mut self, ui: &mut egui::Ui, input: &Input) -> Option<Action> {
        let live = matches!(
            input.source,
            InputSource::Camera { .. } | InputSource::Stream { .. }
        );
        if !live && input.ptz.is_none() {
            return None;
        }
        let id = input.id;
        let (button, menu) = form_menu(ui, "PTZ", |ui| {
            let mut hold = None;
            let mut command = None;
            if input.ptz.is_some() {
                hold = steer(ui);
                ui.separator();
                command = focus(ui, &mut hold);
                ui.separator();
                command = command.or(self.presets(ui));
                ui.separator();
            }
            (hold, command, self.address(ui, input))
        });
        button.on_hover_text("Turn and zoom the camera");
        let (hold, command, changed) = menu.map_or((None, None, None), |menu| menu.inner);
        let command = self.hold(id, hold).or(command);
        changed.or(command.map(|command| Action::Ptz { input: id, command }))
    }

    /// What to send when `now` is held on this input.
    fn hold(&mut self, input: InputId, now: Option<PtzCommand>) -> Option<PtzCommand> {
        let before = self.held.filter(|(held, _)| *held == input);
        if now.is_none() && before.is_none() {
            return None;
        }
        self.held = now.map(|command| (input, command));
        let before = before.map(|(_, command)| command);
        match (before, now) {
            (Some(PtzCommand::Focus(_)), None) => Some(PtzCommand::Focus(PtzFocus::Stop)),
            (_, None) => Some(PtzCommand::Move(PtzMove::default())),
            (before, now) => now.filter(|_| before != now),
        }
    }

    fn presets(&mut self, ui: &mut egui::Ui) -> Option<PtzCommand> {
        let mut command = None;
        ui.horizontal(|ui| {
            for preset in 1..=8 {
                let hint = format!("Go to preset {preset}");
                let button = ui.button(preset.to_string());
                if button.on_hover_text(hint).clicked() {
                    command = Some(PtzCommand::RecallPreset(preset));
                }
            }
        });
        ui.horizontal(|ui| {
            let name = ui.label("Preset").id;
            let field = egui::DragValue::new(&mut self.preset).range(1..=255);
            ui.add(field).labelled_by(name);
            if ui.button("Go").clicked() {
                command = Some(PtzCommand::RecallPreset(self.preset));
            }
            let hint = "The camera remembers where it looks now";
            if ui.button("Save").on_hover_text(hint).clicked() {
                command = Some(PtzCommand::SavePreset(self.preset));
            }
        });
        command
    }

    fn address(&mut self, ui: &mut egui::Ui, input: &Input) -> Option<Action> {
        let draft = match self.draft.take() {
            Some((id, draft)) if id == input.id => draft,
            _ => input.ptz.clone().unwrap_or_else(|| PtzCamera {
                address: String::new(),
                protocol: PtzProtocol::default(),
            }),
        };
        let (_, draft) = self.draft.insert((input.id, draft));
        let mut camera = None;
        ui.horizontal(|ui| {
            let name = ui.label("Camera address").id;
            let field = egui::TextEdit::singleline(&mut draft.address);
            let field = field.hint_text("192.168.1.50").desired_width(140.0);
            ui.add(field).labelled_by(name);
        });
        let known = PROTOCOLS.iter().find(|(p, _)| *p == draft.protocol);
        let picked = known.map_or("", |(_, name)| name);
        drop_down(ui, "ptz protocol", picked, |ui| {
            for (protocol, name) in PROTOCOLS {
                ui.selectable_value(&mut draft.protocol, protocol, name);
            }
        })
        .on_hover_text("Protocol");
        ui.horizontal(|ui| {
            let ready = draft.target().is_some() && input.ptz.as_ref() != Some(draft);
            if ui
                .add_enabled(ready, egui::Button::new("Use this camera"))
                .clicked()
            {
                camera = Some(Some(draft.clone()));
            }
            if input.ptz.is_some() && ui.button("Remove").clicked() {
                camera = Some(None);
            }
        });
        let camera = camera?;
        self.draft = None;
        let input = input.id;
        Some(Action::SetPtz { input, camera })
    }
}

/// Steps of a tenth, so a small shake of the hand sends nothing.
fn stepped(speed: f32) -> f32 {
    (speed.clamp(-1.0, 1.0) * 10.0).round() / 10.0
}

fn steer(ui: &mut egui::Ui) -> Option<PtzCommand> {
    let mut to = PtzMove::default();
    ui.horizontal(|ui| {
        let (area, pad) = ui.allocate_exact_size(PAD, Sense::drag());
        let pad = pad.on_hover_text("Hold and drag to turn the camera, further out for faster");
        pad.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Group, true, "Turn"));
        let mut knob = area.center();
        if let Some(pointer) = pad.interact_pointer_pos().filter(|_| is_held(ui, &pad)) {
            let from_middle = (pointer - area.center()) / (PAD / 2.0);
            to.pan = stepped(from_middle.x);
            to.tilt = stepped(-from_middle.y);
            knob = area.clamp(pointer);
        }
        let colors = ui.visuals();
        let painter = ui.painter();
        painter.rect_filled(area, 4.0, colors.extreme_bg_color);
        let line = Stroke::new(1.0, colors.weak_text_color());
        painter.hline(area.x_range(), area.center().y, line);
        painter.vline(area.center().x, area.y_range(), line);
        painter.circle_filled(knob, 10.0, colors.selection.bg_fill);
        ui.vertical(|ui| {
            ui.label("Zoom");
            for (name, zoom) in [
                ("In", 0.5),
                ("In fast", 1.0),
                ("Out", -0.5),
                ("Out fast", -1.0),
            ] {
                let button = ui.button(name).on_hover_text("Hold to zoom");
                if is_held(ui, &button) {
                    to.zoom = zoom;
                }
            }
        });
    });
    (to != PtzMove::default()).then_some(PtzCommand::Move(to))
}

fn focus(ui: &mut egui::Ui, hold: &mut Option<PtzCommand>) -> Option<PtzCommand> {
    let mut command = None;
    ui.horizontal(|ui| {
        ui.label("Focus");
        for (name, focus) in [("Near", PtzFocus::Near), ("Far", PtzFocus::Far)] {
            let button = ui.button(name).on_hover_text("Hold to focus by hand");
            if is_held(ui, &button) {
                *hold = Some(PtzCommand::Focus(focus));
            }
        }
        if ui.button("Auto").clicked() {
            command = Some(PtzCommand::Focus(PtzFocus::Auto));
        }
        ui.separator();
        if ui.button("Home").clicked() {
            command = Some(PtzCommand::Home);
        }
    });
    command
}

/// Not while another program is in front, because then letting go is not seen.
fn is_held(ui: &egui::Ui, response: &egui::Response) -> bool {
    response.is_pointer_button_down_on() && ui.input(|i| i.focused)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: InputId = InputId(1);

    #[test]
    fn holding_sends_changes_and_one_stop() {
        let mut panel = Panel::default();
        let go = |pan| {
            Some(PtzCommand::Move(PtzMove {
                pan,
                ..PtzMove::default()
            }))
        };
        assert_eq!(panel.hold(ID, None), None);
        assert_eq!(panel.hold(ID, go(0.1)), go(0.1));
        assert_eq!(panel.hold(ID, go(0.1)), None);
        // Another tile with a closed menu.
        assert_eq!(panel.hold(InputId(2), None), None);
        assert_eq!(panel.hold(ID, go(0.2)), go(0.2));
        assert_eq!(panel.hold(ID, None), go(0.0));
        assert_eq!(panel.hold(ID, None), None);
        let near = Some(PtzCommand::Focus(PtzFocus::Near));
        assert_eq!(panel.hold(ID, near), near);
        let stop = Some(PtzCommand::Focus(PtzFocus::Stop));
        assert_eq!(panel.hold(ID, None), stop);
    }
}
