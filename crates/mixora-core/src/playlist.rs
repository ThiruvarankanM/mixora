use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{ActionError, Event, InputId, InputSource, Playback, Show};

/// Videos, sounds and pictures that play one after another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Playlist {
    pub files: Vec<PathBuf>,
    /// The file being played, counted from one.
    #[serde(default = "first")]
    pub item: usize,
    #[serde(default)]
    pub shuffle: bool,
    /// How long a picture stays.
    #[serde(default = "still_ms")]
    pub still_ms: u32,
}

fn first() -> usize {
    1
}

pub(crate) fn still_ms() -> u32 {
    Playlist::STILL_MS
}

/// What a playlist has played. Not saved with the show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Played {
    // Items of this round, the current one last. Empty until the first change.
    items: Vec<usize>,
    ended: bool,
}

impl Playlist {
    pub const MAX_FILES: usize = 1000;
    pub const STILL_MS: u32 = 5000;
    pub const MIN_STILL_MS: u32 = 100;
    pub const MAX_STILL_MS: u32 = 60 * 60 * 1000;

    pub fn new(files: Vec<PathBuf>) -> Self {
        Self {
            files,
            item: first(),
            shuffle: false,
            still_ms: still_ms(),
        }
    }

    pub fn is_valid(&self) -> bool {
        (1..=Self::MAX_FILES).contains(&self.files.len())
            && (1..=self.files.len()).contains(&self.item)
            && self.files.iter().all(|file| !file.as_os_str().is_empty())
            && (Self::MIN_STILL_MS..=Self::MAX_STILL_MS).contains(&self.still_ms)
    }

    pub fn current(&self) -> Option<&PathBuf> {
        self.files.get(self.item.checked_sub(1)?)
    }
}

impl Show {
    /// Makes shuffled playlists differ from one run to the next.
    pub fn set_seed(&mut self, seed: u64) {
        self.seed = seed;
    }

    fn pick(&mut self, items: &[usize]) -> Option<usize> {
        // SplitMix64
        self.seed = self.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        let count = u64::try_from(items.len()).ok().filter(|&n| n > 0)?;
        let index = usize::try_from((z ^ (z >> 31)) % count).ok()?;
        items.get(index).copied()
    }

    fn playlist_mut(&mut self, id: InputId) -> Result<(&mut Playlist, &mut Playback), ActionError> {
        match &mut self.input_mut(id)?.source {
            InputSource::Playlist { playlist, playback } => Ok((playlist, playback)),
            _ => Err(ActionError::NotAPlaylist(id)),
        }
    }

    pub(crate) fn set_playlist(
        &mut self,
        input: InputId,
        files: Vec<PathBuf>,
        shuffle: bool,
        still_ms: u32,
    ) -> Result<Vec<Event>, ActionError> {
        let (current, _) = self.playlist_mut(input)?;
        let playing = current.current();
        let same = |item: &usize| files.get(item - 1) == playing;
        let kept = Some(current.item)
            .filter(same)
            .or_else(|| (1..=files.len()).find(same));
        let playlist = Playlist {
            item: kept.unwrap_or(current.item.min(files.len())),
            files,
            shuffle,
            still_ms,
        };
        if !playlist.is_valid() {
            return Err(ActionError::InvalidPlaylist);
        }
        if *current == playlist {
            return Ok(Vec::new());
        }
        let item = playlist.item;
        *current = playlist.clone();
        let mut events = vec![Event::PlaylistChanged { input, playlist }];
        let ended = self.played.remove(&input).is_some_and(|p| p.ended);
        if kept.is_none() {
            events.push(Event::PlaylistItemChanged { input, item });
        } else if ended {
            self.played.entry(input).or_default().ended = true;
        }
        Ok(events)
    }

