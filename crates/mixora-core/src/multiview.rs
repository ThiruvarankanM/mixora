use serde::{Deserialize, Serialize};

use crate::{
    ActionError, Align, Event, InputId, Motion, Rect, Rgba, Show, TimeOfDay, Title, TitleItem,
};

/// Many pictures on one screen, with a border on the ones that are live or next.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Multiview {
    pub layout: MultiviewLayout,
    /// What each place shows, in order. Empty shows preview, program and then the inputs.
    pub views: Vec<View>,
    pub hide_labels: bool,
    pub hide_meters: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MultiviewLayout {
    /// Two large pictures above eight small ones.
    #[default]
    TwoAndEight,
    /// One large picture with five small ones around it.
    OneAndFive,
    Four,
    Nine,
    Sixteen,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "show", rename_all = "snake_case", deny_unknown_fields)]
pub enum View {
    Preview,
    Program,
    Input {
        input: InputId,
    },
    /// The time of day.
    Clock,
    #[default]
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tally {
    Program,
    Preview,
}

/// One place of the multiview, ready to be drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    pub view: View,
    pub area: Rect,
    pub tally: Option<Tally>,
}

/// Height of a label strip, as a fraction of its tile.
const STRIP: f32 = 0.13;
const STRIP_COLOR: Rgba = Rgba([0, 0, 0, 170]);

impl MultiviewLayout {
    pub const ALL: [Self; 5] = [
        Self::TwoAndEight,
        Self::OneAndFive,
        Self::Four,
        Self::Nine,
        Self::Sixteen,
    ];

    pub fn areas(self) -> Vec<Rect> {
        match self {
            Self::TwoAndEight => {
                let mut areas = grid(2, 1, 2, 0);
                areas.extend(grid(4, 2, 4, 2));
                areas
            }
            Self::OneAndFive => {
                let mut areas = grid(3, 3, 3, 0);
                // The large picture takes the place of the four small ones in the corner.
                let (corner, others): (Vec<_>, Vec<_>) = areas
                    .drain(..)
                    .partition(|a| a.right < 0.9 && a.bottom < 0.9);
                let large = Rect {
                    right: corner[3].right,
                    bottom: corner[3].bottom,
                    ..Rect::FULL
                };
                std::iter::once(large).chain(others).collect()
            }
            Self::Four => grid(2, 2, 2, 0),
            Self::Nine => grid(3, 3, 3, 0),
            Self::Sixteen => grid(4, 4, 4, 0),
        }
    }
}

/// `rows` rows of `columns` tiles that are 1/`parts` of the output, from row `first` down.
fn grid(columns: u8, rows: u8, parts: u8, first: u8) -> Vec<Rect> {
    let edge = |n: u8| f32::from(n) / f32::from(parts);
    (first..first + rows)
        .flat_map(|row| {
            (0..columns).map(move |column| Rect {
                left: edge(column),
                top: edge(row),
                right: edge(column + 1),
                bottom: edge(row + 1),
            })
        })
        .collect()
}

impl View {
    pub(crate) fn input(self) -> Option<InputId> {
        match self {
            Self::Input { input } => Some(input),
            _ => None,
        }
    }
}

impl Show {
    pub fn multiview(&self) -> &Multiview {
        &self.multiview
    }

    /// What each place shows, with the automatic choice filled in.
    pub fn multiview_views(&self) -> Vec<View> {
        let chosen = &self.multiview.views;
        let views: Vec<_> = if chosen.is_empty() {
            let inputs = self.inputs.iter().map(|i| View::Input { input: i.id });
            [View::Preview, View::Program]
                .into_iter()
                .chain(inputs)
                .collect()
        } else {
            chosen.clone()
        };
        let places = self.multiview.layout.areas().len();
        let empty = std::iter::repeat(View::Empty);
        views.into_iter().chain(empty).take(places).collect()
    }

