use std::path::Path;

use mixora_core::{
    AudioBus, AudioChannel, Input, InputId, InputSource, Playback, Show, Ticker, TitleItem,
    TransitionKind,
};
use mixora_engine::{Level, Meters};

use super::functions::{buttons, mixes};
use super::xml::Node;

/// The version of vMix whose published format this follows.
const LEVEL: &str = "27.0.0.0";

pub(super) fn yes(on: bool) -> &'static str {
    if on { "True" } else { "False" }
}

pub(super) fn key(id: InputId) -> String {
    format!("00000000-0000-0000-0000-{:012x}", id.0)
}

pub(super) fn number(show: &Show, id: Option<InputId>) -> usize {
    let place = |id| show.inputs().iter().position(|i| i.id == id);
    id.and_then(place).map_or(0, |i| i + 1)
}

pub(super) fn gain(gain_db: f32) -> f32 {
    AudioChannel {
        gain_db,
        ..AudioChannel::UNITY
    }
    .fader_gain()
}

fn volume(gain_db: f32) -> f32 {
    (gain(gain_db) * 100.0).min(100.0)
}

fn meter(level: Option<Level>) -> f32 {
    level.map_or(0.0, |l| gain(l.peak_db))
}

pub(super) fn playback(source: &InputSource) -> Option<Playback> {
    match source {
        InputSource::Video { playback, .. }
        | InputSource::ImageSequence { playback, .. }
        | InputSource::Audio { playback, .. }
        | InputSource::Playlist { playback, .. } => Some(*playback),
        _ => None,
    }
}

fn kind(source: &InputSource) -> &'static str {
    match source {
        InputSource::Color { .. } | InputSource::TestPattern { .. } => "Colour",
        InputSource::Image { .. } => "Image",
        InputSource::Pdf { .. } => "PDF",
        InputSource::Video { .. } | InputSource::ImageSequence { .. } => "Video",
        InputSource::Title { .. } | InputSource::Graphic { .. } => "GT",
        InputSource::Browser { .. } => "Browser",
        InputSource::Stream { .. } => "Stream",
        InputSource::Camera { .. } => "Capture",
        InputSource::Screen { .. } | InputSource::Window { .. } => "DesktopCapture",
        InputSource::Guest { .. } => "VideoCall",
        InputSource::Mix { .. } => "Mix",
        InputSource::VirtualSet { .. } => "VirtualSet",
        InputSource::Replay { .. } => "Replay",
        InputSource::Audio { .. } => "AudioFile",
        InputSource::Playlist { .. } => "VideoList",
        InputSource::AudioDevice { .. } => "Audio",
    }
}