    pub(crate) fn set_item(
        &mut self,
        input: InputId,
        item: usize,
    ) -> Result<Vec<Event>, ActionError> {
        if self.pdf(input).is_some() {
            return self.turn_to(input, item);
        }
        let (playlist, _) = self.playlist_mut(input)?;
        if !(1..=playlist.files.len()).contains(&item) {
            return Err(ActionError::UnknownItem(item));
        }
        self.go_to(input, item)
    }

    /// Starts `item`, from its beginning if it is the current one.
    fn go_to(&mut self, input: InputId, item: usize) -> Result<Vec<Event>, ActionError> {
        let (playlist, _) = self.playlist_mut(input)?;
        let before = std::mem::replace(&mut playlist.item, item);
        let played = self.played.entry(input).or_default();
        played.ended = false;
        if played.items.is_empty() {
            played.items.push(before);
        }
        played.items.retain(|&i| i != item);
        played.items.push(item);
        Ok(vec![if before == item {
            Event::Seeked {
                input,
                position_ms: 0,
            }
        } else {
            Event::PlaylistItemChanged { input, item }
        }])
    }

    fn following(&mut self, input: InputId) -> Result<Option<usize>, ActionError> {
        let (playlist, playback) = self.playlist_mut(input)?;
        let (count, item, looping) = (playlist.files.len(), playlist.item, playback.looping);
        if !playlist.shuffle {
            return Ok(match item {
                _ if item < count => Some(item + 1),
                _ if looping => Some(1),
                _ => None,
            });
        }
        let played = self.played.entry(input).or_default();
        let mut left: Vec<_> = (1..=count)
            .filter(|i| *i != item && !played.items.contains(i))
            .collect();
        if left.is_empty() && looping {
            played.items.clear();
            left = (1..=count).filter(|&i| i != item || count == 1).collect();
        }
        Ok(self.pick(&left))
    }

    pub(crate) fn next_item(&mut self, input: InputId) -> Result<Vec<Event>, ActionError> {
        if let Some((page, pages)) = self.pdf(input) {
            let last = if pages == 0 { usize::MAX } else { pages };
            return self.turn_to(input, page.saturating_add(1).min(last));
        }
        match self.following(input)? {
            Some(item) => self.go_to(input, item),
            None => Ok(Vec::new()),
        }
    }

    pub(crate) fn previous_item(&mut self, input: InputId) -> Result<Vec<Event>, ActionError> {
        if let Some((page, _)) = self.pdf(input) {
            return self.turn_to(input, page.saturating_sub(1).max(1));
        }
        let (playlist, playback) = self.playlist_mut(input)?;
        let (count, item, looping) = (playlist.files.len(), playlist.item, playback.looping);
        let previous = if playlist.shuffle {
            let played = self.played.entry(input).or_default();
            played.items.pop();
            played.items.last().copied().unwrap_or(item)
        } else if item > 1 {
            item - 1
        } else if looping {
            count
        } else {
            item
        };
        self.go_to(input, previous)
    }

    /// Goes on after the current file has played. Called by the engine.
    pub fn finish_item(&mut self, input: InputId) -> Result<Vec<Event>, ActionError> {
        if let Some(item) = self.following(input)? {
            return self.go_to(input, item);
        }
        let (_, playback) = self.playlist_mut(input)?;
        playback.playing = false;
        let playback = *playback;
        self.played.entry(input).or_default().ended = true;
        Ok(vec![
            Event::PlaybackChanged { input, playback },
            Event::PlaylistEnded { input },
        ])
    }

    /// Playing a list that has ended starts it over.
    pub(crate) fn start_over(&mut self, input: InputId) -> Result<Vec<Event>, ActionError> {
        if !self.played.get(&input).is_some_and(|p| p.ended) {
            return Ok(Vec::new());
        }
        self.played.remove(&input);
        let (playlist, _) = self.playlist_mut(input)?;
        let (count, shuffle) = (playlist.files.len(), playlist.shuffle);
        let item = if shuffle {
            let items: Vec<_> = (1..=count).collect();
            self.pick(&items).unwrap_or(1)
        } else {
            1
        };
        let events = self.go_to(input, item)?;
        self.played.entry(input).or_default().items = vec![item];
        Ok(events)
    }

