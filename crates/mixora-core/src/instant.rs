use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::show::is_film;
use crate::{ActionError, Event, InputId, InputSource, Show};

/// An input that the instant replay records.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayCamera {
    pub input: InputId,
    /// Where its pictures go, if not in the folder of the others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
}

/// A marked moment to play again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayEvent {
    pub id: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    /// The camera to show, counted from one. Without one, the input keeps its angles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<usize>,
    /// 1 is normal, 0.5 is half as fast and -1 is backwards.
    #[serde(default = "normal_speed")]
    pub speed: f32,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub note: String,
}

fn normal_speed() -> f32 {
    1.0
}

/// What a replay input is doing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayPlayer {
    /// The cameras it shows, counted from one.
    pub angles: Vec<usize>,
    pub position_ms: u64,
    pub speed: f32,
    pub playing: bool,
    /// It follows what is being recorded.
    pub live: bool,
    /// The marked moment it plays.
    pub event: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayPosition {
    pub input: InputId,
    pub position_ms: u64,
}

/// Cameras recorded for instant replay, and the moments marked in them. Not saved with the show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InstantReplay {
    pub(crate) folder: PathBuf,
    pub(crate) cameras: Vec<ReplayCamera>,
    pub(crate) recording: bool,
    pub(crate) events: Vec<ReplayEvent>,
    /// Cameras, counted from one, that could not be recorded any further.
    failed: BTreeSet<usize>,
    /// How many frames have been recorded.
    frames: u64,
    marked: Option<u64>,
    next_event: u32,
    players: BTreeMap<InputId, Playhead>,
    since_tick: u32,
    export: Option<ReplayExport>,
}

/// Moments being written to one video file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReplayExport {
    pub path: PathBuf,
    pub percent: u8,
}

/// The pictures of one moment, in the order they play.
#[derive(Debug, Clone, PartialEq)]
pub struct ReplayCut {
    /// The cameras to show, counted from one.
    pub angles: Vec<usize>,
    first: f64,
    length: f64,
    speed: f64,
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "a moment is never before the first frame, and a day has far fewer than 2^52"
)]
impl ReplayCut {
    /// How many pictures it has.
    pub fn count(&self) -> u64 {
        (self.length / self.speed.abs()).ceil() as u64
    }