    pub fn multiview_tiles(&self) -> Vec<Tile> {
        let on_air = self.on_air();
        self.multiview_views()
            .into_iter()
            .zip(self.multiview.layout.areas())
            .map(|(view, area)| Tile {
                view,
                area,
                tally: match view {
                    View::Program => Some(Tally::Program),
                    View::Preview => Some(Tally::Preview),
                    View::Input { input } if on_air.contains_key(&input) => Some(Tally::Program),
                    View::Input { input } if self.preview == Some(input) => Some(Tally::Preview),
                    _ => None,
                },
            })
            .collect()
    }

    /// The names and clocks drawn over the multiview.
    pub fn multiview_text(&self, now: TimeOfDay) -> Title {
        let mut items = Vec::new();
        for Tile { view, area, .. } in self.multiview_tiles() {
            if view == View::Clock {
                items.push(clock(area, now));
            } else if let Some(name) = self.view_name(view)
                && !self.multiview.hide_labels
            {
                items.extend(label(area, &name));
            }
        }
        Title {
            items,
            ..Title::default()
        }
    }

    fn view_name(&self, view: View) -> Option<String> {
        match view {
            View::Preview => Some("PREVIEW".into()),
            View::Program => Some("PROGRAM".into()),
            View::Input { input } => self.input(input).map(|i| i.name.clone()),
            View::Clock | View::Empty => None,
        }
    }

    pub(crate) fn set_multiview(&mut self, next: Multiview) -> Result<Vec<Event>, ActionError> {
        if next.views.len() > next.layout.areas().len() {
            return Err(ActionError::InvalidMultiview);
        }
        for input in next.views.iter().filter_map(|v| v.input()) {
            self.ensure_exists(input)?;
        }
        if self.multiview == next {
            return Ok(Vec::new());
        }
        self.multiview = next.clone();
        Ok(vec![Event::MultiviewChanged { multiview: next }])
    }

    /// Leaves a gap where a removed input was, so the others stay in place.
    pub(crate) fn clear_views_of(&mut self, removed: InputId) -> Option<Event> {
        let mut found = false;
        for view in &mut self.multiview.views {
            if view.input() == Some(removed) {
                *view = View::Empty;
                found = true;
            }
        }
        found.then(|| Event::MultiviewChanged {
            multiview: self.multiview.clone(),
        })
    }
}

fn label(area: Rect, name: &str) -> [TitleItem; 2] {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let strip = height * STRIP;
    [
        TitleItem::Box {
            x: area.left,
            y: area.bottom - strip,
            width,
            height: strip,
            color: STRIP_COLOR,
            motion: Motion::default(),
        },
        line(
            &shortened(name, 24),
            (area.left + width / 2.0, area.bottom - strip * 0.92),
            strip * 0.65,
        ),
    ]
}

fn clock(area: Rect, now: TimeOfDay) -> TitleItem {
    let height = area.bottom - area.top;
    line(
        &format!("{now}:{:02}", now.second),
        (
            f32::midpoint(area.left, area.right),
            area.top + height * 0.36,
        ),
        height * 0.22,
    )
}

fn line(text: &str, (x, y): (f32, f32), size: f32) -> TitleItem {
    TitleItem::Text {
        text: text.into(),
        x,
        y,
        size,
        color: Rgba([255; 4]),
        bold: true,
        align: Align::Center,
        font: String::new(),
        motion: Motion::default(),
    }
}

