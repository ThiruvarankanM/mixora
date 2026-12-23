use eframe::egui;
use mixora_core::{
    Action, AudioBus, AudioChannel, AudioOutput, BusDevice, BusSettings, Input, InputSource, Show,
};
use mixora_engine::Level;

use crate::app::meter;
use crate::link::Snapshot;

/// Faders and sound devices of the buses, the inputs on each and the bus each output takes.
pub fn controls(ui: &mut egui::Ui, snapshot: &Snapshot, devices: &[String]) -> Vec<Action> {
    let show = &snapshot.show;
    let mut actions = Vec::new();
    egui::Grid::new("buses").show(ui, |ui| {
        for bus in AudioBus::ALL {
            let error = snapshot.diagnostics.bus_errors.get(&bus);
            let level = level(snapshot, bus);
            actions.extend(row(ui, bus, &show.bus(bus), level, error, devices));
            ui.end_row();
        }
    });
    ui.separator();
    egui::ScrollArea::vertical()
        .max_height(240.0)
        .show(ui, |ui| {
            egui::Grid::new("bus-inputs").striped(true).show(ui, |ui| {
                for input in show.inputs() {
                    actions.extend(routes(ui, input));
                    ui.end_row();
                }
            });
        });
    ui.separator();
    ui.horizontal(|ui| actions.extend(outputs(ui, show)));
    actions
}

fn level(snapshot: &Snapshot, bus: AudioBus) -> Level {
    let meters = &snapshot.meters;
    if bus == AudioBus::Master {
        return meters.master;
    }
    let found = meters.buses.iter().find(|(b, _)| *b == bus);
    found.map_or(Level::SILENT, |&(_, level)| level)
}

fn row(
    ui: &mut egui::Ui,
    bus: AudioBus,
    settings: &BusSettings,
    level: Level,
    error: Option<&String>,
    devices: &[String],
) -> Option<Action> {
    let mut next = settings.clone();
    ui.label(bus.name());
    meter(ui, level, 80.0);
    let range = AudioChannel::MIN_GAIN_DB..=AudioChannel::MAX_GAIN_DB;
    ui.add(
        egui::Slider::new(&mut next.gain_db, range)
            .fixed_decimals(1)
            .suffix(" dB"),
    );
    ui.toggle_value(&mut next.muted, "M").on_hover_text("Mute");
    ui.horizontal(|ui| {
        device(ui, bus, &mut next.device, devices);
        if let Some(error) = error {
            ui.colored_label(ui.visuals().warn_fg_color, "Not playing")
                .on_hover_text(error);
        }
    });
    (next != *settings).then_some(Action::SetBus {
        bus,
        settings: next,
    })
}

fn device(ui: &mut egui::Ui, bus: AudioBus, selected: &mut BusDevice, devices: &[String]) {
    let shown = match (&*selected, bus) {
        (BusDevice::Auto, AudioBus::Master) => BusDevice::System,
        (BusDevice::Auto, _) => BusDevice::Off,
        (device, _) => device.clone(),
    };
    let mut picked = shown.clone();
    egui::ComboBox::from_id_salt(("bus-device", bus))
        .selected_text(device_name(&shown))
        .show_ui(ui, |ui| {
            let named = devices.iter().cloned().map(BusDevice::Named);
            for choice in [BusDevice::Off, BusDevice::System].into_iter().chain(named) {
                let name = device_name(&choice).to_owned();
                ui.selectable_value(&mut picked, choice, name);
            }
        });
    if picked != shown {
        *selected = picked;
    }
}

fn device_name(device: &BusDevice) -> &str {
    match device {
        BusDevice::Auto | BusDevice::System => "System default",
        BusDevice::Off => "Not played",
        BusDevice::Named(name) => name,
    }
}

fn routes(ui: &mut egui::Ui, input: &Input) -> Option<Action> {
    ui.label(&input.name);
    let mut audio = input.audio;
    for bus in AudioBus::ALL {
        let mut on = audio.buses.contains(bus);
        if ui.toggle_value(&mut on, bus.name()).changed() {
            audio.buses = audio.buses.with(bus, on);
        }
    }
    if matches!(input.source, InputSource::Guest { .. }) {
        egui::ComboBox::from_id_salt(("hears", input.id))
            .selected_text(format!("Hears {}", audio.hears.name()))
            .show_ui(ui, |ui| {
                for choice in AudioBus::ALL {
                    ui.selectable_value(&mut audio.hears, choice, choice.name());
                }
            })
            .response
            .on_hover_text("The mix sent back to this guest, without their own voice");
    }
    (audio != input.audio).then_some(Action::SetAudio {
        input: input.id,
        audio,
    })
}

fn outputs(ui: &mut egui::Ui, show: &Show) -> Vec<Action> {
    let current = show.output_buses();
    let mut actions = Vec::new();
    for (output, name, before) in [
        (AudioOutput::Recording, "Recording", current.recording),
        (AudioOutput::Streaming, "Stream", current.streaming),
        (AudioOutput::Replay, "Replay", current.replay),
    ] {
        let mut bus = before;
        ui.label(name);
        egui::ComboBox::from_id_salt(("output-bus", output as u8))
            .width(70.0)
            .selected_text(bus.name())
            .show_ui(ui, |ui| {
                for choice in AudioBus::ALL {
                    ui.selectable_value(&mut bus, choice, choice.name());
                }
            })
            .response
            .on_hover_text("Used from the next start");
        if bus != before {
            actions.push(Action::SetOutputBus { output, bus });
        }
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;
    use mixora_core::{BusSet, Rgba, VideoFormat};

    fn click(at: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }

    #[test]
    fn a_click_puts_an_input_on_a_bus() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        show.apply(Action::AddInput {
            name: "Voice".into(),
            source: InputSource::Color { color: Rgba::BLACK },
        })
        .unwrap();
        let ctx = egui::Context::default();
        let frame = |events| {
            let mut result = (None, egui::Pos2::ZERO);
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                ui.horizontal(|ui| result.0 = routes(ui, &show.inputs()[0]));
            });
            result.1 = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "B" => {
                        Some(t.visual_bounding_rect().center())
                    }
                    _ => None,
                })
                .unwrap();
            output.drop_without_applying_deltas();
            result
        };
        let (_, b) = frame(vec![]);
        assert_eq!(frame(click(b, true)).0, None);
        let Some(Action::SetAudio { audio, .. }) = frame(click(b, false)).0 else {
            panic!("no action");
        };
        assert_eq!(audio.buses, BusSet::MASTER.with(AudioBus::B, true));
    }
}
