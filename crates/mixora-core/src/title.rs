use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{Count, Motion, Rgba, Timer};

/// Text, boxes and images drawn over a transparent picture, later items in front.
///
/// Positions and sizes are fractions of the output: 0 to 1 from the left or top.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Title {
    pub items: Vec<TitleItem>,
    /// Drives `{timer}` in the texts.
    #[serde(default, skip_serializing_if = "Timer::is_default")]
    pub timer: Timer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TitleItem {
    Text {
        text: String,
        /// The left end, middle or right end of each line, depending on `align`.
        x: f32,
        /// The top of the first line.
        y: f32,
        /// Letter height, as a fraction of the output height.
        size: f32,
        #[serde(default = "white")]
        color: Rgba,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        align: Align,
        /// A font installed on this computer. Empty uses the standard one.
        #[serde(default)]
        font: String,
        #[serde(default, skip_serializing_if = "Motion::is_default")]
        motion: Motion,
    },
    Box {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: Rgba,
        #[serde(default, skip_serializing_if = "Motion::is_default")]
        motion: Motion,
    },
    /// As large as fits in the area, in its middle.
    Image {
        path: PathBuf,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        #[serde(default, skip_serializing_if = "Motion::is_default")]
        motion: Motion,
    },
    Ticker(Ticker),
}

/// One line that keeps running right to left through an area.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ticker {
    /// Each line of it is one message.
    pub text: String,
    pub x: f32,
    /// The top of the letters' line.
    pub y: f32,
    #[serde(default = "whole")]
    pub width: f32,
    /// Letter height, as a fraction of the output height.
    pub size: f32,
    /// Output widths a second.
    #[serde(default = "Ticker::usual_speed")]
    pub speed: f32,
    #[serde(default = "white")]
    pub color: Rgba,
    #[serde(default)]
    pub bold: bool,
    /// A font installed on this computer. Empty uses the standard one.
    #[serde(default)]
    pub font: String,
    #[serde(default, skip_serializing_if = "Motion::is_default")]
    pub motion: Motion,
}

impl Default for Ticker {
    fn default() -> Self {
        Self {
            text: String::new(),
            x: 0.0,
            y: 0.91,
            width: whole(),
            size: 0.04,
            speed: Self::usual_speed(),
            color: white(),
            bold: false,
            font: String::new(),
            motion: Motion::default(),
        }
    }
}

impl Ticker {
    /// Keeps the picture of a long text to a reasonable size.
    pub const MAX_SIZE: f32 = 0.1;
    pub const MAX_SPEED: f32 = 1.0;

    fn usual_speed() -> f32 {
        0.08
    }

    pub fn messages(&self) -> impl Iterator<Item = &str> {
        let lines = self.text.lines().map(str::trim);
        lines.filter(|line| !line.is_empty())
    }
}

