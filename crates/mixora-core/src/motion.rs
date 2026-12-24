use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{InputId, InputSource, Rect, Show, Title, TitleItem};

/// How an item of a title comes on. It plays backwards when the title goes off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Motion {
    pub effect: MotionEffect,
    /// Counted from when the title goes on air.
    pub delay_ms: u32,
    pub duration_ms: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionEffect {
    /// Is there at once.
    #[default]
    Cut,
    Fade,
    /// Moves up a little while fading in.
    Rise,
    /// Is revealed left to right.
    Wipe,
    /// Comes in from the left edge of the picture.
    FromLeft,
    /// Comes in from the right edge of the picture.
    FromRight,
}

/// How to draw something that is on its way in. All values are fractions of the picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionStep {
    pub x: f32,
    pub y: f32,
    pub opacity: f32,
    pub clip: Rect,
}

const RISE: f32 = 0.04;
const STAGGER_MS: u32 = 120;
const ANIMATED_MS: u32 = 500;

impl Motion {
    pub const MAX_MS: u32 = 60_000;

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn is_valid(self) -> bool {
        self.delay_ms.max(self.duration_ms) <= Self::MAX_MS
    }

    /// When it has fully come on. A cut takes no time of its own.
    fn end_ms(self) -> u32 {
        match self.effect {
            MotionEffect::Cut => self.delay_ms,
            _ => self.delay_ms + self.duration_ms,
        }
    }

    /// What covers `area` looks like this long after the title came on, if it shows at all.
    #[allow(clippy::cast_precision_loss)]
    pub fn step(self, time_ms: f32, area: Rect) -> Option<MotionStep> {
        let still = MotionStep {
            x: 0.0,
            y: 0.0,
            opacity: 1.0,
            clip: Rect::FULL,
        };
        if time_ms >= self.end_ms() as f32 {
            return Some(still);
        }
        let done = (time_ms - self.delay_ms as f32) / self.duration_ms as f32;
        if self.effect == MotionEffect::Cut || done <= 0.0 {
            return None;
        }
        // Starts fast and settles gently.
        let left = (1.0 - done).powi(3);
        Some(match self.effect {
            MotionEffect::Cut => still,
            MotionEffect::Fade => MotionStep {
                opacity: done,
                ..still
            },
            MotionEffect::Rise => MotionStep {
                y: RISE * left,
                opacity: done,
                ..still
            },
            MotionEffect::Wipe => MotionStep {
                clip: Rect {
                    right: area.right - (area.right - area.left) * left,
                    ..Rect::FULL
                },
                ..still
            },
            MotionEffect::FromLeft => MotionStep {
                x: -area.right * left,
                ..still
            },
            MotionEffect::FromRight => MotionStep {
                x: (1.0 - area.left) * left,
                ..still
            },
        })
    }
}

impl Title {
    pub fn is_animated(&self) -> bool {
        self.items.iter().any(|item| !item.motion().is_default())
    }

    /// Neighbouring items that move together, from back to front. A ticker is on its own.
    pub fn parts(&self) -> impl Iterator<Item = &[TitleItem]> {
        let ticker = |item: &TitleItem| matches!(item, TitleItem::Ticker(_));
        self.items
            .chunk_by(move |a, b| a.motion() == b.motion() && !ticker(a) && !ticker(b))
    }

    pub fn has_ticker(&self) -> bool {
        let mut items = self.items.iter();
        items.any(|item| matches!(item, TitleItem::Ticker(_)))
    }

    /// Items come on one after another: boxes are wiped in, texts and images rise.
    #[must_use]
    pub fn animated(mut self) -> Self {
        for (index, item) in (0..).zip(&mut self.items) {
            let effect = match item {
                TitleItem::Box { .. } => MotionEffect::Wipe,
                _ => MotionEffect::Rise,
            };
            *item.motion_mut() = Motion {
                effect,
                delay_ms: index * STAGGER_MS,
                duration_ms: ANIMATED_MS,
            };
        }
        self
    }

    fn motion_ms(&self) -> u32 {
        let ends = self.items.iter().map(|item| item.motion().end_ms());
        ends.max().unwrap_or(0)
    }
}

impl Show {
    pub(crate) fn is_animated(&self, id: InputId) -> bool {
        self.title(id).is_ok_and(Title::is_animated)
            || self.graphic(id).is_ok_and(|graphic| graphic.leave_ms > 0)
    }

    /// How many frames the items of a title take to come on. Zero if nothing moves.
    fn motion_frames(&self, id: InputId) -> u32 {
        match self.title(id).map_or(0, Title::motion_ms) {
            0 => 0,
            ms => self.format.frame_rate.frames_for_millis(ms),
        }
    }

    /// Frames until the items of a title have all come on.
    pub(crate) fn motion_left(&self, id: InputId) -> u32 {
        let done = self.title_frames.get(&id).copied().unwrap_or(0);
        self.motion_frames(id).saturating_sub(done)
    }

