use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{ActionError, Event, InputId, InputSource, Show, Title, TitleItem};

/// What a title's `{timer}` shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Timer {
    pub count: Count,
    /// Where a countdown starts and a stopwatch ends. A stopwatch with zero never ends.
    pub length_ms: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Count {
    #[default]
    Up,
    Down,
}

impl Timer {
    pub const MAX_LENGTH_MS: u32 = 24 * 60 * 60 * 1000;

    pub(crate) fn is_valid(self) -> bool {
        self.length_ms <= Self::MAX_LENGTH_MS
    }

    #[allow(clippy::trivially_copy_pass_by_ref)]
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn ends_at(self) -> Option<u64> {
        (self.count == Count::Down || self.length_ms > 0).then_some(self.length_ms.into())
    }

    /// Whole seconds to show. A countdown reaches zero only when it ends.
    fn seconds(self, elapsed_ms: u64) -> u64 {
        let length = u64::from(self.length_ms);
        match self.count {
            Count::Up => elapsed_ms / 1000,
            Count::Down => length.saturating_sub(elapsed_ms).div_ceil(1000),
        }
    }
}

/// How far a title's timer has got. Not saved with the show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Progress {
    frames: u64,
    running: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TimerState {
    pub input: InputId,
    pub running: bool,
    pub seconds: u64,
}

/// A local wall-clock time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TimeOfDay {
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// Hours and minutes, such as `19:30`.
impl fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.hour, self.minute)
    }
}

impl TimeOfDay {
    fn twelve_hour(self) -> String {
        let hour = (self.hour + 11) % 12 + 1;
        let half = if self.hour < 12 { "AM" } else { "PM" };
        format!("{hour}:{:02} {half}", self.minute)
    }
}

