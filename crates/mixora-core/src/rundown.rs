use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::automation::{Due, MAX_DELAY_MS, check_saved_action};
use crate::show::valid_name;
use crate::{Action, ActionError, Event, Show};

/// One part of the show, such as an interview.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RundownItem {
    pub name: String,
    /// How long it is planned to take.
    #[serde(default)]
    pub duration_ms: u32,
    /// Goes on to the next item by itself when the planned time is over.
    #[serde(default)]
    pub auto_next: bool,
    /// What to do when it starts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
}

impl RundownItem {
    fn validate(&self) -> Result<(), ActionError> {
        if self.name.trim().is_empty()
            || self.duration_ms > MAX_DELAY_MS
            || (self.auto_next && self.duration_ms == 0)
        {
            return Err(ActionError::InvalidRundown);
        }
        self.actions.iter().try_for_each(check_saved_action)
    }
}

pub(crate) fn check_rundown(items: &[RundownItem]) -> Result<(), ActionError> {
    if items.len() > Rundown::MAX_ITEMS {
        return Err(ActionError::InvalidRundown);
    }
    items.iter().try_for_each(RundownItem::validate)
}

/// The order of the show, and where it is now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rundown {
    pub(crate) items: Vec<RundownItem>,
    running: Option<Running>,
}

#[derive(Debug, Clone, PartialEq)]
struct Running {
    index: usize,
    /// Frames since it started.
    frames: u64,
    /// Its actions were handed out.
    done: bool,
}

impl Rundown {
    pub const MAX_ITEMS: usize = 500;

    pub fn items(&self) -> &[RundownItem] {
        &self.items
    }

    /// The running item, counted from one.
    pub fn item(&self) -> Option<usize> {
        self.running.as_ref().map(|r| r.index + 1)
    }
}

impl Show {
    pub fn rundown(&self) -> &Rundown {
        &self.rundown
    }

    /// How long the running item has been going.
    pub fn rundown_elapsed(&self) -> Option<Duration> {
        let running = self.rundown.running.as_ref()?;
        let rate = self.format.frame_rate;
        let ms = running.frames * 1000 * u64::from(rate.den) / u64::from(rate.num);
        Some(Duration::from_millis(ms))
    }

    /// The running item goes on if an item with its name is still there.
    pub(crate) fn set_rundown(
        &mut self,
        mut items: Vec<RundownItem>,
    ) -> Result<Vec<Event>, ActionError> {
        check_rundown(&items)?;
        for item in &mut items {
            item.name = valid_name(std::mem::take(&mut item.name))?;
        }
        if items == self.rundown.items {
            return Ok(Vec::new());
        }
        let mut events = vec![Event::RundownChanged { items: items.len() }];
        let before = std::mem::replace(&mut self.rundown.items, items);
        let items = &self.rundown.items;
        if let Some(running) = &mut self.rundown.running {
            let same = |item: &RundownItem| item.name == before[running.index].name;
            if !items.get(running.index).is_some_and(same) {
                match items.iter().position(same) {
                    Some(index) => running.index = index,
                    None => events.extend(self.stop_rundown()),
                }
            }
        }
        Ok(events)
    }

    pub(crate) fn start_rundown_item(&mut self, item: usize) -> Result<Vec<Event>, ActionError> {
        let index = item.checked_sub(1).ok_or(ActionError::UnknownItem(item))?;
        let name = self.rundown.items.get(index);
        let name = name.ok_or(ActionError::UnknownItem(item))?.name.clone();
        self.rundown.running = Some(Running {
            index,
            frames: 0,
            done: false,
        });
        Ok(vec![Event::RundownItemStarted { item, name }])
    }

    /// Starts the first item, or the one after the running one. The rundown ends after the last.
    pub(crate) fn next_rundown_item(&mut self) -> Result<Vec<Event>, ActionError> {
        match self.rundown.item() {
            Some(item) if item == self.rundown.items.len() => Ok(self.stop_rundown()),
            item => self.start_rundown_item(item.unwrap_or(0) + 1),
        }
    }

    /// Leaves everything that is on air as it is.
    pub(crate) fn stop_rundown(&mut self) -> Vec<Event> {
        let running = self.rundown.running.take();
        running.map(|_| Event::RundownEnded).into_iter().collect()
    }

    pub(crate) fn take_rundown_actions(&mut self) -> Option<Due> {
        let running = self.rundown.running.as_mut().filter(|r| !r.done)?;
        running.done = true;
        let item = &self.rundown.items[running.index];
        Some(Due {
            trigger: format!("Rundown: {}", item.name),
            started: false,
            skipped: false,
            actions: item.actions.clone(),
        })
    }

    pub(crate) fn advance_rundown(&mut self) -> Vec<Event> {
        let before = self.rundown_elapsed();
        let Some(running) = &mut self.rundown.running else {
            return Vec::new();
        };
        running.frames += 1;
        let item = &self.rundown.items[running.index];
        let planned = self.format.frame_rate.frames_for_millis(item.duration_ms);
        if item.auto_next && running.frames >= u64::from(planned) {
            return self.next_rundown_item().unwrap_or_default();
        }
        let item = running.index + 1;
        let seconds = self.rundown_elapsed().map(|t| t.as_secs());
        if seconds == before.map(|t| t.as_secs()) {
            return Vec::new();
        }
        let ticked = seconds.map(|seconds| Event::RundownTicked { item, seconds });
        ticked.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InputId, InputSource, Rgba, VideoFormat};