    /// The recorded frames to show one after another.
    pub fn frames(&self) -> impl Iterator<Item = u64> + use<> {
        let (first, speed) = (self.first, self.speed);
        (0..self.count()).map(move |picture| (first + picture as f64 * speed) as u64)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Playhead {
    frame: f64,
    speed: f32,
    playing: bool,
    live: bool,
    event: Option<u32>,
    queue: VecDeque<u32>,
}

impl Default for Playhead {
    fn default() -> Self {
        Self {
            frame: 0.0,
            speed: 1.0,
            playing: true,
            live: true,
            event: None,
            queue: VecDeque::new(),
        }
    }
}

impl ReplayEvent {
    const MAX_TEXT: usize = 500;
    const MAX_TAGS: usize = 20;

    fn is_valid(&self) -> bool {
        let short = |text: &String| text.chars().count() <= Self::MAX_TEXT;
        self.start_ms < self.end_ms
            && self.angle.is_none_or(InstantReplay::is_camera)
            && InstantReplay::is_speed(self.speed)
            && short(&self.folder)
            && short(&self.note)
            && self.tags.len() <= Self::MAX_TAGS
            && self.tags.iter().all(short)
    }
}

impl InstantReplay {
    pub const MAX_CAMERAS: usize = 8;
    /// How many cameras one input shows at once.
    pub const MAX_ANGLES: usize = 4;
    pub const MAX_SPEED: f32 = 8.0;
    const MAX_EVENTS: usize = 10_000;
    const TICK_MS: u32 = 250;

    pub fn folder(&self) -> &PathBuf {
        &self.folder
    }

    pub fn cameras(&self) -> &[ReplayCamera] {
        &self.cameras
    }

    pub fn is_recording(&self) -> bool {
        self.recording
    }

    pub fn events(&self) -> &[ReplayEvent] {
        &self.events
    }

    pub fn failed(&self) -> &BTreeSet<usize> {
        &self.failed
    }

    pub fn export(&self) -> Option<&ReplayExport> {
        self.export.as_ref()
    }

    /// The number of the frame being recorded.
    pub fn newest(&self) -> u64 {
        self.frames.saturating_sub(1)
    }

    /// The number the next recorded frame gets.
    pub fn next(&self) -> u64 {
        self.frames
    }

    fn is_camera(camera: usize) -> bool {
        (1..=Self::MAX_CAMERAS).contains(&camera)
    }

    fn is_speed(speed: f32) -> bool {
        speed.is_finite() && speed != 0.0 && speed.abs() <= Self::MAX_SPEED
    }

    pub(crate) fn are_angles(angles: &[usize]) -> bool {
        (1..=Self::MAX_ANGLES).contains(&angles.len()) && angles.iter().all(|&a| Self::is_camera(a))
    }

    fn event(&self, id: u32) -> Result<&ReplayEvent, ActionError> {
        let found = self.events.iter().find(|event| event.id == id);
        found.ok_or(ActionError::UnknownReplayEvent(id))
    }

    pub(crate) fn forget(&mut self, input: InputId) {
        self.players.remove(&input);
    }
}

impl Show {
    pub fn instant_replay(&self) -> &InstantReplay {
        &self.instant
    }

    pub(crate) fn start_instant_replay(
        &mut self,
        folder: PathBuf,
        cameras: Vec<ReplayCamera>,
    ) -> Result<Vec<Event>, ActionError> {
        if self.instant.recording {
            return Err(ActionError::AlreadyRecording);
        }
        let inputs: BTreeSet<InputId> = cameras.iter().map(|camera| camera.input).collect();
        for &input in &inputs {
            self.ensure_exists(input)?;
        }
        if cameras.is_empty()
            || cameras.len() > InstantReplay::MAX_CAMERAS
            || inputs.len() < cameras.len()
        {
            return Err(ActionError::InvalidReplayCameras);
        }
        let mut folders = cameras.iter().filter_map(|camera| camera.folder.as_ref());
        if folder.as_os_str().is_empty() || folders.any(|own| own.as_os_str().is_empty()) {
            return Err(ActionError::InvalidFile);
        }
        self.instant = InstantReplay {
            folder: folder.clone(),
            cameras: cameras.clone(),
            recording: true,
            export: self.instant.export.take(),
            ..InstantReplay::default()
        };
        Ok(vec![Event::InstantReplayStarted { folder, cameras }])
    }

    /// Ends the recording. What was recorded can still be played.
    pub fn stop_instant_replay(
        &mut self,
        error: Option<String>,
    ) -> Result<Vec<Event>, ActionError> {
        if !self.instant.recording {
            return Err(ActionError::NotRecording);
        }
        self.instant.recording = false;
        Ok(vec![Event::InstantReplayStopped { error }])
    }

    /// Goes on without a camera, counted from one, or stops if it was the last.
    pub fn fail_replay_camera(&mut self, camera: usize, error: String) -> Vec<Event> {
        let known = (1..=self.instant.cameras.len()).contains(&camera);
        if !self.instant.recording || !known || !self.instant.failed.insert(camera) {
            return Vec::new();
        }
        let mut events = vec![Event::ReplayCameraFailed {
            camera,
            error: error.clone(),
        }];
        if self.instant.failed.len() == self.instant.cameras.len() {
            events.extend(self.stop_instant_replay(Some(error)).unwrap_or_default());
        }
        events
    }

    /// The frame a replay input shows, or none if nothing has been recorded.
    pub fn replay_frame(&self, input: InputId) -> Option<u64> {
        self.replay_angles(input).ok()?;
        (self.instant.frames > 0).then(|| self.playhead_frame(input))
    }

    pub fn replay_angles(&self, input: InputId) -> Result<&[usize], ActionError> {
        match self.input(input).map(|found| &found.source) {
            Some(InputSource::Replay { angles }) => Ok(angles),
            Some(_) => Err(ActionError::NotAReplay(input)),
            None => Err(ActionError::UnknownInput(input)),
        }
    }

    pub fn replay_player(&self, input: InputId) -> Option<ReplayPlayer> {
        let angles = self.replay_angles(input).ok()?.to_vec();
        let head = self.instant.players.get(&input).cloned();
        let head = head.unwrap_or_default();
        Some(ReplayPlayer {
            angles,
            position_ms: self.millis_at(self.playhead_frame(input)),
            speed: head.speed,
            playing: head.playing,
            live: head.live,
            event: head.event,
        })
    }

    pub fn replay_length_ms(&self) -> u64 {
        self.millis_at(self.instant.frames)
    }

    pub fn replay_marked_ms(&self) -> Option<u64> {
        self.instant.marked.map(|frame| self.millis_at(frame))
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a playhead is never negative, and a day has far fewer frames than 2^52"
    )]
    fn playhead_frame(&self, input: InputId) -> u64 {
        match self.instant.players.get(&input) {
            Some(head) if !head.live => (head.frame as u64).min(self.instant.newest()),
            _ => self.instant.newest(),
        }
    }

    fn millis_at(&self, frame: u64) -> u64 {
        let nanos = self.format.frame_rate.frame_start_nanos(frame);
        u64::try_from(nanos.div_ceil(1_000_000)).unwrap_or(u64::MAX)
    }

    /// The last frame that starts at or before a time.
    fn frame_at(&self, millis: u64) -> u64 {
        let rate = self.format.frame_rate;
        let frame = u128::from(millis) * u128::from(rate.num) / (1000 * u128::from(rate.den));
        u64::try_from(frame).unwrap_or(u64::MAX)
    }

    fn head_mut(&mut self, input: InputId) -> Result<&mut Playhead, ActionError> {
        self.replay_angles(input)?;
        Ok(self.instant.players.entry(input).or_default())
    }

    /// Where a mark goes: at the picture of a replay input, or at the one being recorded.
    fn mark_position(&self, input: Option<InputId>) -> Result<u64, ActionError> {
        if self.instant.frames == 0 {
            return Err(ActionError::NothingRecorded);
        }
        let Some(input) = input else {
            return Ok(self.instant.newest());
        };
        self.replay_angles(input)?;
        Ok(self.playhead_frame(input))
    }

    pub(crate) fn mark_replay_in(
        &mut self,
        input: Option<InputId>,
    ) -> Result<Vec<Event>, ActionError> {
        let frame = self.mark_position(input)?;
        self.instant.marked = Some(frame);
        let position_ms = self.millis_at(frame);
        Ok(vec![Event::ReplayMarked { position_ms }])
    }

    pub(crate) fn mark_replay_out(
        &mut self,
        input: Option<InputId>,
    ) -> Result<Vec<Event>, ActionError> {
        let end = self.mark_position(input)?;
        let start = self.instant.marked.ok_or(ActionError::NoReplayMark)?;
        let events = self.keep_moment(start, end, input)?;
        self.instant.marked = None;
        Ok(events)
    }

    pub(crate) fn add_replay_event(
        &mut self,
        seconds: u32,
        input: Option<InputId>,
    ) -> Result<Vec<Event>, ActionError> {
        let end = self.mark_position(input)?;
        let start = end.saturating_sub(self.frame_at(u64::from(seconds) * 1000));
        self.keep_moment(start, end, input)
    }

    fn keep_moment(
        &mut self,
        start: u64,
        end: u64,
        input: Option<InputId>,
    ) -> Result<Vec<Event>, ActionError> {
        let angle = match input.map(|input| self.replay_angles(input)).transpose()? {
            Some(&[angle]) => Some(angle),
            _ => None,
        };
        let event = ReplayEvent {
            id: self.instant.next_event + 1,
            start_ms: self.millis_at(start),
            end_ms: self.millis_at(end),
            angle,
            speed: normal_speed(),
            folder: String::new(),
            tags: Vec::new(),
            note: String::new(),
        };
        if !event.is_valid() || self.instant.events.len() >= InstantReplay::MAX_EVENTS {
            return Err(ActionError::InvalidReplayEvent);
        }
        self.instant.next_event = event.id;
        self.instant.events.push(event.clone());
        Ok(vec![Event::ReplayEventSaved { event }])
    }

    pub(crate) fn set_replay_event(
        &mut self,
        event: ReplayEvent,
    ) -> Result<Vec<Event>, ActionError> {
        let current = self.instant.event(event.id)?;
        if !event.is_valid() || event.end_ms > self.replay_length_ms() {
            return Err(ActionError::InvalidReplayEvent);
        }
        if *current == event {
            return Ok(Vec::new());
        }
        let mut events = self.instant.events.iter_mut();
        if let Some(kept) = events.find(|kept| kept.id == event.id) {
            kept.clone_from(&event);
        }
        Ok(vec![Event::ReplayEventSaved { event }])
    }

    pub(crate) fn move_replay_event(
        &mut self,
        id: u32,
        place: usize,
    ) -> Result<Vec<Event>, ActionError> {
        self.instant.event(id)?;
        let events = &mut self.instant.events;
        if !(1..=events.len()).contains(&place) {
            return Err(ActionError::InvalidReplayEvent);
        }
        let from = events.iter().position(|event| event.id == id);
        let from = from.unwrap_or_default();
        if from + 1 == place {
            return Ok(Vec::new());
        }
        let event = events.remove(from);
        events.insert(place - 1, event);
        Ok(vec![Event::ReplayEventMoved { id, place }])
    }

    pub(crate) fn remove_replay_event(&mut self, id: u32) -> Result<Vec<Event>, ActionError> {
        self.instant.event(id)?;
        self.instant.events.retain(|event| event.id != id);
        for head in self.instant.players.values_mut() {
            head.queue.retain(|&queued| queued != id);
            if head.event == Some(id) {
                head.event = None;
            }
        }
        Ok(vec![Event::ReplayEventRemoved { id }])
    }

    pub(crate) fn play_replay_events(
        &mut self,
        input: InputId,
        events: Vec<u32>,
    ) -> Result<Vec<Event>, ActionError> {
        self.replay_angles(input)?;
        for &id in &events {
            self.instant.event(id)?;
        }
        let mut queue = VecDeque::from(events);
        let first = queue.pop_front().ok_or(ActionError::InvalidReplayEvent)?;
        self.head_mut(input)?.queue = queue;
        self.cue_moment(input, first);
        Ok(self.player_changed(input))
    }

    pub(crate) fn export_replay_events(
        &mut self,
        path: PathBuf,
        moments: Vec<u32>,
        input: Option<InputId>,
    ) -> Result<Vec<Event>, ActionError> {
        let angles = match input {
            Some(input) => self.replay_angles(input)?.to_vec(),
            None => vec![1],
        };
        for &id in &moments {
            self.instant.event(id)?;
        }
        if moments.is_empty() || !is_film(&path) {
            return Err(ActionError::InvalidExport);
        }
        if self.instant.export.is_some() {
            return Err(ActionError::AlreadyExporting);
        }
        if self.outputs.is_busy(&path) {
            return Err(ActionError::FileBusy);
        }
        self.instant.export = Some(ReplayExport {
            path: path.clone(),
            percent: 0,
        });
        Ok(vec![Event::ReplayExportStarted {
            path,
            moments,
            angles,
        }])
    }

    /// Leaves out moments that are gone. Those without a camera of their own show `angles`.
    pub fn replay_cuts(&self, moments: &[u32], angles: &[usize]) -> Vec<ReplayCut> {
        let moments = moments.iter().filter_map(|&id| self.instant.event(id).ok());
        let cut = |event: &ReplayEvent| {
            let (start, end) = self.frames_of(event);
            let speed = f64::from(event.speed);
            ReplayCut {
                angles: event.angle.map_or(angles.to_vec(), |angle| vec![angle]),
                first: if speed < 0.0 { end } else { start },
                length: end - start,
                speed,
            }
        };
        moments.map(cut).collect()
    }

    pub fn progress_replay_export(&mut self, percent: u8) -> Vec<Event> {
        match &mut self.instant.export {
            Some(export) if export.percent != percent => {
                export.percent = percent;
                vec![Event::ReplayExportProgressed { percent }]
            }
            _ => Vec::new(),
        }
    }

    /// The file is complete, or `error` says why not.
    pub fn finish_replay_export(&mut self, error: Option<String>) -> Vec<Event> {
        let export = self.instant.export.take();
        let ended = export.map(|ReplayExport { path, .. }| match error {
            None => Event::ReplayExported { path },
            error => Event::ReplayExportStopped { path, error },
        });
        ended.into_iter().collect()
    }

    pub(crate) fn stop_replay_export(&mut self) -> Result<Vec<Event>, ActionError> {
        let export = self.instant.export.take();
        let path = export.ok_or(ActionError::NotExporting)?.path;
        Ok(vec![Event::ReplayExportStopped { path, error: None }])
    }

    /// Puts an input at the beginning of a moment, which is its end when played backwards.
    fn cue_moment(&mut self, input: InputId, id: u32) {
        let Ok(event) = self.instant.event(id).cloned() else {
            return;
        };
        let (start, end) = self.frames_of(&event);
        if let Some(angle) = event.angle
            && let Some(InputSource::Replay { angles }) = self
                .inputs
                .iter_mut()
                .find(|found| found.id == input)
                .map(|found| &mut found.source)
        {
            *angles = vec![angle];
        }
        let head = self.instant.players.entry(input).or_default();
        head.frame = if event.speed < 0.0 { end } else { start };
        head.speed = event.speed;
        head.event = Some(id);
        head.playing = true;
        head.live = false;
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a day has far fewer frames than 2^52"
    )]
    fn frames_of(&self, event: &ReplayEvent) -> (f64, f64) {
        let newest = self.instant.newest();
        let [start, end] = [event.start_ms, event.end_ms].map(|ms| self.frame_at(ms).min(newest));
        (start as f64, end as f64)
    }

