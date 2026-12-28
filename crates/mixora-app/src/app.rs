use std::error::Error;
use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText, Sense, Stroke};
use eframe::egui_wgpu::RenderState;
use mixora_core::{
    Action, ActiveTransition, Align, AudioBus, AudioChannel, Codec, ColorCorrection, Compressor,
    Count, DestinationStatus, Equalizer, Input, InputId, InputLayer, InputSource, Key, Motion,
    OverlayEffect, Playback, Rgba, Show, Ticker, Timer, TimerState, Title, TitleItem, Transform,
    TransitionButton, TransitionKind,
};

use mixora_engine::Level;

use crate::automation;
use crate::buses;
use crate::custom;
use crate::data;
use crate::graphic;
use crate::guests::GuestPage;
use crate::instant;
use crate::keymap::{self, Command, Target};
use crate::layout::{Layouts, Panel, Panels};
use crate::link::Snapshot;
use crate::missing;
use crate::mixes;
use crate::motion;
use crate::new_show::{Start, Wizard};
use crate::playlist;
use crate::plugins::Plugins;
use crate::rundown;
use crate::scopes;
use crate::screens;
use crate::scripts;
use crate::session::Session;
use crate::sources::Sources;
use crate::stinger;
use crate::virtual_set;
use crate::{ptz, shots};
use mixora_control::file;

const PREVIEW: Color32 = Color32::from_rgb(46, 160, 67);
pub const PROGRAM: Color32 = Color32::from_rgb(218, 54, 51);

const TILE_WIDTH: f32 = 150.0;

pub const KINDS: [(TransitionKind, &str); 7] = [
    (TransitionKind::Fade, "Fade"),
    (TransitionKind::AlphaFade, "Alpha fade"),
    (TransitionKind::Wipe, "Wipe"),
    (TransitionKind::Slide, "Slide"),
    (TransitionKind::Zoom, "Zoom"),
    (TransitionKind::Fly, "Fly"),
    (TransitionKind::Merge, "Merge"),
];

/// Ways to control the show besides the window.
pub struct Controls {
    pub listen: Option<std::net::SocketAddr>,
    pub listen_tcp: Option<std::net::SocketAddr>,
    pub listen_compat: Option<std::net::SocketAddr>,
    pub access: mixora_control::Access,
    pub bindings: Vec<keymap::Binding>,
    pub midi: Option<mixora_control::MidiMap>,
    pub osc: Option<mixora_control::OscOptions>,
    pub tally: mixora_control::TallyOptions,
    pub guests: mixora_control::GuestOptions,
    pub layouts: Layouts,
    pub plugins: PathBuf,
}

