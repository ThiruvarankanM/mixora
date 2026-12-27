use eframe::egui;
use mixora_core::{
    Action, AudioBus, AudioChannel, AudioOutput, BusDevice, BusSet, BusSettings, Input, InputId,
    InputSource, Show,
};
use mixora_engine::{Level, Loudness};
use mixora_media::SoundPort;

use crate::app::{drop_down, form_menu, meter};
use crate::link::Snapshot;

/// Faders and sound devices of the buses, the inputs on each and the bus each output takes.
pub fn controls(ui: &mut egui::Ui, snapshot: &Snapshot, devices: &[SoundPort]) -> Vec<Action> {
    let show = &snapshot.show;
    let mut actions = Vec::new();
    egui::Grid::new("buses").show(ui, |ui| {
        for bus in AudioBus::ALL {
            let error = snapshot.diagnostics.bus_errors.get(&bus);
            let level = level(snapshot, bus);
            actions.extend(row(ui, show, bus, level, error, devices));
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
                    actions.extend(routes(ui, show, input));
                    ui.end_row();
                }
            });
        });
    ui.separator();
    ui.horizontal(|ui| {
        actions.extend(outputs(ui, show));
        actions.extend(mixes_without(ui, show));
    });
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
    show: &Show,
    bus: AudioBus,
    level: Level,
    error: Option<&String>,
    devices: &[SoundPort],
) -> Option<Action> {
    let settings = show.bus(bus);
    let mut next = settings.clone();
    let label = ui.label(bus.name()).id;
    meter(ui, level, 80.0);
    let range = AudioChannel::MIN_GAIN_DB..=AudioChannel::MAX_GAIN_DB;
    ui.add(
        egui::Slider::new(&mut next.gain_db, range)
            .fixed_decimals(1)
            .suffix(" dB"),
    )
    .labelled_by(label);
    ui.toggle_value(&mut next.muted, "M").on_hover_text("Mute");
    ui.horizontal(|ui| {
        device(ui, bus, &mut next, devices);
        if let Some(error) = error {
            ui.colored_label(ui.visuals().warn_fg_color, "Not playing")
                .on_hover_text(error);
        }
    });
    (next != settings).then_some(Action::SetBus {
        bus,
        settings: next,
    })
}

/// The buses that carry the master without one input.
fn mixes_without(ui: &mut egui::Ui, show: &Show) -> Vec<Action> {
    let buses = || AudioBus::ALL.into_iter().filter(|b| *b != AudioBus::Master);
    let name = |id: Option<InputId>| {
        let input = show.inputs().iter().find(|i| Some(i.id) == id);
        input.map_or_else(
            || "Inputs you pick".to_owned(),
            |i| format!("Master without {}", i.name),
        )
    };
    let used = buses().filter(|b| show.bus(*b).without.is_some()).count();
    let mut actions = Vec::new();
    form_menu(ui, &format!("Mix-minus ({used})"), |ui| {
        egui::Grid::new("mixes-without").show(ui, |ui| {
            for bus in buses() {
                let mut settings = show.bus(bus);
                let before = settings.without;
                ui.label(bus.name());
                drop_down(ui, ("bus-without", bus), &name(before), |ui| {
                    let inputs = show.inputs().iter().map(|i| Some(i.id));
                    for choice in std::iter::once(None).chain(inputs) {
                        ui.selectable_value(&mut settings.without, choice, name(choice));
                    }
                });
                ui.end_row();
                if settings.without != before {
                    actions.push(Action::SetBus { bus, settings });
                }
            }
        });
    })
    .0
    .on_hover_text("Buses with everything on the master except one input");
    actions
}

fn device(ui: &mut egui::Ui, bus: AudioBus, settings: &mut BusSettings, devices: &[SoundPort]) {
    let shown = match (&settings.device, bus) {
        (BusDevice::Auto, AudioBus::Master) => BusDevice::System,
        (BusDevice::Auto, _) => BusDevice::Off,
        (device, _) => device.clone(),
    };
    let mut picked = shown.clone();
    drop_down(ui, ("bus-device", bus), device_name(&shown), |ui| {
        let named = devices.iter().map(|d| BusDevice::Named(d.name.clone()));
        for choice in [BusDevice::Off, BusDevice::System].into_iter().chain(named) {
            let name = device_name(&choice).to_owned();
            ui.selectable_value(&mut picked, choice, name);
        }
    })
    .on_hover_text(format!("Where {} is played", bus.name()));
    if picked != shown {
        settings.device = picked.clone();
        settings.channels.clear();
    }
    let count = match &picked {
        BusDevice::Off => return,
        BusDevice::Named(name) => devices.iter().find(|d| d.name == *name),
        _ => None,
    };
    let count = count.and_then(|d| d.channels);
    if count.is_none_or(|count| count > 1) || !settings.channels.is_empty() {
        let name = channels_name(&settings.channels);
        drop_down(ui, ("bus-channels", bus), &name, |ui| {
            for choice in channel_choices(count) {
                let name = channels_name(&choice);
                ui.selectable_value(&mut settings.channels, choice, name);
            }
        })
        .on_hover_text(format!("Channels of the device that play {}", bus.name()));
    }
}

