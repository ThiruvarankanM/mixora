use eframe::egui::{self, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use mixora_core::{Action, Input, InputSource, Transform};

use crate::app::form_menu;

const PAD: egui::Vec2 = vec2(256.0, 144.0);
const MAX_ZOOM: f32 = 8.0;

/// Moves inside a picture and its saved shots.
#[derive(Debug)]
pub struct Panel {
    name: String,
    duration_ms: u32,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            name: String::new(),
            duration_ms: 1500,
        }
    }
}

impl Panel {
    pub fn menu(&mut self, ui: &mut egui::Ui, input: &Input) -> Option<Action> {
        if matches!(
            input.source,
            InputSource::Audio { .. } | InputSource::AudioDevice { .. }
        ) {
            return None;
        }
        let (_, menu) = form_menu("Shots").ui(ui, |ui| {
            let framed = frame(ui, input.transform).map(|transform| Action::SetTransform {
                input: input.id,
                transform,
            });
            ui.separator();
            framed.or(self.saved(ui, input))
        });
        menu.and_then(|menu| menu.inner)
    }

    fn saved(&mut self, ui: &mut egui::Ui, input: &Input) -> Option<Action> {
        let mut action = None;
        ui.horizontal(|ui| {
            ui.label("Move for");
            let field = egui::DragValue::new(&mut self.duration_ms).range(0..=60_000);
            ui.add(field.speed(10).suffix(" ms"));
        });
        let id = input.id;
        for shot in &input.shots {
            let name = || shot.name.clone();
            ui.horizontal(|ui| {
                if ui.button(&shot.name).on_hover_text("Go there").clicked() {
                    action = Some(Action::RecallShot {
                        input: id,
                        name: name(),
                        duration_ms: self.duration_ms,
                    });
                }
                let hint = "Add an input that stays on this shot";
                if ui.small_button("As input").on_hover_text(hint).clicked() {
                    action = Some(Action::AddShotInput {
                        input: id,
                        shot: name(),
                        name: format!("{} · {}", input.name, shot.name),
                    });
                }
                if ui.small_button("Remove").clicked() {
                    action = Some(Action::RemoveShot {
                        input: id,
                        name: name(),
                    });
                }
            });
        }
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut self.name);
            ui.add(field.hint_text("Shot name").desired_width(140.0));
            let named = !self.name.trim().is_empty();
            if ui
                .add_enabled(named, egui::Button::new("Save shot"))
                .clicked()
            {
                action = Some(Action::SaveShot {
                    input: id,
                    name: std::mem::take(&mut self.name),
                });
            }
        });
        action
    }
}

/// A map of the whole picture. Dragging moves the part that is shown, scrolling zooms.
fn frame(ui: &mut egui::Ui, now: Transform) -> Option<Transform> {
    let (map, pad) = ui.allocate_exact_size(PAD, Sense::click_and_drag());
    let pad = pad.on_hover_text("Drag to move, scroll to zoom");
    let mut next = now;
    if let Some(pointer) = pad.interact_pointer_pos() {
        next = aimed(now, (pointer - map.min) / PAD);
    }
    if pad.hovered() {
        let scroll = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
        if scroll != 0.0 {
            next = zoomed(next, next.scale * (scroll / 200.0).exp());
        }
    }
    let mut scale = next.scale;
    let slider = egui::Slider::new(&mut scale, 1.0..=MAX_ZOOM)
        .logarithmic(true)
        .clamping(egui::SliderClamping::Edits);
    if ui.add(slider.text("Zoom")).changed() {
        next = zoomed(next, scale);
    }
    if ui.button("Whole picture").clicked() {
        next = zoomed(next, 1.0);
    }

    let [x, y] = center(now);
    let shown = Rect::from_center_size(map.min + vec2(x, y) * PAD, PAD / now.scale);
    let colors = ui.visuals();
    let painter = ui.painter().with_clip_rect(map);
    painter.rect_filled(map, 2.0, colors.extreme_bg_color);
    let accent = colors.selection.bg_fill;
    let line = Stroke::new(2.0, accent);
    painter.rect(
        shown.intersect(map),
        2.0,
        accent.gamma_multiply(0.3),
        line,
        StrokeKind::Inside,
    );
    let middle = pos2(shown.center().x, shown.center().y);
    painter.circle_filled(middle, 2.0, colors.text_color());
    (next != now).then_some(next)
}

/// The place in the picture that is in the middle of the output, from 0 to 1.
fn center(t: Transform) -> [f32; 2] {
    [0.5 - t.x / t.scale, 0.5 - t.y / t.scale]
}

/// Puts a place of the picture in the middle, but never shows past its edges.
fn aimed(t: Transform, to: egui::Vec2) -> Transform {
    let room = ((t.scale - 1.0) / 2.0).max(0.0);
    let offset = |to: f32| ((0.5 - to) * t.scale).clamp(-room, room);
    Transform {
        x: offset(to.x),
        y: offset(to.y),
        ..t
    }
}

fn zoomed(t: Transform, scale: f32) -> Transform {
    let [x, y] = center(t);
    let scale = scale.clamp(1.0, MAX_ZOOM);
    aimed(Transform { scale, ..t }, vec2(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    #[test]
    fn zooming_keeps_the_middle_and_stops_at_the_edges() {
        let zoomed_in = zoomed(Transform::IDENTITY, 4.0);
        let right = aimed(zoomed_in, vec2(0.75, 0.5));
        assert!(close(center(right), [0.75, 0.5]));
        assert!(close(center(zoomed(right, 6.0)), [0.75, 0.5]));
        assert!(close(
            center(aimed(zoomed_in, vec2(1.0, -3.0))),
            [0.875, 0.125]
        ));
        assert_eq!(zoomed(right, 0.2), Transform::IDENTITY);
    }
}