pub struct App {
    gpu: RenderState,
    bindings: Vec<keymap::Binding>,
    midi: Option<mixora_control::Midi>,
    osc: Option<mixora_control::Osc>,
    tally: mixora_control::TallyLights,
    script_runner: mixora_control::ScriptRunner,
    remote: Option<mixora_control::Remote>,
    pub(crate) guests: GuestPage,
    pub session: Session,
    // Where Save writes; set by opening or saving a show file.
    path: Option<PathBuf>,
    // Where snapshots and clips go; asked for on the first one.
    pub(crate) captures: Option<PathBuf>,
    input_codec: Codec,
    pub(crate) notice: Option<String>,
    kind: TransitionKind,
    pub(crate) duration_ms: u32,
    // The operator's T-bar position while dragging; otherwise the show's progress is shown.
    tbar: Option<f32>,
    sources: Sources,
    // Listed again each time the Audio buses menu opens.
    speakers: Option<Vec<mixora_media::SoundPort>>,
    // RTMP URLs with stream keys, one per line; never saved.
    destinations: String,
    editing: Option<(Input, Input)>,
    shots: shots::Panel,
    ptz: ptz::Panel,
    chats: crate::guests::Chats,
    automation: automation::Panel,
    scripts: scripts::Panel,
    rundown: rundown::Panel,
    pub(crate) instant: instant::Panel,
    mixes: mixes::Panel,
    data: data::Panel,
    missing: missing::Panel,
    scopes: scopes::Panel,
    wizard: Wizard,
    layouts: Layouts,
    plugins: Plugins,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        show: Show,
        path: Option<PathBuf>,
        controls: Controls,
    ) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let gpu = cc
            .wgpu_render_state
            .clone()
            .ok_or("Mixora needs the wgpu renderer")?;
        let session = Session::start(&gpu, &cc.egui_ctx, show)?;
        let remote = controls
            .listen
            .map(|addr| {
                mixora_control::Remote::start(
                    addr,
                    controls.listen_tcp,
                    controls.listen_compat,
                    controls.access,
                    session.controller(),
                )
                .map(|remote| remote.plugins_in(controls.plugins.clone()))
            })
            .transpose()?;
        let midi = controls
            .midi
            .map(|map| mixora_control::Midi::start(map, session.controller()))
            .transpose()?;
        let osc = controls
            .osc
            .map(|options| mixora_control::Osc::start(options, session.controller()))
            .transpose()?;
        let tally = mixora_control::TallyLights::start(controls.tally, session.controller())?;
        let script_runner = mixora_control::ScriptRunner::start(session.controller())?;
        Ok(Self {
            bindings: controls.bindings,
            midi,
            osc,
            tally,
            script_runner,
            remote,
            guests: GuestPage::new(controls.guests),
            gpu,
            session,
            path,
            captures: None,
            input_codec: Codec::default(),
            notice: None,
            kind: TransitionKind::Fade,
            duration_ms: 1000,
            tbar: None,
            sources: Sources::default(),
            speakers: None,
            destinations: String::new(),
            editing: None,
            shots: shots::Panel::default(),
            ptz: ptz::Panel::default(),
            chats: crate::guests::Chats::default(),
            automation: automation::Panel::default(),
            scripts: scripts::Panel::default(),
            rundown: rundown::Panel::default(),
            instant: instant::Panel::default(),
            mixes: mixes::Panel::default(),
            data: data::Panel::default(),
            missing: missing::Panel::default(),
            scopes: scopes::Panel::default(),
            wizard: Wizard::default(),
            layouts: controls.layouts,
            plugins: Plugins::new(controls.plugins),
        })
    }

    /// Opens a show file. Save goes back to it only if `keep_path`.
    fn open(&mut self, ctx: &egui::Context, keep_path: bool) {
        let Some(path) = show_dialog().pick_file() else {
            return;
        };
        let opened = file::read(&path).and_then(|show| self.start(ctx, show));
        match opened {
            Ok(()) => self.path = keep_path.then_some(path),
            Err(e) => self.notice = Some(format!("Could not open {}: {e}", path.display())),
        }
    }

    /// Replaces the running show, or keeps it if the new one cannot start.
    fn start(&mut self, ctx: &egui::Context, show: Show) -> Result<(), String> {
        let session = Session::start(&self.gpu, ctx, show).map_err(|e| e.to_string())?;
        if let Some(remote) = &mut self.remote
            && let Err(error) = remote.switch_show(session.controller())
        {
            session.close(&self.gpu);
            return Err(format!("could not switch remote: {error}"));
        }
        if let Some(midi) = &self.midi
            && let Err(error) = midi.switch_show(session.controller())
        {
            eprintln!("could not switch MIDI: {error}");
        }
        if let Some(osc) = &self.osc
            && let Err(error) = osc.switch_show(session.controller())
        {
            eprintln!("could not switch OSC: {error}");
        }
        if let Err(error) = self.tally.switch_show(session.controller()) {
            eprintln!("could not switch tally: {error}");
        }
        if let Err(error) = self.script_runner.switch_show(session.controller()) {
            eprintln!("could not switch scripts: {error}");
        }
        self.guests.switch_show(session.controller());
        std::mem::replace(&mut self.session, session).close(&self.gpu);
        self.notice = None;
        self.editing = None;
        self.path = None;
        self.missing = missing::Panel::default();
        self.scripts = scripts::Panel::default();
        self.scopes = scopes::Panel::default();
        self.wizard.close();
        Ok(())
    }

    fn new_show(&mut self, ctx: &egui::Context) {
        match self.wizard.window(ctx) {
            Some(Start::Template(show)) => {
                if let Err(e) = self.start(ctx, *show) {
                    self.notice = Some(format!("Could not start the show: {e}"));
                }
            }
            Some(Start::File) => self.open(ctx, false),
            None => {}
        }
    }

    fn save(&mut self, choose: bool) {
        let path = match (&self.path, choose) {
            (Some(path), false) => path.clone(),
            _ => match show_dialog().set_file_name("show.json").save_file() {
                Some(path) => path,
                None => return,
            },
        };
        match file::write(&path, &self.session.link.snapshot().show) {
            Ok(()) => {
                self.notice = Some(format!("Saved {}", path.display()));
                self.path = Some(path);
            }
            Err(e) => self.notice = Some(format!("Could not save {}: {e}", path.display())),
        }
    }

    fn status(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        ui.horizontal_wrapped(|ui| {
            ui.strong("Mixora");
            if let Some(remote) = &self.remote {
                ui.label("Remote").on_hover_ui(|ui| {
                    ui.label(format!("Listening on {}", remote.address()));
                    for mixora_control::Operator { name, role } in remote.operators() {
                        ui.label(format!("{name} ({role})").trim_start());
                    }
                });
            }
            if let Some(midi) = &self.midi {
                ui.label("MIDI")
                    .on_hover_ui(|ui| midi_status(ui, &midi.status()));
            }
            ui.separator();
            if ui.button("New…").clicked() {
                self.wizard.open();
            }
            if ui.button("Open…").clicked() {
                self.open(ui.ctx(), true);
            }
            if ui.button("Save").clicked() {
                self.save(false);
            }
            if ui.button("Save As…").clicked() {
                self.save(true);
            }
            let bundle = ui.button("Bundle…");
            if bundle
                .on_hover_text("Save the show with a copy of all its media in a new folder")
                .clicked()
                && let Some(folder) = rfd::FileDialog::new().set_file_name("My show").save_file()
            {
                self.session.link.send(Action::SaveBundle { folder });
            }
            ui.separator();
            self.screens(ui, &snapshot.show);
            self.buses(ui, snapshot);
            ui.separator();
            self.outputs(ui, &snapshot.show);
            ui.separator();
            if let Err(e) = self.layouts.menu(ui) {
                self.notice = Some(format!("Could not save the layout: {e}"));
            }
            self.missing.button(ui, &snapshot.missing);
            if let Some(error) = &snapshot.error {
                ui.separator();
                ui.colored_label(ui.visuals().error_fg_color, error);
                if ui.small_button("Dismiss").clicked() {
                    self.session.link.clear_error();
                }
            }
            if let Some(notice) = &snapshot.notice {
                self.notice = Some(notice.clone());
                self.session.link.clear_notice();
            }
            if let Some(notice) = &self.notice {
                ui.separator();
                ui.label(notice);
                if ui.small_button("Dismiss").clicked() {
                    self.notice = None;
                }
            }
        });
    }

    fn buses(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let (menu, content) = form_menu(ui, "Audio buses", |ui| {
            self.bus_controls(ui, snapshot);
        });
        if content.is_some() && menu.clicked() {
            self.speakers = Some(mixora_media::audio_outputs());
        }
    }

    fn bus_controls(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let speakers = self
            .speakers
            .get_or_insert_with(mixora_media::audio_outputs);
        for action in buses::controls(ui, snapshot, speakers) {
            self.session.link.send(action);
        }
    }

    fn pick_captures(&mut self) {
        self.captures = rfd::FileDialog::new()
            .pick_folder()
            .or(self.captures.take());
    }

    /// A new file name in the captures folder, asking for the folder the first time.
    fn capture_path(&mut self, name: &str, extension: &str) -> Option<PathBuf> {
        if self.captures.is_none() {
            self.pick_captures();
        }
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let file = format!("{name}-{}.{extension}", time.as_millis());
        self.captures.as_ref().map(|folder| folder.join(file))
    }

    fn replay(&mut self, ui: &mut egui::Ui, kept: u32) {
        if kept == 0 {
            ui.menu_button("Replay", |ui| {
                ui.label("Keep the last of program, to save as clips");
                for seconds in REPLAYS {
                    if ui.button(length_name(seconds)).clicked() {
                        self.session.link.send(Action::SetReplay { seconds });
                    }
                }
            });
            return;
        }
        ui.menu_button(RichText::new("Save clip").color(PROGRAM), |ui| {
            for seconds in CLIPS.into_iter().filter(|&s| s < kept).chain([kept]) {
                if ui
                    .button(format!("Last {}", length_name(seconds)))
                    .clicked()
                    && let Some(path) = self.capture_path("clip", "mp4")
                {
                    self.session.link.send(Action::SaveClip { path, seconds });
                }
            }
            ui.separator();
            if ui.button("Turn replay off").clicked() {
                self.session.link.send(Action::SetReplay { seconds: 0 });
            }
        });
    }

    fn record_inputs(&mut self, ui: &mut egui::Ui, show: &Show) {
        let recorded = &show.outputs().inputs;
        let label = match recorded.len() {
            0 => "Record inputs".into(),
            count => format!("Recording inputs ({count})"),
        };
        form_menu(ui, &label, |ui| {
            ui.label("Each to a file of its own, with its sound as it comes in");
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.input_codec, Codec::H264, "H.264");
                ui.radio_value(&mut self.input_codec, Codec::ProRes, "ProRes");
            });
            ui.separator();
            let is_on = |input: &Input| recorded.contains_key(&input.id);
            let mut start: Vec<&Input> = Vec::new();
            let mut stop = Vec::new();
            for input in show.inputs() {
                let mut on = is_on(input);
                if ui.checkbox(&mut on, &input.name).changed() {
                    if on {
                        start.push(input);
                    } else {
                        stop.push(input.id);
                    }
                }
            }
            ui.separator();
            if ui.button("Record all").clicked() {
                start.extend(show.inputs().iter().filter(|input| !is_on(input)));
            }
            if ui.button("Stop all").clicked() {
                stop.extend(recorded.keys());
            }
            for input in start {
                self.record_input(input);
            }
            for input in stop {
                self.session.link.send(Action::StopInputRecording { input });
            }
        });
    }

    fn record_input(&mut self, input: &Input) {
        let codec = self.input_codec;
        let extension = match codec {
            Codec::H264 => "mp4",
            Codec::ProRes => "mov",
        };
        let name = input
            .name
            .replace(|c: char| !c.is_alphanumeric() && c != ' ', "-");
        if let Some(path) = self.capture_path(&format!("{} {name}", input.id.0), extension) {
            self.session.link.send(Action::StartInputRecording {
                input: input.id,
                path,
                codec,
            });
        }
    }

    fn outputs(&mut self, ui: &mut egui::Ui, show: &Show) {
        let outputs = show.outputs();
        recording_history(ui, outputs);
        if outputs.recording.is_some() {
            if ui
                .button(RichText::new("■ Stop recording").color(PROGRAM))
                .clicked()
            {
                self.session.link.send(Action::StopRecording);
            }
        } else {
            ui.menu_button("⏺ Record", |ui| {
                for (label, codec, extensions, name) in RECORDINGS {
                    if ui.button(label).clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter("Video", extensions)
                            .set_file_name(name)
                            .save_file()
                    {
                        self.session
                            .link
                            .send(Action::StartRecording { path, codec });
                    }
                }
            });
        }
        self.record_inputs(ui, show);
        let snapshot = ui
            .button("Snapshot")
            .on_hover_text(self.captures.as_ref().map_or(
                "Saves the program picture".into(),
                |folder| {
                    format!(
                        "Saves the program picture in {}. Right-click to change the folder",
                        folder.display()
                    )
                },
            ));
        if snapshot.secondary_clicked() {
            self.pick_captures();
        }
        if snapshot.clicked()
            && let Some(path) = self.capture_path("snapshot", "png")
        {
            self.session.link.send(Action::Snapshot { path });
        }
        self.replay(ui, outputs.replay_seconds);
        if !outputs.streaming.is_empty() {
            let (live, lines) = stream_status(&outputs.destinations);
            if ui
                .button(RichText::new(live).color(PROGRAM))
                .on_hover_ui(|ui| {
                    for line in lines {
                        ui.label(line);
                    }
                })
                .clicked()
            {
                self.session.link.send(Action::StopStreaming);
            }
            return;
        }
        form_menu(ui, "Stream", |ui| {
            ui.label("RTMP, SRT or WHIP destinations or .m3u8 files, one per line:");
            ui.add(
                egui::TextEdit::multiline(&mut self.destinations)
                    .hint_text("rtmp://server/app/stream-key")
                    .password(true)
                    .desired_rows(3),
            );
            let live = ui.button("Go live").clicked();
            let later = ui
                .button("Use later")
                .on_hover_text("For a stream the schedule or a trigger starts, until you quit")
                .clicked();
            if live || later {
                let destinations = self
                    .destinations
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(String::from)
                    .collect();
                self.session.link.send(if live {
                    Action::StartStreaming { destinations }
                } else {
                    Action::SetDestinations { destinations }
                });
                ui.close();
            }
        });
    }

    fn panels(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let mut panels = self.layouts.take_panels();
        let mut behavior = Panels {
            arranging: self.layouts.arranging(),
            draw: |ui: &mut egui::Ui, panel| self.panel(ui, panel, snapshot),
        };
        panels.ui(&mut behavior, ui);
        self.layouts.put_panels(panels);
    }

    fn panel(&mut self, ui: &mut egui::Ui, panel: Panel, snapshot: &Snapshot) {
        let (session, aspect) = (&self.session, self.session.aspect);
        match panel {
            Panel::Preview => monitor(ui, "PREVIEW", PREVIEW, session.preview, aspect),
            Panel::Program => monitor(ui, "PROGRAM", PROGRAM, session.program, aspect),
            Panel::Inputs => {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| self.inputs(ui, snapshot));
            }
            Panel::AudioBuses => {
                egui::ScrollArea::both()
                    .auto_shrink(false)
                    .show(ui, |ui| self.bus_controls(ui, snapshot));
            }
            Panel::Scopes => self.scopes.show(ui, || self.session.controller()),
        }
    }

    fn transition(&mut self, ui: &mut egui::Ui, show: &Show) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Cut").on_hover_text("Space").clicked() {
                self.session.link.send(Action::Cut);
            }
            if ui.button("Auto").on_hover_text("Enter").clicked() {
                self.session.link.send(self.auto());
            }
            egui::ComboBox::from_id_salt("effect")
                .selected_text(kind_name(self.kind))
                .show_ui(ui, |ui| {
                    for (kind, name) in KINDS {
                        ui.selectable_value(&mut self.kind, kind, name);
                    }
                    for kind in stinger::kinds(show).chain(custom::kinds(show)) {
                        ui.selectable_value(&mut self.kind, kind, kind_name(kind));
                    }
                });
            // A stinger has its own length and cannot follow the T-bar.
            let stinger = matches!(self.kind, TransitionKind::Stinger(_));
            ui.add_enabled(
                !stinger,
                egui::DragValue::new(&mut self.duration_ms)
                    .range(0..=10_000)
                    .speed(10)
                    .suffix(" ms"),
            );
            // egui numbers widgets in order. A scope counts as one, so a new button in it
            // does not take the T-bar out of the operator's hand.
            ui.scope(|ui| self.transition_buttons(ui, show));
            ui.separator();
            if let Some(action) = stinger::menu(ui, show) {
                self.session.link.send(action);
            }
            match custom::menu(ui, show) {
                Some(Ok(action)) => self.session.link.send(action),
                Some(Err(e)) => self.notice = Some(e),
                None => {}
            }
            self.overlay_menu(ui, show);
            if let Some(action) = self.automation.menu(ui, show, &mut self.scripts.open) {
                self.session.link.send(action);
            }
            if let Some(action) = self.rundown.menu(ui, show) {
                self.session.link.send(action);
            }
            self.instant.button(ui, show);
            if let Some(action) = self.data.menu(ui, show) {
                self.session.link.send(action);
            }
            self.plugins.button(ui);
            let name = ui.label("T-bar").id;
            let mut position = self
                .tbar
                .unwrap_or_else(|| show.transition().map_or(0.0, ActiveTransition::progress));
            ui.spacing_mut().slider_width = ui.available_size_before_wrap().x.max(100.0);
            let slider = egui::Slider::new(&mut position, 0.0..=1.0).show_value(false);
            let response = ui.add_enabled(!stinger, slider).labelled_by(name);
            if response.changed() {
                self.session.link.send(Action::SetTransitionPosition {
                    kind: self.kind,
                    position,
                });
            }
            self.tbar = (response.dragged() && position < 1.0).then_some(position);
        });
    }

    fn plugin_windows(&mut self, ctx: &egui::Context, show: &Show) {
        let clicked = self.plugins.windows(ctx, show);
        for action in clicked.actions {
            self.session.link.send(action);
        }
        if let Some(destination) = clicked.destination {
            if !self.destinations.is_empty() && !self.destinations.ends_with('\n') {
                self.destinations.push('\n');
            }
            self.destinations.push_str(&destination);
            self.notice = Some("Added. Start it under Stream with Go live".into());
        }
        if let Some(error) = clicked.error {
            self.notice = Some(error);
        }
    }

    fn overlay_menu(&self, ui: &mut egui::Ui, show: &Show) {
        let active = show.overlays().iter().flatten().count();
        ui.menu_button(format!("Overlays ({active})"), |ui| {
            let used = show.overlays().iter().copied();
            let used = used.zip(show.overlay_effects().iter().copied());
            // One more than the show has, so there is always a free one.
            let channels = used.chain([(None, OverlayEffect::default())]);
            for (channel, (current, effect)) in (1..).zip(channels) {
                let label = current
                    .and_then(|id| show.input(id))
                    .map_or("Off", |input| input.name.as_str());
                ui.menu_button(format!("{channel}   {label}"), |ui| {
                    let mut selected = current;
                    ui.selectable_value(&mut selected, None, "Off");
                    for input in show.inputs() {
                        ui.selectable_value(&mut selected, Some(input.id), &input.name);
                    }
                    if selected != current {
                        self.session.link.send(Action::SetOverlay {
                            channel,
                            input: selected,
                        });
                        ui.close();
                    }
                    ui.separator();
                    let mut next = effect;
                    effect_menu(ui, "Comes on", &mut next.enter, &mut next.enter_ms);
                    effect_menu(ui, "Goes off", &mut next.leave, &mut next.leave_ms);
                    if next != effect {
                        let effect = next;
                        self.session
                            .link
                            .send(Action::SetOverlayEffect { channel, effect });
                    }
                });
            }
        });
    }

    fn transition_buttons(&self, ui: &mut egui::Ui, show: &Show) {
        let saved = show.transition_buttons();
        let mut changed = None;
        for (index, button) in saved.iter().enumerate() {
            let response = ui
                .button(button_name(*button))
                .on_hover_text("Right-click to remove");
            if response.clicked() {
                self.session.link.send(Action::Transition {
                    kind: button.kind,
                    duration_ms: button.duration_ms,
                });
            }
            response.context_menu(|ui| {
                if ui.button("Remove").clicked() {
                    let mut buttons = saved.to_vec();
                    buttons.remove(index);
                    changed = Some(buttons);
                    ui.close();
                }
            });
        }
        if ui
            .button("+")
            .on_hover_text("Save this effect and duration as a button")
            .clicked()
        {
            let mut buttons = saved.to_vec();
            buttons.push(TransitionButton {
                kind: self.kind,
                duration_ms: self.duration_ms,
            });
            changed = Some(buttons);
        }
        if let Some(buttons) = changed {
            self.session
                .link
                .send(Action::SetTransitionButtons { buttons });
        }
    }

    fn inputs(&mut self, ui: &mut egui::Ui, snapshot: &Snapshot) {
        let meters = &snapshot.meters.inputs;
        let gap = ui.spacing().item_spacing.x;
        let columns = columns(ui.available_width(), gap);
        let inputs: Vec<_> = (1..).zip(snapshot.show.inputs()).collect();
        ui.scope(|ui| {
            for row in inputs.chunks(columns) {
                ui.horizontal_top(|ui| {
                    for &(number, input) in row {
                        let level = meters
                            .iter()
                            .find(|(id, _)| *id == input.id)
                            .map_or(Level::SILENT, |&(_, level)| level);
                        self.tile(ui, snapshot, number, input, level);
                    }
                });
            }
        });
        let menu = ui.menu_button("+ Add input", |ui| {
            let source = self.sources.menu(ui);
            if ui.button("Title from a file…").clicked()
                && let Some((_, path)) = pick("Mixora title", &[Title::FILE])
            {
                self.session.link.send(Action::OpenTitle { path });
            }
            source
        });
        if menu.response.clicked() {
            self.sources.find_devices();
        }
        if let Some((name, source)) = menu.inner.flatten() {
            self.session.link.send(Action::AddInput { name, source });
        }
    }

    fn tile(
        &mut self,
        ui: &mut egui::Ui,
        snapshot: &Snapshot,
        number: usize,
        input: &Input,
        level: Level,
    ) {
        let show = &snapshot.show;
        let border = if show.program() == Some(input.id) {
            PROGRAM
        } else if show.preview() == Some(input.id) {
            PREVIEW
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke.color
        };
        // Sensed under the buttons, which would get no clicks otherwise.
        let under = egui::UiBuilder::new()
            .scope_id(egui::Id::unique(("tile", input.id)))
            .sense(Sense::click());
        let tile = ui.scope_builder(under, |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            let frame = egui::Frame::group(ui.style()).stroke(Stroke::new(2.0, border));
            frame.show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(TILE_WIDTH);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(number.to_string()).small().weak());
                        if ui.small_button("Edit").clicked() {
                            self.editing = Some((input.clone(), input.clone()));
                        }
                        if ui
                            .small_button("GO")
                            .on_hover_text("Play from the start and take to Program")
                            .clicked()
                        {
                            self.session.link.send(Action::QuickPlay {
                                input: input.id,
                                kind: self.kind,
                                duration_ms: self.duration_ms,
                            });
                        }
                        self.replace(ui, input.id);
                        if show.overlays().contains(&Some(input.id)) {
                            ui.colored_label(PROGRAM, "Overlay");
                        }
                    });
                    ui.add(egui::Label::new(RichText::new(&input.name).strong()).truncate());
                    ui.horizontal_wrapped(|ui| self.tile_controls(ui, show, input));
                    if let InputSource::Playlist { playlist, .. } = &input.source
                        && let Some(action) = playlist::items(ui, input.id, playlist)
                    {
                        self.session.link.send(action);
                    }
                    if let InputSource::Pdf { page, pages, .. } = input.source
                        && let Some(action) = playlist::pages(ui, input.id, page.get(), pages)
                    {
                        self.session.link.send(action);
                    }
                    ui.scope(|ui| self.condition(ui, snapshot, input.id));
                    self.fader(ui, input);
                    meter(ui, level, ui.available_width());
                })
            });
        });
        self.select(&tile.response, input.id);
    }

    fn condition(&self, ui: &mut egui::Ui, snapshot: &Snapshot, input: InputId) {
        let diagnostics = &snapshot.diagnostics;
        if let Some(stats) = diagnostics.guests.get(&input) {
            let source = diagnostics.sources.get(&input);
            crate::guests::connection(ui, stats, source.and_then(|source| source.size));
        }
        if let Some(message) = diagnostics.input_errors.get(&input)
            && ui
                .small_button("Source error · Retry")
                .on_hover_text(message)
                .clicked()
        {
            self.session.link.send(Action::RetryInput { input });
        }
    }

    fn replace(&mut self, ui: &mut egui::Ui, input: InputId) {
        let menu = ui.menu_button(RichText::new("Source").small(), |ui| self.sources.menu(ui));
        if menu.response.clicked() {
            self.sources.find_devices();
        }
        menu.response
            .on_hover_text("Show something else and keep the name, place, look and sound");
        if let Some((_, source)) = menu.inner.flatten() {
            self.session.link.send(Action::SetSource { input, source });
        }
    }

    fn tile_controls(&mut self, ui: &mut egui::Ui, show: &Show, input: &Input) {
        let mut muted = input.audio.muted;
        if ui
            .toggle_value(&mut muted, "M")
            .on_hover_text("Mute")
            .changed()
        {
            self.session.link.send(Action::SetAudio {
                input: input.id,
                audio: AudioChannel {
                    muted,
                    ..input.audio
                },
            });
        }
        let mut solo = input.audio.solo;
        if ui
            .toggle_value(&mut solo, "S")
            .on_hover_text("Solo")
            .changed()
        {
            self.session.link.send(Action::SetAudio {
                input: input.id,
                audio: AudioChannel {
                    solo,
                    ..input.audio
                },
            });
        }
        if let Some(action) = self.shots.menu(ui, input) {
            self.session.link.send(action);
        }
        if let Some(action) = self.ptz.menu(ui, input) {
            self.session.link.send(action);
        }
        if let InputSource::Video { playback, .. }
        | InputSource::ImageSequence { playback, .. }
        | InputSource::Audio { playback, .. }
        | InputSource::Playlist { playback, .. } = input.source
        {
            self.transport(ui, input.id, playback);
        }
        if input.source.mix().is_some() {
            self.mixes.button(ui, input.id);
        }
        if matches!(input.source, InputSource::Graphic { .. })
            && ui
                .small_button("Next")
                .on_hover_text("Next step of the graphic")
                .clicked()
        {
            let input = input.id;
            self.session.link.send(Action::NextGraphicStep { input });
        }
        if let InputSource::Guest { key, waiting } = &input.source {
            let hint = "Send this to one person, who joins with a browser";
            if ui.small_button("Copy link").on_hover_text(hint).clicked() {
                match self.guests.link(key) {
                    Ok(link) => ui.ctx().copy_text(link),
                    Err(e) => self.notice = Some(e.to_owned()),
                }
            }
            let on_air = show.tallies().program.contains(&input.id);
            let written = self.chats.menu(ui, input.id, show.guest_messages(input.id));
            let door = crate::guests::door(ui, input.id, *waiting, on_air);
            for action in door.into_iter().chain(written) {
                self.session.link.send(action);
            }
        }
        if let Some(timer) = show.timers().iter().find(|t| t.input == input.id) {
            self.timer_buttons(ui, timer);
        }
    }

    fn editor(&mut self, ctx: &egui::Context, show: &Show) {
        let Some((original, draft)) = &mut self.editing else {
            return;
        };
        let input = draft.id;
        let Some(current) = show.input(input) else {
            self.editing = None;
            return;
        };
        let mut open = true;
        let mut close = false;
        egui::Window::new("Edit input")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                let room = ui.ctx().content_rect().height() - 120.0;
                egui::ScrollArea::vertical()
                    .max_height(room)
                    .show(ui, |ui| {
                        ui.label("Name");
                        ui.text_edit_singleline(&mut draft.name);
                        if let InputSource::Title { title } = &mut draft.source {
                            ui.separator();
                            title_controls(ui, title, show);
                            let applied =
                                (&current.name, &current.source) == (&draft.name, &draft.source);
                            if share_button(ui, applied)
                                && let Some(path) = rfd::FileDialog::new()
                                    .add_filter("Mixora title", &[Title::FILE])
                                    .set_file_name(format!("{}.{}", draft.name, Title::FILE))
                                    .save_file()
                            {
                                self.session.link.send(Action::SaveTitle { input, path });
                            }
                        }
                        if let InputSource::Graphic { graphic } = &mut draft.source {
                            ui.separator();
                            graphic::controls(ui, graphic);
                        }
                        if let InputSource::Playlist { playlist, .. } = &mut draft.source {
                            ui.separator();
                            playlist::controls(ui, playlist);
                        }
                        if let InputSource::VirtualSet { set } = &mut draft.source {
                            ui.separator();
                            virtual_set::controls(ui, set);
                        }
                        if !matches!(
                            current.source,
                            InputSource::Audio { .. } | InputSource::AudioDevice { .. }
                        ) {
                            let error = picture_controls(ui, draft, show);
                            self.notice = error.or(self.notice.take());
                        }
                        ui.separator();
                        backup_control(ui, input, &mut draft.backup, show);
                        ui.separator();
                        ui.label("Audio");
                        ui.checkbox(&mut draft.audio.follow_video, "Heard only while on Program");
                        ui.add(
                            egui::DragValue::new(&mut draft.audio.delay_ms)
                                .range(0..=AudioChannel::MAX_DELAY_MS)
                                .prefix("Delay ")
                                .suffix(" ms"),
                        );
                        sound_controls(ui, &mut draft.audio);
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    let valid = !draft.name.trim().is_empty() && draft.transform.is_valid();
                    if ui.add_enabled(valid, egui::Button::new("Apply")).clicked() {
                        for action in edits(original, draft, &current.audio) {
                            self.session.link.send(action);
                        }
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                    let on_air = show.program().into_iter();
                    let on_air = on_air.chain(show.overlays().iter().copied().flatten());
                    let live = show.shown(on_air).contains(&input);
                    if ui
                        .add_enabled(!live, egui::Button::new("Remove input"))
                        .on_disabled_hover_text("Take this input off Program and overlays first")
                        .clicked()
                    {
                        self.session.link.send(Action::RemoveInput { input });
                        close = true;
                    }
                });
            });
        if close || !open {
            self.editing = None;
        }
    }

    fn fader(&self, ui: &mut egui::Ui, input: &Input) {
        let mut gain_db = input.audio.gain_db;
        ui.spacing_mut().slider_width = ui.available_width();
        let fader = egui::Slider::new(
            &mut gain_db,
            AudioChannel::MIN_GAIN_DB..=AudioChannel::MAX_GAIN_DB,
        )
        .show_value(false);
        if ui
            .add(fader)
            .on_hover_text(format!("{gain_db:.1} dB"))
            .changed()
        {
            self.session.link.send(Action::SetAudio {
                input: input.id,
                audio: AudioChannel {
                    gain_db,
                    ..input.audio
                },
            });
        }
    }

    fn transport(&self, ui: &mut egui::Ui, input: InputId, playback: Playback) {
        let mut next = playback;
        let label = if playback.playing { "⏸" } else { "▶" };
        if ui.button(label).on_hover_text("Play / pause").clicked() {
            next.playing = !playback.playing;
        }
        ui.toggle_value(&mut next.looping, "🔁")
            .on_hover_text("Loop");
        if next != playback {
            self.session.link.send(Action::SetPlayback {
                input,
                playback: next,
            });
        }
        if ui.button("⏮").on_hover_text("Restart").clicked() {
            self.session.link.send(Action::Seek {
                input,
                position_ms: 0,
            });
        }
    }

    fn timer_buttons(&self, ui: &mut egui::Ui, timer: &TimerState) {
        let input = timer.input;
        let (label, action) = if timer.running {
            ("⏸", Action::StopTimer { input })
        } else {
            ("▶", Action::StartTimer { input })
        };
        if ui
            .button(label)
            .on_hover_text("Start / stop the timer")
            .clicked()
        {
            self.session.link.send(action);
        }
        if ui.button("⏮").on_hover_text("Reset the timer").clicked() {
            self.session.link.send(Action::ResetTimer { input });
        }
    }

    fn screens(&self, ui: &mut egui::Ui, show: &Show) {
        let mut action = None;
        form_menu(ui, "Screens", |ui| {
            action = screens::screens(ui, show);
            ui.separator();
            ui.strong("Multiview");
            action = action.take().or(screens::multiview(ui, show));
            ui.separator();
            ui.strong("Send over the network (OMT)");
            action = action.take().or(screens::omt(ui, show));
        });
        if let Some(action) = action {
            self.session.link.send(action);
        }
    }

    fn auto(&self) -> Action {
        Action::Transition {
            kind: self.kind,
            duration_ms: self.duration_ms,
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context, show: &Show) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let mut layout = None;
        ctx.input(|i| {
            for event in &i.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } = event
                {
                    let bound = self.bindings.iter().find(|b| b.matches(*key, *modifiers));
                    if let Some(binding) = bound {
                        match binding.target() {
                            Target::Action(action) => self.session.link.send(action.clone()),
                            Target::Layout(name) => layout = Some(name.clone()),
                        }
                    } else if let Some(command) = keymap::command(*key, *modifiers) {
                        self.run(command, show);
                    }
                }
            }
        });
        if let Some(name) = layout {
            self.layouts.show(&name);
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
            self.session.link.send(action);
        }
    }

    fn select(&self, tile: &egui::Response, input: InputId) {
        if tile.double_clicked() {
            self.session.link.send(Action::SetProgram { input });
        } else if tile.clicked() {
            self.session.link.send(Action::SetPreview { input });
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // The monitors change every engine frame without egui knowing.
        ui.ctx().request_repaint();
        ui.ctx().set_theme(self.layouts.theme());
        let snapshot = self.session.link.snapshot();
        self.shortcuts(ui.ctx(), &snapshot.show);
        self.guests
            .update(&snapshot.show, || self.session.controller());
        egui::Panel::top("status").show(ui, |ui| self.status(ui, &snapshot));
        egui::Panel::bottom("health").show(ui, |ui| health(ui, &snapshot));
        // Not a panel, so nothing can push Cut out of sight.
        egui::Panel::bottom("transition").show(ui, |ui| self.transition(ui, &snapshot.show));
        egui::CentralPanel::default()
            .frame(egui::Frame::central_panel(ui.style()).inner_margin(0.0))
            .show(ui, |ui| self.panels(ui, &snapshot));
        self.editor(ui.ctx(), &snapshot.show);
        self.new_show(ui.ctx());
        for action in self.automation.window(ui.ctx(), &snapshot.show) {
            self.session.link.send(action);
        }
        for action in self.scripts.window(ui.ctx(), &snapshot.show) {
            self.session.link.send(action);
        }
        if let Some(action) = self.rundown.window(ui.ctx(), &snapshot.show) {
            self.session.link.send(action);
        }
        for action in self.instant.window(ui.ctx(), &snapshot.show) {
            self.session.link.send(action);
        }
        for action in self.mixes.windows(ui.ctx(), &snapshot.show) {
            self.session.link.send(action);
        }
        for action in self.missing.window(ui.ctx(), &snapshot.missing) {
            self.session.link.send(action);
        }
        for action in self.data.window(ui.ctx(), &snapshot.show) {
            self.session.link.send(action);
        }
        self.plugin_windows(ui.ctx(), &snapshot.show);
        for action in screens::windows(ui.ctx(), &snapshot.show, &self.session) {
            self.session.link.send(action);
        }
    }
}