    /// Makes a title go backwards from where it is, and returns how many frames that takes.
    /// A graphic goes off in its own way.
    pub(crate) fn rewind_motion(&mut self, id: InputId) -> u32 {
        if let Ok(graphic) = self.graphic(id) {
            return self.format.frame_rate.frames_for_millis(graphic.leave_ms);
        }
        let length = self.motion_frames(id);
        let Some(done) = self.title_frames.get_mut(&id) else {
            return 0;
        };
        *done = length.min(*done);
        *done
    }

    /// Milliseconds since each title on air came on, for those with items still moving.
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    pub(crate) fn moving_titles(&self) -> Vec<(InputId, f32)> {
        let frame_ms = self.frame_ms();
        self.inputs
            .iter()
            .filter(|input| matches!(input.source, InputSource::Title { .. }))
            .filter(|input| self.motion_left(input.id) > 0)
            .map(|input| {
                let done = self.title_frames.get(&input.id).copied().unwrap_or(0);
                (input.id, (f64::from(done) * frame_ms) as f32)
            })
            .collect()
    }

    fn frame_ms(&self) -> f64 {
        let rate = self.format.frame_rate;
        1000.0 * f64::from(rate.den) / f64::from(rate.num)
    }

    /// Milliseconds since each title with a ticker went on air. Zero if it is not on air.
    #[allow(clippy::cast_precision_loss)]
    pub(crate) fn running_titles(&self) -> Vec<(InputId, f64)> {
        let ids = self.inputs.iter().map(|input| input.id);
        ids.filter(|id| self.title(*id).is_ok_and(Title::has_ticker))
            .map(|id| {
                let frames = self.ticker_frames.get(&id).copied().unwrap_or(0);
                (id, frames as f64 * self.frame_ms())
            })
            .collect()
    }

    /// What is on air, and what of it is on its way off by itself.
    pub(crate) fn shown_and_leaving(&self) -> (HashSet<InputId>, HashSet<InputId>) {
        let on_air = self.program_composition().layers;
        let shown = self.shown(on_air.iter().map(|layer| layer.input));
        let background = self.background().layers.into_iter().map(|l| l.input);
        let kept = self.shown(background.chain(self.overlays.iter().flatten().copied()));
        let leaving = self.rewinding().filter(|id| !kept.contains(id)).collect();
        (shown, leaving)
    }