    fn player_changed(&self, input: InputId) -> Vec<Event> {
        let player = self.replay_player(input);
        player
            .map(|player| Event::ReplayPlayerChanged { input, player })
            .into_iter()
            .collect()
    }

    /// Reports only what is different afterwards.
    fn change_player(
        &mut self,
        input: InputId,
        change: impl FnOnce(&mut Playhead),
    ) -> Result<Vec<Event>, ActionError> {
        let before = self.replay_player(input);
        change(self.head_mut(input)?);
        if self.replay_player(input) == before {
            return Ok(Vec::new());
        }
        Ok(self.player_changed(input))
    }

    pub(crate) fn set_replay_angles(
        &mut self,
        input: InputId,
        wanted: Vec<usize>,
    ) -> Result<Vec<Event>, ActionError> {
        if self.replay_angles(input)? == wanted {
            return Ok(Vec::new());
        }
        if !InstantReplay::are_angles(&wanted) {
            return Err(ActionError::InvalidReplayAngles);
        }
        self.input_mut(input)?.source = InputSource::Replay { angles: wanted };
        Ok(self.player_changed(input))
    }

    pub(crate) fn set_replay_speed(
        &mut self,
        input: InputId,
        speed: f32,
    ) -> Result<Vec<Event>, ActionError> {
        self.replay_angles(input)?;
        if !InstantReplay::is_speed(speed) {
            return Err(ActionError::InvalidReplaySpeed);
        }
        self.leave_live(input)?;
        self.change_player(input, |head| head.speed = speed)
    }