/// A small picture in the top right corner.
const NEW_LAYER: Transform = Transform {
    x: 0.32,
    y: -0.32,
    scale: 0.3,
    ..Transform::IDENTITY
};
const REPLAYS: [u32; 4] = [30, 60, 120, 300];
const CLIPS: [u32; 3] = [10, 30, 60];

fn length_name(seconds: u32) -> String {
    if seconds >= 60 && seconds.is_multiple_of(60) {
        format!("{} min", seconds / 60)
    } else {
        format!("{seconds} s")
    }
}

pub fn form_config() -> egui::containers::menu::MenuConfig {
    egui::containers::menu::MenuConfig::new()
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
}

/// A menu that stays open while its fields are clicked and typed in.
/// Inside a menu it is a submenu, as a second popup would close the first.
pub fn form_menu<R>(
    ui: &mut egui::Ui,
    label: &str,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> (egui::Response, Option<egui::InnerResponse<R>>) {
    use egui::containers::menu::{MenuButton, SubMenuButton, is_in_menu};
    if is_in_menu(ui) {
        let button = SubMenuButton::new(label).config(form_config());
        button.ui(ui, content)
    } else {
        MenuButton::new(label).config(form_config()).ui(ui, content)
    }
}

/// A list to pick one thing from, in a panel or a menu.
pub fn drop_down<R>(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    picked: &str,
    choices: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::Response {
    if egui::containers::menu::is_in_menu(ui) {
        return form_menu(ui, picked, choices).0;
    }
    egui::ComboBox::from_id_salt(id)
        .selected_text(picked)
        .show_ui(ui, choices)
        .response
}

fn recording_summary(outputs: &mixora_core::Outputs) -> Option<String> {
    if let Some((&id, _)) = outputs.finalizing.first_key_value() {
        return Some(if outputs.finalizing.len() == 1 {
            format!("Saving #{id}…")
        } else {
            format!("Saving {} files…", outputs.finalizing.len())
        });
    }
    let last = outputs.last_recording.as_ref()?;
    let status = if last.error.is_some() {
        "Save failed"
    } else {
        "Saved"
    };
    Some(format!("{status} #{}", last.recording_id))
}

fn recording_history(ui: &mut egui::Ui, outputs: &mixora_core::Outputs) {
    let Some(summary) = recording_summary(outputs) else {
        return;
    };
    ui.menu_button(summary, |ui| {
        ui.strong("Recording history");
        ui.separator();
        egui::ScrollArea::vertical()
            .max_height(300.0)
            .show(ui, |ui| {
                for (id, path) in &outputs.finalizing {
                    ui.label(format!("Saving #{id} · {}", path.display()));
                }
                for result in outputs.recording_results() {
                    let id = result.recording_id;
                    let path = result.path.display();
                    if let Some(reason) = &result.error {
                        ui.colored_label(
                            ui.visuals().error_fg_color,
                            format!("Failed #{id} · {path}"),
                        );
                        ui.small(reason);
                    } else {
                        ui.label(format!("Saved #{id} · {path}"));
                    }
                }
            });
    });
}

/// The stream button's label and one line per destination, in configured order.
fn stream_status(destinations: &[DestinationStatus]) -> (String, Vec<String>) {
    let sending = destinations
        .iter()
        .filter(|&&s| s == DestinationStatus::Transmitting)
        .count();
    let lines = (1..)
        .zip(destinations)
        .map(|(number, status)| format!("Destination {number} · {status:?}"))
        .collect();
    let label = format!("■ Stop stream ({sending}/{} sending)", destinations.len());
    (label, lines)
}

fn placement(ui: &mut egui::Ui, transform: &mut Transform) {
    ui.separator();
    ui.label("Position and size");
    ui.horizontal(|ui| {
        ui.add(
            egui::DragValue::new(&mut transform.x)
                .speed(0.005)
                .prefix("X "),
        );
        ui.add(
            egui::DragValue::new(&mut transform.y)
                .speed(0.005)
                .prefix("Y "),
        );
    });
    ui.horizontal(|ui| {
        ui.add(
            egui::DragValue::new(&mut transform.scale)
                .speed(0.01)
                .prefix("Zoom ")
                .range(0.001..=Transform::MAX_SCALE),
        );
        ui.add(
            egui::DragValue::new(&mut transform.rotation)
                .speed(0.5)
                .suffix("°")
                .prefix("Rotate "),
        );
    });
    ui.label("Crop bounds (0–1)");
    let crop = &mut transform.crop;
    for (left, a, right, b) in [
        ("Left ", &mut crop.left, "Right ", &mut crop.right),
        ("Top ", &mut crop.top, "Bottom ", &mut crop.bottom),
    ] {
        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(a)
                    .speed(0.005)
                    .range(0.0..=1.0)
                    .prefix(left),
            );
            ui.add(
                egui::DragValue::new(b)
                    .speed(0.005)
                    .range(0.0..=1.0)
                    .prefix(right),
            );
        });
    }
    if ui.button("Reset placement").clicked() {
        *transform = Transform::IDENTITY;
    }
    if !transform.is_valid() {
        ui.colored_label(
            ui.visuals().error_fg_color,
            "Keep left below right and top below bottom.",
        );
    }
}