fn shortened(name: &str, longest: usize) -> String {
    let name = name.replace(['\n', '\r'], " ");
    if name.chars().count() <= longest {
        return name;
    }
    let start: String = name.chars().take(longest - 1).collect();
    format!("{}…", start.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, InputSource, VideoFormat};

    fn show_with(count: u32) -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for n in 1..=count {
            show.apply(Action::AddInput {
                name: format!("Camera {n}"),
                source: InputSource::Color { color: Rgba::BLACK },
            })
            .unwrap();
        }
        show
    }

    fn input(id: u32) -> View {
        View::Input { input: InputId(id) }
    }

    fn set(show: &mut Show, layout: MultiviewLayout, views: &[View]) -> Vec<Event> {
        show.apply(Action::SetMultiview {
            multiview: Multiview {
                layout,
                views: views.to_vec(),
                ..Multiview::default()
            },
        })
        .unwrap()
    }

    #[test]
    fn layouts_fill_the_screen_without_overlap() {
        let sizes = [10, 6, 4, 9, 16];
        for (layout, size) in MultiviewLayout::ALL.into_iter().zip(sizes) {
            let areas = layout.areas();
            assert_eq!(areas.len(), size, "{layout:?}");
            let covered: f32 = areas
                .iter()
                .map(|a| (a.right - a.left) * (a.bottom - a.top))
                .sum();
            assert!((covered - 1.0).abs() < 1e-4, "{layout:?} {covered}");
            for (index, a) in areas.iter().enumerate() {
                // Every tile has the shape of the output.
                assert!((a.right - a.left - (a.bottom - a.top)).abs() < 1e-5);
                for b in &areas[index + 1..] {
                    let wide = a.right.min(b.right) - a.left.max(b.left);
                    let tall = a.bottom.min(b.bottom) - a.top.max(b.top);
                    assert!(wide < 1e-5 || tall < 1e-5, "{layout:?} {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn inputs_appear_by_themselves_until_places_are_chosen() {
        let mut show = show_with(12);
        let views = show.multiview_views();
        assert_eq!(views[..3], [View::Preview, View::Program, input(1)]);
        assert_eq!(views.len(), 10);
        set(&mut show, MultiviewLayout::Four, &[input(7), View::Clock]);
        assert_eq!(
            show.multiview_views(),
            [input(7), View::Clock, View::Empty, View::Empty]
        );
    }

    #[test]
    fn borders_follow_program_preview_and_overlays() {
        let mut show = show_with(4);
        for action in [
            Action::SetProgram { input: InputId(1) },
            Action::SetPreview { input: InputId(2) },
            Action::SetOverlay {
                channel: 1,
                input: Some(InputId(3)),
            },
        ] {
            show.apply(action).unwrap();
        }
        let tally: Vec<_> = show.multiview_tiles()[2..6]
            .iter()
            .map(|t| t.tally)
            .collect();
        assert_eq!(
            tally,
            [
                Some(Tally::Program),
                Some(Tally::Preview),
                Some(Tally::Program),
                None
            ]
        );
    }

    #[test]
    fn labels_name_inputs_and_clocks_show_seconds() {
        let mut show = show_with(1);
        set(&mut show, MultiviewLayout::Four, &[input(1), View::Clock]);
        let now = TimeOfDay {
            hour: 9,
            minute: 5,
            second: 7,
        };
        let texts = |show: &Show| -> Vec<String> {
            let items = show.multiview_text(now).items.into_iter();
            items
                .filter_map(|item| match item {
                    TitleItem::Text { text, .. } => Some(text),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(texts(&show), ["Camera 1", "09:05:07"]);
        show.apply(Action::RenameInput {
            input: InputId(1),
            name: "A camera with a very long name".into(),
        })
        .unwrap();
        assert_eq!(texts(&show)[0], "A camera with a very lo…");
    }

    #[test]
    fn removing_an_input_leaves_its_place_empty() {
        let mut show = show_with(2);
        let views = [input(1), input(2)];
        assert_eq!(set(&mut show, MultiviewLayout::Four, &views).len(), 1);
        assert_eq!(set(&mut show, MultiviewLayout::Four, &views), []);
        show.apply(Action::RemoveInput { input: InputId(1) })
            .unwrap();
        assert_eq!(show.multiview().views, [View::Empty, input(2)]);
        let loaded = Show::from_show_file(&show.to_show_file()).unwrap();
        assert_eq!(loaded.multiview(), show.multiview());
    }

    #[test]
    fn unknown_inputs_and_too_many_views_are_refused() {
        let mut show = show_with(1);
        for views in [vec![input(9)], vec![View::Clock; 5]] {
            let multiview = Multiview {
                layout: MultiviewLayout::Four,
                views,
                ..Multiview::default()
            };
            show.apply(Action::SetMultiview { multiview }).unwrap_err();
        }
        assert_eq!(show.multiview(), &Multiview::default());
    }
}
