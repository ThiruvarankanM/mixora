use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::automation::check_saved_action;
use crate::show::valid_name;
use crate::{Action, ActionError, Event, Show};

const MAX_SCRIPTS: usize = 100;
/// Deeply nested code could otherwise use up the memory of its thread.
const MAX_CODE: usize = 64 * 1024;
const LOG_LINES: usize = 100;
const LOG_LINE: usize = 1000;

/// A small program saved with the show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    pub name: String,
    pub language: ScriptLanguage,
    pub code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptLanguage {
    #[serde(rename = "lua")]
    Lua,
    #[serde(rename = "javascript")]
    JavaScript,
    #[serde(rename = "typescript")]
    TypeScript,
}

impl Script {
    pub(crate) fn is_valid(&self) -> bool {
        !self.name.trim().is_empty() && self.code.len() <= MAX_CODE
    }

    /// Scripts are shared with the show, like triggers, so they may not hold stream keys.
    pub fn may_do(action: &Action) -> Result<(), ActionError> {
        check_saved_action(action)
    }
}

/// What the latest run of a script has done.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ScriptRun {
    #[serde(skip)]
    number: u64,
    pub running: bool,
    pub error: Option<String>,
    /// The last lines it wrote.
    pub log: VecDeque<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Scripts {
    pub saved: Vec<Script>,
    runs: BTreeMap<String, ScriptRun>,
    /// The number of the latest run of any script.
    latest: u64,
}

impl Scripts {
    pub fn new(saved: Vec<Script>) -> Option<Self> {
        let twice = |(i, s): (usize, &Script)| saved[..i].iter().any(|other| other.name == s.name);
        let valid = saved.len() <= MAX_SCRIPTS
            && saved.iter().all(Script::is_valid)
            && !saved.iter().enumerate().any(twice);
        valid.then(|| Self {
            saved,
            ..Self::default()
        })
    }

    fn position(&self, name: &str) -> Result<usize, ActionError> {
        let found = self.saved.iter().position(|s| s.name == name);
        found.ok_or_else(|| ActionError::UnknownScript(name.to_owned()))
    }

    fn running(&mut self, number: u64) -> Result<(&String, &mut ScriptRun), ActionError> {
        let mut runs = self.runs.iter_mut();
        runs.find(|(_, run)| run.running && run.number == number)
            .ok_or(ActionError::ScriptStopped)
    }
}

impl Show {
    pub fn scripts(&self) -> &[Script] {
        &self.scripts.saved
    }

    /// The latest run of the script with this name, if it ran since the show was opened.
    pub fn script_run(&self, name: &str) -> Option<&ScriptRun> {
        self.scripts.runs.get(name)
    }

    pub(crate) fn set_script(&mut self, mut script: Script) -> Result<Vec<Event>, ActionError> {
        script.name = valid_name(script.name)?;
        if !script.is_valid() {
            return Err(ActionError::ScriptTooLong);
        }
        let name = script.name.clone();
        let saved = &mut self.scripts.saved;
        let full = saved.len() == MAX_SCRIPTS;
        match saved.iter_mut().find(|s| s.name == name) {
            Some(old) if *old == script => return Ok(Vec::new()),
            Some(old) => *old = script,
            None if full => return Err(ActionError::TooManyScripts),
            None => saved.push(script),
        }
        Ok(vec![Event::ScriptSaved { name }])
    }

    pub(crate) fn remove_script(&mut self, name: String) -> Result<Vec<Event>, ActionError> {
        let index = self.scripts.position(&name)?;
        let mut events = self.stop_script(name.clone())?;
        self.scripts.saved.remove(index);
        self.scripts.runs.remove(&name);
        events.push(Event::ScriptRemoved { name });
        Ok(events)
    }

    pub(crate) fn run_script(&mut self, name: String) -> Result<Vec<Event>, ActionError> {
        self.scripts.position(&name)?;
        if self.script_run(&name).is_some_and(|run| run.running) {
            return Err(ActionError::ScriptRunning(name));
        }
        self.scripts.latest += 1;
        let number = self.scripts.latest;
        let run = ScriptRun {
            number,
            running: true,
            ..ScriptRun::default()
        };
        self.scripts.runs.insert(name.clone(), run);
        Ok(vec![Event::ScriptStarted { name, run: number }])
    }

    pub(crate) fn stop_script(&mut self, name: String) -> Result<Vec<Event>, ActionError> {
        self.scripts.position(&name)?;
        match self.scripts.runs.get_mut(&name) {
            Some(run) if run.running => {
                run.running = false;
                Ok(vec![Event::ScriptStopped { name, error: None }])
            }
            _ => Ok(Vec::new()),
        }
    }

