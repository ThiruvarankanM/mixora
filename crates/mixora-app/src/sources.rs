use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use eframe::egui;
use mixora_core::{FrameRate, InputSource, Mix, Playback, Rgba, TestPattern, Title};
use mixora_media::{DesktopSources, DesktopWindow, MediaError, SoundPort};

use crate::app::{AUDIO, IMAGES, VIDEOS, form_config, pick};
use crate::buses::{channel_choices, channels_name};
use crate::{graphic, playlist, virtual_set};

const SEQUENCES: &[&str] = &["png", "jpg", "jpeg"];

/// The menu that picks what an input shows.
#[derive(Default)]
pub struct Sources {
    cameras: Vec<String>,
    microphones: Vec<SoundPort>,
    desktop: Desktop,
    url: String,
    stream_url: String,
    graphic_url: String,
}

impl Sources {
    pub fn find_devices(&mut self) {
        self.cameras = mixora_media::cameras();
        self.microphones = mixora_media::audio_devices();
        self.desktop = Desktop::default();
    }

    /// The chosen source and a name for it.
    pub fn menu(&mut self, ui: &mut egui::Ui) -> Option<(String, InputSource)> {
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
        } else if ui.button("PDF or slides…").clicked() {
            pick(
                "PDF or slides",
                &["pdf", "pptx", "ppsx", "ppt", "pps", "odp"],
            )
            .map(|(name, path)| {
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
        } else if let Some(source) = omt_menu(ui, mixora_media::omt_sources) {
            Some(source)
        } else if let Some(device) = device_menu(ui, "Camera", &self.cameras) {
            let name = if device.is_empty() { "Camera" } else { &device };
            Some((name.to_owned(), InputSource::Camera { device }))
        } else if let Some(source) = self.desktop.menu(ui) {
            Some(source)
        } else if ui.button("Instant replay").clicked() {
            let source = InputSource::Replay { angles: vec![1] };
            Some(("Replay".to_owned(), source))
        } else if ui.button("Mix").clicked() {
            let mix = Mix::default();
            Some(("Mix".to_owned(), InputSource::Mix { mix }))
        } else if let Some(source) = virtual_set::new(ui) {
            Some(("Virtual set".to_owned(), source))
        } else if ui.button("Guest").clicked() {
            new_guest()
        } else {
            Some(sound_menu(ui, &self.microphones)?)
        };
        ui.close();
        source
    }
}

fn new_guest() -> Option<(String, InputSource)> {
    mixora_control::new_guest_key()
        .inspect_err(|e| eprintln!("could not invite a guest: {e}"))
        .ok()
        .map(|key| {
            (
                "Guest".to_owned(),
                InputSource::Guest { key, waiting: true },
            )
        })
}

/// The screens and windows, looked up once a submenu opens.
#[derive(Default)]
enum Desktop {
    #[default]
    Unknown,
    Looking(Receiver<Result<DesktopSources, MediaError>>),
    Found(Result<DesktopSources, MediaError>),
}

impl Desktop {
    fn menu(&mut self, ui: &mut egui::Ui) -> Option<(String, InputSource)> {
        let screen = ui.menu_button("Screen", |ui| {
            if ui.button("System default").clicked() {
                return Some(String::new());
            }
            let screens = &self.list(ui)?.screens;
            screens.iter().find(|s| ui.button(*s).clicked()).cloned()
        });
        if let Some(screen) = screen.inner.flatten() {
            let name = if screen.is_empty() { "Screen" } else { &screen };
            return Some((name.to_owned(), InputSource::Screen { screen }));
        }
        let window = ui.menu_button("Window", |ui| {
            if mixora_media::desktop_asks() {
                let chosen = ui.button("Choose…").clicked();
                return chosen.then(DesktopWindow::default);
            }
            let windows = &self.list(ui)?.windows;
            if windows.is_empty() {
                ui.label("No open windows");
            }
            let area = egui::ScrollArea::vertical();
            let chosen = area.show(ui, |ui| windows.iter().find(|w| window_button(ui, w)));
            chosen.inner.cloned()
        });
        let DesktopWindow { app, title } = window.inner.flatten()?;
        let names = [app.as_str(), &title, "Window"];
        let name = names.into_iter().find(|n| !n.is_empty())?.to_owned();
        Some((name, InputSource::Window { app, title }))
    }