/// Gives an error to show.
fn picture_controls(ui: &mut egui::Ui, draft: &mut Input, show: &Show) -> Option<String> {
    placement(ui, &mut draft.transform);
    ui.separator();
    color_controls(ui, &mut draft.color);
    ui.separator();
    key_controls(ui, &mut draft.key);
    ui.separator();
    let error = custom::effect(ui, &mut draft.effect);
    ui.separator();
    layer_controls(ui, draft, show);
    error
}

fn color_controls(ui: &mut egui::Ui, color: &mut ColorCorrection) {
    ui.label("Colour");
    let factor = 0.0..=ColorCorrection::MAX_FACTOR;
    let drag = |value, range| egui::DragValue::new(value).speed(0.01).range(range);
    ui.horizontal(|ui| {
        ui.add(drag(&mut color.brightness, -1.0..=1.0).prefix("Brightness "));
        ui.add(drag(&mut color.contrast, factor.clone()).prefix("Contrast "));
    });
    ui.horizontal(|ui| {
        ui.add(drag(&mut color.saturation, factor.clone()).prefix("Saturation "));
        let gamma = ColorCorrection::MIN_GAMMA..=ColorCorrection::MAX_FACTOR;
        ui.add(drag(&mut color.gamma, gamma).prefix("Gamma "));
    });
    ui.horizontal(|ui| {
        for (name, value) in ["Red ", "Green ", "Blue "].into_iter().zip(&mut color.gain) {
            ui.add(drag(value, factor.clone()).prefix(name));
        }
    });
    if ui.button("Reset colour").clicked() {
        *color = ColorCorrection::NEUTRAL;
    }
}

