use eframe::egui;
use mixora_core::{Motion, MotionEffect, Title};

use crate::app::form_menu;

const EFFECTS: [(MotionEffect, &str); 6] = [
    (MotionEffect::Cut, "At once"),
    (MotionEffect::Fade, "Fades in"),
    (MotionEffect::Rise, "Rises"),
    (MotionEffect::Wipe, "Wipes in"),
    (MotionEffect::FromLeft, "From the left"),
    (MotionEffect::FromRight, "From the right"),
];

/// How one item of a title comes on.
pub fn menu(ui: &mut egui::Ui, motion: &mut Motion) {
    let effect = EFFECTS.iter().find(|(effect, _)| *effect == motion.effect);
    let name = effect.map_or("", |(_, name)| name);
    form_menu(name).ui(ui, |ui| {
        for (effect, name) in EFFECTS {
            if ui.selectable_label(motion.effect == effect, name).clicked() {
                motion.effect = effect;
                if effect == MotionEffect::Cut {
                    motion.duration_ms = 0;
                } else if motion.duration_ms == 0 {
                    motion.duration_ms = 500;
                }
            }
        }
        ui.separator();
        milliseconds(ui, &mut motion.delay_ms, "Waits ");
        if motion.effect != MotionEffect::Cut {
            milliseconds(ui, &mut motion.duration_ms, "Takes ");
        }
    });
}

fn milliseconds(ui: &mut egui::Ui, value: &mut u32, name: &str) {
    ui.add(
        egui::DragValue::new(value)
            .range(0..=Motion::MAX_MS)
            .speed(10)
            .prefix(name)
            .suffix(" ms"),
    );
}

/// Makes a whole title move, or stand still.
pub fn buttons(ui: &mut egui::Ui, title: &mut Title) {
    ui.horizontal(|ui| {
        let name = if title.is_animated() {
            "Animate again"
        } else {
            "Animate"
        };
        let hint = "Items come on one after another, and go off the same way back";
        if ui.button(name).on_hover_text(hint).clicked() {
            *title = std::mem::take(title).animated();
        }
        if title.is_animated() && ui.button("No animation").clicked() {
            for item in &mut title.items {
                *item.motion_mut() = Motion::default();
            }
        }
    });
}
