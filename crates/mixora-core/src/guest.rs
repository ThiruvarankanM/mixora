use serde::{Deserialize, Serialize};

use crate::{ActionError, Event, InputId, InputSource, Show};

const LONGEST_MESSAGE: usize = 500;
const KEPT_MESSAGES: usize = 100;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sender {
    #[default]
    Producer,
    Guest,
}

/// A message between the producer and one guest. It is not saved with the show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuestMessage {
    /// Counts up from one for each guest.
    pub id: u64,
    pub from: Sender,
    pub text: String,
}

impl InputSource {
    pub(crate) fn guest_key(&self) -> Option<&str> {
        match self {
            Self::Guest { key, .. } => Some(key),
            _ => None,
        }
    }
}

impl Show {
    /// The latest messages with a guest, oldest first.
    pub fn guest_messages(&self, input: InputId) -> &[GuestMessage] {
        self.guest_messages.get(&input).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn set_guest_waiting(
        &mut self,
        id: InputId,
        wait: bool,
    ) -> Result<Vec<Event>, ActionError> {
        let on_air = self.on_air().contains_key(&id);
        let InputSource::Guest { waiting, .. } = &mut self.input_mut(id)?.source else {
            return Err(ActionError::NotAGuest(id));
        };
        if *waiting == wait {
            return Ok(Vec::new());
        }
        if wait && on_air {
            return Err(ActionError::GuestOnAir(id));
        }
        *waiting = wait;
        Ok(vec![Event::GuestWaitingChanged {
            input: id,
            waiting: wait,
        }])
    }

    pub(crate) fn send_guest_message(
        &mut self,
        id: InputId,
        from: Sender,
        text: &str,
    ) -> Result<Vec<Event>, ActionError> {
        if self.input_mut(id)?.source.guest_key().is_none() {
            return Err(ActionError::NotAGuest(id));
        }
        let text = text.trim();
        if text.is_empty() || text.chars().count() > LONGEST_MESSAGE {
            return Err(ActionError::InvalidMessage);
        }
        let messages = self.guest_messages.entry(id).or_default();
        if messages.len() == KEPT_MESSAGES {
            messages.remove(0);
        }
        messages.push(GuestMessage {
            id: messages.last().map_or(1, |last| last.id + 1),
            from,
            text: text.to_owned(),
        });
        Ok(vec![Event::GuestMessage {
            input: id,
            from,
            text: text.to_owned(),
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, VideoFormat};

    const GUEST: InputId = InputId(1);

    fn guest(key: &str, waiting: bool) -> InputSource {
        let key = key.repeat(16);
        InputSource::Guest { key, waiting }
    }

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let add = Action::AddInput {
            name: "Ada".into(),
            source: guest("a", true),
        };
        show.apply(add).unwrap();
        show
    }

    fn wait(show: &mut Show, waiting: bool) -> Result<Vec<Event>, ActionError> {
        let input = GUEST;
        show.apply(Action::SetGuestWaiting { input, waiting })
    }

    fn say(show: &mut Show, from: Sender, text: &str) -> Result<Vec<Event>, ActionError> {
        show.apply(Action::SendGuestMessage {
            input: GUEST,
            from,
            text: text.into(),
        })
    }

    #[test]
    fn a_waiting_guest_is_silent_until_let_in() {
        let mut show = show();
        assert_eq!(show.audio_gains(), [(GUEST, 0.0)]);
        let changed = |waiting| {
            vec![Event::GuestWaitingChanged {
                input: GUEST,
                waiting,
            }]
        };
        assert_eq!(wait(&mut show, false), Ok(changed(false)));
        assert_eq!(show.audio_gains(), [(GUEST, 1.0)]);
        assert_eq!(wait(&mut show, false), Ok(vec![]));
        assert_eq!(wait(&mut show, true), Ok(changed(true)));

        wait(&mut show, false).unwrap();
        show.apply(Action::SetProgram { input: GUEST }).unwrap();
        assert_eq!(wait(&mut show, true), Err(ActionError::GuestOnAir(GUEST)));
    }

    #[test]
    fn the_waiting_room_is_saved_and_older_files_have_none() {
        let show = show();
        let text = show.to_show_file();
        assert_eq!(Show::from_show_file(&text).unwrap().inputs(), show.inputs());
        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        let source = &mut file["inputs"][0]["source"];
        source.as_object_mut().unwrap().remove("waiting").unwrap();
        let old = Show::from_show_file(&file.to_string()).unwrap();
        assert_eq!(old.inputs()[0].source, guest("a", false));
    }

    #[test]
    fn the_same_key_keeps_the_guest_connected() {
        let mut show = show();
        say(&mut show, Sender::Guest, "Hello").unwrap();
        let mut set = |key| {
            let source = guest(key, false);
            show.apply(Action::SetSource {
                input: GUEST,
                source,
            })
            .unwrap()
        };
        assert!(matches!(
            set("a")[..],
            [Event::GuestWaitingChanged { waiting: false, .. }]
        ));
        assert_eq!(set("b"), [Event::SourceChanged { input: GUEST }]);
        assert_eq!(show.guest_messages(GUEST), [], "someone else has the link");
        let add = Action::AddInput {
            name: "Bob".into(),
            source: guest("b", true),
        };
        assert_eq!(show.apply(add), Err(ActionError::InvalidGuest));
    }

    #[test]
    fn messages_go_both_ways_and_the_oldest_leave() {
        let mut show = show();
        let sent = say(&mut show, Sender::Guest, " Hello ").unwrap();
        let hello = Event::GuestMessage {
            input: GUEST,
            from: Sender::Guest,
            text: "Hello".into(),
        };
        assert_eq!(sent, [hello]);
        for bad in [" ", &"é".repeat(501)] {
            let refused = say(&mut show, Sender::Producer, bad);
            assert_eq!(refused, Err(ActionError::InvalidMessage));
        }
        for _ in 0..100 {
            say(&mut show, Sender::Producer, &"é".repeat(500)).unwrap();
        }
        let messages = show.guest_messages(GUEST);
        assert_eq!(messages.len(), 100);
        assert_eq!((messages[0].id, messages[99].id), (2, 101));

        show.apply(Action::RemoveInput { input: GUEST }).unwrap();
        assert_eq!(show.guest_messages(GUEST), []);
    }

    #[test]
    fn only_guests_wait_and_chat() {
        let mut show = show();
        let color = crate::Rgba::BLACK;
        show.apply(Action::SetSource {
            input: GUEST,
            source: InputSource::Color { color },
        })
        .unwrap();
        let refused = Err(ActionError::NotAGuest(GUEST));
        assert_eq!(wait(&mut show, true), refused);
        assert_eq!(say(&mut show, Sender::Producer, "Hi"), refused);
    }

    #[test]
    fn a_macro_records_what_the_producer_writes() {
        let mut show = show();
        let name = "Welcome".to_owned();
        show.apply(Action::StartMacro { name }).unwrap();
        for from in [Sender::Guest, Sender::Producer] {
            show.record_action(&Action::SendGuestMessage {
                input: GUEST,
                from,
                text: "Hello".into(),
            });
        }
        show.apply(Action::StopMacro).unwrap();
        assert_eq!(show.triggers()[0].actions.len(), 1);
    }
}