fn edits(original: &Input, draft: &Input, current: &AudioChannel) -> Vec<Action> {
    let input = draft.id;
    let mut actions = Vec::new();
    if draft.name != original.name {
        actions.push(Action::RenameInput {
            input,
            name: draft.name.clone(),
        });
    }
    if draft.transform != original.transform {
        actions.push(Action::SetTransform {
            input,
            transform: draft.transform,
        });
    }
    if let InputSource::Title { title } = &draft.source
        && draft.source != original.source
    {
        actions.push(Action::SetTitle {
            input,
            title: title.clone(),
        });
    }
    actions.extend(playlist::edit(input, &original.source, &draft.source));
    actions.extend(graphic::edit(input, &original.source, &draft.source));
    actions.extend(virtual_set::edit(input, &original.source, &draft.source));
    if draft.color != original.color {
        actions.push(Action::SetColor {
            input,
            color: draft.color,
        });
    }
    if draft.key != original.key {
        actions.push(Action::SetKey {
            input,
            key: draft.key,
        });
    }
    actions.extend(custom::edit(
        input,
        original.effect.as_ref(),
        draft.effect.as_ref(),
    ));
    if draft.layers != original.layers {
        actions.push(Action::SetLayers {
            input,
            layers: draft.layers.clone(),
        });
    }
    if draft.backup != original.backup {
        actions.push(Action::SetBackup {
            input,
            backup: draft.backup,
        });
    }
    let audio = AudioChannel {
        follow_video: draft.audio.follow_video,
        delay_ms: draft.audio.delay_ms,
        eq: draft.audio.eq,
        gate_db: draft.audio.gate_db,
        compressor: draft.audio.compressor,
        ..*current
    };
    if audio != *current {
        actions.push(Action::SetAudio { input, audio });
    }
    actions
}

