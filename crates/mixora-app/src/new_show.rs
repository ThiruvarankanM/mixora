use eframe::egui;
use mixora_core::{Action, ActionError, FrameRate, InputSource, Show, Template, VideoFormat};

const SIZES: [(&str, u32, u32); 5] = [
    ("720p (1280x720)", 1280, 720),
    ("1080p (1920x1080)", 1920, 1080),
    ("1440p (2560x1440)", 2560, 1440),
    ("4K (3840x2160)", 3840, 2160),
    ("Vertical (1080x1920)", 1080, 1920),
];

const RATES: [(&str, FrameRate); 8] = [
    ("23.976", FrameRate::FPS_23_976),
    ("24", FrameRate::FPS_24),
    ("25", FrameRate::FPS_25),
    ("29.97", FrameRate::FPS_29_97),
    ("30", FrameRate::FPS_30),
    ("50", FrameRate::FPS_50),
    ("59.94", FrameRate::FPS_59_94),
    ("60", FrameRate::FPS_60),
];

/// What the new show starts from.
pub enum Start {
    Template(Box<Show>),
    File,
}

/// The New show window.
#[derive(Default)]
pub struct Wizard {
    open: bool,
    template: Template,
    format: VideoFormat,
    devices: Vec<String>,
    // The device for each camera of the template; none is chosen later.
    cameras: [Option<String>; 3],
}

impl Wizard {
    pub fn open(&mut self) {
        *self = Self {
            open: true,
            devices: mixora_media::cameras(),
            ..Self::default()
        };
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn window(&mut self, ctx: &egui::Context) -> Option<Start> {
        let mut open = self.open;
        let start = egui::Window::new("New show")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| self.controls(ui))
            .and_then(|window| window.inner.flatten());
        self.open = open;
        start
    }

    fn controls(&mut self, ui: &mut egui::Ui) -> Option<Start> {
        for template in Template::ALL {
            let (name, about) = describe(template);
            ui.radio_value(&mut self.template, template, name);
            ui.indent(name, |ui| ui.weak(about));
        }
        ui.separator();
        egui::Grid::new("new show").num_columns(2).show(ui, |ui| {
            let format = &mut self.format;
            let size = ui.label("Picture").id;
            egui::ComboBox::from_id_salt("size")
                .selected_text(size_name(*format))
                .show_ui(ui, |ui| {
                    for (name, width, height) in SIZES {
                        let chosen = (format.width, format.height) == (width, height);
                        if ui.selectable_label(chosen, name).clicked() {
                            (format.width, format.height) = (width, height);
                        }
                    }
                })
                .response
                .labelled_by(size);
            ui.end_row();
            let rate = ui.label("Frames per second").id;
            egui::ComboBox::from_id_salt("rate")
                .selected_text(rate_name(format.frame_rate))
                .show_ui(ui, |ui| {
                    for (name, value) in RATES {
                        ui.selectable_value(&mut format.frame_rate, value, name);
                    }
                })
                .response
                .labelled_by(rate);
            ui.end_row();
            for (camera, device) in self.template.cameras().iter().zip(&mut self.cameras) {
                let label = ui.label(*camera).id;
                egui::ComboBox::from_id_salt(camera)
                    .selected_text(device_name(device.as_deref()))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(device, None, device_name(None));
                        ui.selectable_value(device, Some(String::new()), device_name(Some("")));
                        for name in &self.devices {
                            ui.selectable_value(device, Some(name.clone()), name);
                        }
                    })
                    .response
                    .labelled_by(label);
                ui.end_row();
            }
        });
        ui.separator();
        ui.label("This replaces the current show and stops its outputs.");
        ui.horizontal(|ui| {
            if ui.button("Create").clicked() {
                return self.show().ok().map(|show| Start::Template(Box::new(show)));
            }
            ui.button("Start from my own show file…")
                .on_hover_text("Opens a copy, so Save asks for a new file")
                .clicked()
                .then_some(Start::File)
        })
        .inner
    }

    fn show(&self) -> Result<Show, ActionError> {
        let template = self.template;
        let mut show = Show::new(self.format)?;
        show.apply(Action::UseTemplate { template })?;
        for (camera, device) in template.cameras().iter().zip(&self.cameras) {
            let input = show.inputs().iter().find(|input| input.name == *camera);
            if let (Some(input), Some(device)) = (input.map(|input| input.id), device) {
                let device = device.clone();
                let source = InputSource::Camera { device };
                show.apply(Action::SetSource { input, source })?;
            }
        }
        Ok(show)
    }
}

fn describe(template: Template) -> (&'static str, &'static str) {
    match template {
        Template::Basic => ("Basic", "Color bars and black"),
        Template::Interview => (
            "Interview",
            "Two cameras, side by side, a name and a countdown",
        ),
        Template::Presentation => (
            "Presentation",
            "Slides, a speaker camera, both together, a name and a countdown",
        ),
        Template::Sports => (
            "Sports",
            "Three cameras, a scoreboard, a name and a countdown",
        ),
    }
}

fn size_name(format: VideoFormat) -> &'static str {
    let size = (format.width, format.height);
    SIZES
        .iter()
        .find(|(_, width, height)| size == (*width, *height))
        .map_or("", |(name, ..)| name)
}

fn rate_name(rate: FrameRate) -> &'static str {
    RATES
        .iter()
        .find(|(_, value)| *value == rate)
        .map_or("", |(name, _)| name)
}

fn device_name(device: Option<&str>) -> &str {
    match device {
        None => "Choose later",
        Some("") => "System default",
        Some(name) => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_choices_make_the_default_show() {
        let wizard = Wizard::default();
        assert_eq!(size_name(wizard.format), "1080p (1920x1080)");
        assert_eq!(rate_name(wizard.format.frame_rate), "60");
        assert_eq!(wizard.show().unwrap().inputs().len(), 2);
    }

    #[test]
    fn every_template_has_a_device_for_each_camera() {
        for template in Template::ALL {
            let wizard = Wizard {
                template,
                ..Wizard::default()
            };
            assert!(template.cameras().len() <= wizard.cameras.len());
        }
    }

    #[test]
    fn chosen_cameras_replace_their_placeholders() {
        let wizard = Wizard {
            template: Template::Sports,
            format: VideoFormat {
                width: 1080,
                height: 1920,
                frame_rate: FrameRate::FPS_50,
            },
            cameras: [None, Some("Desk".into()), None],
            ..Wizard::default()
        };
        let show = wizard.show().unwrap();
        assert_eq!(show.format(), wizard.format);
        assert!(matches!(show.inputs()[0].source, InputSource::Title { .. }));
        let device = "Desk".into();
        assert_eq!(show.inputs()[1].source, InputSource::Camera { device });
    }
}