/// All together, in pairs and one by one. Eight are offered if a device does not say how many.
pub fn channel_choices(count: Option<u8>) -> Vec<Vec<u8>> {
    let count = count.unwrap_or(8).min(64);
    let pairs = (1..count).step_by(2).map(|left| vec![left, left + 1]);
    let single = (1..=count).map(|channel| vec![channel]);
    std::iter::once(Vec::new())
        .chain(pairs)
        .chain(single)
        .collect()
}

pub fn channels_name(channels: &[u8]) -> String {
    match channels {
        [] => "Usual channels".to_owned(),
        [one] => format!("Channel {one}"),
        [left, right, ..] => format!("Channels {left} + {right}"),
    }
}

fn device_name(device: &BusDevice) -> &str {
    match device {
        BusDevice::Auto | BusDevice::System => "System default",
        BusDevice::Off => "Not played",
        BusDevice::Named(name) => name,
    }
}

fn routes(ui: &mut egui::Ui, show: &Show, input: &Input) -> Option<Action> {
    ui.label(&input.name);
    let mut audio = input.audio;
    for bus in AudioBus::ALL {
        let mut on = show.buses_of(input).contains(bus);
        let own = show.bus(bus).without.is_none();
        let button = ui.add_enabled_ui(own, |ui| ui.toggle_value(&mut on, bus.name()));
        if button.inner.changed() {
            audio.buses = audio.buses.with(bus, on);
        }
    }
    if matches!(input.source, InputSource::Guest { .. }) {
        let heard = format!("Hears {}", audio.hears.name());
        drop_down(ui, ("hears", input.id), &heard, |ui| {
            for choice in AudioBus::ALL {
                ui.selectable_value(&mut audio.hears, choice, choice.name());
            }
        })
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
        form_menu(ui, &label, |ui| {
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
    fn a_bus_can_play_on_some_channels_of_a_device() {
        let port = |name: &str, channels| SoundPort {
            name: name.into(),
            channels,
        };
        let devices = [port("Desk", Some(4)), port("Speaker", Some(1))];
        let mut window = Harness::new_ui_state(
            |ui, settings: &mut BusSettings| {
                ui.horizontal(|ui| device(ui, AudioBus::A, settings, &devices));
            },
            BusSettings::default(),
        );
        let pick = |window: &mut Harness<BusSettings>, now: &str, next: &str| {
            window.get_by_value(now).click();
            window.run();
            window.get_by_label(next).click();
            window.run();
        };
        pick(&mut window, "Not played", "Desk");
        pick(&mut window, "Usual channels", "Channels 3 + 4");
        assert_eq!(window.state().channels, [3, 4]);
        pick(&mut window, "Channels 3 + 4", "Channel 2");
        assert_eq!(window.state().channels, [2]);
        pick(&mut window, "Desk", "Speaker");
        assert_eq!(window.state().device, BusDevice::Named("Speaker".into()));
        assert_eq!(window.state().channels, Vec::<u8>::new());
        assert!(window.query_by_value("Usual channels").is_none());
    }

    #[test]
    fn a_bus_can_leave_out_one_input() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for name in ["Caller", "Music"] {
            let source = InputSource::Color { color: Rgba::BLACK };
            let name = name.into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        let mut window = Harness::new_ui_state(
            |ui, show: &mut Show| {
                for action in mixes_without(ui, show) {
                    show.apply(action).unwrap();
                }
            },
            show,
        );
        window.get_by_label("Mix-minus (0)").click();
        window.run();
        let mut buses = window.get_all_by_label("Inputs you pick");
        buses.next().unwrap().click();
        drop(buses);
        window.run();
        window.get_by_label("Master without Caller").click();
        window.run();
        window.get_by_label("Mix-minus (1)");
        let show = window.state();
        let on_a = |i: &Input| show.buses_of(i).contains(AudioBus::A);
        assert_eq!(
            show.inputs().iter().map(on_a).collect::<Vec<_>>(),
            [false, true]
        );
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
                ui.horizontal(|ui| result.0 = routes(ui, &show, &show.inputs()[0]));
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