fn backup_control(ui: &mut egui::Ui, own: InputId, backup: &mut Option<InputId>, show: &Show) {
    ui.horizontal(|ui| {
        ui.label("If it fails on air, show");
        let picked = backup.and_then(|id| show.input(id));
        let picked = picked.map_or("Nothing else", |i| i.name.as_str());
        drop_down(ui, "backup", picked, |ui| {
            ui.selectable_value(backup, None, "Nothing else");
            for input in show.inputs().iter().filter(|i| i.id != own) {
                ui.selectable_value(backup, Some(input.id), &input.name);
            }
        })
        .on_hover_text("Backup input");
    });
}

fn layer_controls(ui: &mut egui::Ui, draft: &mut Input, show: &Show) {
    let in_set = draft.source.virtual_set().is_some();
    let (own, layers) = (draft.id, &mut draft.layers);
    let name = |id| show.input(id).map_or("Removed", |i| i.name.as_str());
    ui.label("Layers on top of this input");
    let (mut removed, mut raised) = (None, None);
    let count = layers.len();
    for (index, layer) in layers.iter_mut().enumerate().rev() {
        egui::CollapsingHeader::new(name(layer.input))
            .id_salt(("layer", index))
            .show(ui, |ui| {
                placement(ui, &mut layer.transform);
                if in_set {
                    virtual_set::distance(ui, layer);
                }
                ui.horizontal(|ui| {
                    let top = index + 1 == count;
                    if ui.add_enabled(!top, egui::Button::new("Move up")).clicked() {
                        raised = Some(index);
                    }
                    if ui.button("Remove layer").clicked() {
                        removed = Some(index);
                    }
                });
            });
    }
    if let Some(index) = raised {
        layers.swap(index, index + 1);
    }
    if let Some(index) = removed {
        layers.remove(index);
    }
    ui.menu_button("+ Layer", |ui| {
        let others = show.inputs().iter().filter(|i| {
            let sound = matches!(
                i.source,
                InputSource::Audio { .. } | InputSource::AudioDevice { .. }
            );
            !sound && !show.shown([i.id]).contains(&own)
        });
        for input in others {
            if ui.button(&input.name).clicked() {
                let place = if in_set {
                    Transform::IDENTITY
                } else {
                    NEW_LAYER
                };
                layers.push(InputLayer::new(input.id, place));
                ui.close();
            }
        }
    });
}

fn title_drag(value: &mut f32, range: std::ops::RangeInclusive<f32>) -> egui::DragValue<'_> {
    egui::DragValue::new(value).speed(0.002).range(range)
}

fn area_controls(ui: &mut egui::Ui, [x, y, width, height]: [&mut f32; 4]) {
    ui.add(title_drag(x, -1.0..=2.0).prefix("X "));
    ui.add(title_drag(y, -1.0..=2.0).prefix("Y "));
    ui.add(title_drag(width, 0.0..=2.0).prefix("Width "));
    ui.add(title_drag(height, 0.0..=2.0).prefix("Height "));
}

fn title_controls(ui: &mut egui::Ui, title: &mut Title, show: &Show) {
    let mut removed = None;
    egui::ScrollArea::vertical()
        .max_height(280.0)
        .show(ui, |ui| {
            for (index, item) in title.items.iter_mut().enumerate() {
                if let Some(text) = item.text_mut() {
                    ui.add(egui::TextEdit::multiline(text).desired_rows(1));
                }
                ui.horizontal(|ui| {
                    match item {
                        TitleItem::Text {
                            x,
                            y,
                            size,
                            color,
                            bold,
                            align,
                            ..
                        } => {
                            ui.color_edit_button_srgba_unmultiplied(&mut color.0);
                            ui.add(title_drag(x, -1.0..=2.0).prefix("X "));
                            ui.add(title_drag(y, -1.0..=2.0).prefix("Y "));
                            ui.add(title_drag(size, Title::MIN_SIZE..=1.0).prefix("Size "));
                            ui.toggle_value(bold, "Bold");
                            for (name, value) in [
                                ("Left", Align::Left),
                                ("Center", Align::Center),
                                ("Right", Align::Right),
                            ] {
                                ui.selectable_value(align, value, name);
                            }
                        }
                        TitleItem::Ticker(ticker) => {
                            let messages = "Runs right to left. Each line is one message";
                            ui.label("Ticker").on_hover_text(messages);
                            ui.color_edit_button_srgba_unmultiplied(&mut ticker.color.0);
                            ui.add(title_drag(&mut ticker.x, -1.0..=2.0).prefix("X "));
                            ui.add(title_drag(&mut ticker.y, -1.0..=2.0).prefix("Y "));
                            ui.add(title_drag(&mut ticker.width, 0.0..=2.0).prefix("Width "));
                            let sizes = Title::MIN_SIZE..=Ticker::MAX_SIZE;
                            ui.add(title_drag(&mut ticker.size, sizes).prefix("Size "));
                            let speeds = 0.0..=Ticker::MAX_SPEED;
                            ui.add(title_drag(&mut ticker.speed, speeds).prefix("Speed "));
                            ui.toggle_value(&mut ticker.bold, "Bold");
                        }
                        TitleItem::Box {
                            x,
                            y,
                            width,
                            height,
                            color,
                            ..
                        } => {
                            ui.label("Box");
                            ui.color_edit_button_srgba_unmultiplied(&mut color.0);
                            area_controls(ui, [x, y, width, height]);
                        }
                        TitleItem::Image {
                            path,
                            x,
                            y,
                            width,
                            height,
                            ..
                        } => {
                            let name = path.file_name().unwrap_or_default().to_string_lossy();
                            if ui.button(name).on_hover_text("Choose another").clicked()
                                && let Some((_, chosen)) = pick("Image", IMAGES)
                            {
                                *path = chosen;
                            }
                            area_controls(ui, [x, y, width, height]);
                        }
                    }
                    motion::menu(ui, item.motion_mut());
                    if ui.small_button("Remove").clicked() {
                        removed = Some(index);
                    }
                });
            }
        });
    if let Some(index) = removed {
        title.items.remove(index);
    }
    if title.has_timer() {
        timer_controls(ui, &mut title.timer);
    }
    title_buttons(ui, title, show);
    if !title.items.is_empty() {
        motion::buttons(ui, title);
    }
}

fn share_button(ui: &mut egui::Ui, applied: bool) -> bool {
    ui.add_enabled(applied, egui::Button::new("Save as a file…"))
        .on_hover_text("Share this design, with its pictures, as one file")
        .on_disabled_hover_text("Apply your changes first")
        .clicked()
}