fn clock_face(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

impl Title {
    pub fn has_timer(&self) -> bool {
        self.mentions("{timer}")
    }

    fn mentions(&self, part: &str) -> bool {
        let mut texts = self.items.iter().filter_map(TitleItem::text);
        texts.any(|text| text.contains(part))
    }

    fn filled(&self, timer: u64, now: TimeOfDay) -> Self {
        let mut title = self.clone();
        for item in &mut title.items {
            if let Some(text) = item.text_mut()
                && text.contains('{')
            {
                *text = text
                    .replace("{timer}", &clock_face(timer))
                    .replace("{time}", &now.to_string())
                    .replace("{time:seconds}", &format!("{now}:{:02}", now.second))
                    .replace("{time:12}", &now.twelve_hour());
            }
        }
        title
    }
}

impl Show {
    /// The title as it reads now, with its timer, the time of day and data filled in.
    pub fn title_at(&self, id: InputId, now: TimeOfDay) -> Option<Title> {
        let title = self.title(id).ok()?;
        let mut title = title.filled(self.timer_state(id, title.timer).seconds, now);
        self.fill_data(&mut title);
        Some(title)
    }

    /// Titles whose picture can change by itself.
    pub fn live_titles(&self) -> impl Iterator<Item = InputId> {
        self.inputs.iter().filter_map(|input| match &input.source {
            InputSource::Title { title }
                if title.has_timer() || title.mentions("{time") || self.shows_data(title) =>
            {
                Some(input.id)
            }
            _ => None,
        })
    }

    /// The timer of every title that shows one.
    pub fn timers(&self) -> Vec<TimerState> {
        self.inputs
            .iter()
            .filter_map(|input| match &input.source {
                InputSource::Title { title } if title.has_timer() => {
                    Some(self.timer_state(input.id, title.timer))
                }
                _ => None,
            })
            .collect()
    }

    fn timer_state(&self, input: InputId, timer: Timer) -> TimerState {
        let progress = self.timers.get(&input).copied().unwrap_or_default();
        TimerState {
            input,
            running: progress.running,
            seconds: timer.seconds(self.elapsed_ms(timer, progress.frames)),
        }
    }

    fn elapsed_ms(&self, timer: Timer, frames: u64) -> u64 {
        let rate = self.format.frame_rate;
        let ms = frames * 1000 * u64::from(rate.den) / u64::from(rate.num);
        timer.ends_at().map_or(ms, |end| ms.min(end))
    }

    pub(crate) fn title(&self, id: InputId) -> Result<&Title, ActionError> {
        self.ensure_exists(id)?;
        match self.input(id).map(|input| &input.source) {
            Some(InputSource::Title { title }) => Ok(title),
            _ => Err(ActionError::NotATitle(id)),
        }
    }

    /// Starting a timer that has ended starts it over.
    pub(crate) fn start_timer(&mut self, input: InputId) -> Result<Vec<Event>, ActionError> {
        let timer = self.title(input)?.timer;
        let mut progress = self.timers.get(&input).copied().unwrap_or_default();
        if progress.running {
            return Ok(Vec::new());
        }
        if timer.ends_at() == Some(self.elapsed_ms(timer, progress.frames)) {
            progress.frames = 0;
        }
        progress.running = true;
        self.timers.insert(input, progress);
        Ok(vec![Event::TimerStarted { input }])
    }

    pub(crate) fn stop_timer(&mut self, input: InputId) -> Result<Vec<Event>, ActionError> {
        self.title(input)?;
        match self.timers.get_mut(&input) {
            Some(progress) if progress.running => {
                progress.running = false;
                Ok(vec![Event::TimerStopped { input }])
            }
            _ => Ok(Vec::new()),
        }
    }

    pub(crate) fn reset_timer(&mut self, input: InputId) -> Result<Vec<Event>, ActionError> {
        self.title(input)?;
        Ok(match self.timers.remove(&input) {
            Some(_) => vec![Event::TimerReset { input }],
            None => Vec::new(),
        })
    }

    pub(crate) fn advance_timers(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        let running: Vec<_> = self
            .timers
            .iter()
            .filter(|(_, progress)| progress.running)
            .map(|(&input, &progress)| (input, progress))
            .collect();
        for (input, mut progress) in running {
            let Ok(timer) = self.title(input).map(|title| title.timer) else {
                self.timers.remove(&input);
                continue;
            };
            let before = timer.seconds(self.elapsed_ms(timer, progress.frames));
            progress.frames += 1;
            let elapsed = self.elapsed_ms(timer, progress.frames);
            let seconds = timer.seconds(elapsed);
            if seconds != before {
                events.push(Event::TimerTicked { input, seconds });
            }
            if timer.ends_at() == Some(elapsed) {
                progress.running = false;
                events.push(Event::TimerEnded { input });
            }
            self.timers.insert(input, progress);
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, FrameRate, VideoFormat};

    const ID: InputId = InputId(1);

    fn show(text: &str, count: Count, length_ms: u32) -> Show {
        let mut show = Show::new(VideoFormat {
            frame_rate: FrameRate::FPS_59_94,
            ..VideoFormat::default()
        })
        .unwrap();
        let mut title = Title::lower_third(text, "");
        title.timer = Timer { count, length_ms };
        let source = InputSource::Title { title };
        let name = "Clock".into();
        show.apply(Action::AddInput { name, source }).unwrap();
        show
    }

    fn text(show: &Show, now: TimeOfDay) -> String {
        let title = show.title_at(ID, now).unwrap();
        let TitleItem::Text { text, .. } = &title.items[2] else {
            panic!("{title:?}");
        };
        text.clone()
    }

    fn run(show: &mut Show, frames: u32) -> Vec<Event> {
        (0..frames).flat_map(|_| show.advance_frame()).collect()
    }

    #[test]
    fn a_countdown_runs_pauses_ends_and_starts_over() {
        let mut show = show("{timer} left", Count::Down, 3000);
        let now = TimeOfDay::default();
        assert_eq!(text(&show, now), "0:03 left");
        assert_eq!(run(&mut show, 60), []);

        let start = Action::StartTimer { input: ID };
        let started = [Event::TimerStarted { input: ID }];
        assert_eq!(show.apply(start.clone()).unwrap(), started);
        assert_eq!(show.apply(start.clone()).unwrap(), []);
        let ticked = |seconds| Event::TimerTicked { input: ID, seconds };
        assert_eq!(run(&mut show, 60), [ticked(2)]);
        assert_eq!(text(&show, now), "0:02 left");

        let stopped = [Event::TimerStopped { input: ID }];
        assert_eq!(
            show.apply(Action::StopTimer { input: ID }),
            Ok(stopped.into())
        );
        assert_eq!(run(&mut show, 600), []);
        show.apply(start.clone()).unwrap();
        // Three seconds are 179.82 frames.
        assert_eq!(run(&mut show, 119), [ticked(1)]);
        let end = [ticked(0), Event::TimerEnded { input: ID }];
        assert_eq!(run(&mut show, 1), end);
        assert_eq!(run(&mut show, 60), []);
        assert_eq!(text(&show, now), "0:00 left");
        assert!(!show.timers()[0].running);

        show.apply(start).unwrap();
        assert_eq!(show.timers()[0].seconds, 3);
    }

    #[test]
    fn a_stopwatch_counts_up_until_it_is_reset() {
        let mut show = show("{timer}", Count::Up, 0);
        let now = TimeOfDay::default();
        show.apply(Action::StartTimer { input: ID }).unwrap();
        let ticks = run(&mut show, 59_940 * 4).len();
        assert_eq!(ticks, 3999 + usize::from(show.timers()[0].seconds == 4000));
        assert!(text(&show, now).starts_with("1:06:"));
        let reset = Action::ResetTimer { input: ID };
        let events = [Event::TimerReset { input: ID }];
        assert_eq!(show.apply(reset.clone()).unwrap(), events);
        assert_eq!(show.apply(reset).unwrap(), []);
        assert_eq!(text(&show, now), "0:00");
        assert_eq!(run(&mut show, 120), []);
    }

    #[test]
    fn a_countdown_can_start_a_trigger() {
        let mut show = show("{timer}", Count::Down, 1000);
        let trigger = serde_json::json!({
            "name": "Go", "when": {"event": "timer_ended", "input": 1},
            "actions": [{"action": "cut"}],
        });
        let trigger = serde_json::from_value(trigger).unwrap();
        show.apply(Action::SetTrigger { trigger }).unwrap();
        show.apply(Action::StartTimer { input: ID }).unwrap();
        for frame in 1..=60 {
            let events = show.advance_frame();
            show.observe(&events);
            assert_eq!(show.take_due_actions().len(), usize::from(frame == 60));
        }
    }

    #[test]
    fn the_time_of_day_is_filled_in() {
        let text = |text_: &str, hour, minute| {
            let show = show(text_, Count::Up, 0);
            assert_eq!(show.live_titles().count(), usize::from(text_ != "{x}"));
            let second = 7;
            text(
                &show,
                TimeOfDay {
                    hour,
                    minute,
                    second,
                },
            )
        };
        assert_eq!(text("{time}", 9, 5), "09:05");
        assert_eq!(text("{time:seconds}", 19, 30), "19:30:07");
        assert_eq!(text("{time:12}", 0, 5), "12:05 AM");
        assert_eq!(text("{time:12}", 12, 5), "12:05 PM");
        assert_eq!(text("{time:12}", 23, 5), "11:05 PM");
        assert_eq!(text("{x}", 1, 1), "{x}");
    }

    #[test]
    fn only_titles_have_timers() {
        let mut show = show("", Count::Up, 0);
        let missing = InputId(9);
        assert_eq!(
            show.apply(Action::StartTimer { input: missing }),
            Err(ActionError::UnknownInput(missing))
        );
        let source = InputSource::Color {
            color: crate::Rgba::BLACK,
        };
        let name = "Black".into();
        show.apply(Action::AddInput { name, source }).unwrap();
        let input = InputId(2);
        for action in [
            Action::StartTimer { input },
            Action::StopTimer { input },
            Action::ResetTimer { input },
        ] {
            assert_eq!(show.apply(action), Err(ActionError::NotATitle(input)));
        }
        show.apply(Action::StartTimer { input: ID }).unwrap();
        show.apply(Action::RemoveInput { input: ID }).unwrap();
        assert_eq!(run(&mut show, 60), []);
    }
}
