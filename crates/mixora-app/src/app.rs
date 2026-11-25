use std::error::Error;

use eframe::egui::{self, Color32, RichText, Sense, Stroke};
use eframe::wgpu;
use mixora_core::{Action, ActiveTransition, AudioChannel, Input, InputId, Show, TransitionKind};
use mixora_engine::{Engine, EngineHandle};
use mixora_render::{Output, Renderer};

use crate::keymap::{self, Command};
use crate::link::{Link, Snapshot};

const PREVIEW: Color32 = Color32::from_rgb(46, 160, 67);
const PROGRAM: Color32 = Color32::from_rgb(218, 54, 51);

/// Displays offered for fullscreen output; egui does not list connected monitors.
const DISPLAYS: usize = 4;

const KINDS: [(TransitionKind, &str); 5] = [
    (TransitionKind::Fade, "Fade"),
    (TransitionKind::Wipe, "Wipe"),
    (TransitionKind::Slide, "Slide"),
    (TransitionKind::Zoom, "Zoom"),
    (TransitionKind::Fly, "Fly"),
];

#[derive(Debug)]
pub struct App {
    link: Link,
    // Dropping the handle stops the engine, so it lives as long as the window.
    _engine: EngineHandle,
    program: egui::TextureId,
    preview: egui::TextureId,
    aspect: f32,
    kind: TransitionKind,
    duration_ms: u32,
    // The operator's T-bar position while dragging; otherwise the show's progress is shown.
    tbar: Option<f32>,
    // Display index showing program fullscreen, if any.
    output: Option<usize>,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        show: Show,
    ) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let gpu = cc
            .wgpu_render_state
            .as_ref()
            .ok_or("Mixora needs the wgpu renderer")?;
        let format = show.format();
        let renderer = Renderer::with_device(
            gpu.device.clone(),
            gpu.queue.clone(),
            format.width,
            format.height,
        )?;
        let (program, preview) = {
            let mut ui_renderer = gpu.renderer.write();
            let mut register = |output| {
                ui_renderer.register_native_texture(
                    &gpu.device,
                    renderer.output_view(output),
                    wgpu::FilterMode::Linear,
                )
            };
            (register(Output::Program), register(Output::Preview))
        };
        let engine = Engine::with_renderer(show, renderer)?.start();
        let link = Link::start(engine.controller(), cc.egui_ctx.clone())?;
        #[allow(clippy::cast_precision_loss)]
        let aspect = format.width as f32 / format.height as f32;
        Ok(Self {
            link,
            _engine: engine,
            program,
            preview,
            aspect,
            kind: TransitionKind::Fade,
            duration_ms: 1000,
            tbar: None,
            output: None,
        })
    }

    fn status(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.horizontal(|ui| {
            ui.strong("Mixora");
            ui.separator();
            egui::ComboBox::from_label("Fullscreen output")
                .selected_text(self.output.map_or("Off".into(), display_name))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.output, None, "Off");
                    for index in 0..DISPLAYS {
                        ui.selectable_value(&mut self.output, Some(index), display_name(index));
                    }
                });
            if let Some(error) = &snapshot.error {
                ui.separator();
                ui.colored_label(ui.visuals().error_fg_color, error);
                if ui.small_button("Dismiss").clicked() {
                    self.link.clear_error();
                }
            }
        });
    }

    fn monitors(&self, ui: &mut egui::Ui) {
        let gap = ui.spacing().item_spacing.x * 3.0;
        let label = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
        let available = ui.available_size();
        let width = ((available.x - gap) / 2.0)
            .min((available.y - label) * self.aspect)
            .max(0.0);
        let size = egui::vec2(width, width / self.aspect);
        ui.horizontal(|ui| {
            monitor(ui, "PREVIEW", PREVIEW, self.preview, size);
            ui.add_space(gap);
            monitor(ui, "PROGRAM", PROGRAM, self.program, size);
        });
    }

    fn transition(&mut self, ui: &mut egui::Ui, show: &Show) {
        ui.horizontal(|ui| {
            if ui.button("Cut").on_hover_text("Space").clicked() {
                self.link.send(Action::Cut);
            }
            if ui.button("Auto").on_hover_text("Enter").clicked() {
                self.link.send(self.auto());
            }
            egui::ComboBox::from_id_salt("effect")
                .selected_text(kind_name(self.kind))
                .show_ui(ui, |ui| {
                    for (kind, name) in KINDS {
                        ui.selectable_value(&mut self.kind, kind, name);
                    }
                });
            ui.add(
                egui::DragValue::new(&mut self.duration_ms)
                    .range(0..=10_000)
                    .speed(10)
                    .suffix(" ms"),
            );
            ui.separator();
            ui.label("T-bar");
            let mut position = self
                .tbar
                .unwrap_or_else(|| show.transition().map_or(0.0, ActiveTransition::progress));
            ui.spacing_mut().slider_width = ui.available_width().max(100.0);
            let response = ui.add(egui::Slider::new(&mut position, 0.0..=1.0).show_value(false));
            if response.changed() {
                self.link.send(Action::SetTransitionPosition {
                    kind: self.kind,
                    position,
                });
            }
            self.tbar = (response.dragged() && position < 1.0).then_some(position);
        });
    }

    fn inputs(&self, ui: &mut egui::Ui, show: &Show) {
        ui.horizontal_wrapped(|ui| {
            for (number, input) in (1..).zip(show.inputs()) {
                self.tile(ui, show, number, input);
            }
        });
    }

    fn tile(&self, ui: &mut egui::Ui, show: &Show, number: usize, input: &Input) {
        let border = if show.program() == Some(input.id) {
            PROGRAM
        } else if show.preview() == Some(input.id) {
            PREVIEW
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke.color
        };
        let frame = egui::Frame::group(ui.style())
            .stroke(Stroke::new(2.0, border))
            .show(ui, |ui| {
                ui.set_width(150.0);
                ui.label(RichText::new(number.to_string()).small().weak());
                ui.add(egui::Label::new(RichText::new(&input.name).strong()).truncate());
                let mut muted = input.audio.muted;
                if ui
                    .toggle_value(&mut muted, "M")
                    .on_hover_text("Mute")
                    .changed()
                {
                    self.link.send(Action::SetAudio {
                        input: input.id,
                        audio: AudioChannel {
                            muted,
                            ..input.audio
                        },
                    });
                }
            });
        let tile = ui.interact(
            frame.response.rect,
            ui.scope_id().with(("tile", input.id)),
            Sense::click(),
        );
        self.select(&tile, input.id);
    }

    fn fullscreen_output(&mut self, ctx: &egui::Context) {
        let Some(display) = self.output else {
            return;
        };
        let (texture, aspect) = (self.program, self.aspect);
        let closed = ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("fullscreen-output"),
            egui::ViewportBuilder::default()
                .with_title("Mixora Output")
                .with_monitor(display),
            |ui, _| {
                let rect = ui.max_rect();
                ui.painter().rect_filled(rect, 0.0, Color32::BLACK);
                let size = fit(rect.size(), aspect);
                let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter().image(
                    texture,
                    egui::Rect::from_center_size(rect.center(), size),
                    uv,
                    Color32::WHITE,
                );
                ui.input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape))
            },
        );
        if closed {
            self.output = None;
        }
    }

    fn auto(&self) -> Action {
        Action::Transition {
            kind: self.kind,
            duration_ms: self.duration_ms,
        }
    }

    fn shortcuts(&self, ctx: &egui::Context, show: &Show) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let commands: Vec<Command> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|event| match event {
                    egui::Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        modifiers,
                        ..
                    } => keymap::command(*key, *modifiers),
                    _ => None,
                })
                .collect()
        });
        for command in commands {
            self.run(command, show);
        }
    }

    fn run(&self, command: Command, show: &Show) {
        let input = |number: usize| show.inputs().get(number - 1).map(|i| i.id);
        let action = match command {
            Command::Cut => Some(Action::Cut),
            Command::Auto => Some(self.auto()),
            Command::Preview(number) => input(number).map(|input| Action::SetPreview { input }),
            Command::Program(number) => input(number).map(|input| Action::SetProgram { input }),
        };
        if let Some(action) = action {
            self.link.send(action);
        }
    }

    fn select(&self, tile: &egui::Response, input: InputId) {
        if tile.double_clicked() {
            self.link.send(Action::SetProgram { input });
        } else if tile.clicked() {
            self.link.send(Action::SetPreview { input });
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // The monitors change every engine frame without egui knowing.
        ui.ctx().request_repaint();
        let snapshot = self.link.snapshot();
        self.shortcuts(ui.ctx(), &snapshot.show);
        egui::Panel::top("status").show(ui, |ui| self.status(ui, &snapshot));
        egui::Panel::bottom("inputs").show(ui, |ui| self.inputs(ui, &snapshot.show));
        egui::Panel::bottom("transition").show(ui, |ui| self.transition(ui, &snapshot.show));
        egui::CentralPanel::default().show(ui, |ui| self.monitors(ui));
        self.fullscreen_output(ui.ctx());
    }
}

