use std::path::PathBuf;

use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime};
use eframe::egui;
use mixora_core::{Action, Codec, Show, Trigger};
use serde_json::{Map, json};

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Day {
    Every,
    Weekday(&'static str),
    Once,
}

#[derive(Debug, Clone, PartialEq)]
enum Task {
    GoLive,
    StopStream,
    Record,
    StopRecording,
    Scene(String),
    Trigger(String),
}

/// Sets up something that happens by itself at a time of day.
#[derive(Debug)]
pub struct Schedule {
    hour: u32,
    minute: u32,
    day: Day,
    date: String,
    task: Task,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            hour: 19,
            minute: 30,
            day: Day::Every,
            date: Local::now().format("%Y-%m-%d").to_string(),
            task: Task::GoLive,
        }
    }
}

impl Day {
    fn label(self) -> &'static str {
        match self {
            Self::Every => "every day",
            Self::Weekday(name) => name,
            Self::Once => "once, on",
        }
    }
}

impl Task {
    fn label(&self) -> String {
        match self {
            Self::GoLive => "Go live".into(),
            Self::StopStream => "Stop stream".into(),
            Self::Record => "Record".into(),
            Self::StopRecording => "Stop recording".into(),
            Self::Scene(name) => format!("Scene {name}"),
            Self::Trigger(name) => format!("Run {name}"),
        }
    }

    fn action(&self, folder: Option<PathBuf>) -> Option<Action> {
        Some(match self {
            Self::GoLive => Action::StartStreaming {
                destinations: Vec::new(),
            },
            Self::StopStream => Action::StopStreaming,
            Self::Record => Action::StartRecording {
                path: folder?.join("recording {date} {time}.mp4"),
                codec: Codec::H264,
            },
            Self::StopRecording => Action::StopRecording,
            Self::Scene(name) => Action::RecallScene { name: name.clone() },
            Self::Trigger(name) => Action::RunTrigger { name: name.clone() },
        })
    }
}

impl Schedule {
    /// Why this cannot be added, if so.
    fn problem(&self, now: NaiveDateTime) -> Option<&'static str> {
        if self.day != Day::Once {
            return None;
        }
        let Ok(date) = NaiveDate::parse_from_str(&self.date, "%Y-%m-%d") else {
            return Some("Type the date as year-month-day, such as 2026-12-31.");
        };
        let time = NaiveTime::from_hms_opt(self.hour, self.minute, 0)?;
        (date.and_time(time) <= now).then_some("This time has passed.")
    }

    fn trigger(&self, action: Action) -> Trigger {
        let time = format!("{:02}:{:02}", self.hour, self.minute);
        let mut when = Map::new();
        when.insert("event".into(), json!("minute_started"));
        when.insert("time".into(), json!(time));
        let day = match self.day {
            Day::Every => self.day.label().to_owned(),
            Day::Weekday(name) => {
                when.insert("weekday".into(), json!(name.to_lowercase()));
                name.to_owned()
            }
            Day::Once => {
                // The event always writes two digits.
                let date = NaiveDate::parse_from_str(&self.date, "%Y-%m-%d")
                    .map_or_else(|_| self.date.clone(), |date| date.to_string());
                when.insert("date".into(), json!(date));
                date
            }
        };
        Trigger {
            name: format!("{time} {day}: {}", self.task.label()),
            when,
            cancel_when: Map::new(),
            delay_ms: 0,
            only_if: Vec::new(),
            actions: vec![action.into()],
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, show: &Show) -> Option<Action> {
        ui.strong("Schedule");
        ui.horizontal(|ui| {
            ui.label("At");
            for (value, last) in [(&mut self.hour, 23), (&mut self.minute, 59)] {
                ui.add(
                    egui::DragValue::new(value)
                        .range(0..=last)
                        .speed(0.1)
                        .custom_formatter(|n, _| format!("{n:02}")),
                );
            }
            egui::ComboBox::from_id_salt("day")
                .selected_text(self.day.label())
                .show_ui(ui, |ui| {
                    let days = WEEKDAYS.map(Day::Weekday);
                    for day in [Day::Every].into_iter().chain(days).chain([Day::Once]) {
                        ui.selectable_value(&mut self.day, day, day.label());
                    }
                });
            if self.day == Day::Once {
                ui.add(egui::TextEdit::singleline(&mut self.date).desired_width(90.0));
            }
        });
        let action = ui.horizontal(|ui| self.task(ui, show)).inner;
        if let Some(problem) = self.problem(Local::now().naive_local()) {
            ui.label(problem);
        } else if self.task == Task::GoLive && !show.outputs().has_destinations() {
            ui.label("First type the destinations under Stream and click Use later.");
        }
        action
    }

    fn task(&mut self, ui: &mut egui::Ui, show: &Show) -> Option<Action> {
        egui::ComboBox::from_id_salt("task")
            .selected_text(self.task.label())
            .show_ui(ui, |ui| {
                let fixed = [
                    Task::GoLive,
                    Task::StopStream,
                    Task::Record,
                    Task::StopRecording,
                ];
                let scenes = show.scenes().iter().map(|s| Task::Scene(s.name.clone()));
                let macros = show.triggers().iter().filter(|t| t.when.is_empty());
                let macros = macros.map(|t| Task::Trigger(t.name.clone()));
                for task in fixed.into_iter().chain(scenes).chain(macros) {
                    let label = task.label();
                    ui.selectable_value(&mut self.task, task, label);
                }
            });
        let ready = self.problem(Local::now().naive_local()).is_none();
        let label = if self.task == Task::Record {
            "Choose folder and add…"
        } else {
            "Add to schedule"
        };
        if !ui.add_enabled(ready, egui::Button::new(label)).clicked() {
            return None;
        }
        let folder = (self.task == Task::Record)
            .then(|| rfd::FileDialog::new().pick_folder())
            .flatten();
        let action = self.task.action(folder)?;
        Some(Action::SetTrigger {
            trigger: self.trigger(action),
        })
    }
}