    pub(crate) fn set_replay_playing(
        &mut self,
        input: InputId,
        playing: bool,
    ) -> Result<Vec<Event>, ActionError> {
        let live = self.replay_player(input).is_some_and(|player| player.live);
        if live && playing {
            return Ok(Vec::new());
        }
        self.leave_live(input)?;
        if let Some(again) = self.finished_moment(input)
            && playing
        {
            self.cue_moment(input, again);
            return Ok(self.player_changed(input));
        }
        let mut events = self.change_player(input, |head| head.playing = playing)?;
        if live && events.is_empty() {
            events = self.player_changed(input);
        }
        Ok(events)
    }

    /// The moment an input has played to its end.
    fn finished_moment(&self, input: InputId) -> Option<u32> {
        let head = self.instant.players.get(&input).filter(|h| !h.playing)?;
        let (start, end) = self.frames_of(self.instant.event(head.event?).ok()?);
        let over = if head.speed > 0.0 {
            head.frame >= end
        } else {
            head.frame <= start
        };
        over.then_some(head.event?)
    }

    /// Goes some frames forwards, or backwards, and holds that picture.
    pub(crate) fn step_replay(
        &mut self,
        input: InputId,
        frames: i32,
    ) -> Result<Vec<Event>, ActionError> {
        let now = self.mark_position(Some(input))?;
        let wanted = now.saturating_add_signed(frames.into());
        self.leave_live(input)?;
        self.jump_replay(input, wanted)?;
        self.head_mut(input)?.playing = false;
        Ok(self.player_changed(input))
    }

