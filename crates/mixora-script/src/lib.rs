//! Runs a script of a show. All it can reach is its [`Host`]: no files, network or programs.

mod javascript;
mod lua;
mod typescript;

use std::rc::Rc;
use std::time::Duration;

use mixora_core::ScriptLanguage;
use serde_json::Value;

/// For the values of one script.
const MEMORY: usize = 64 * 1024 * 1024;

/// What a script can do.
pub trait Host {
    /// Applies an action and returns its events.
    fn apply(&self, action: Value) -> Result<Value, String>;
    fn state(&self) -> Result<Value, String>;
    /// Waits for the next event, for ever without a limit. `None` when the time is over.
    fn next_event(&self, limit: Option<Duration>) -> Option<Value>;
    fn sleep(&self, time: Duration);
    fn log(&self, text: String);
    /// Asked all the time while a script runs. Once true, the script ends.
    fn stopped(&self) -> bool;
}

/// Runs until the script ends, or tells why it failed.
pub fn run(language: ScriptLanguage, code: &str, host: Rc<dyn Host>) -> Result<(), String> {
    match language {
        ScriptLanguage::Lua => lua::run(code, host),
        ScriptLanguage::JavaScript => javascript::run(code, &host).map_err(|e| e.to_string()),
        ScriptLanguage::TypeScript => {
            let script = typescript::to_javascript(code)?;
            javascript::run(&script.code, &host).map_err(|mut e| {
                e.place = e.place.and_then(|place| script.original(place));
                e.to_string()
            })
        }
    }
}

fn milliseconds(time: f64) -> Duration {
    const DAYS: f64 = 1e10;
    if time > 0.0 {
        Duration::from_secs_f64(time.min(DAYS) / 1000.0)
    } else {
        Duration::ZERO
    }
}