fn monitor(
    ui: &mut egui::Ui,
    label: &str,
    color: Color32,
    texture: egui::TextureId,
    size: egui::Vec2,
) {
    ui.vertical(|ui| {
        ui.label(RichText::new(label).color(color).strong());
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        ui.painter().image(texture, rect, uv, Color32::WHITE);
        ui.painter().rect_stroke(
            rect,
            0.0,
            Stroke::new(2.0, color),
            egui::StrokeKind::Outside,
        );
    });
}

/// Largest size with `aspect` that fits in `area`.
fn fit(area: egui::Vec2, aspect: f32) -> egui::Vec2 {
    let width = area.x.min(area.y * aspect);
    egui::vec2(width, width / aspect)
}

fn display_name(index: usize) -> String {
    format!("Display {}", index + 1)
}

fn kind_name(kind: TransitionKind) -> &'static str {
    KINDS
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or("Fade", |(_, name)| name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_letterboxes_and_pillarboxes() {
        assert_eq!(
            fit(egui::vec2(1920.0, 1200.0), 16.0 / 9.0),
            egui::vec2(1920.0, 1080.0)
        );
        assert_eq!(
            fit(egui::vec2(2000.0, 900.0), 2.0),
            egui::vec2(1800.0, 900.0)
        );
    }
}