    pub(crate) fn seek_replay(
        &mut self,
        input: InputId,
        position_ms: u64,
    ) -> Result<Vec<Event>, ActionError> {
        self.mark_position(Some(input))?;
        self.leave_live(input)?;
        self.jump_replay(input, self.frame_at(position_ms))?;
        Ok(self.player_changed(input))
    }

    pub(crate) fn follow_replay(&mut self, input: InputId) -> Result<Vec<Event>, ActionError> {
        self.change_player(input, |head| *head = Playhead::default())
    }

    /// Keeps the picture it shows, but no longer follows the recording.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a day has far fewer frames than 2^52"
    )]
    fn leave_live(&mut self, input: InputId) -> Result<(), ActionError> {
        let now = self.playhead_frame(input) as f64;
        let head = self.head_mut(input)?;
        if head.live {
            head.live = false;
            head.frame = now;
        }
        Ok(())
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a day has far fewer frames than 2^52"
    )]
    fn jump_replay(&mut self, input: InputId, frame: u64) -> Result<(), ActionError> {
        let frame = frame.min(self.instant.newest()) as f64;
        let head = self.head_mut(input)?;
        head.frame = frame;
        head.event = None;
        head.queue.clear();
        Ok(())
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a day has far fewer frames than 2^52"
    )]
    pub(crate) fn advance_replays(&mut self) -> Vec<Event> {
        if self.instant.recording {
            self.instant.frames += 1;
        }
        let newest = self.instant.newest() as f64;
        let mut events = Vec::new();
        let mut moving = Vec::new();
        for (&input, head) in &mut self.instant.players {
            if head.playing && !head.live {
                head.frame += f64::from(head.speed);
                moving.push(input);
            }
        }
        for &input in &moving {
            let head = &self.instant.players[&input];
            let event = head.event.and_then(|id| self.instant.event(id).ok());
            let (start, end) = event.map_or((0.0, newest), |event| self.frames_of(event));
            let forwards = head.speed > 0.0;
            let over = if forwards {
                head.frame >= end
            } else {
                head.frame <= start
            };
            if over {
                let in_moment = event.is_some();
                events.extend(self.finish_moment(input, in_moment, forwards, (start, end)));
            }
        }
        if self.instant.recording || !moving.is_empty() {
            events.extend(self.tick_replay());
        }
        events
    }

    /// Plays the next moment, catches up with the recording, or holds the last picture.
    fn finish_moment(
        &mut self,
        input: InputId,
        in_moment: bool,
        forwards: bool,
        (start, end): (f64, f64),
    ) -> Vec<Event> {
        let recording = self.instant.recording;
        let head = self.instant.players.entry(input).or_default();
        if let Some(next) = head.queue.pop_front() {
            self.cue_moment(input, next);
            return self.player_changed(input);
        }
        if !in_moment && forwards && recording {
            *head = Playhead::default();
            return self.player_changed(input);
        }
        head.frame = if forwards { end } else { start };
        head.playing = false;
        let mut events = self.player_changed(input);
        events.push(Event::ReplayEnded { input });
        events
    }

    fn tick_replay(&mut self) -> Option<Event> {
        let rate = self.format.frame_rate;
        self.instant.since_tick += 1;
        if self.instant.since_tick < rate.frames_for_millis(InstantReplay::TICK_MS) {
            return None;
        }
        self.instant.since_tick = 0;
        let inputs = self.inputs.iter().map(|input| input.id);
        let positions = inputs.filter_map(|input| {
            let position_ms = self.replay_player(input)?.position_ms;
            Some(ReplayPosition { input, position_ms })
        });
        Some(Event::ReplayTicked {
            length_ms: self.replay_length_ms(),
            positions: positions.collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, FrameRate, Rgba, VideoFormat};

    const CAMERA: InputId = InputId(1);
    const REPLAY: InputId = InputId(3);

    fn add(show: &mut Show, source: InputSource) {
        let name = "Input".into();
        show.apply(Action::AddInput { name, source }).unwrap();
    }

    fn start(show: &mut Show, inputs: &[u32]) -> Result<Vec<Event>, ActionError> {
        let camera = |&id| ReplayCamera {
            input: InputId(id),
            folder: None,
        };
        show.apply(Action::StartInstantReplay {
            folder: "replay".into(),
            cameras: inputs.iter().map(camera).collect(),
        })
    }

    /// Two cameras and a replay input at 50 frames a second, recorded for some frames.
    fn recorded(frames: usize) -> Show {
        let mut show = Show::new(VideoFormat {
            frame_rate: FrameRate::FPS_50,
            ..VideoFormat::default()
        })
        .unwrap();
        for _ in 0..2 {
            add(&mut show, InputSource::Color { color: Rgba::BLACK });
        }
        add(&mut show, InputSource::Replay { angles: vec![1] });
        start(&mut show, &[1, 2]).unwrap();
        advance(&mut show, frames);
        show
    }

    fn advance(show: &mut Show, frames: usize) -> Vec<Event> {
        (0..frames).flat_map(|_| show.advance_frame()).collect()
    }

    fn player(show: &Show) -> ReplayPlayer {
        show.replay_player(REPLAY).unwrap()
    }

    fn moment(show: &mut Show, start: u64, end: u64) -> u32 {
        for (position_ms, mark) in [
            (
                start,
                Action::MarkReplayIn {
                    input: Some(REPLAY),
                },
            ),
            (
                end,
                Action::MarkReplayOut {
                    input: Some(REPLAY),
                },
            ),
        ] {
            let input = REPLAY;
            show.apply(Action::Seek { input, position_ms }).unwrap();
            show.apply(mark).unwrap();
        }
        show.instant.events.last().unwrap().id
    }

    #[test]
    fn a_replay_input_follows_the_recording_until_it_is_moved() {
        let mut show = recorded(100);
        assert_eq!(show.replay_length_ms(), 2000);
        assert_eq!(show.replay_frame(REPLAY), Some(99));
        assert!(player(&show).live);

        let (input, position_ms) = (REPLAY, 1000);
        show.apply(Action::Seek { input, position_ms }).unwrap();
        advance(&mut show, 10);
        assert_eq!(show.replay_frame(REPLAY), Some(60));
        assert_eq!(show.instant.newest(), 109);

        show.apply(Action::FollowReplay { input }).unwrap();
        assert_eq!(show.replay_frame(REPLAY), Some(109));
    }

    #[test]
    fn pictures_play_slowly_backwards_and_one_by_one() {
        let mut show = recorded(100);
        let (input, position_ms) = (REPLAY, 1000);
        show.apply(Action::Seek { input, position_ms }).unwrap();
        for (speed, expected) in [(0.5, 55), (-1.0, 45), (2.0, 65)] {
            show.apply(Action::SetReplaySpeed { input, speed }).unwrap();
            advance(&mut show, 10);
            assert_eq!(show.replay_frame(REPLAY), Some(expected), "{speed}");
        }
        let frames = -1;
        show.apply(Action::StepReplay { input, frames }).unwrap();
        advance(&mut show, 10);
        assert_eq!(show.replay_frame(REPLAY), Some(64));
        assert!(!player(&show).playing);
    }

    #[test]
    fn catching_up_with_the_recording_follows_it_again() {
        let mut show = recorded(100);
        let (input, position_ms) = (REPLAY, 1000);
        show.apply(Action::Seek { input, position_ms }).unwrap();
        let speed = 4.0;
        show.apply(Action::SetReplaySpeed { input, speed }).unwrap();
        advance(&mut show, 30);
        assert!(player(&show).live);
        assert_eq!(player(&show).speed.to_bits(), 1.0_f32.to_bits());
    }

    #[test]
    fn moments_play_one_after_another_and_hold_the_last_picture() {
        let mut show = recorded(100);
        let first = moment(&mut show, 200, 400);
        let second = moment(&mut show, 1000, 1200);
        let mut backwards = show.instant.event(second).unwrap().clone();
        (backwards.speed, backwards.angle) = (-0.5, Some(2));
        let event = backwards;
        show.apply(Action::SetReplayEvent { event }).unwrap();

        let play = Action::PlayReplayEvents {
            input: REPLAY,
            events: vec![first, second],
        };
        show.apply(play).unwrap();
        assert_eq!(show.replay_frame(REPLAY), Some(10));
        assert_eq!(player(&show).angles, [1]);

        advance(&mut show, 10);
        assert_eq!(show.replay_frame(REPLAY), Some(60));
        assert_eq!(player(&show).angles, [2]);

        let events = advance(&mut show, 20);
        assert_eq!(show.replay_frame(REPLAY), Some(50));
        assert!(!player(&show).playing);
        assert!(events.contains(&Event::ReplayEnded { input: REPLAY }));

        let (input, playing) = (REPLAY, true);
        show.apply(Action::SetReplayPlaying { input, playing })
            .unwrap();
        assert_eq!(show.replay_frame(REPLAY), Some(60), "it starts again");
    }

    #[test]
    fn moments_are_exported_in_order_with_their_angle_and_speed() {
        let mut show = recorded(100);
        let ids = [(200, 300), (1000, 1100)].map(|(from, to)| moment(&mut show, from, to));
        let mut backwards = show.instant.event(ids[1]).unwrap().clone();
        (backwards.speed, backwards.angle) = (-0.5, Some(2));
        let mut anywhere = show.instant.event(ids[0]).unwrap().clone();
        anywhere.angle = None;
        for event in [backwards, anywhere] {
            show.apply(Action::SetReplayEvent { event }).unwrap();
        }

        let export = |path: &str, events: &[u32]| Action::ExportReplayEvents {
            path: path.into(),
            events: events.to_vec(),
            input: Some(REPLAY),
        };
        let order = [ids[1], ids[0]];
        for (action, error) in [
            (export("a.gif", &order), ActionError::InvalidExport),
            (export("a.mp4", &[]), ActionError::InvalidExport),
            (export("a.mp4", &[9]), ActionError::UnknownReplayEvent(9)),
            (Action::StopReplayExport, ActionError::NotExporting),
        ] {
            assert_eq!(show.apply(action), Err(error));
        }
        let path = PathBuf::from("a.mp4");
        let started = Event::ReplayExportStarted {
            path: path.clone(),
            moments: order.to_vec(),
            angles: vec![1],
        };
        assert_eq!(show.apply(export("a.mp4", &order)), Ok(vec![started]));
        assert_eq!(
            show.apply(export("b.mp4", &order)),
            Err(ActionError::AlreadyExporting)
        );
        let cuts = show.replay_cuts(&order, &[1, 2]);
        let expected = [
            (vec![2], vec![55, 54, 54, 53, 53, 52, 52, 51, 51, 50]),
            (vec![1, 2], vec![10, 11, 12, 13, 14]),
        ];
        assert_eq!(cuts.len(), 2);
        for (cut, (angles, frames)) in cuts.iter().zip(expected) {
            let found: Vec<_> = cut.frames().collect();
            assert_eq!((&cut.angles, found), (&angles, frames));
        }

        let percent = 40;
        let progressed = vec![Event::ReplayExportProgressed { percent }];
        assert_eq!(show.progress_replay_export(percent), progressed);
        assert_eq!(show.progress_replay_export(percent), []);
        let done = vec![Event::ReplayExported { path }];
        assert_eq!(show.finish_replay_export(None), done);
        assert_eq!(show.finish_replay_export(None), []);
    }

    #[test]
    fn marks_and_the_last_seconds_become_moments() {
        let mut show = recorded(100);
        let out = Action::MarkReplayOut { input: None };
        assert_eq!(show.apply(out.clone()), Err(ActionError::NoReplayMark));
        show.apply(Action::MarkReplayIn { input: None }).unwrap();
        assert_eq!(
            show.apply(out.clone()),
            Err(ActionError::InvalidReplayEvent)
        );
        advance(&mut show, 50);
        show.apply(out).unwrap();
        let (seconds, input) = (1, None);
        show.apply(Action::AddReplayEvent { seconds, input })
            .unwrap();
        let range = |event: &ReplayEvent| (event.start_ms, event.end_ms, event.angle);
        let kept: Vec<_> = show.instant.events.iter().map(range).collect();
        assert_eq!(kept, [(1980, 2980, None); 2]);
    }

    #[test]
    fn moments_are_changed_moved_and_removed() {
        let mut show = recorded(100);
        let ids = [0, 200, 400].map(|at| moment(&mut show, at, at + 100));
        let (id, place) = (ids[2], 1);
        show.apply(Action::MoveReplayEvent { id, place }).unwrap();
        show.apply(Action::RemoveReplayEvent { id: ids[0] })
            .unwrap();
        let left: Vec<_> = show.instant.events.iter().map(|event| event.id).collect();
        assert_eq!(left, [ids[2], ids[1]]);

        let good = show.instant.events[0].clone();
        let bad = [
            ReplayEvent {
                end_ms: good.start_ms,
                ..good.clone()
            },
            ReplayEvent {
                end_ms: 60_000,
                ..good.clone()
            },
            ReplayEvent {
                speed: 0.0,
                ..good.clone()
            },
            ReplayEvent {
                angle: Some(9),
                ..good
            },
        ];
        for event in bad {
            let refused = show.apply(Action::SetReplayEvent { event });
            assert_eq!(refused, Err(ActionError::InvalidReplayEvent));
        }
    }

    #[test]
    fn a_failed_camera_leaves_the_others_recording() {
        let mut show = recorded(10);
        assert_eq!(show.fail_replay_camera(1, "disk full".into()).len(), 1);
        assert_eq!(show.fail_replay_camera(1, "disk full".into()), []);
        assert!(show.instant.recording);
        assert_eq!(show.fail_replay_camera(2, "disk full".into()).len(), 2);
        assert!(!show.instant.recording);
        advance(&mut show, 10);
        assert_eq!(show.replay_length_ms(), 200, "it can still be played");
    }

    #[test]
    fn only_different_known_inputs_are_recorded() {
        let mut show = recorded(1);
        assert_eq!(start(&mut show, &[1]), Err(ActionError::AlreadyRecording));
        show.apply(Action::StopInstantReplay).unwrap();
        for wrong in [&[][..], &[1, 1]] {
            let refused = start(&mut show, wrong);
            assert_eq!(refused, Err(ActionError::InvalidReplayCameras));
        }
        let unknown = InputId(9);
        assert_eq!(
            start(&mut show, &[9]),
            Err(ActionError::UnknownInput(unknown))
        );
        let (input, angles) = (CAMERA, vec![1]);
        let refused = show.apply(Action::SetReplayAngles { input, angles });
        assert_eq!(refused, Err(ActionError::NotAReplay(CAMERA)));
    }

    #[test]
    fn times_name_the_same_frame_at_every_rate() {
        for frame_rate in [
            FrameRate::FPS_29_97,
            FrameRate::FPS_59_94,
            FrameRate::FPS_60,
        ] {
            let format = VideoFormat {
                frame_rate,
                ..VideoFormat::default()
            };
            let show = Show::new(format).unwrap();
            for frame in 0..5000 {
                assert_eq!(show.frame_at(show.millis_at(frame)), frame);
            }
        }
    }
}
