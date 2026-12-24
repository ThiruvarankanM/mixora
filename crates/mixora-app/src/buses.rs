use eframe::egui;
use mixora_core::{
    Action, AudioBus, AudioChannel, AudioOutput, BusDevice, BusSet, BusSettings, Input,
    InputSource, Show,
};
use mixora_engine::{Level, Loudness};

use crate::app::{form_menu, meter};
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
            let reset = loudness(ui, loudness_of(snapshot, bus));
            actions.extend(reset.then_some(Action::ResetLoudness { bus }));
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

pub fn loudness_of(snapshot: &Snapshot, bus: AudioBus) -> Loudness {
    let mut buses = snapshot.meters.loudness.iter();
    let found = buses.find(|(b, _)| *b == bus);
    found.map_or_default(|&(_, loudness)| loudness)
}

/// The loudness since the last reset, all readings on hover. Returns whether to start again.
fn loudness(ui: &mut egui::Ui, loudness: Loudness) -> bool {
    ui.horizontal(|ui| {
        ui.monospace(lufs(loudness.integrated))
            .on_hover_text(loudness_details(loudness));
        ui.add_enabled(loudness.true_peak_db.is_some(), egui::Button::new("Reset"))
            .on_hover_text("Measure the loudness from now")
            .clicked()
    })
    .inner
}

pub fn lufs(value: Option<f32>) -> String {
    let value = value.map_or_else(|| "–".to_owned(), |v| format!("{v:.1}"));
    format!("{value:>5} LUFS")
}

pub fn loudness_details(loudness: Loudness) -> String {
    let show = |value: Option<f32>, unit| {
        value.map_or_else(|| "–".to_owned(), |v| format!("{v:.1} {unit}"))
    };
    format!(
        "Since the last reset: {}\nLast 3 seconds: {}\nRight now: {}\nRange: {}\nTrue peak: {}",
        show(loudness.integrated, "LUFS"),
        show(loudness.short_term, "LUFS"),
        show(loudness.momentary, "LUFS"),
        show(loudness.range, "LU"),
        show(loudness.true_peak_db, "dBTP"),
    )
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

fn bus_names(buses: BusSet) -> String {
    let names: Vec<_> = buses.iter().map(AudioBus::name).collect();
    if names.is_empty() {
        "no sound".into()
    } else {
        names.join(" + ")
    }
}

fn outputs(ui: &mut egui::Ui, show: &Show) -> Vec<Action> {
    let current = show.output_buses();
    let mut actions = Vec::new();
    for (output, name, before) in [
        (AudioOutput::Recording, "Recording", current.recording),
        (AudioOutput::Streaming, "Stream", current.streaming),
        (AudioOutput::Replay, "Replay", current.replay),
    ] {
        let mut picked = before;
        let label = format!("{name}: {}", bus_names(before));
        form_menu(&label)
            .ui(ui, |ui| {
                ui.weak("Each bus becomes its own track.");
                for bus in AudioBus::ALL {
                    let mut on = picked.contains(bus);
                    if ui.checkbox(&mut on, bus.name()).changed() {
                        picked = picked.with(bus, on);
                    }
                }
            })
            .0
            .on_hover_text("Used from the next start");
        if picked != before {
            actions.push(Action::SetOutputBus {
                output,
                bus: picked,
            });
        }
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use mixora_core::{Rgba, VideoFormat};

    #[test]
    fn loudness_is_shown_and_can_start_again() {
        let heard = Loudness {
            momentary: Some(-22.0),
            short_term: Some(-22.5),
            integrated: Some(-23.0),
            range: Some(4.0),
            true_peak_db: Some(-3.0),
        };
        let mut window = Harness::new_ui_state(
            |ui, (value, reset)| *reset |= loudness(ui, *value),
            (heard, false),
        );
        window.get_by_label("Reset").click();
        window.run();
        assert!(window.state().1);
        window.get_by_label("-23.0 LUFS").hover();
        window.run();
        window.get_by_label_contains("True peak: -3.0 dBTP");
    }

    #[test]
    fn an_output_can_take_several_buses() {
        let show = Show::new(VideoFormat::default()).unwrap();
        let mut window = Harness::new_ui_state(
            |ui, (show, done): &mut (Show, Vec<Action>)| {
                for action in outputs(ui, show) {
                    show.apply(action.clone()).unwrap();
                    done.push(action);
                }
            },
            (show, Vec::new()),
        );
        window.get_by_label("Recording: Master").click();
        window.run();
        window.get_by_label("B").click();
        window.run();
        window.get_by_label("Recording: Master + B");
        window.get_by_label("B").click();
        window.run();
        window.get_by_label("Master").click();
        window.run();
        window.get_by_label("Recording: no sound");
        assert_eq!(window.state().1.len(), 3);
    }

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
