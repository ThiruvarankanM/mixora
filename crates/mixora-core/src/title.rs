use serde::{Deserialize, Serialize};

use crate::{Rgba, Timer};

/// Text and boxes drawn over a transparent picture, later items in front.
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
    },
    Box {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: Rgba,
    },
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

impl Title {
    pub const MAX_ITEMS: usize = 64;
    pub const MAX_TEXT: usize = 2000;
    pub const MIN_SIZE: f32 = 0.005;

    /// A name and a role on a dark bar, near the bottom left.
    pub fn lower_third(name: &str, role: &str) -> Self {
        let text = |text: &str, y, size, bold| TitleItem::Text {
            text: text.into(),
            x: 0.08,
            y,
            size,
            color: white(),
            bold,
            align: Align::Left,
            font: String::new(),
        };
        let bar = |x, width, color| TitleItem::Box {
            x,
            y: 0.76,
            width,
            height: 0.15,
            color,
        };
        Self {
            items: vec![
                bar(0.06, 0.45, Rgba([16, 20, 28, 225])),
                bar(0.06, 0.006, Rgba([230, 60, 50, 255])),
                text(name, 0.775, 0.06, true),
                text(role, 0.85, 0.036, false),
            ],
            timer: Timer::default(),
        }
    }

    pub fn is_valid(&self) -> bool {
        let place = |v: &f32| (-1.0..=2.0).contains(v);
        let length = |v: &f32| (0.0..=2.0).contains(v);
        self.timer.is_valid()
            && self.items.len() <= Self::MAX_ITEMS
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
            }
        );
    }

    #[test]
    fn ranges_are_checked() {
        assert!(Title::default().is_valid());
        assert!(Title::lower_third("Ada", "Engineer").is_valid());
        for bad in [
            r#"{"type": "text", "text": "Hi", "x": 3, "y": 0, "size": 0.1}"#,
            r#"{"type": "text", "text": "Hi", "x": 0, "y": 0, "size": 0}"#,
            r#"{"type": "text", "text": "Hi", "x": 0, "y": 0, "size": 1.1}"#,
            r#"{"type": "box", "x": 0, "y": 0, "width": -1, "height": 1, "color": [0, 0, 0, 0]}"#,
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