    /// What was found; until then, or after an error, it says so in the menu.
    fn list(&mut self, ui: &mut egui::Ui) -> Option<&DesktopSources> {
        if matches!(self, Self::Unknown) {
            let (found, sources) = mpsc::channel();
            let context = ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = found.send(mixora_media::desktop_sources());
                context.request_repaint();
            });
            *self = Self::Looking(sources);
        }
        if let Self::Looking(sources) = self
            && let Ok(found) = sources.try_recv()
        {
            *self = Self::Found(found);
        }
        match self {
            Self::Found(Ok(sources)) => return Some(sources),
            Self::Found(Err(error)) => ui.label(error.to_string()),
            _ => ui.label("Looking…"),
        };
        None
    }
}

fn window_button(ui: &mut egui::Ui, window: &DesktopWindow) -> bool {
    let name = match window.app.as_str() {
        "" => window.title.clone(),
        app => format!("{app}: {}", window.title),
    };
    ui.add(egui::Button::new(name).truncate()).clicked()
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

/// The OMT sources on the network, looked up while the submenu is open.
fn omt_menu(
    ui: &mut egui::Ui,
    sources: impl FnOnce() -> Result<Vec<String>, String>,
) -> Option<(String, InputSource)> {
    let chosen = ui.menu_button("OMT", |ui| {
        let sources = match sources() {
            Ok(sources) => sources,
            Err(error) => {
                ui.label(error);
                return None;
            }
        };
        if sources.is_empty() {
            ui.label("Looking for sources…");
        }
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        sources.into_iter().find(|name| ui.button(name).clicked())
    });
    let name = chosen.inner.flatten()?;
    let url = format!("omt://{name}");
    Some((name, InputSource::Stream { url }))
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
            ("Ticker", Title::ticker("First message\nSecond message")),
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

/// An audio device, and which of its channels if it has several.
fn sound_menu(ui: &mut egui::Ui, devices: &[SoundPort]) -> Option<(String, InputSource)> {
    let (device, channels) = ui
        .menu_button("Audio device", |ui| {
            if ui.button("System default").clicked() {
                return Some((String::new(), Vec::new()));
            }
            devices.iter().find_map(|port| {
                let channels = if port.channels == Some(1) {
                    ui.button(&port.name).clicked().then(Vec::new)
                } else {
                    ui.menu_button(&port.name, |ui| channel_menu(ui, port.channels))
                        .inner
                        .flatten()
                };
                channels.map(|channels| (port.name.clone(), channels))
            })
        })
        .inner
        .flatten()?;
    let mut name = if device.is_empty() { "Audio" } else { &device }.to_owned();
    if !channels.is_empty() {
        name = format!("{name}, {}", channels_name(&channels).to_lowercase());
    }
    Some((name, InputSource::AudioDevice { device, channels }))
}

fn channel_menu(ui: &mut egui::Ui, count: Option<u8>) -> Option<Vec<u8>> {
    let area = egui::ScrollArea::vertical();
    let chosen = area.show(ui, |ui| {
        channel_choices(count)
            .into_iter()
            .find(|choice| ui.button(channels_name(choice)).clicked())
    });
    chosen.inner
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

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use egui_kittest::{Harness, kittest::Queryable};

    use super::*;

    type Chosen = Rc<RefCell<Option<(String, InputSource)>>>;

    /// Never looks at the real desktop.
    fn desktop(found: Result<DesktopSources, MediaError>) -> (Harness<'static>, Chosen) {
        let chosen = Chosen::default();
        let result = chosen.clone();
        let desktop = Cell::new(Some(Desktop::Found(found)));
        let harness = Harness::new_ui(move |ui| {
            let mut found = desktop.take().unwrap();
            ui.menu_button("Add", |ui| {
                if let Some(source) = found.menu(ui) {
                    result.replace(Some(source));
                }
            });
            desktop.set(Some(found));
        });
        (harness, chosen)
    }

    fn click(harness: &mut Harness, label: &str) {
        harness.get_by_label_contains(label).click();
        harness.run();
    }

    #[test]
    fn a_window_and_a_screen_are_picked_from_the_menu() {
        let window = DesktopWindow {
            app: "Keynote".into(),
            title: "Talk".into(),
        };
        let (mut harness, chosen) = desktop(Ok(DesktopSources {
            screens: vec!["Display 1".into()],
            windows: vec![window],
        }));
        click(&mut harness, "Add");
        click(&mut harness, "Window");
        click(&mut harness, "Keynote: Talk");
        let (app, title) = ("Keynote".to_owned(), "Talk".to_owned());
        let expected = (app.clone(), InputSource::Window { app, title });
        assert_eq!(chosen.take(), Some(expected));

        click(&mut harness, "Add");
        click(&mut harness, "Screen");
        click(&mut harness, "Display 1");
        let screen = "Display 1".to_owned();
        let expected = (screen.clone(), InputSource::Screen { screen });
        assert_eq!(chosen.take(), Some(expected));
    }

    #[test]
    fn the_menu_says_why_no_window_can_be_shown() {
        let (mut harness, chosen) = desktop(Err(MediaError::Desktop("not allowed".into())));
        click(&mut harness, "Add");
        click(&mut harness, "Window");
        harness.get_by_label_contains("not allowed");
        assert_eq!(chosen.take(), None);
    }

    #[test]
    fn an_omt_source_is_picked_from_the_menu() {
        let found = Rc::new(RefCell::new(Ok(vec![])));
        let chosen = Chosen::default();
        let (list, result) = (found.clone(), chosen.clone());
        let mut harness = Harness::new_ui(move |ui| {
            ui.menu_button("Add", |ui| {
                if let Some(source) = omt_menu(ui, || list.borrow().clone()) {
                    result.replace(Some(source));
                }
            });
        });
        for label in ["Add", "OMT"] {
            harness.get_by_label_contains(label).click();
            harness.run_steps(5);
        }
        harness.get_by_label("Looking for sources…");
        let _ = found.replace(Err("no network".to_owned()));
        harness.run_steps(2);
        harness.get_by_label("no network");
        let _ = found.replace(Ok(vec!["STUDIO (Camera 1)".to_owned()]));
        harness.run_steps(2);
        harness.get_by_label("STUDIO (Camera 1)").click();
        harness.run_steps(2);
        let url = "omt://STUDIO (Camera 1)".to_owned();
        let expected = ("STUDIO (Camera 1)".into(), InputSource::Stream { url });
        assert_eq!(chosen.take(), Some(expected));
    }

    #[test]
    fn channels_of_an_audio_device_are_picked_from_the_menu() {
        let port = |name: &str, channels| SoundPort {
            name: name.into(),
            channels: Some(channels),
        };
        let devices = [port("Webcam", 1), port("Desk", 4)];
        let chosen = Chosen::default();
        let result = chosen.clone();
        let mut harness = Harness::new_ui(move |ui| {
            ui.menu_button("Add", |ui| {
                if let Some(source) = sound_menu(ui, &devices) {
                    result.replace(Some(source));
                }
            });
        });
        let source = |device: &str, channels| InputSource::AudioDevice {
            device: device.into(),
            channels,
        };
        for label in ["Add", "Audio device", "Desk", "Channels 3 + 4"] {
            click(&mut harness, label);
        }
        let expected = ("Desk, channels 3 + 4".into(), source("Desk", vec![3, 4]));
        assert_eq!(chosen.take(), Some(expected));
        for label in ["Add", "Audio device", "Webcam"] {
            click(&mut harness, label);
        }
        let expected = ("Webcam".into(), source("Webcam", vec![]));
        assert_eq!(chosen.take(), Some(expected));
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
}
