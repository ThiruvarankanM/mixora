use std::collections::BTreeSet;

use crate::{ActionError, Event, InputId, Show};

impl Show {
    /// Says which inputs do not work now. Their backups take over with the next frame.
    pub fn set_failed(&mut self, failed: BTreeSet<InputId>) {
        self.failed = failed;
    }

    pub(crate) fn set_backup(
        &mut self,
        id: InputId,
        backup: Option<InputId>,
    ) -> Result<Vec<Event>, ActionError> {
        if let Some(backup) = backup {
            self.ensure_exists(backup)?;
        }
        let input = self.input_mut(id)?;
        if backup == Some(id) {
            return Err(ActionError::InvalidBackup);
        }
        if input.backup == backup {
            return Ok(Vec::new());
        }
        input.backup = backup;
        Ok(vec![Event::BackupChanged { input: id, backup }])
    }

    pub(crate) fn drop_backup(&mut self, removed: InputId) -> Vec<Event> {
        self.failed.remove(&removed);
        let used = self.inputs.iter_mut();
        used.filter(|i| i.backup == Some(removed))
            .map(|i| {
                i.backup = None;
                Event::BackupChanged {
                    input: i.id,
                    backup: None,
                }
            })
            .collect()
    }

    /// The first working backup of a failed input, which may be the backup of its backup.
    fn stand_in(&self, id: InputId) -> Option<InputId> {
        let mut seen = BTreeSet::new();
        let mut next = id;
        while self.failed.contains(&next) {
            if !seen.insert(next) {
                return None;
            }
            next = self.input(next)?.backup?;
        }
        (next != id).then_some(next)
    }

    /// Replaces failed inputs on program and the overlays, for good.
    pub(crate) fn advance_backups(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        if self.failed.is_empty() {
            return events;
        }
        if self.transition().is_none()
            && let Some(input) = self.program
            && let Some(backup) = self.stand_in(input)
        {
            self.program = Some(backup);
            events.extend(self.take_over(input, backup));
            events.push(Event::ProgramChanged {
                from: Some(input),
                to: Some(backup),
            });
        }
        events.extend(self.back_up_mixes());
        for index in 0..self.overlays.len() {
            let Some(input) = self.overlays[index] else {
                continue;
            };
            let Some(backup) = self.stand_in(input) else {
                continue;
            };
            self.overlays[index] = Some(backup);
            self.stop_moves(index);
            events.extend(self.take_over(input, backup));
            events.push(Event::OverlayChanged {
                channel: index + 1,
                input: Some(backup),
            });
        }
        events
    }

    fn back_up_mixes(&mut self) -> Vec<Event> {
        let failed = self.inputs.iter().filter_map(|i| {
            let mix = i.source.mix().filter(|mix| mix.transition.is_none())?;
            let input = mix.program?;
            Some((i.id, input, self.stand_in(input)?))
        });
        let mut events = Vec::new();
        for (mix, input, backup) in failed.collect::<Vec<_>>() {
            if let Ok(changed) = self.set_mix_program(mix, backup) {
                events.extend(self.take_over(input, backup));
                events.extend(changed);
            }
        }
        events
    }

    fn take_over(&mut self, input: InputId, backup: InputId) -> Vec<Event> {
        let mut events = vec![Event::BackupTookOver { input, backup }];
        if let Ok(playback) = self.playback_mut(backup).cloned() {
            let playing = crate::Playback {
                playing: true,
                ..playback
            };
            events.extend(self.set_playback(backup, playing).unwrap_or_default());
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, InputSource, Rgba, TransitionKind, VideoFormat};

    const A: InputId = InputId(1);
    const B: InputId = InputId(2);
    const C: InputId = InputId(3);

    fn show() -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for name in ["A", "B", "C"] {
            let source = InputSource::Color { color: Rgba::BLACK };
            let name = name.into();
            show.apply(Action::AddInput { name, source }).unwrap();
        }
        show.apply(Action::SetProgram { input: A }).unwrap();
        show.apply(Action::SetPreview { input: C }).unwrap();
        show
    }

    fn back_up(show: &mut Show, input: InputId, backup: InputId) {
        let backup = Some(backup);
        show.apply(Action::SetBackup { input, backup }).unwrap();
    }

    #[test]
    fn a_failed_input_on_program_is_replaced_and_stays_replaced() {
        let mut show = show();
        back_up(&mut show, A, B);
        assert_eq!(show.advance_frame(), []);
        show.set_failed([A].into());
        assert_eq!(
            show.advance_frame(),
            [
                Event::BackupTookOver {
                    input: A,
                    backup: B
                },
                Event::ProgramChanged {
                    from: Some(A),
                    to: Some(B)
                },
            ]
        );
        assert_eq!((show.program(), show.preview()), (Some(B), Some(C)));
        assert_eq!(show.advance_frame(), []);
        show.set_failed([].into());
        assert_eq!(show.advance_frame(), []);
        assert_eq!(show.program(), Some(B));
    }

    #[test]
    fn the_backup_of_a_failed_backup_is_used() {
        let mut show = show();
        back_up(&mut show, A, B);
        back_up(&mut show, B, A);
        show.set_failed([A, B].into());
        assert_eq!(show.advance_frame(), []);
        back_up(&mut show, B, C);
        show.advance_frame();
        assert_eq!(show.program(), Some(C));
    }

    #[test]
    fn a_failure_waits_for_the_transition_and_reaches_overlays() {
        let mut show = show();
        back_up(&mut show, C, B);
        let fade = |duration_ms| Action::Transition {
            kind: TransitionKind::Fade,
            duration_ms,
        };
        show.apply(fade(100)).unwrap();
        show.apply(Action::SetOverlay {
            channel: 1,
            input: Some(C),
        })
        .unwrap();
        show.set_failed([C].into());
        show.advance_frame();
        assert_eq!(show.overlays()[0], Some(B));
        assert!(show.transition().is_some());
        for _ in 0..10 {
            show.advance_frame();
        }
        assert_eq!(show.program(), Some(B));
    }

    #[test]
    fn a_paused_clip_starts_when_it_takes_over() {
        let mut show = show();
        let source = InputSource::Video {
            path: "standby.mp4".into(),
            playback: crate::Playback::default(),
        };
        show.apply(Action::SetSource { input: B, source }).unwrap();
        back_up(&mut show, A, B);
        show.set_failed([A].into());
        show.advance_frame();
        assert!(show.playback_mut(B).unwrap().playing);
    }

    #[test]
    fn a_backup_is_another_input_of_the_show_and_is_saved() {
        let mut show = show();
        let set = |backup| Action::SetBackup {
            input: A,
            backup: Some(backup),
        };
        assert_eq!(show.apply(set(A)), Err(ActionError::InvalidBackup));
        let unknown = InputId(9);
        let error = Err(ActionError::UnknownInput(unknown));
        assert_eq!(show.apply(set(unknown)), error);
        back_up(&mut show, A, B);
        let text = show.to_show_file();
        let saved = Show::from_show_file(&text).unwrap();
        assert_eq!(saved.input(A).unwrap().backup, Some(B));
        for wrong in ["\"backup\": 1", "\"backup\": 9"] {
            let text = text.replace("\"backup\": 2", wrong);
            assert!(Show::from_show_file(&text).is_err());
        }

        let events = show.apply(Action::RemoveInput { input: B }).unwrap();
        assert!(events.contains(&Event::BackupChanged {
            input: A,
            backup: None
        }));
        assert_eq!(show.input(A).unwrap().backup, None);
    }
}