fn title_buttons(ui: &mut egui::Ui, title: &mut Title, show: &Show) {
    ui.add_enabled_ui(title.items.len() < Title::MAX_ITEMS, |ui| {
        ui.horizontal(|ui| {
            for (name, text) in [
                ("+ Text", "Text"),
                ("+ Timer", "{timer}"),
                ("+ Clock", "{time}"),
            ] {
                if ui.button(name).clicked() {
                    title.items.push(TitleItem::Text {
                        text: text.into(),
                        x: 0.5,
                        y: 0.4,
                        size: 0.1,
                        color: Rgba([255; 4]),
                        bold: false,
                        align: Align::Center,
                        font: String::new(),
                        motion: Motion::default(),
                    });
                }
            }
            data::insert(ui, title, show);
            if ui.button("+ Ticker").clicked() {
                title.items.push(TitleItem::Ticker(Ticker {
                    text: "First message\nSecond message".into(),
                    ..Ticker::default()
                }));
            }
            if ui.button("+ Box").clicked() {
                title.items.push(TitleItem::Box {
                    x: 0.25,
                    y: 0.35,
                    width: 0.5,
                    height: 0.2,
                    color: Rgba([16, 20, 28, 225]),
                    motion: Motion::default(),
                });
            }
            if ui.button("+ Image…").clicked()
                && let Some((_, path)) = pick("Image", IMAGES)
            {
                title.items.push(TitleItem::Image {
                    path,
                    x: 0.4,
                    y: 0.4,
                    width: 0.2,
                    height: 0.2,
                    motion: Motion::default(),
                });
            }
        });
    });
}

fn timer_controls(ui: &mut egui::Ui, timer: &mut Timer) {
    ui.horizontal(|ui| {
        ui.label("Timer");
        ui.selectable_value(&mut timer.count, Count::Down, "Counts down from");
        ui.selectable_value(&mut timer.count, Count::Up, "Counts up to");
        let seconds = timer.length_ms / 1000;
        let (mut minutes, mut rest) = (seconds / 60, seconds % 60);
        let most = Timer::MAX_LENGTH_MS / 60_000 - 1;
        let changed = ui
            .add(
                egui::DragValue::new(&mut minutes)
                    .range(0..=most)
                    .suffix(" min"),
            )
            .changed()
            | ui.add(egui::DragValue::new(&mut rest).range(0..=59).suffix(" s"))
                .changed();
        if changed {
            timer.length_ms = (minutes * 60 + rest) * 1000;
        }
        if timer.count == Count::Up && timer.length_ms == 0 {
            ui.weak("no end");
        }
    });
}

fn sound_controls(ui: &mut egui::Ui, audio: &mut AudioChannel) {
    let db = |value, range| {
        egui::DragValue::new(value)
            .speed(0.1)
            .range(range)
            .suffix(" dB")
    };
    let eq = &mut audio.eq;
    ui.horizontal(|ui| {
        for (name, value) in [
            ("Bass ", &mut eq.low_db),
            ("Middle ", &mut eq.mid_db),
            ("Treble ", &mut eq.high_db),
        ] {
            ui.add(db(value, -Equalizer::MAX_DB..=Equalizer::MAX_DB).prefix(name));
        }
    });
    ui.horizontal(|ui| {
        let mut on = audio.gate_db.is_some();
        if ui.checkbox(&mut on, "Noise gate").changed() {
            audio.gate_db = on.then_some(-50.0);
        }
        if let Some(gate) = &mut audio.gate_db {
            ui.add(db(gate, AudioChannel::MIN_GATE_DB..=0.0).prefix("Silent below "));
        }
    });
    let mut on = audio.compressor.is_some();
    if ui.checkbox(&mut on, "Compressor").changed() {
        audio.compressor = on.then(Compressor::default);
    }
    if let Some(compressor) = &mut audio.compressor {
        ui.horizontal(|ui| {
            let threshold = Compressor::MIN_THRESHOLD_DB..=0.0;
            ui.add(db(&mut compressor.threshold_db, threshold).prefix("Above "));
            ui.add(
                egui::DragValue::new(&mut compressor.ratio)
                    .speed(0.1)
                    .range(1.0..=Compressor::MAX_RATIO)
                    .prefix("Ratio ")
                    .suffix(":1"),
            );
            let makeup = 0.0..=Compressor::MAX_MAKEUP_DB;
            ui.add(db(&mut compressor.makeup_db, makeup).prefix("Make up "));
        });
    }
}

fn slider<'a>(value: &'a mut f32, name: &str) -> egui::Slider<'a> {
    egui::Slider::new(value, 0.0..=1.0).text(name)
}

fn key_controls(ui: &mut egui::Ui, key: &mut Key) {
    ui.horizontal(|ui| {
        ui.label("Key");
        for (name, preset) in [
            ("None", Key::None),
            ("Colour", Key::GREEN_SCREEN),
            ("Brightness", Key::BLACK),
        ] {
            let active = std::mem::discriminant(key) == std::mem::discriminant(&preset);
            if ui.selectable_label(active, name).clicked() && !active {
                *key = preset;
            }
        }
    });
    match key {
        Key::None => {}
        Key::Chroma {
            color,
            similarity,
            smoothness,
            spill,
        } => {
            let [r, g, b, _] = color.0;
            let mut rgb = [r, g, b];
            if ui.color_edit_button_srgb(&mut rgb).changed() {
                *color = Rgba([rgb[0], rgb[1], rgb[2], 255]);
            }
            ui.add(slider(similarity, "Range"));
            ui.add(slider(smoothness, "Softness"));
            ui.add(slider(spill, "Spill removal"));
        }
        Key::Luma {
            low,
            high,
            smoothness,
        } => {
            ui.add(slider(low, "Darkest kept"));
            let kept = *low..=1.0;
            ui.add(egui::Slider::new(high, kept).text("Brightest kept"));
            ui.add(slider(smoothness, "Softness"));
        }
    }
}

fn monitor(ui: &mut egui::Ui, label: &str, color: Color32, texture: egui::TextureId, aspect: f32) {
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(label).color(color).strong());
        let size = fit(ui.available_size(), aspect);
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

/// How many input tiles fit side by side.
fn columns(width: f32, gap: f32) -> usize {
    // The frame around a tile adds a margin and a border on each side.
    let tile = TILE_WIDTH + 16.0 + gap;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let fit = ((width + gap) / tile) as usize;
    fit.max(1)
}

/// Largest size with `aspect` that fits in `area`.
pub fn fit(area: egui::Vec2, aspect: f32) -> egui::Vec2 {
    let width = area.x.min(area.y * aspect);
    egui::vec2(width, width / aspect)
}

fn health(ui: &mut egui::Ui, snapshot: &Snapshot) {
    let health = snapshot.health;
    let rate = snapshot.show.format().frame_rate;
    ui.horizontal(|ui| {
        ui.small(format!(
            "{} @ {:.2} fps",
            format_size(&snapshot.show),
            f64::from(rate.num) / f64::from(rate.den)
        ));
        ui.separator();
        ui.small(format!(
            "Render {:.2?} (max {:.2?})",
            health.render, health.render_max
        ));
        ui.separator();
        let dropped = format!("Dropped {}", health.dropped);
        if health.dropped > 0 {
            ui.small(RichText::new(dropped).color(ui.visuals().warn_fg_color));
        } else {
            ui.small(dropped);
        }
        ui.separator();
        for (label, depth) in [
            ("Record", snapshot.diagnostics.recording_queue),
            ("Stream", snapshot.diagnostics.streaming_queue),
        ] {
            if let Some((waiting, capacity)) = depth {
                let mut text = RichText::new(format!("{label} queue {waiting}/{capacity}"));
                if waiting >= capacity {
                    text = text.color(ui.visuals().warn_fg_color);
                }
                ui.small(text)
                    .on_hover_text("Frames awaiting encoding. A full queue can drop frames.");
                ui.separator();
            }
        }
        ui.menu_button("Timing", |ui| {
            let frames = snapshot.diagnostics.frames;
            ui.label(format!(
                "Media preparation · mean {:.2?} · max {:.2?}",
                frames.media_mean(),
                frames.media_max
            ));
            ui.label(format!(
                "Missed slots · wake {} · commands {} · media {} · render {}",
                frames.wake_misses,
                frames.command_misses,
                frames.media_misses,
                frames.render_misses
            ));
            for input in snapshot.show.inputs() {
                if let Some(s) = snapshot.diagnostics.sources.get(&input.id) {
                    let age = s
                        .age_ms
                        .map_or_else(|| "no video".into(), |ms| format!("{ms} ms ago"));
                    let late = s.late.map_or_else(String::new, |n| format!(" · {n} late"));
                    ui.label(format!(
                        "{} · {} frames · {} replaced{late} · {age}",
                        input.name, s.received, s.replaced
                    ));
                }
            }
            for (name, stats) in [
                ("Record", snapshot.diagnostics.recording),
                ("Stream", snapshot.diagnostics.streaming),
            ] {
                if let Some(s) = stats {
                    let skew = s
                        .skew_ms()
                        .map_or_else(|| "pending".into(), |ms| format!("{ms:+} ms"));
                    ui.label(format!(
                        "{name} · {} · {} submitted · {} skipped · audio lead {skew}",
                        s.video_factory, s.submitted, s.skipped
                    ));
                }
            }
        });
        ui.small("Master");
        meter(ui, snapshot.meters.master, 120.0);
        let loudness = buses::loudness_of(snapshot, AudioBus::Master);
        ui.monospace(buses::lufs(loudness.short_term))
            .on_hover_text(buses::loudness_details(loudness));
    });
}