    pub(crate) fn advance_titles(&mut self) {
        let is_title = |input: &&crate::Input| matches!(input.source, InputSource::Title { .. });
        let titles: Vec<_> = self.inputs.iter().filter(is_title).map(|i| i.id).collect();
        if titles.is_empty() {
            return;
        }
        let (shown, leaving) = self.shown_and_leaving();
        for id in titles {
            if !shown.contains(&id) {
                self.title_frames.remove(&id);
                self.ticker_frames.remove(&id);
                continue;
            }
            if self.title(id).is_ok_and(Title::has_ticker) {
                *self.ticker_frames.entry(id).or_insert(0) += 1;
            } else {
                self.ticker_frames.remove(&id);
            }
            let frames = self.title_frames.entry(id).or_insert(0);
            *frames = if leaving.contains(&id) {
                frames.saturating_sub(1)
            } else {
                frames.saturating_add(1)
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, Event, OverlayEffect, VideoFormat};

    const NAME: InputId = InputId(1);
    // Four items: the last starts at 360 ms and takes 500 ms, 52 frames in all.
    const FRAMES: u32 = 52;

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for title in [
            Title::lower_third("Ada", "Engineer").animated(),
            Title::default(),
        ] {
            let source = InputSource::Title { title };
            let name = "Name".into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        show
    }

    fn put(show: &mut Show, input: Option<InputId>) {
        show.apply(Action::SetOverlay { channel: 1, input })
            .unwrap();
    }

    fn run(show: &mut Show, frames: u32) -> Vec<Event> {
        (0..frames).flat_map(|_| show.advance_frame()).collect()
    }

    /// Frames into its motion, or `None` once it has settled.
    #[allow(clippy::cast_possible_truncation)]
    fn position(show: &Show) -> Option<i32> {
        let moving = show.program_composition().moving;
        let time = moving.iter().find(|(id, _)| *id == NAME)?.1;
        Some((time * 0.06).round() as i32)
    }

    #[test]
    fn a_title_comes_on_and_goes_off_by_itself() {
        let mut show = show();
        let effect = OverlayEffect {
            enter_ms: 5000,
            leave_ms: 5000,
            ..OverlayEffect::default()
        };
        show.apply(Action::SetOverlayEffect { channel: 1, effect })
            .unwrap();
        put(&mut show, Some(NAME));
        assert_eq!(position(&show), Some(0));
        assert_eq!(run(&mut show, 10), []);
        assert_eq!(position(&show), Some(10));
        let (channel, input) = (1, NAME);
        let entered = Event::OverlayEntered { channel, input };
        assert_eq!(run(&mut show, FRAMES - 10), [entered]);
        assert_eq!(position(&show), None);
        run(&mut show, 100);

        put(&mut show, None);
        assert_eq!(position(&show), None);
        assert_eq!(run(&mut show, FRAMES - 1), []);
        assert_eq!(position(&show), Some(1));
        assert_eq!(show.program_composition().layers.len(), 1);
        let left = Event::OverlayLeft { channel, input };
        assert_eq!(run(&mut show, 1), [left]);
        assert_eq!(show.program_composition().layers.len(), 0);
        put(&mut show, Some(NAME));
        assert_eq!(position(&show), Some(0));
    }

    #[test]
    fn turning_back_carries_on_from_where_the_items_are() {
        let mut show = show();
        put(&mut show, Some(NAME));
        run(&mut show, 20);
        put(&mut show, None);
        run(&mut show, 5);
        assert_eq!(position(&show), Some(15));
        put(&mut show, Some(NAME));
        assert_eq!(position(&show), Some(15));
        assert_eq!(run(&mut show, FRAMES - 15).len(), 1);
        assert_eq!(position(&show), None);
    }

    #[test]
    fn a_title_on_program_starts_when_it_is_cut_in() {
        let mut show = show();
        run(&mut show, 30);
        show.apply(Action::SetPreview { input: NAME }).unwrap();
        assert_eq!(show.preview_composition().moving.len(), 0);
        show.apply(Action::Cut).unwrap();
        assert_eq!(position(&show), Some(0));
        run(&mut show, FRAMES);
        assert_eq!(position(&show), None);
        show.apply(Action::SetProgram { input: InputId(2) })
            .unwrap();
        run(&mut show, 1);
        show.apply(Action::SetProgram { input: NAME }).unwrap();
        assert_eq!(position(&show), Some(0));
    }

    #[test]
    fn a_ticker_runs_on_until_its_title_is_off_air() {
        let mut show = show();
        let title = Title::ticker("News").animated();
        show.apply(Action::SetTitle { input: NAME, title }).unwrap();
        put(&mut show, Some(NAME));
        let ran = |show: &Show| {
            let running = show.program_composition().running;
            let [(NAME, ms)] = running[..] else {
                panic!("{running:?}");
            };
            (ms * 0.06).round()
        };
        assert_eq!(ran(&show), 0.0);
        run(&mut show, 100);
        assert_eq!(ran(&show), 100.0);
        assert_eq!(show.preview_composition().running, []);
        put(&mut show, None);
        run(&mut show, 5);
        // The bar and text are on their way back, but the news is not.
        assert!(position(&show).is_some());
        assert_eq!(ran(&show), 105.0);
        run(&mut show, 100);
        assert_eq!(ran(&show), 0.0);
    }

    #[test]
    fn effects_end_where_the_item_belongs() {
        let area = Rect {
            left: 0.25,
            top: 0.5,
            right: 0.75,
            bottom: 1.0,
        };
        let at = |effect, time| {
            let motion = Motion {
                effect,
                delay_ms: 100,
                duration_ms: 100,
            };
            motion.step(time, area)
        };
        for effect in [
            MotionEffect::Cut,
            MotionEffect::Fade,
            MotionEffect::Rise,
            MotionEffect::Wipe,
            MotionEffect::FromLeft,
            MotionEffect::FromRight,
        ] {
            assert_eq!(at(effect, 100.0 - 0.1), None, "{effect:?}");
            let end = at(effect, 200.0).unwrap();
            assert_eq!((end.x, end.y, end.opacity), (0.0, 0.0, 1.0), "{effect:?}");
            assert_eq!(end.clip, Rect::FULL);
        }
        // Halfway in time, an eighth of the way is left.
        assert_eq!(at(MotionEffect::Fade, 150.0).unwrap().opacity, 0.5);
        assert_eq!(at(MotionEffect::Wipe, 150.0).unwrap().clip.right, 0.6875);
        assert_eq!(at(MotionEffect::FromLeft, 150.0).unwrap().x, -0.09375);
        assert_eq!(at(MotionEffect::FromRight, 150.0).unwrap().x, 0.09375);
    }

    #[test]
    fn items_that_move_together_are_one_part() {
        let mut title = Title::lower_third("Ada", "Engineer");
        assert_eq!(title.parts().count(), 1);
        assert!(!title.is_animated());
        title.items[3].motion_mut().delay_ms = 500;
        assert!(title.is_animated());
        assert_eq!(title.parts().map(<[_]>::len).collect::<Vec<_>>(), [3, 1]);
        title.items[0].motion_mut().duration_ms = Motion::MAX_MS + 1;
        assert!(!title.is_valid());
    }
}