    /// Fails once the run was stopped, so it cannot do anything more.
    pub fn check_script_runs(&mut self, run: u64) -> Result<(), ActionError> {
        self.scripts.running(run).map(|_| ())
    }

    /// Writes a line to the log of a running script.
    pub fn log_script(&mut self, run: u64, mut text: String) -> Result<Vec<Event>, ActionError> {
        let (name, run) = self.scripts.running(run)?;
        text.truncate(text.floor_char_boundary(LOG_LINE));
        if run.log.len() == LOG_LINES {
            run.log.pop_front();
        }
        run.log.push_back(text.clone());
        let name = name.clone();
        Ok(vec![Event::ScriptLogged { name, text }])
    }

    /// The script came to its end, or failed.
    pub fn finish_script(
        &mut self,
        run: u64,
        error: Option<String>,
    ) -> Result<Vec<Event>, ActionError> {
        let (name, run) = self.scripts.running(run)?;
        run.running = false;
        run.error.clone_from(&error);
        let name = name.clone();
        Ok(vec![Event::ScriptStopped { name, error }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VideoFormat;

    fn script(name: &str, code: &str) -> Action {
        let script = Script {
            name: name.into(),
            language: ScriptLanguage::Lua,
            code: code.into(),
        };
        Action::SetScript { script }
    }

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        show.apply(script(" Count ", "mixora.cut()")).unwrap();
        show
    }

    fn run(show: &mut Show) -> Result<u64, ActionError> {
        let name = "Count".into();
        let events = show.apply(Action::RunScript { name })?;
        let [Event::ScriptStarted { run, .. }] = events[..] else {
            panic!("{events:?}");
        };
        Ok(run)
    }

    #[test]
    fn a_script_runs_once_at_a_time_and_keeps_its_log() {
        let mut show = show();
        let first = run(&mut show).unwrap();
        assert_eq!(
            run(&mut show),
            Err(ActionError::ScriptRunning("Count".into()))
        );
        for line in 0..=LOG_LINES {
            show.log_script(first, line.to_string()).unwrap();
        }
        let log = &show.script_run("Count").unwrap().log;
        assert_eq!((log.len(), log[0].as_str()), (LOG_LINES, "1"));
        show.log_script(first, "é".repeat(LOG_LINE)).unwrap();
        let log = &show.script_run("Count").unwrap().log;
        assert_eq!(log.back().unwrap().len(), LOG_LINE);
        let failed = show.finish_script(first, Some("line 2".into())).unwrap();
        let name = "Count".into();
        let error = Some("line 2".into());
        assert_eq!(failed, [Event::ScriptStopped { name, error }]);
        assert!(run(&mut show).unwrap() > first);
        assert_eq!(show.script_run("Count").unwrap().error, None);
    }

    #[test]
    fn a_stopped_run_can_do_nothing_more() {
        let mut show = show();
        let first = run(&mut show).unwrap();
        show.check_script_runs(first).unwrap();
        let name = "Count".to_owned();
        let stop = Action::StopScript { name: name.clone() };
        assert_eq!(show.apply(stop.clone()).unwrap().len(), 1);
        assert_eq!(show.apply(stop).unwrap(), []);
        run(&mut show).unwrap();
        let stopped = Err(ActionError::ScriptStopped);
        assert_eq!(show.check_script_runs(first), stopped);
        assert!(show.log_script(first, "late".into()).is_err());
        assert!(show.finish_script(first, None).is_err());
        let removed = show.apply(Action::RemoveScript { name }).unwrap();
        assert!(matches!(
            removed[..],
            [Event::ScriptStopped { .. }, Event::ScriptRemoved { .. }]
        ));
        assert_eq!(show.scripts(), []);
    }

    #[test]
    fn scripts_are_saved_with_the_show_but_do_not_run_when_it_opens() {
        let mut show = show();
        run(&mut show).unwrap();
        let file = show.to_show_file();
        let opened = Show::from_show_file(&file).unwrap();
        assert_eq!(opened.scripts(), show.scripts());
        assert_eq!(opened.script_run("Count"), None);
        let nameless = file.replace("\"Count\"", "\" \"");
        assert!(Show::from_show_file(&nameless).is_err());
        let long = script("Long", &" ".repeat(MAX_CODE + 1));
        assert_eq!(show.apply(long), Err(ActionError::ScriptTooLong));
    }
}