    fn item(name: &str, duration_ms: u32, input: u32) -> RundownItem {
        RundownItem {
            name: name.into(),
            duration_ms,
            auto_next: duration_ms > 0,
            actions: vec![Action::SetProgram {
                input: InputId(input),
            }],
        }
    }

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for name in ["One", "Two", "Three"] {
            let source = InputSource::Color { color: Rgba::BLACK };
            let name = name.into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        let items = vec![
            item("Opening", 1000, 1),
            item("Talk", 0, 2),
            item("End", 500, 3),
        ];
        show.apply(Action::SetRundown { items }).unwrap();
        show
    }

    /// One frame, as the engine does it.
    fn frame(show: &mut Show) -> Vec<Event> {
        let due = show.take_due_actions();
        let mut events = Vec::new();
        for action in due.into_iter().flat_map(|due| due.actions) {
            events.extend(show.apply(action).unwrap());
        }
        events.extend(show.advance_frame());
        events
    }

    #[test]
    fn it_runs_by_itself_and_waits_where_it_is_told_to() {
        let mut show = show();
        show.apply(Action::NextRundownItem).unwrap();
        let second = show.frames(1000);
        let mut frames = 0;
        while show.rundown().item() == Some(1) {
            frame(&mut show);
            assert_eq!(show.program(), Some(InputId(1)));
            frames += 1;
        }
        assert_eq!(frames, second);
        let events: Vec<_> = (0..second * 5).flat_map(|_| frame(&mut show)).collect();
        let ticks = events.iter().filter_map(|event| match event {
            Event::RundownTicked { item: 2, seconds } => Some(*seconds),
            _ => None,
        });
        assert_eq!(ticks.collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
        assert_eq!(show.rundown().item(), Some(2));
        assert_eq!(show.program(), Some(InputId(2)));
        assert_eq!(show.rundown_elapsed(), Some(Duration::from_secs(5)));

        show.apply(Action::NextRundownItem).unwrap();
        let events: Vec<_> = (0..second).flat_map(|_| frame(&mut show)).collect();
        assert_eq!(events.last(), Some(&Event::RundownEnded));
        assert_eq!(show.rundown().item(), None);
        assert_eq!(show.program(), Some(InputId(3)));
    }

    #[test]
    fn an_item_runs_its_actions_once() {
        let mut show = show();
        show.apply(Action::StartRundownItem { item: 2 }).unwrap();
        assert_eq!(show.take_due_actions().len(), 1);
        assert_eq!(show.take_due_actions(), []);
        show.apply(Action::StartRundownItem { item: 2 }).unwrap();
        assert_eq!(show.take_due_actions().len(), 1);
        assert_eq!(
            show.apply(Action::StartRundownItem { item: 4 }),
            Err(ActionError::UnknownItem(4))
        );
        assert_eq!(show.rundown().item(), Some(2));
    }

    #[test]
    fn it_can_be_changed_while_it_runs() {
        let mut show = show();
        show.apply(Action::StartRundownItem { item: 2 }).unwrap();
        frame(&mut show);
        let mut items = show.rundown().items().to_vec();
        items.insert(0, item("Countdown", 100, 1));
        show.apply(Action::SetRundown {
            items: items.clone(),
        })
        .unwrap();
        assert_eq!(show.rundown().item(), Some(3));
        assert_eq!(show.take_due_actions(), []);

        items.remove(2);
        let events = show.apply(Action::SetRundown { items }).unwrap();
        assert_eq!(
            events,
            [Event::RundownChanged { items: 3 }, Event::RundownEnded]
        );
    }

    #[test]
    fn it_is_saved_but_does_not_start_by_itself() {
        let mut show = show();
        show.apply(Action::NextRundownItem).unwrap();
        let opened = Show::from_show_file(&show.to_show_file()).unwrap();
        assert_eq!(opened.rundown().items(), show.rundown().items());
        assert_eq!(opened.rundown().item(), None);
    }

    #[test]
    fn a_wrong_item_or_a_stream_key_is_refused() {
        let mut show = show();
        let before = show.clone();
        let mut endless = item("Endless", 0, 1);
        endless.auto_next = true;
        let mut secret = item("Live", 0, 1);
        secret.actions = vec![Action::StartStreaming {
            destinations: vec!["rtmp://host/app/key".into()],
        }];
        for wrong in [item(" ", 0, 1), endless, secret.clone()] {
            let items = vec![wrong];
            assert!(show.apply(Action::SetRundown { items }).is_err());
        }
        // Not hidden inside a trigger either.
        let trigger = crate::Trigger {
            name: "Hidden".into(),
            when: serde_json::Map::new(),
            cancel_when: serde_json::Map::new(),
            delay_ms: 0,
            only_if: Vec::new(),
            actions: vec![
                Action::SetRundown {
                    items: vec![secret],
                }
                .into(),
            ],
        };
        assert!(show.apply(Action::SetTrigger { trigger }).is_err());
        assert_eq!(show, before);
    }
}