#[cfg(test)]
mod tests {
    use mixora_core::{Event, VideoFormat};

    use super::*;

    fn runs(schedule: &Schedule, date: &str, weekday: &str) -> Vec<Action> {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let action = schedule.task.action(Some("/videos".into())).unwrap();
        let trigger = schedule.trigger(action);
        show.apply(Action::SetTrigger { trigger }).unwrap();
        show.observe(&[Event::MinuteStarted {
            time: "09:05".into(),
            date: date.into(),
            weekday: weekday.into(),
        }]);
        let due = show.take_due_actions();
        due.into_iter().flat_map(|due| due.actions).collect()
    }

    #[test]
    fn things_happen_on_their_day() {
        let mut schedule = Schedule {
            hour: 9,
            minute: 5,
            date: "2026-12-31".into(),
            ..Schedule::default()
        };
        let live = [Action::StartStreaming {
            destinations: Vec::new(),
        }];
        assert_eq!(runs(&schedule, "2027-01-02", "saturday"), live);
        schedule.day = Day::Weekday("Friday");
        assert_eq!(runs(&schedule, "2027-01-02", "saturday"), []);
        assert_eq!(runs(&schedule, "2027-01-01", "friday"), live);
        schedule.day = Day::Once;
        schedule.task = Task::Record;
        assert_eq!(runs(&schedule, "2027-01-01", "friday"), []);
        assert_eq!(runs(&schedule, "2026-12-31", "thursday").len(), 1);
    }

    #[test]
    fn a_past_or_mistyped_date_is_refused() {
        let at = |text| NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap();
        let mut schedule = Schedule {
            day: Day::Once,
            date: "2026-12-31".into(),
            ..Schedule::default()
        };
        assert_eq!(schedule.problem(at("2026-12-31 19:29")), None);
        assert!(schedule.problem(at("2026-12-31 19:30")).is_some());
        schedule.date = "31.12.2026".into();
        assert!(schedule.problem(at("2026-12-01 10:00")).is_some());
    }
}
