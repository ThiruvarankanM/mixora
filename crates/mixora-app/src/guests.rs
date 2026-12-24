use std::collections::HashMap;
use std::time::{Duration, Instant};

use eframe::egui::{self, RichText};
use mixora_control::{GuestOptions, GuestServer};
use mixora_core::{Action, GuestMessage, InputId, InputSource, Sender, Show};
use mixora_engine::Controller;
use mixora_media::GuestStats;

use crate::app::form_menu;

/// How long to wait after the page could not start, such as while its port is taken.
const RETRY: Duration = Duration::from_secs(5);

/// More than this is seen or heard.
const MUCH_LOST: f32 = 0.02;
const CHAT_WIDTH: f32 = 260.0;
const SLOW: Duration = Duration::from_millis(300);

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

/// Lets a guest in, or sends them back to the waiting room.
pub fn door(ui: &mut egui::Ui, input: InputId, waiting: bool, on_air: bool) -> Option<Action> {
    let (label, hint) = if waiting {
        let hint = "In the waiting room: nobody hears this guest yet";
        ("Let in", hint)
    } else {
        let hint = "Send the guest to the waiting room, where nobody hears them";
        ("Make wait", hint)
    };
    let button = ui.add_enabled(!on_air, egui::Button::new(label).small());
    let clicked = button
        .on_hover_text(hint)
        .on_disabled_hover_text("This guest is on air")
        .clicked();
    clicked.then_some(Action::SetGuestWaiting {
        input,
        waiting: !waiting,
    })
}

/// What the producer writes to each guest and has read.
#[derive(Debug, Default)]
pub struct Chats {
    drafts: HashMap<InputId, String>,
    read: HashMap<InputId, u64>,
}

impl Chats {
    pub fn menu(
        &mut self,
        ui: &mut egui::Ui,
        input: InputId,
        messages: &[GuestMessage],
    ) -> Option<Action> {
        let last = messages.last().map_or(0, |message| message.id);
        let read = self.read.entry(input).or_default();
        // Another show was opened.
        if *read > last {
            *read = 0;
        }
        let new = |message: &&GuestMessage| message.from == Sender::Guest && message.id > *read;
        let label = match messages.iter().filter(new).count() {
            0 => "Chat".to_owned(),
            count => format!("Chat ({count} new)"),
        };
        let draft = self.drafts.entry(input).or_default();
        let (_, menu) = form_menu(ui, &label, |ui| chat(ui, messages, draft));
        let text = menu.map(|menu| {
            *read = last;
            menu.inner
        })??;
        Some(Action::SendGuestMessage {
            input,
            from: Sender::Producer,
            text,
        })
    }
}

/// Returns what to send.
fn chat(ui: &mut egui::Ui, messages: &[GuestMessage], draft: &mut String) -> Option<String> {
    ui.set_width(CHAT_WIDTH);
    let list = egui::ScrollArea::vertical().max_height(CHAT_WIDTH);
    list.stick_to_bottom(true).show(ui, |ui| {
        for message in messages {
            let name = match message.from {
                Sender::Producer => "You",
                Sender::Guest => "Guest",
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(name).strong());
                ui.label(&message.text);
            });
        }
    });
    ui.horizontal(|ui| {
        let field = egui::TextEdit::singleline(draft)
            .char_limit(500)
            .hint_text("Write to the guest");
        let field = ui.add(field);
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let sent = ui.button("Send").clicked() || entered;
        if entered {
            field.request_focus();
        }
        (sent && !draft.trim().is_empty()).then(|| std::mem::take(draft))
    })
    .inner
}

/// Shows how well a guest is connected.
pub fn connection(ui: &mut egui::Ui, stats: &GuestStats, size: Option<(u32, u32)>) {
    let time = stats
        .round_trip
        .map_or_else(|| "–".into(), |time| format!("{} ms", time.as_millis()));
    let lost = [stats.lost_receiving, stats.lost_sending];
    let lost = lost.into_iter().flatten().fold(0.0, f32::max);
    let mut text = RichText::new(format!(
        "{time} · {} · {} lost",
        rate(stats.receiving),
        percent(lost)
    ));
    if lost > MUCH_LOST || stats.round_trip.is_some_and(|time| time > SLOW) {
        text = text.color(ui.visuals().warn_fg_color);
    }
    let picture = size.map_or_else(
        || "No picture yet".into(),
        |(width, height)| format!("Picture {width}x{height}"),
    );
    let share = |lost: Option<f32>| lost.map_or_else(|| "–".into(), percent);
    ui.small(text).on_hover_text(format!(
        "{picture}\nThere and back {time}\nFrom the guest {}, {} lost\nTo the guest {}, {} lost",
        rate(stats.receiving),
        share(stats.lost_receiving),
        rate(stats.sending),
        share(stats.lost_sending),
    ));
}

fn rate(bits: u64) -> String {
    if bits < 1_000_000 {
        return format!("{} kb/s", bits / 1000);
    }
    let tenths = bits / 100_000;
    format!("{}.{} Mb/s", tenths / 10, tenths % 10)
}

fn percent(share: f32) -> String {
    format!("{:.0}%", share * 100.0)
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use super::*;

    #[test]
    fn a_connection_reads_as_time_rate_and_loss() {
        let stats = GuestStats {
            round_trip: Some(Duration::from_millis(42)),
            receiving: 2_190_000,
            sending: 640_000,
            lost_receiving: Some(0.031),
            lost_sending: None,
        };
        let mut window = Harness::new_ui(|ui| connection(ui, &stats, Some((640, 360))));
        window.get_by_label("42 ms · 2.1 Mb/s · 3% lost").hover();
        window.run();
        let details = "Picture 640x360\nThere and back 42 ms\n\
            From the guest 2.1 Mb/s, 3% lost\nTo the guest 640 kb/s, – lost";
        window.get_by_label(details);
    }
}