    pub(crate) fn seek(
        &mut self,
        input: InputId,
        position_ms: u64,
    ) -> Result<Vec<Event>, ActionError> {
        if self.replay_angles(input).is_ok() {
            return self.seek_replay(input, position_ms);
        }
        self.playback_mut(input)?;
        self.uncued.insert(input);
        if let Some(played) = self.played.get_mut(&input) {
            played.ended = false;
        }
        Ok(vec![Event::Seeked { input, position_ms }])
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{Action, VideoFormat};

    const LIST: InputId = InputId(1);

    fn show(count: usize, shuffle: bool, looping: bool) -> Show {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let source = InputSource::Playlist {
            playlist: Playlist {
                shuffle,
                ..Playlist::new(files(count))
            },
            playback: Playback {
                playing: true,
                looping,
            },
        };
        let name = "List".into();
        show.apply(Action::AddInput { name, source }).unwrap();
        show
    }

    fn files(count: usize) -> Vec<PathBuf> {
        (1..=count).map(|n| format!("{n}.mp4").into()).collect()
    }

    fn item(show: &Show) -> usize {
        match &show.input(LIST).unwrap().source {
            InputSource::Playlist { playlist, .. } => playlist.item,
            other => panic!("{other:?}"),
        }
    }

    fn changed(item: usize) -> Event {
        Event::PlaylistItemChanged { input: LIST, item }
    }

    const RESTARTED: Event = Event::Seeked {
        input: LIST,
        position_ms: 0,
    };

    fn set(files: Vec<PathBuf>) -> Action {
        Action::SetPlaylist {
            input: LIST,
            files,
            shuffle: false,
            still_ms: Playlist::STILL_MS,
        }
    }

    #[test]
    fn a_list_plays_through_ends_and_starts_over() {
        let mut show = show(2, false, false);
        assert_eq!(show.finish_item(LIST).unwrap(), [changed(2)]);
        assert_eq!(show.apply(Action::NextItem { input: LIST }).unwrap(), []);
        let playback = Playback::default();
        let ended = [
            Event::PlaybackChanged {
                input: LIST,
                playback,
            },
            Event::PlaylistEnded { input: LIST },
        ];
        assert_eq!(show.finish_item(LIST).unwrap(), ended);
        assert_eq!(item(&show), 2);

        let playback = Playback {
            playing: true,
            looping: false,
        };
        let play = Action::SetPlayback {
            input: LIST,
            playback,
        };
        let started = Event::PlaybackChanged {
            input: LIST,
            playback,
        };
        assert_eq!(show.apply(play).unwrap(), [started, changed(1)]);
    }

    #[test]
    fn a_looping_list_goes_round_and_back() {
        let mut show = show(3, false, true);
        let previous = Action::PreviousItem { input: LIST };
        assert_eq!(show.apply(previous.clone()).unwrap(), [changed(3)]);
        assert_eq!(show.finish_item(LIST).unwrap(), [changed(1)]);
        assert_eq!(show.finish_item(LIST).unwrap(), [changed(2)]);
        assert_eq!(show.apply(previous).unwrap(), [changed(1)]);
    }

    #[test]
    fn a_single_looping_file_starts_again() {
        for shuffle in [false, true] {
            let mut show = show(1, shuffle, true);
            assert_eq!(show.finish_item(LIST).unwrap(), [RESTARTED]);
            assert_eq!(show.finish_item(LIST).unwrap(), [RESTARTED]);
        }
    }

    #[test]
    fn shuffle_plays_everything_once_a_round_and_can_go_back() {
        let mut orders = BTreeSet::new();
        for seed in 0..20 {
            let mut show = show(6, true, true);
            show.set_seed(seed);
            let mut round = vec![item(&show)];
            for _ in 1..6 {
                show.finish_item(LIST).unwrap();
                round.push(item(&show));
            }
            assert_eq!(BTreeSet::from_iter(round.clone()).len(), 6, "{round:?}");
            for &before in round.iter().rev().skip(1) {
                let previous = Action::PreviousItem { input: LIST };
                show.apply(previous).unwrap();
                assert_eq!(item(&show), before);
            }
            orders.insert(round);
        }
        assert!(orders.len() > 10, "{orders:?}");

        let mut show = show(4, true, true);
        let mut last = item(&show);
        for _ in 0..100 {
            show.finish_item(LIST).unwrap();
            assert_ne!(item(&show), last, "no file plays twice in a row");
            last = item(&show);
        }
    }

    #[test]
    fn shuffle_without_loop_ends_after_every_file() {
        let mut show = show(4, true, false);
        let mut played = 1;
        while matches!(
            show.finish_item(LIST).unwrap()[..],
            [Event::PlaylistItemChanged { .. }]
        ) {
            played += 1;
        }
        assert_eq!(played, 4);
    }

    #[test]
    fn editing_the_list_keeps_the_current_file_playing() {
        let mut show = show(3, false, false);
        let go = Action::SetItem {
            input: LIST,
            item: 2,
        };
        assert_eq!(show.apply(go.clone()).unwrap(), [changed(2)]);
        assert_eq!(show.apply(go).unwrap(), [RESTARTED]);

        let mut files = files(3);
        files.rotate_right(1);
        let events = show.apply(set(files.clone())).unwrap();
        assert!(matches!(events[..], [Event::PlaylistChanged { .. }]));
        assert_eq!(item(&show), 3);
        assert_eq!(show.apply(set(files.clone())).unwrap(), []);

        files.pop();
        let events = show.apply(set(files)).unwrap();
        assert_eq!(events[1..], [changed(2)]);
    }

    #[test]
    fn bad_lists_are_refused() {
        let mut show = show(2, false, false);
        let before = show.clone();
        for files in [Vec::new(), vec![PathBuf::new()], files(1001)] {
            assert_eq!(show.apply(set(files)), Err(ActionError::InvalidPlaylist));
        }
        for item in [0, 3] {
            let input = LIST;
            assert_eq!(
                show.apply(Action::SetItem { input, item }),
                Err(ActionError::UnknownItem(item))
            );
        }
        let source = InputSource::Playlist {
            playlist: Playlist::new(Vec::new()),
            playback: Playback::default(),
        };
        let name = "Empty".into();
        assert_eq!(
            show.apply(Action::AddInput { name, source }),
            Err(ActionError::InvalidPlaylist)
        );
        assert_eq!(show, before);

        let source = InputSource::Color {
            color: crate::Rgba::BLACK,
        };
        let name = "Black".into();
        show.apply(Action::AddInput { name, source }).unwrap();
        let input = InputId(2);
        assert_eq!(
            show.apply(Action::NextItem { input }),
            Err(ActionError::NotAPlaylist(input))
        );
    }

    #[test]
    fn a_saved_show_keeps_the_list_and_its_place() {
        let mut show = show(3, true, true);
        show.apply(Action::SetItem {
            input: LIST,
            item: 3,
        })
        .unwrap();
        let text = show.to_show_file();
        let loaded = Show::from_show_file(&text).unwrap();
        assert_eq!(loaded.inputs(), show.inputs());
        let broken = text.replace("\"item\": 3", "\"item\": 4");
        assert!(Show::from_show_file(&broken).is_err());

        let short = r#"{"type":"playlist","files":["a.mp4"]}"#;
        assert_eq!(
            serde_json::from_str::<InputSource>(short).unwrap(),
            InputSource::Playlist {
                playlist: Playlist::new(vec!["a.mp4".into()]),
                playback: Playback::default(),
            }
        );
    }
}