impl TitleItem {
    /// The words it shows, if it is made of words.
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text { text, .. } | Self::Ticker(Ticker { text, .. }) => Some(text),
            Self::Box { .. } | Self::Image { .. } => None,
        }
    }

    pub fn text_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Text { text, .. } | Self::Ticker(Ticker { text, .. }) => Some(text),
            Self::Box { .. } | Self::Image { .. } => None,
        }
    }

    pub fn motion(&self) -> Motion {
        match self {
            Self::Text { motion, .. }
            | Self::Box { motion, .. }
            | Self::Image { motion, .. }
            | Self::Ticker(Ticker { motion, .. }) => *motion,
        }
    }

    pub fn motion_mut(&mut self) -> &mut Motion {
        match self {
            Self::Text { motion, .. }
            | Self::Box { motion, .. }
            | Self::Image { motion, .. }
            | Self::Ticker(Ticker { motion, .. }) => motion,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

fn white() -> Rgba {
    Rgba([255; 4])
}

fn whole() -> f32 {
    1.0
}

const DARK: Rgba = Rgba([16, 20, 28, 225]);
const ACCENT: Rgba = Rgba([230, 60, 50, 255]);

fn text(text: &str, (x, y): (f32, f32), size: f32, bold: bool, align: Align) -> TitleItem {
    TitleItem::Text {
        text: text.into(),
        x,
        y,
        size,
        color: white(),
        bold,
        align,
        font: String::new(),
        motion: Motion::default(),
    }
}

fn bar(x: f32, y: f32, width: f32, height: f32, color: Rgba) -> TitleItem {
    TitleItem::Box {
        x,
        y,
        width,
        height,
        color,
        motion: Motion::default(),
    }
}

impl Title {
    /// How the name of a file with a shared title ends.
    pub const FILE: &str = "mixora-title";
    pub const MAX_ITEMS: usize = 64;
    pub const MAX_TEXT: usize = 2000;
    pub const MIN_SIZE: f32 = 0.005;

    /// A name and a role on a dark bar, near the bottom left.
    pub fn lower_third(name: &str, role: &str) -> Self {
        Self {
            items: vec![
                bar(0.06, 0.76, 0.45, 0.15, DARK),
                bar(0.06, 0.76, 0.006, 0.15, ACCENT),
                text(name, (0.08, 0.775), 0.06, true, Align::Left),
                text(role, (0.08, 0.85), 0.036, false, Align::Left),
            ],
            timer: Timer::default(),
        }
    }

    /// Fills the screen with the name of what goes there.
    pub(crate) fn placeholder(name: &str) -> Self {
        Self {
            items: vec![
                bar(0.0, 0.0, 1.0, 1.0, Rgba([44, 50, 62, 255])),
                text(name, (0.5, 0.4), 0.1, true, Align::Center),
            ],
            timer: Timer::default(),
        }
    }

    /// Five minutes in the middle of the screen.
    pub fn countdown() -> Self {
        Self {
            items: vec![
                bar(0.3, 0.33, 0.4, 0.34, DARK),
                text("Starting in", (0.5, 0.37), 0.05, false, Align::Center),
                text("{timer}", (0.5, 0.43), 0.18, true, Align::Center),
            ],
            timer: Timer {
                count: Count::Down,
                length_ms: 5 * 60 * 1000,
            },
        }
    }

    /// The time of day, near the top right.
    pub fn clock() -> Self {
        Self {
            items: vec![
                bar(0.84, 0.05, 0.12, 0.09, DARK),
                text("{time}", (0.9, 0.058), 0.06, true, Align::Center),
            ],
            timer: Timer::default(),
        }
    }

    /// Two teams, their scores and a game clock, near the top left.
    pub fn scoreboard(home: &str, away: &str) -> Self {
        Self {
            items: vec![
                bar(0.04, 0.05, 0.42, 0.08, DARK),
                bar(0.18, 0.05, 0.1, 0.08, ACCENT),
                text(home, (0.11, 0.065), 0.04, true, Align::Center),
                text("0", (0.205, 0.06), 0.05, true, Align::Center),
                text("0", (0.255, 0.06), 0.05, true, Align::Center),
                text(away, (0.33, 0.065), 0.04, true, Align::Center),
                text("{timer}", (0.42, 0.065), 0.04, false, Align::Center),
            ],
            timer: Timer::default(),
        }
    }

    /// News running along the bottom.
    pub fn ticker(text: &str) -> Self {
        Self {
            items: vec![
                bar(0.0, 0.9, 1.0, 0.07, DARK),
                TitleItem::Ticker(Ticker {
                    text: text.into(),
                    ..Ticker::default()
                }),
            ],
            timer: Timer::default(),
        }
    }

    pub fn is_valid(&self) -> bool {
        let place = |v: &f32| (-1.0..=2.0).contains(v);
        let length = |v: &f32| (0.0..=2.0).contains(v);
        self.timer.is_valid()
            && self.items.len() <= Self::MAX_ITEMS
            && self.items.iter().all(|item| item.motion().is_valid())
            && self
                .items
                .iter()
                .filter_map(TitleItem::text)
                .all(|text| text.chars().count() <= Self::MAX_TEXT)
            && self.items.iter().all(|item| match item {
                TitleItem::Text { x, y, size, .. } => {
                    place(x) && place(y) && (Self::MIN_SIZE..=1.0).contains(size)
                }
                TitleItem::Ticker(ticker) => {
                    place(&ticker.x)
                        && place(&ticker.y)
                        && length(&ticker.width)
                        && (Self::MIN_SIZE..=Ticker::MAX_SIZE).contains(&ticker.size)
                        && (0.0..=Ticker::MAX_SPEED).contains(&ticker.speed)
                }
                TitleItem::Box {
                    x,
                    y,
                    width,
                    height,
                    ..
                }
                | TitleItem::Image {
                    x,
                    y,
                    width,
                    height,
                    ..
                } => place(x) && place(y) && length(width) && length(height),
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(items: &str) -> Title {
        serde_json::from_str(&format!(r#"{{"items": [{items}]}}"#)).unwrap()
    }

    #[test]
    fn short_text_uses_defaults() {
        let title = parse(r#"{"type": "text", "text": "Hi", "x": 0.5, "y": 0.1, "size": 0.1}"#);
        assert!(title.is_valid());
        assert_eq!(
            title.items[0],
            TitleItem::Text {
                text: "Hi".into(),
                x: 0.5,
                y: 0.1,
                size: 0.1,
                color: Rgba([255; 4]),
                bold: false,
                align: Align::Left,
                font: String::new(),
                motion: Motion::default(),
            }
        );
    }

    #[test]
    fn a_ticker_has_a_message_on_each_line() {
        let title =
            parse(r#"{"type": "ticker", "text": "One\n\n Two ", "x": 0, "y": 0.9, "size": 0.05}"#);
        assert!(title.is_valid());
        let TitleItem::Ticker(ticker) = &title.items[0] else {
            panic!("not a ticker");
        };
        assert_eq!(ticker.messages().collect::<Vec<_>>(), ["One", "Two"]);
        assert_eq!((ticker.width, ticker.speed), (1.0, 0.08));
        let long = Title::ticker(&"a".repeat(Title::MAX_TEXT + 1));
        assert!(!long.is_valid());
    }

    #[test]
    fn ranges_are_checked() {
        assert!(Title::default().is_valid());
        for title in [
            Title::lower_third("Ada", "Engineer"),
            Title::countdown(),
            Title::clock(),
            Title::scoreboard("HOME", "AWAY"),
            Title::ticker("News"),
        ] {
            assert!(title.is_valid());
        }
        for bad in [
            r#"{"type": "text", "text": "Hi", "x": 3, "y": 0, "size": 0.1}"#,
            r#"{"type": "text", "text": "Hi", "x": 0, "y": 0, "size": 0}"#,
            r#"{"type": "text", "text": "Hi", "x": 0, "y": 0, "size": 1.1}"#,
            r#"{"type": "box", "x": 0, "y": 0, "width": -1, "height": 1, "color": [0, 0, 0, 0]}"#,
            r#"{"type": "image", "path": "logo.png", "x": 0, "y": 0, "width": 3, "height": 1}"#,
            r#"{"type": "ticker", "text": "Hi", "x": 0, "y": 0, "size": 0.2}"#,
            r#"{"type": "ticker", "text": "Hi", "x": 0, "y": 0, "size": 0.05, "speed": -1}"#,
        ] {
            assert!(!parse(bad).is_valid(), "{bad}");
        }
        let mut long = Title::lower_third(&"a".repeat(Title::MAX_TEXT + 1), "");
        assert!(!long.is_valid());
        long.items.clear();
        long.timer.length_ms = Timer::MAX_LENGTH_MS + 1;
        assert!(!long.is_valid());
        long.timer = Timer::default();
        long.items = vec![Title::lower_third("", "").items[0].clone(); Title::MAX_ITEMS + 1];
        assert!(!long.is_valid());
    }
}
