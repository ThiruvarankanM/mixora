use std::num::NonZeroUsize;
use std::path::PathBuf;

use eframe::egui;
use mixora_core::{FrameRate, InputSource, Playback, Rgba, TestPattern, Title};

use crate::app::{AUDIO, IMAGES, VIDEOS, form_config, pick};
use crate::{graphic, playlist};

const SEQUENCES: &[&str] = &["png", "jpg", "jpeg"];

/// The menu that picks what an input shows.
#[derive(Default)]
pub struct Sources {
    cameras: Vec<String>,
    microphones: Vec<String>,
    url: String,
    stream_url: String,
    graphic_url: String,
}

impl Sources {
    pub fn find_devices(&mut self) {
        self.cameras = mixora_media::cameras();
        self.microphones = mixora_media::audio_devices();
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
        } else if ui.button("Guest").clicked() {
            mixora_control::new_guest_key()
                .inspect_err(|e| eprintln!("could not invite a guest: {e}"))
                .ok()
                .map(|key| ("Guest".to_owned(), InputSource::Guest { key }))
        } else {
            let device = device_menu(ui, "Audio device", &self.microphones)?;
            let name = if device.is_empty() { "Audio" } else { &device };
            Some((name.to_owned(), InputSource::AudioDevice { device }))
        };
        ui.close();
        source
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
