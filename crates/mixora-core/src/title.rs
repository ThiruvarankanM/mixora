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
}

impl TitleItem {
    pub fn motion(&self) -> Motion {
        match self {
            Self::Text { motion, .. } | Self::Box { motion, .. } | Self::Image { motion, .. } => {
                *motion
            }
        }
    }

    pub fn motion_mut(&mut self) -> &mut Motion {
        match self {
            Self::Text { motion, .. } | Self::Box { motion, .. } | Self::Image { motion, .. } => {
                motion
            }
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

    pub fn is_valid(&self) -> bool {
        let place = |v: &f32| (-1.0..=2.0).contains(v);
        let length = |v: &f32| (0.0..=2.0).contains(v);
        self.timer.is_valid()
            && self.items.len() <= Self::MAX_ITEMS
            && self.items.iter().all(|item| item.motion().is_valid())
            && self.items.iter().all(|item| match item {
                TitleItem::Text {
                    text, x, y, size, ..
                } => {
                    text.chars().count() <= Self::MAX_TEXT
                        && place(x)
                        && place(y)
                        && (Self::MIN_SIZE..=1.0).contains(size)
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
    fn ranges_are_checked() {
        assert!(Title::default().is_valid());
        for title in [
            Title::lower_third("Ada", "Engineer"),
            Title::countdown(),
            Title::clock(),
            Title::scoreboard("HOME", "AWAY"),
        ] {
            assert!(title.is_valid());
        }
        for bad in [
            r#"{"type": "text", "text": "Hi", "x": 3, "y": 0, "size": 0.1}"#,
            r#"{"type": "text", "text": "Hi", "x": 0, "y": 0, "size": 0}"#,
            r#"{"type": "text", "text": "Hi", "x": 0, "y": 0, "size": 1.1}"#,
            r#"{"type": "box", "x": 0, "y": 0, "width": -1, "height": 1, "color": [0, 0, 0, 0]}"#,
            r#"{"type": "image", "path": "logo.png", "x": 0, "y": 0, "width": 3, "height": 1}"#,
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