fn format_size(show: &Show) -> String {
    let format = show.format();
    format!("{}x{}", format.width, format.height)
}

pub const IMAGES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
pub const VIDEOS: &[&str] = &["mp4", "mov", "mkv", "webm", "avi", "m4v"];
pub const AUDIO: &[&str] = &["wav", "mp3", "flac", "ogg", "opus", "m4a", "aac"];
const RECORDINGS: [(&str, Codec, &[&str], &str); 2] = [
    (
        "H.264 (MP4, MOV, MKV)…",
        Codec::H264,
        &["mp4", "mov", "mkv"],
        "recording.mp4",
    ),
    (
        "ProRes for editing (MOV)…",
        Codec::ProRes,
        &["mov"],
        "recording.mov",
    ),
];

/// Lowest level a meter shows.
const METER_FLOOR_DB: f32 = -60.0;

/// A horizontal peak meter: green, yellow from -12 dB, red from -3 dB.
pub fn meter(ui: &mut egui::Ui, level: Level, width: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 6.0), Sense::hover());
    let painter = ui.painter();
    let empty = ui.visuals().widgets.noninteractive.bg_stroke.color;
    painter.rect_filled(rect, 1.0, empty);
    let fill = ((level.peak_db - METER_FLOOR_DB) / -METER_FLOOR_DB).clamp(0.0, 1.0);
    let color = if level.peak_db > -3.0 {
        PROGRAM
    } else if level.peak_db > -12.0 {
        Color32::from_rgb(210, 170, 40)
    } else {
        PREVIEW
    };
    let mut bar = rect;
    bar.set_width(rect.width() * fill);
    painter.rect_filled(bar, 1.0, color);
}

fn effect_menu(ui: &mut egui::Ui, title: &str, kind: &mut TransitionKind, duration_ms: &mut u32) {
    let effect = if *duration_ms == 0 {
        "Instantly".to_owned()
    } else {
        button_name(TransitionButton {
            kind: *kind,
            duration_ms: *duration_ms,
        })
    };
    let button = egui::containers::menu::SubMenuButton::new(format!("{title}: {effect}"));
    button.config(form_config()).ui(ui, |ui| {
        for (value, name) in KINDS {
            // These need an outgoing input, which an overlay does not have.
            let pairs = [TransitionKind::AlphaFade, TransitionKind::Merge];
            if !pairs.contains(&value) && ui.selectable_value(kind, value, name).clicked() {
                *duration_ms = (*duration_ms).max(500);
            }
        }
        ui.add(
            egui::DragValue::new(duration_ms)
                .range(0..=10_000)
                .speed(10)
                .suffix(" ms"),
        );
    });
}

/// Asks for a media file; the input is named after the file.
pub fn pick(kind: &str, extensions: &[&str]) -> Option<(String, PathBuf)> {
    let path = rfd::FileDialog::new()
        .add_filter(kind, extensions)
        .pick_file()?;
    let name = path.file_stem()?.to_string_lossy().into_owned();
    Some((name, path))
}

fn midi_status(ui: &mut egui::Ui, status: &mixora_control::MidiStatus) {
    if status.devices.is_empty() {
        ui.label("No MIDI controller is connected");
    }
    for device in &status.devices {
        ui.label(device);
    }
    if let Some(last) = &status.last {
        ui.separator();
        ui.label(last);
    }
}

fn show_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("Mixora show", &["json"])
}

pub fn kind_name(kind: TransitionKind) -> String {
    if let TransitionKind::Stinger(slot) = kind {
        return format!("Stinger {slot}");
    }
    if let TransitionKind::Custom(slot) = kind {
        return format!("Custom {slot}");
    }
    let name = KINDS.iter().find(|(k, _)| *k == kind);
    name.map_or("Fade", |(_, name)| name).to_owned()
}

fn button_name(button: TransitionButton) -> String {
    if matches!(button.kind, TransitionKind::Stinger(_)) {
        return kind_name(button.kind);
    }
    let seconds = f64::from(button.duration_ms) / 1000.0;
    format!("{} {seconds} s", kind_name(button.kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_symbol_is_in_the_bundled_fonts() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
            let path = file.unwrap().path();
            for symbol in std::fs::read_to_string(&path).unwrap().chars() {
                let drawn = symbol.is_ascii()
                    || ctx.fonts_mut(|fonts| fonts.has_glyph(&egui::FontId::default(), symbol));
                assert!(drawn, "{symbol} in {}", path.display());
            }
        }
    }

    #[test]
    fn transition_buttons_name_their_effect_and_time() {
        let name = |kind, duration_ms| button_name(TransitionButton { kind, duration_ms });
        assert_eq!(name(TransitionKind::Fade, 1000), "Fade 1 s");
        assert_eq!(name(TransitionKind::Fly, 250), "Fly 0.25 s");
        assert_eq!(name(TransitionKind::Stinger(3), 250), "Stinger 3");
    }

    #[test]
    fn tiles_wrap_before_they_are_cut_off() {
        assert_eq!(columns(100.0, 8.0), 1);
        assert_eq!(columns(339.0, 8.0), 1);
        assert_eq!(columns(340.0, 8.0), 2);
        assert_eq!(columns(1268.0, 8.0), 7);
    }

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

    #[test]
    fn recording_menu_keeps_each_outcome_with_its_file() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;

        let mut show = Show::new(mixora_core::VideoFormat::default()).unwrap();
        for id in 1..=3 {
            show.apply(Action::StartRecording {
                path: format!("take{id}.mp4").into(),
                codec: Codec::H264,
            })
            .unwrap();
            show.apply(Action::StopRecording).unwrap();
        }
        show.finish_recording(3, None).unwrap();
        show.finish_recording(1, Some("Disk full".into())).unwrap();

        let mut window = Harness::new_ui(|ui| recording_history(ui, show.outputs()));
        window.get_by_label("Saving #2…").click();
        window.run();
        window.get_by_label("Saving #2 · take2.mp4");
        window.get_by_label("Failed #1 · take1.mp4");
        window.get_by_label("Disk full");
        window.get_by_label("Saved #3 · take3.mp4");
    }

    #[test]
    fn recording_summary_distinguishes_pending_and_completed_ids() {
        let mut show = Show::new(mixora_core::VideoFormat::default()).unwrap();
        assert!(recording_summary(show.outputs()).is_none());
        for id in 1..=2 {
            show.apply(Action::StartRecording {
                path: format!("file{id}.mp4").into(),
                codec: Codec::H264,
            })
            .unwrap();
            show.apply(Action::StopRecording).unwrap();
        }
        assert_eq!(
            recording_summary(show.outputs()).as_deref(),
            Some("Saving 2 files…")
        );
        show.finish_recording(2, None).unwrap();
        assert_eq!(
            recording_summary(show.outputs()).as_deref(),
            Some("Saving #1…")
        );
        show.finish_recording(1, Some("disk full".into())).unwrap();
        assert_eq!(
            recording_summary(show.outputs()).as_deref(),
            Some("Save failed #1")
        );
    }

    #[test]
    fn stream_status_keeps_each_destination_in_place() {
        use DestinationStatus::{Connecting, Failed, Transmitting};
        let (label, lines) = stream_status(&[Failed, Transmitting, Connecting]);
        assert_eq!(label, "■ Stop stream (1/3 sending)");
        assert_eq!(
            lines,
            [
                "Destination 1 · Failed",
                "Destination 2 · Transmitting",
                "Destination 3 · Connecting"
            ]
        );
    }

    #[test]
    fn lengths_read_as_minutes_when_whole() {
        assert_eq!(
            [30, 60, 90, 300].map(length_name),
            ["30 s", "1 min", "90 s", "5 min"]
        );
    }

    #[test]
    fn form_menus_stay_open_while_typing() {
        let ctx = egui::Context::default();
        let (mut text, mut url) = (String::new(), String::new());
        let mut frame = |events: Vec<egui::Event>| {
            let mut fields = [None, None, None, None];
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| {
                let (button, menu) = form_menu(ui, "Stream", |ui| {
                    let field = ui.text_edit_singleline(&mut text).rect.center();
                    let config = form_config();
                    let page =
                        egui::containers::menu::SubMenuButton::new("Web page").config(config);
                    let (page, menu) = page.ui(ui, |ui| ui.text_edit_singleline(&mut url));
                    (
                        field,
                        page.rect.center(),
                        menu.map(|m| m.inner.rect.center()),
                    )
                });
                let menu = menu.map(|m| m.inner);
                fields = [
                    Some(button.rect.center()),
                    menu.map(|m| m.0),
                    menu.map(|m| m.1),
                    menu.and_then(|m| m.2),
                ];
            });
            output.drop_without_applying_deltas();
            fields
        };
        for step in 0..4 {
            frame(vec![]);
            let pos = frame(vec![])[step].unwrap_or_else(|| panic!("step {step}: menu closed"));
            frame(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
        }
        frame(vec![egui::Event::Text("https".into())]);
        assert!(frame(vec![])[3].is_some());
        assert_eq!(url, "https");
    }
}