pub(super) fn effect(kind: TransitionKind) -> String {
    match kind {
        TransitionKind::Stinger(slot) => format!("Stinger{slot}"),
        TransitionKind::Custom(slot) => format!("Custom{slot}"),
        kind => format!("{kind:?}"),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub(super) fn state(show: &Show, meters: &Meters) -> Node {
    let outputs = show.outputs();
    let on = |name, on| Node::new(name).text(yes(on));
    let overlays = show.overlays();
    let transitions = buttons(show).into_iter().zip(1..).map(|(b, n)| {
        Node::new("transition")
            .attr("number", n)
            .attr("effect", effect(b.kind))
            .attr("duration", b.duration_ms)
    });
    Node::new("vmix")
        .children([
            Node::new("version").text(LEVEL),
            Node::new("edition").text("Mixora"),
            Node::new("inputs").children(
                show.inputs()
                    .iter()
                    .zip(1..)
                    .map(|(i, n)| input(show, meters, i, n)),
            ),
            // Clients expect at least the four channels that vMix always lists.
            Node::new("overlays").children((0..overlays.len().max(4)).map(|i| {
                let node = Node::new("overlay").attr("number", i + 1);
                match overlays.get(i).copied().flatten() {
                    Some(id) => node.text(number(show, Some(id))),
                    None => node,
                }
            })),
            Node::new("preview").text(number(show, show.preview())),
            Node::new("active").text(number(show, show.program())),
            on("fadeToBlack", false),
            Node::new("transitions").children(transitions),
            on("recording", outputs.recording.is_some()),
            on("external", false),
            on("streaming", !outputs.streaming.is_empty()),
            on("playList", false),
            on("multiCorder", !outputs.inputs.is_empty()),
            on("fullscreen", false),
            audio(show, meters),
        ])
        .children(mixes(show).zip(2..).map(|((_, mix), n)| {
            Node::new("mix").attr("number", n).children([
                Node::new("preview").text(number(show, mix.preview)),
                Node::new("active").text(number(show, mix.program)),
            ])
        }))
}

fn audio(show: &Show, meters: &Meters) -> Node {
    let names = [
        "master", "busA", "busB", "busC", "busD", "busE", "busF", "busG",
    ];
    let buses = AudioBus::ALL.into_iter().zip(names).map(|(bus, name)| {
        let settings = show.bus(bus);
        let level = if bus == AudioBus::Master {
            Some(meters.master)
        } else {
            meters.buses.iter().find(|m| m.0 == bus).map(|m| m.1)
        };
        Node::new(name)
            .attr("volume", volume(settings.gain_db))
            .attr("muted", yes(settings.muted))
            .attr("meterF1", meter(level))
            .attr("meterF2", meter(level))
    });
    Node::new("audio").children(buses)
}

fn input(show: &Show, meters: &Meters, input: &Input, n: usize) -> Node {
    let playback = playback(&input.source);
    let audio = &input.audio;
    let level = meters.inputs.iter().find(|m| m.0 == input.id).map(|m| m.1);
    let buses: Vec<_> = show.buses_of(input).iter().map(bus_letter).collect();
    let selected = match &input.source {
        InputSource::Playlist { playlist, .. } => playlist.item,
        InputSource::Pdf { page, .. } => page.get(),
        _ => 0,
    };
    Node::new("input")
        .attr("key", key(input.id))
        .attr("number", n)
        .attr("type", kind(&input.source))
        .attr("title", &input.name)
        .attr("shortTitle", &input.name)
        .attr(
            "state",
            match playback {
                Some(p) if !p.playing => "Paused",
                _ => "Running",
            },
        )
        .attr("position", 0)
        .attr("duration", 0)
        .attr("loop", yes(playback.is_some_and(|p| p.looping)))
        .attr("muted", yes(audio.muted))
        .attr("volume", volume(audio.gain_db))
        .attr("balance", 0)
        .attr("solo", yes(audio.solo))
        .attr("audiobusses", buses.join(","))
        .attr("meterF1", meter(level))
        .attr("meterF2", meter(level))
        .attr("selectedIndex", selected)
        .text(&input.name)
        .children(input.layers.iter().enumerate().map(|(i, layer)| {
            Node::new("overlay")
                .attr("index", i)
                .attr("key", key(layer.input))
                .attr("number", number(show, Some(layer.input)))
        }))
        .children(contents(&input.source))
}

pub(super) fn bus_letter(bus: AudioBus) -> &'static str {
    match bus {
        AudioBus::Master => "M",
        bus => bus.name(),
    }
}

/// What can be filled in or picked inside an input.
fn contents(source: &InputSource) -> Vec<Node> {
    let field = |kind, index: usize, name: String, value: &str| {
        Node::new(kind)
            .attr("index", index)
            .attr("name", name)
            .text(value)
    };
    match source {
        InputSource::Title { title } => {
            let (mut texts, mut images) = (0, 0);
            let mut nodes = Vec::new();
            for item in &title.items {
                match item {
                    TitleItem::Text { text, .. } | TitleItem::Ticker(Ticker { text, .. }) => {
                        let name = format!("Text{}.Text", texts + 1);
                        nodes.push(field("text", texts, name, text));
                        texts += 1;
                    }
                    TitleItem::Image { path, .. } => {
                        let name = format!("Image{}.Source", images + 1);
                        nodes.push(field("image", images, name, &path.to_string_lossy()));
                        images += 1;
                    }
                    TitleItem::Box { .. } => {}
                }
            }
            nodes
        }
        InputSource::Graphic { graphic } => graphic
            .data
            .iter()
            .enumerate()
            .map(|(i, (name, value))| field("text", i, format!("{name}.Text"), value))
            .collect(),
        InputSource::Playlist { playlist, .. } => {
            let items = playlist.files.iter().zip(1..).map(|(file, n)| {
                let item = Node::new("item").text(file_name(file));
                if n == playlist.item {
                    item.attr("selected", "true")
                } else {
                    item
                }
            });
            // Companion stops reading the state without these.
            let list = Node::new("list")
                .attr("totalPosition", 0)
                .attr("totalDuration", 0)
                .attr("totalRemaining", 0);
            vec![list.children(items)]
        }
        _ => Vec::new(),
    }
}
