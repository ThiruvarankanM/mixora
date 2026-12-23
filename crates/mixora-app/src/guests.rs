use std::time::{Duration, Instant};

use mixora_control::{GuestOptions, GuestServer};
use mixora_core::{InputSource, Show};
use mixora_engine::Controller;

/// How long to wait after the page could not start, such as while its port is taken.
const RETRY: Duration = Duration::from_secs(5);

/// Runs the page guests join from, only while the show has guest inputs.
pub struct GuestPage {
    options: GuestOptions,
    server: Option<GuestServer>,
    failed: Option<(Instant, String)>,
}

impl GuestPage {
    pub fn new(options: GuestOptions) -> Self {
        Self {
            options,
            server: None,
            failed: None,
        }
    }

    pub fn update(&mut self, show: &Show, controller: impl FnOnce() -> Controller) {
        let guest = |source: &InputSource| matches!(source, InputSource::Guest { .. });
        if !show.inputs().iter().any(|input| guest(&input.source)) {
            self.server = None;
            self.failed = None;
            return;
        }
        let waiting = |(at, _): &(Instant, String)| at.elapsed() < RETRY;
        if self.server.is_some() || self.failed.as_ref().is_some_and(waiting) {
            return;
        }
        match GuestServer::start(self.options.clone(), controller()) {
            Ok(server) => {
                self.server = Some(server);
                self.failed = None;
            }
            Err(e) => {
                let text = format!("Guests cannot join at {}: {e}", self.options.address);
                self.failed = Some((Instant::now(), text));
            }
        }
    }

    pub fn switch_show(&self, controller: Controller) {
        if let Some(server) = &self.server {
            server.switch_show(controller);
        }
    }

    /// The link for the guest with `key`, or why there is none.
    pub fn link(&self, key: &str) -> Result<String, &str> {
        let failed = self.failed.as_ref();
        let reason = || failed.map_or("The page for guests is starting", |(_, text)| text);
        let server = self.server.as_ref().ok_or_else(reason)?;
        Ok(server.link(key))
    }
}
