use std::error::Error;
use std::num::NonZeroUsize;
use std::path::PathBuf;

use eframe::egui::{self, Color32, RichText, Sense, Stroke};
use eframe::egui_wgpu::RenderState;
use mixora_core::{
    Action, ActiveTransition, Align, AudioChannel, Codec, ColorCorrection, Compressor, Count,
    DestinationStatus, Equalizer, FrameRate, Input, InputId, InputLayer, InputSource, Key, Motion,
    OverlayEffect, Playback, Rgba, Show, TestPattern, Timer, TimerState, Title, TitleItem,
    Transform, TransitionButton, TransitionKind,
};

use mixora_engine::Level;

use crate::automation;
use crate::buses;
use crate::file;
use crate::graphic;
use crate::keymap::{self, Command};
use crate::link::Snapshot;
use crate::motion;
use crate::playlist;
use crate::screens;
use crate::session::Session;
use crate::stinger;

const PREVIEW: Color32 = Color32::from_rgb(46, 160, 67);
const PROGRAM: Color32 = Color32::from_rgb(218, 54, 51);

const KINDS: [(TransitionKind, &str); 7] = [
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
    pub bindings: Vec<keymap::Binding>,
    pub midi: Option<mixora_control::MidiMap>,
}

pub struct App {
    gpu: RenderState,
    bindings: Vec<keymap::Binding>,
    midi: Option<mixora_control::Midi>,
    remote: Option<mixora_control::Remote>,
    session: Session,
    // Where Save writes; set by opening or saving a show file.
    path: Option<PathBuf>,
    // Where snapshots and clips go; asked for on the first one.
    captures: Option<PathBuf>,
    notice: Option<String>,
    kind: TransitionKind,
    duration_ms: u32,
    // The operator's T-bar position while dragging; otherwise the show's progress is shown.
    tbar: Option<f32>,
    // Listed when the Add input menu opens.
    cameras: Vec<String>,
    microphones: Vec<String>,
    // Listed when the Audio buses menu opens.
    speakers: Vec<String>,
    // RTMP URLs with stream keys, one per line; never saved.
    destinations: String,
    // Typed into the Add input > Web page field.
    url: String,
    stream_url: String,
    graphic_url: String,
    editing: Option<(Input, Input)>,
    automation: automation::Panel,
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
                    std::env::var("MIXORA_PASSWORD").ok(),
                    session.controller(),
                )
            })
            .transpose()?;
        let midi = controls
            .midi
            .map(|map| mixora_control::Midi::start(map, session.controller()))
            .transpose()?;
        Ok(Self {
            bindings: controls.bindings,
            midi,
            remote,
            gpu,
            session,
            path,
            captures: None,
            notice: None,
            kind: TransitionKind::Fade,
            duration_ms: 1000,
            tbar: None,
            cameras: Vec::new(),
            microphones: Vec::new(),
            speakers: Vec::new(),
            destinations: String::new(),
            url: String::new(),
            stream_url: String::new(),
            graphic_url: String::new(),
            editing: None,
            automation: automation::Panel::default(),
        })
    }

    fn open(&mut self, ctx: &egui::Context) {
        let Some(path) = show_dialog().pick_file() else {
            return;
        };
        let opened = file::read(&path)
            .and_then(|show| Session::start(&self.gpu, ctx, show).map_err(|e| e.to_string()));
        match opened {
            Ok(session) => {
                if let Some(remote) = &mut self.remote
                    && let Err(error) = remote.switch_show(session.controller())
                {
                    session.close(&self.gpu);
                    self.notice = Some(format!("Could not switch remote: {error}"));
                    return;
                }
                if let Some(midi) = &self.midi
                    && let Err(error) = midi.switch_show(session.controller())
                {
                    eprintln!("could not switch MIDI: {error}");
                }
                std::mem::replace(&mut self.session, session).close(&self.gpu);
                self.notice = None;
                self.editing = None;
                self.path = Some(path);
            }
            Err(e) => self.notice = Some(format!("Could not open {}: {e}", path.display())),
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
        ui.horizontal(|ui| {
            ui.strong("Mixora");
            if let Some(remote) = &self.remote {
                ui.label("Remote")
                    .on_hover_text(format!("Listening on {}", remote.address()));
            }
            if let Some(midi) = &self.midi {
                ui.label("MIDI")
                    .on_hover_ui(|ui| midi_status(ui, &midi.status()));
            }
            ui.separator();
            if ui.button("Open…").clicked() {
                self.open(ui.ctx());
            }
            if ui.button("Save").clicked() {
                self.save(false);
            }
            if ui.button("Save As…").clicked() {
                self.save(true);
            }
            ui.separator();
            self.screens(ui, &snapshot.show);
            self.buses(ui, snapshot);
            ui.separator();
            self.outputs(ui, &snapshot.show);
            if let Some(error) = &snapshot.error {
                ui.separator();
                ui.colored_label(ui.visuals().error_fg_color, error);
                if ui.small_button("Dismiss").clicked() {
                    self.session.link.clear_error();
                }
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
        let (menu, content) = form_menu("Audio buses").ui(ui, |ui| {
            for action in buses::controls(ui, snapshot, &self.speakers) {
                self.session.link.send(action);
            }
        });
        if content.is_some() && menu.clicked() {
            self.speakers = mixora_media::audio_outputs();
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

    fn outputs(&mut self, ui: &mut egui::Ui, show: &Show) {
        let outputs = show.outputs();
        if !outputs.finalizing.is_empty() {
            ui.label(format!("Saving {}…", outputs.finalizing.len()));
        } else if let Some(result) = &outputs.last_recording {
            let label = if result.error.is_some() {
                "Save failed"
            } else {
                "Saved"
            };
            ui.label(format!("{label} #{}", result.recording_id))
                .on_hover_text(result.path.display().to_string());
        }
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
        form_menu("Stream").ui(ui, |ui| {
            ui.label("RTMP or SRT destinations, one per line:");
            ui.add(
                egui::TextEdit::multiline(&mut self.destinations)
                    .hint_text("rtmp://server/app/stream-key")
                    .password(true)
                    .desired_rows(3),
            );
            if ui.button("Go live").clicked() {
                let destinations = self
                    .destinations
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(String::from)
                    .collect();
                self.session
                    .link
                    .send(Action::StartStreaming { destinations });
                ui.close();
            }
        });
    }

    fn monitors(&self, ui: &mut egui::Ui) {
        let gap = ui.spacing().item_spacing.x * 3.0;
        let label = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
        let available = ui.available_size();
        let width = ((available.x - gap) / 2.0)
            .min((available.y - label) * self.session.aspect)
            .max(0.0);
        let size = egui::vec2(width, width / self.session.aspect);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            monitor(ui, "PREVIEW", PREVIEW, self.session.preview, size);
            monitor(ui, "PROGRAM", PROGRAM, self.session.program, size);
        });
    }

    fn transition(&mut self, ui: &mut egui::Ui, show: &Show) {
        ui.horizontal(|ui| {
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
                    for kind in stinger::kinds(show) {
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
            self.transition_buttons(ui, show);
            ui.separator();
            if let Some(action) = stinger::menu(ui, show) {
                self.session.link.send(action);
            }
            self.overlay_menu(ui, show);
            if let Some(action) = self.automation.menu(ui, show) {
                self.session.link.send(action);
            }
            ui.label("T-bar");
            let mut position = self
                .tbar
                .unwrap_or_else(|| show.transition().map_or(0.0, ActiveTransition::progress));
            ui.spacing_mut().slider_width = ui.available_width().max(100.0);
            let slider = egui::Slider::new(&mut position, 0.0..=1.0).show_value(false);
            let response = ui.add_enabled(!stinger, slider);
            if response.changed() {
                self.session.link.send(Action::SetTransitionPosition {
                    kind: self.kind,
                    position,
                });
            }
            self.tbar = (response.dragged() && position < 1.0).then_some(position);
        });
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
        ui.with_layout(
            egui::Layout::left_to_right(egui::Align::TOP).with_main_wrap(true),
            |ui| {
                for (number, input) in (1..).zip(snapshot.show.inputs()) {
                    let level = snapshot
                        .meters
                        .inputs
                        .iter()
                        .find(|(id, _)| *id == input.id)
                        .map_or(Level::SILENT, |&(_, level)| level);
                    self.tile(ui, snapshot, number, input, level);
                }
                let menu = ui.menu_button("+ Add input", |ui| self.add_input(ui));
                if menu.response.clicked() {
                    self.cameras = mixora_media::cameras();
                    self.microphones = mixora_media::audio_devices();
                }
            },
        );
    }

    fn add_input(&mut self, ui: &mut egui::Ui) {
        let source = if ui.button("Color bars").clicked() {
            Some((
                "Color bars".to_owned(),
                InputSource::TestPattern {
                    pattern: TestPattern::ColorBars,
                },
            ))
        } else if ui.button("Black").clicked() {
            Some((
                "Black".to_owned(),
                InputSource::Color { color: Rgba::BLACK },
            ))
        } else if let Some((name, title)) = title_menu(ui) {
            Some((name.to_owned(), InputSource::Title { title }))
        } else if ui.button("Image…").clicked() {
            pick("Image", IMAGES).map(|(name, path)| (name, image_source(path)))
        } else if ui.button("PDF…").clicked() {
            pick("PDF", &["pdf"]).map(|(name, path)| {
                let (page, pages) = (NonZeroUsize::MIN, 0);
                (name, InputSource::Pdf { path, page, pages })
            })
        } else if ui.button("Image sequence…").clicked() {
            pick("First frame", SEQUENCES).map(|(name, path)| {
                (
                    name,
                    InputSource::ImageSequence {
                        path,
                        fps: FrameRate::FPS_30,
                        playback: Playback {
                            playing: true,
                            looping: true,
                        },
                    },
                )
            })
        } else if ui.button("Video…").clicked() {
            pick("Video", VIDEOS).map(|(name, path)| {
                (
                    name,
                    InputSource::Video {
                        path,
                        playback: Playback::default(),
                    },
                )
            })
        } else if ui.button("Audio file…").clicked() {
            pick("Audio", AUDIO).map(|(name, path)| {
                (
                    name,
                    InputSource::Audio {
                        path,
                        playback: Playback::default(),
                    },
                )
            })
        } else if ui.button("Playlist…").clicked() {
            playlist::new()
        } else if let Some(url) = address_menu(ui, "Web page", "https://…", &mut self.url) {
            Some(("Web page".to_owned(), InputSource::Browser { url }))
        } else if let Some(source) = graphic::new(ui, &mut self.graphic_url) {
            source
        } else if let Some(url) = address_menu(
            ui,
            "Network stream",
            "rtsp://, srt://, rtmp:// or https://…",
            &mut self.stream_url,
        ) {
            Some(("Stream".to_owned(), InputSource::Stream { url }))
        } else if let Some(device) = device_menu(ui, "Camera", &self.cameras) {
            let name = if device.is_empty() { "Camera" } else { &device };
            Some((name.to_owned(), InputSource::Camera { device }))
        } else if let Some(device) = device_menu(ui, "Audio device", &self.microphones) {
            let name = if device.is_empty() { "Audio" } else { &device };
            Some((name.to_owned(), InputSource::AudioDevice { device }))
        } else {
            return;
        };
        ui.close();
        if let Some((name, source)) = source {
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
        let frame = egui::Frame::group(ui.style())
            .stroke(Stroke::new(2.0, border))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_width(150.0);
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
                        if show.overlays().contains(&Some(input.id)) {
                            ui.colored_label(PROGRAM, "Overlay");
                        }
                    });
                    ui.add(egui::Label::new(RichText::new(&input.name).strong()).truncate());
                    ui.horizontal(|ui| self.tile_controls(ui, show, input));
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
                    if let Some(message) = snapshot.diagnostics.input_errors.get(&input.id)
                        && ui
                            .small_button("Source error · Retry")
                            .on_hover_text(message)
                            .clicked()
                    {
                        self.session
                            .link
                            .send(Action::RetryInput { input: input.id });
                    }
                    self.fader(ui, input);
                    meter(ui, level, ui.available_width());
                })
            });
        let tile = ui.interact(
            frame.response.rect,
            ui.scope_id().with(("tile", input.id)),
            Sense::click(),
        );
        self.select(&tile, input.id);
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
        if let InputSource::Video { playback, .. }
        | InputSource::ImageSequence { playback, .. }
        | InputSource::Audio { playback, .. }
        | InputSource::Playlist { playback, .. } = input.source
        {
            self.transport(ui, input.id, playback);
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
                ui.label("Name");
                ui.text_edit_singleline(&mut draft.name);
                if let InputSource::Title { title } = &mut draft.source {
                    ui.separator();
                    title_controls(ui, title);
                }
                if let InputSource::Graphic { graphic } = &mut draft.source {
                    ui.separator();
                    graphic::controls(ui, graphic);
                }
                if let InputSource::Playlist { playlist, .. } = &mut draft.source {
                    ui.separator();
                    playlist::controls(ui, playlist);
                }
                if !matches!(
                    current.source,
                    InputSource::Audio { .. } | InputSource::AudioDevice { .. }
                ) {
                    placement(ui, &mut draft.transform);
                    ui.separator();
                    color_controls(ui, &mut draft.color);
                    ui.separator();
                    key_controls(ui, &mut draft.key);
                    ui.separator();
                    layer_controls(ui, input, &mut draft.layers, show);
                }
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
        form_menu("Screens").ui(ui, |ui| {
            action = screens::screens(ui, show);
            ui.separator();
            ui.strong("Multiview");
            action = action.take().or(screens::multiview(ui, show));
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

    fn shortcuts(&self, ctx: &egui::Context, show: &Show) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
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
                    if let Some(binding) =
                        self.bindings.iter().find(|b| b.matches(*key, *modifiers))
                    {
                        self.session.link.send(binding.action());
                    } else if let Some(command) = keymap::command(*key, *modifiers) {
                        self.run(command, show);
                    }
                }
            }
        });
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
        let snapshot = self.session.link.snapshot();
        self.shortcuts(ui.ctx(), &snapshot.show);
        egui::Panel::top("status").show(ui, |ui| self.status(ui, &snapshot));
        egui::Panel::bottom("health").show(ui, |ui| health(ui, &snapshot));
        egui::Panel::bottom("inputs").show(ui, |ui| self.inputs(ui, &snapshot));
        egui::Panel::bottom("transition").show(ui, |ui| self.transition(ui, &snapshot.show));
        egui::CentralPanel::default().show(ui, |ui| self.monitors(ui));
        self.editor(ui.ctx(), &snapshot.show);
        for action in self.automation.window(ui.ctx(), &snapshot.show) {
            self.session.link.send(action);
        }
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
pub fn form_menu(label: &str) -> egui::containers::menu::MenuButton<'_> {
    egui::containers::menu::MenuButton::new(label).config(form_config())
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
    if draft.layers != original.layers {
        actions.push(Action::SetLayers {
            input,
            layers: draft.layers.clone(),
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

fn layer_controls(ui: &mut egui::Ui, own: InputId, layers: &mut Vec<InputLayer>, show: &Show) {
    let name = |id| show.input(id).map_or("Removed", |i| i.name.as_str());
    ui.label("Layers on top of this input");
    let (mut removed, mut raised) = (None, None);
    let count = layers.len();
    for (index, layer) in layers.iter_mut().enumerate().rev() {
        egui::CollapsingHeader::new(name(layer.input))
            .id_salt(("layer", index))
            .show(ui, |ui| {
                placement(ui, &mut layer.transform);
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
                layers.push(InputLayer {
                    input: input.id,
                    transform: NEW_LAYER,
                });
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

fn title_controls(ui: &mut egui::Ui, title: &mut Title) {
    let mut removed = None;
    egui::ScrollArea::vertical()
        .max_height(280.0)
        .show(ui, |ui| {
            for (index, item) in title.items.iter_mut().enumerate() {
                if let TitleItem::Text { text, .. } = item {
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
    title_buttons(ui, title);
    if !title.items.is_empty() {
        motion::buttons(ui, title);
    }
}

fn title_buttons(ui: &mut egui::Ui, title: &mut Title) {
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
    });
}

fn format_size(show: &Show) -> String {
    let format = show.format();
    format!("{}x{}", format.width, format.height)
}

pub const IMAGES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
const SEQUENCES: &[&str] = &["png", "jpg", "jpeg"];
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
    painter.rect_filled(rect, 1.0, ui.visuals().extreme_bg_color);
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

/// A submenu asking for an address, returned once it is entered.
pub fn address_menu(
    ui: &mut egui::Ui,
    title: &str,
    hint: &str,
    url: &mut String,
) -> Option<String> {
    let button = egui::containers::menu::SubMenuButton::new(title).config(form_config());
    let (_, menu) = button.ui(ui, |ui| {
        let field = ui.add(egui::TextEdit::singleline(url).hint_text(hint));
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let url = url.trim();
        ((ui.button("Add").clicked() || entered) && !url.is_empty()).then(|| url.to_owned())
    });
    menu.and_then(|menu| menu.inner)
}

fn title_menu(ui: &mut egui::Ui) -> Option<(&'static str, Title)> {
    ui.menu_button("Title", |ui| {
        [
            ("Name and role", Title::lower_third("Name", "Role")),
            (
                "Name and role, animated",
                Title::lower_third("Name", "Role").animated(),
            ),
            ("Countdown", Title::countdown()),
            ("Clock", Title::clock()),
            ("Scoreboard", Title::scoreboard("HOME", "AWAY")),
        ]
        .into_iter()
        .find(|(name, _)| ui.button(*name).clicked())
    })
    .inner
    .flatten()
}

/// The chosen device's name; empty for the system default.
fn device_menu(ui: &mut egui::Ui, title: &str, devices: &[String]) -> Option<String> {
    ui.menu_button(title, |ui| {
        if ui.button("System default").clicked() {
            return Some(String::new());
        }
        devices
            .iter()
            .find(|name| ui.button(name.as_str()).clicked())
            .cloned()
    })
    .inner
    .flatten()
}

// GIFs may be animated, so they play as looping video.
fn image_source(path: PathBuf) -> InputSource {
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("gif"))
    {
        InputSource::Video {
            path,
            playback: Playback {
                playing: true,
                looping: true,
            },
        }
    } else {
        InputSource::Image { path }
    }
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

fn kind_name(kind: TransitionKind) -> String {
    if let TransitionKind::Stinger(slot) = kind {
        return format!("Stinger {slot}");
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
    fn gifs_play_as_looping_video() {
        assert!(matches!(
            image_source("intro.GIF".into()),
            InputSource::Video { playback, .. } if playback.playing && playback.looping
        ));
        assert!(matches!(
            image_source("logo.png".into()),
            InputSource::Image { .. }
        ));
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
                let (button, menu) = form_menu("Stream").ui(ui, |ui| {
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
