//! Mixora real-time engine: owns the show and drives one rendered frame per clock tick.

mod clock;
mod custom;
mod data;
mod files;
mod graphics;
mod input_recordings;
mod instant;
mod loader;
mod omt;
mod playlist;
mod ptz;
mod returns;
mod runtime;
mod scopes;
mod screens;
mod snapshot;
mod stats;
mod title_file;
mod wall_clock;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::hash::{BuildHasher, RandomState};
use std::num::NonZeroUsize;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use mixora_core::{
    Action, ActionError, AudioBus, BusDevice, BusSet, Codec, CustomTransition, Event, Graphic,
    Input, InputId, InputSource, OutputBuses, Show, Tallies, TimeOfDay, Title,
};
use mixora_media::MediaError;
use mixora_render::{PendingFrame, RenderError, Renderer};
use thiserror::Error;

use custom::{Blenders, Slot};
use data::DataReaders;
use graphics::{Change, Graphics};
use input_recordings::InputRecorder;
use loader::{Loaded, Loader, Media, Request, TitlePart, TitleParts};
use mixora_media::{
    AudioFeed, BrowserSource, DesktopTarget, DesktopWindow, Effects, Encoder, GuestStats, Guests,
    Sound, SoundDevice, SoundOf, TitleItem, VideoPlayer, VideoSpec,
};
use playlist::Playlists;
use returns::Returns;
use snapshot::Snapshots;
use wall_clock::{WallClock, dated, minute_started, time_of_day};

pub use clock::FrameClock;
pub use mixora_media::{AudioMixer, Level, Loudness};
pub use mixora_render::Output;
pub use runtime::{ControlError, Controller, Diagnostics, EngineHandle};
pub use scopes::{LEVELS, Scopes};
pub use stats::FrameStats;

fn effects(audio: &mixora_core::AudioChannel) -> Effects {
    Effects {
        eq_db: [audio.eq.low_db, audio.eq.mid_db, audio.eq.high_db],
        gate_db: audio.gate_db,
        compressor: audio.compressor.map(|c| mixora_media::Compressor {
            threshold_db: c.threshold_db,
            ratio: c.ratio,
            makeup_db: c.makeup_db,
        }),
    }
}

/// The items of a title, in groups that move together.
fn title_parts(title: &Title) -> TitleParts {
    let part = |items: &[mixora_core::TitleItem]| {
        if let [mixora_core::TitleItem::Ticker(ticker)] = items {
            return TitlePart::Ticker(ticker.clone());
        }
        let motion = items[0].motion();
        TitlePart::Items(
            motion,
            items.iter().cloned().filter_map(title_item).collect(),
        )
    };
    title.parts().map(part).collect()
}

/// `None` for a ticker, which is not part of a still picture.
fn title_item(item: mixora_core::TitleItem) -> Option<TitleItem> {
    Some(match item {
        mixora_core::TitleItem::Text {
            text,
            x,
            y,
            size,
            color,
            bold,
            align,
            font,
            ..
        } => TitleItem::Text {
            text,
            x,
            y,
            size,
            color: color.0,
            bold,
            align: match align {
                mixora_core::Align::Left => 0.0,
                mixora_core::Align::Center => 0.5,
                mixora_core::Align::Right => 1.0,
            },
            font,
        },
        mixora_core::TitleItem::Box {
            x,
            y,
            width,
            height,
            color,
            ..
        } => TitleItem::Box {
            x,
            y,
            width,
            height,
            color: color.0,
        },
        mixora_core::TitleItem::Image {
            path,
            x,
            y,
            width,
            height,
            ..
        } => TitleItem::Image {
            path,
            x,
            y,
            width,
            height,
        },
        mixora_core::TitleItem::Ticker(_) => return None,
    })
}

/// Audio levels after each input's fader, and of each bus.
#[derive(Debug, Clone, PartialEq)]
pub struct Meters {
    pub master: Level,
    /// The buses other than the master.
    pub buses: Vec<(AudioBus, Level)>,
    pub inputs: Vec<(InputId, Level)>,
    /// Of every bus, the master first.
    pub loudness: Vec<(AudioBus, Loudness)>,
}

impl Default for Meters {
    fn default() -> Self {
        Self {
            master: Level::SILENT,
            buses: Vec::new(),
            inputs: Vec::new(),
            loudness: Vec::new(),
        }
    }
}

/// Why an input's media could not be shown. The input stays in the show and is drawn as nothing.
#[derive(Debug, Error)]
pub enum LoadError {
    #[error(transparent)]
    Media(#[from] MediaError),
    #[error(transparent)]
    Render(#[from] RenderError),
    #[error("playback failed: {0}")]
    Playback(String),
    #[error("audio is off in this engine")]
    NoAudio,
}

#[derive(Debug)]
pub struct Engine {
    show: Show,
    renderer: Renderer,
    program_only: bool,
    nv12: bool,
    load_errors: HashMap<InputId, LoadError>,
    // Inputs whose source is open.
    loaded: HashSet<InputId>,
    // Failures already announced.
    failed: HashSet<InputId>,
    failed_buses: HashSet<AudioBus>,
    // As last announced.
    tallies: Tallies,
    pending_seek: HashMap<InputId, u64>,
    playlists: Playlists,
    retry_at: HashMap<InputId, Instant>,
    loader: Loader,
    data: DataReaders,
    players: HashMap<InputId, VideoPlayer>,
    browsers: HashMap<InputId, BrowserSource>,
    graphics: Graphics,
    audio: Option<Arc<AudioMixer>>,
    guests: Guests,
    returns: Returns,
    omt: omt::Offers,
    subscribers: Vec<Sender<Event>>,
    stats: FrameStats,
    recorder: Option<Encoder>,
    streamer: Option<Encoder>,
    replay: Option<Encoder>,
    input_recordings: BTreeMap<InputId, InputRecorder>,
    instant: instant::InstantReplay,
    clips: Vec<(PathBuf, JoinHandle<Result<(), MediaError>>)>,
    finishing: Vec<Finalizer>,
    snapshots: Snapshots,
    blenders: Blenders,
    files: files::Files,
    cameras: ptz::Cameras,
    pending: VecDeque<PendingOutput>,
    // Published on the next frame, so triggers that cancel each other cannot loop.
    cancelled: Vec<Event>,
    controller: Option<Controller>,
    wall_clock: WallClock,
    time: TimeOfDay,
    // Titles as last sent to be drawn.
    titles: HashMap<InputId, Title>,
    // Inputs that still show the picture of their last source.
    swapped: HashSet<InputId>,
}

// Rides out GPU pauses of about 150 ms at 60 fps.
const MAX_PENDING: usize = 10;

#[derive(Debug)]
struct PendingOutput {
    captured: Instant,
    primary: PendingFrame,
    // An H.264 stream and a ProRes recording require distinct pixel formats.
    rgba: Option<PendingFrame>,
}

#[derive(Debug)]
struct Finalizer {
    recording_id: Option<u64>,
    failure: Option<String>,
    worker: JoinHandle<Result<(), MediaError>>,
}

#[derive(Debug, Clone, Copy)]
enum Out {
    Recording,
    Streaming,
    Replay,
}

struct OutputConfig {
    nv12: bool,
    spec: VideoSpec,
    audio: Option<Arc<AudioMixer>>,
    buses: OutputBuses,
}

fn changes_output(action: &Action) -> bool {
    matches!(
        action,
        Action::StartRecording { .. }
            | Action::StartStreaming { .. }
            | Action::StopRecording
            | Action::StopStreaming
            | Action::StartInputRecording { .. }
            | Action::StopInputRecording { .. }
            | Action::SetReplay { .. }
    )
}

fn opens_output(action: &Action) -> bool {
    matches!(
        action,
        Action::StartRecording { .. }
            | Action::StartStreaming { .. }
            | Action::StartInputRecording { .. }
            | Action::SetReplay { seconds: 1.. }
    )
}

/// Fills in the destinations the show picked for a stream started without any.
fn with_destinations(action: Action, show: &Show) -> Action {
    match action {
        Action::StartStreaming { .. } => Action::StartStreaming {
            destinations: show.outputs().streaming.clone(),
        },
        action => action,
    }
}

type Prepared = Result<Encoder, MediaError>;

impl OutputConfig {
    fn sound(&self, buses: BusSet) -> Option<SoundOf<'_>> {
        let buses = buses.iter().map(|bus| Sound::Bus(bus as u32)).collect();
        Some((self.audio.as_deref()?, buses))
    }

    fn record(
        &self,
        path: &Path,
        codec: Codec,
        sound: Option<SoundOf<'_>>,
        nv12: bool,
    ) -> Prepared {
        let nv12 = nv12 && codec == Codec::H264;
        let codec = match codec {
            Codec::H264 => mixora_media::Codec::H264,
            Codec::ProRes => mixora_media::Codec::ProRes,
        };
        Encoder::record_with_input(path, self.spec, codec, sound, nv12)
    }

    fn open(&self, action: &Action) -> Prepared {
        match action {
            Action::StartRecording { path, codec } => {
                self.record(path, *codec, self.sound(self.buses.recording), self.nv12)
            }
            Action::StartInputRecording { input, path, codec } => {
                let mixer = self.audio.as_deref();
                let sound = mixer.map(|mixer| (mixer, vec![Sound::Input(input.0)]));
                self.record(path, *codec, sound, false)
            }
            Action::StartStreaming { destinations } => Encoder::stream_with_input(
                destinations,
                self.spec,
                self.sound(self.buses.streaming),
                self.nv12,
            ),
            &Action::SetReplay { seconds } => Encoder::replay(
                Duration::from_secs(seconds.into()),
                self.spec,
                self.sound(self.buses.replay),
                self.nv12,
            ),
            _ => unreachable!("only start actions open encoders"),
        }
    }
}

impl Engine {
    /// Opens the GPU at the show's output size.
    pub fn new(show: Show) -> Result<Self, RenderError> {
        Self::with_audio(show, None)
    }

    /// Opens the show's GPU outputs with an optional program mixer.
    pub fn with_audio(show: Show, audio: Option<AudioMixer>) -> Result<Self, RenderError> {
        let format = show.format();
        Self::with_parts(show, Renderer::new(format.width, format.height)?, audio)
    }

    /// Uses a renderer created elsewhere, such as on a UI's GPU device.
    /// Its size must match the show's format.
    pub fn with_renderer(show: Show, renderer: Renderer) -> Result<Self, RenderError> {
        Self::with_parts(show, renderer, None)
    }

    /// Like [`Engine::with_renderer`], with input audio mixed by `audio`. Without one, inputs are silent.
    pub fn with_parts(
        mut show: Show,
        renderer: Renderer,
        audio: Option<AudioMixer>,
    ) -> Result<Self, RenderError> {
        let format = show.format();
        if renderer.size() != (format.width, format.height) {
            return Err(RenderError::InvalidSize {
                width: format.width,
                height: format.height,
            });
        }
        show.set_seed(RandomState::new().hash_one(0));
        let wall_clock = WallClock::new();
        let mut engine = Self {
            show,
            renderer,
            program_only: false,
            nv12: false,
            load_errors: HashMap::new(),
            loaded: HashSet::new(),
            failed: HashSet::new(),
            failed_buses: HashSet::new(),
            tallies: Tallies::default(),
            pending_seek: HashMap::new(),
            playlists: Playlists::default(),
            retry_at: HashMap::new(),
            loader: Loader::new(),
            data: DataReaders::default(),
            players: HashMap::new(),
            browsers: HashMap::new(),
            graphics: Graphics::default(),
            audio: audio.map(Arc::new),
            guests: Guests::default(),
            returns: Returns::default(),
            omt: omt::Offers::default(),
            subscribers: Vec::new(),
            stats: FrameStats::default(),
            recorder: None,
            streamer: None,
            replay: None,
            input_recordings: BTreeMap::new(),
            instant: instant::InstantReplay::default(),
            clips: Vec::new(),
            finishing: Vec::new(),
            snapshots: Snapshots::default(),
            blenders: Blenders::default(),
            files: files::Files::default(),
            cameras: ptz::Cameras::default(),
            pending: VecDeque::new(),
            cancelled: Vec::new(),
            controller: None,
            time: time_of_day(wall_clock.now()),
            wall_clock,
            titles: HashMap::new(),
            swapped: HashSet::new(),
        };
        let ids: Vec<InputId> = engine.show.inputs().iter().map(|i| i.id).collect();
        engine.apply_buses();
        for id in ids {
            engine.load_media(id);
        }
        let sources = engine.show.data().iter();
        let names: Vec<_> = sources.map(|data| data.source.name.clone()).collect();
        for name in names {
            engine.read_data(&name);
        }
        for slot in 1..=CustomTransition::COUNT {
            engine.prepare_custom(slot);
        }
        let affected = engine.show.inputs().iter().filter(|i| i.effect.is_some());
        let affected: Vec<_> = affected.map(|i| i.id).collect();
        for input in affected {
            engine.prepare_effect(input);
        }
        Ok(engine)
    }

    pub fn show(&self) -> &Show {
        &self.show
    }

    /// For headless servers with no preview texture consumer. Preview routing
    /// and playback remain active, so a cut still selects the newest sample.
    #[must_use]
    pub fn program_only(mut self) -> Self {
        self.program_only = true;
        self.nv12 = std::env::var_os("MIXORA_GPU_NV12").as_deref()
            == Some(std::ffi::OsStr::new("1"))
            && self.renderer.prepare_nv12();
        self
    }

    pub fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    /// Timing of the current, or last, run of the render loop.
    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    /// The last media load failure for `input`, if any.
    pub fn load_error(&self, input: InputId) -> Option<&LoadError> {
        self.load_errors.get(&input)
    }

    pub fn meters(&self) -> Meters {
        let Some(audio) = &self.audio else {
            return Meters::default();
        };
        Meters {
            master: audio.master_level(),
            buses: AudioBus::ALL[1..]
                .iter()
                .map(|&bus| (bus, audio.bus_level(bus as u32)))
                .collect(),
            inputs: self
                .show
                .inputs()
                .iter()
                .map(|i| (i.id, audio.level(i.id.0)))
                .collect(),
            loudness: AudioBus::ALL
                .iter()
                .map(|&bus| (bus, audio.loudness(bus as u32)))
                .collect(),
        }
    }

    /// Receives every event the show emits from now on.
    pub fn subscribe(&mut self) -> Receiver<Event> {
        let (tx, rx) = mpsc::channel();
        self.subscribers.push(tx);
        rx
    }

    fn publish(&mut self, events: &[Event]) {
        if events.is_empty() {
            return;
        }
        self.subscribers
            .retain(|tx| events.iter().all(|e| tx.send(e.clone()).is_ok()));
        let cancelled = self.show.observe(events);
        self.cancelled.extend(cancelled);
    }

    /// Runs triggers whose delay is over. What they cause can start others on the next frame.
    fn run_triggers(&mut self) {
        let cancelled = std::mem::take(&mut self.cancelled);
        self.publish(&cancelled);
        for due in self.show.take_due_actions() {
            let name = due.trigger;
            if due.skipped {
                self.publish(&[Event::TriggerSkipped { name }]);
                continue;
            }
            if due.started {
                self.publish(&[Event::TriggerRan { name: name.clone() }]);
            }
            let now = self.wall_clock.now();
            let (outputs, actions): (Vec<_>, Vec<_>) = due
                .actions
                .into_iter()
                .map(|action| dated(action, now))
                .partition(changes_output);
            for action in actions {
                if let Err(e) = self.apply(action) {
                    self.trigger_failed(name.clone(), e.to_string());
                }
            }
            match self.controller.clone() {
                _ if outputs.is_empty() => {}
                // Opening files and connections must not hold up a frame.
                Some(controller) => controller.run_outputs(name, outputs),
                None => {
                    for action in outputs {
                        if let Err(e) = self.apply(action) {
                            self.trigger_failed(name.clone(), e.to_string());
                        }
                    }
                }
            }
        }
    }

    fn log_script(&mut self, run: u64, text: String) -> Result<Vec<Event>, ActionError> {
        let events = self.show.log_script(run, text)?;
        self.publish(&events);
        Ok(events)
    }

    fn finish_script(
        &mut self,
        run: u64,
        error: Option<String>,
    ) -> Result<Vec<Event>, ActionError> {
        let events = self.show.finish_script(run, error)?;
        self.publish(&events);
        Ok(events)
    }

    fn trigger_failed(&mut self, name: String, error: String) {
        self.publish(&[Event::TriggerFailed { name, error }]);
    }

    /// Blocks until every requested media load has finished and been uploaded.
    pub fn finish_loading(&mut self) {
        while let Some(loaded) = self.loader.next() {
            self.upload(loaded);
        }
        self.receive_blenders(true);
    }

    fn prepare_custom(&mut self, slot: usize) {
        let custom = self.show.custom_transitions()[slot - 1].as_ref();
        let code = custom.map(|t| t.code.as_str());
        let slot = Slot::Transition(u8::try_from(slot).expect("there are 8 slots"));
        self.blenders.prepare(slot, code, &mut self.renderer);
    }

    fn prepare_effect(&mut self, input: InputId) {
        let effect = self.show.input(input).and_then(|i| i.effect.as_ref());
        let code = effect.map(|e| e.code.as_str());
        self.blenders
            .prepare(Slot::Effect(input), code, &mut self.renderer);
    }

    fn receive_blenders(&mut self, wait: bool) {
        let failed = self.blenders.finished(wait, &mut self.renderer);
        self.publish(&failed);
    }

    /// Applies an action, then loads or frees media for added or removed inputs.
    /// Loading runs in the background; failures do not fail the action, see [`Engine::load_error`].
    pub fn apply(&mut self, action: Action) -> Result<Vec<Event>, ActionError> {
        if changes_output(&action) {
            self.flush_program();
        }
        if opens_output(&action) {
            let events = self.show.apply(action.clone())?;
            if events.is_empty() {
                return Ok(events);
            }
            let prepared = self
                .output_config()
                .open(&with_destinations(action, &self.show));
            return Ok(self.attach_output(events, prepared));
        }
        if let Action::RetryInput { input } = &action
            && self.show.input(*input).is_some()
            && !self.load_errors.contains_key(input)
        {
            return Err(ActionError::RetryUnavailable);
        }
        let events = self.show.apply(action)?;
        self.react(&events);
        Ok(events)
    }

    /// Does what `events` ask of the media, then announces them.
    fn react(&mut self, events: &[Event]) {
        for event in events {
            match *event {
                Event::SnapshotRequested { ref path } => self.snapshots.request(path.clone()),
                Event::FilesRequested { ref folder } => {
                    self.files.search(self.show.clone(), folder.clone());
                }
                Event::BundleRequested { ref folder } => {
                    self.files.bundle(self.show.clone(), folder.clone());
                }
                Event::TitleSaveRequested { input, ref path } => self.save_title(input, path),
                Event::TitleOpenRequested { ref path } => self.files.open_title(path.clone()),
                Event::DataSourceSaved { ref name } => self.read_data(name),
                Event::DataSourceRemoved { ref name } => self.data.stop(name),
                Event::DataReloadRequested { ref name } => self.data.reload(name),
                Event::BusChanged { .. } => self.apply_buses(),
                Event::CustomTransitionChanged { slot, .. } => self.prepare_custom(slot),
                Event::EffectChanged { input, .. } => self.prepare_effect(input),
                Event::LoudnessReset { bus } => {
                    if let Some(audio) = &self.audio {
                        audio.reset_loudness(bus as u32);
                    }
                }
                Event::RecordingStopped { .. } => self.finish(Out::Recording, None),
                Event::InputRecordingStopped { input, .. } => {
                    self.finish_input_recording(input, None);
                }
                Event::StreamingStopped { .. } => self.finish(Out::Streaming, None),
                Event::InstantReplayStarted {
                    ref folder,
                    ref cameras,
                } => self.start_instant_replay(folder.clone(), cameras.clone()),
                Event::InstantReplayStopped { .. } => self.instant.finish(),
                Event::ReplayExportStarted {
                    ref path,
                    ref moments,
                    ref angles,
                } => self.start_export(path, moments, angles),
                Event::ReplayExportStopped { .. } => self.instant.stop_export(),
                Event::ReplayChanged { .. } => self.finish(Out::Replay, None),
                Event::ClipRequested { ref path, seconds } => self.save_clip(path, seconds),
                Event::InputAdded { input }
                | Event::TitleChanged { input, .. }
                | Event::PageChanged { input, .. } => {
                    self.load_media(input);
                }
                Event::SourceChanged { input } => self.change_source(input),
                Event::GraphicChanged { input, ref graphic } => self.change_graphic(input, graphic),
                Event::GraphicStepped { input } => self.graphics.step(input),
                Event::PlaylistItemChanged { input, .. } => self.change_item(input),
                Event::PlaylistChanged { input, .. } => self.playlists.forgive(input),
                Event::InputRetryRequested { input } => {
                    self.playlists.forgive(input);
                    // The old graphic stays until the new one is ready.
                    if !self.is_graphic(input) {
                        self.release_source(input);
                    }
                    self.load_media(input);
                }
                Event::InputRemoved { input } => {
                    self.renderer.remove_frame(input);
                    self.prepare_effect(input);
                    self.swapped.remove(&input);
                    self.drop_source(input);
                    self.cameras.keep_used(&self.show);
                }
                Event::PtzChanged { .. } => self.cameras.keep_used(&self.show),
                Event::PtzRequested { input, command } => {
                    if let Some(camera) = self.show.input(input).and_then(|i| i.ptz.as_ref()) {
                        self.cameras.send(camera, input, command);
                    }
                }
                Event::PlaybackChanged { input, playback } => {
                    self.playlists.forgive(input);
                    if let Some(player) = self.players.get(&input) {
                        player.set_looping(playback.looping && !self.is_playlist(input));
                        player.set_playing(playback.playing);
                    }
                }
                Event::Seeked { input, position_ms } => {
                    self.restart_picture(input);
                    if let Some(player) = self.players.get(&input) {
                        player.seek(Duration::from_millis(position_ms));
                    } else {
                        self.pending_seek.insert(input, position_ms);
                    }
                }
                _ => {}
            }
        }
        // Switching moves the gain of inputs that follow video.
        if !events.is_empty() {
            self.apply_audio();
        }
        self.publish(events);
    }

    fn save_title(&mut self, input: InputId, path: &Path) {
        if let Some(Input {
            name,
            source: InputSource::Title { title },
            ..
        }) = self.show.input(input)
        {
            let (name, title) = (name.clone(), title.clone());
            self.files.save_title(input, name, title, path.to_owned());
        }
    }

    fn attach_output(&mut self, mut events: Vec<Event>, prepared: Prepared) -> Vec<Event> {
        // A newly attached output must not receive an earlier show's frame.
        self.flush_program();
        let out = match events.first() {
            Some(Event::RecordingStarted { .. }) => Out::Recording,
            Some(&Event::InputRecordingStarted {
                input,
                recording_id,
                ..
            }) => return self.attach_input_recording(events, (input, recording_id), prepared),
            Some(Event::StreamingStarted { .. }) => Out::Streaming,
            Some(Event::ReplayChanged { .. }) => Out::Replay,
            _ => return events,
        };
        // Only a replay can be running already, when its length changes.
        self.finish(out, None);
        match prepared {
            Ok(encoder) => *self.encoder(out) = Some(encoder),
            Err(error) => {
                events.push(self.fail(out, error.to_string()));
                if matches!(out, Out::Recording) {
                    events.extend(self.show.finish_recording(
                        self.show.outputs().recording_id,
                        Some(error.to_string()),
                    ));
                }
            }
        }
        self.publish(&events);
        events
    }

    fn spec(&self) -> VideoSpec {
        let format = self.show.format();
        VideoSpec {
            width: format.width,
            height: format.height,
            fps_num: format.frame_rate.num,
            fps_den: format.frame_rate.den,
        }
    }

    fn output_config(&self) -> OutputConfig {
        OutputConfig {
            nv12: self.nv12,
            spec: self.spec(),
            audio: self.audio.clone(),
            buses: self.show.output_buses(),
        }
    }

    fn encoder(&mut self, out: Out) -> &mut Option<Encoder> {
        match out {
            Out::Recording => &mut self.recorder,
            Out::Streaming => &mut self.streamer,
            Out::Replay => &mut self.replay,
        }
    }

    fn encoders(&self) -> impl Iterator<Item = &Encoder> {
        self.recorder
            .iter()
            .chain(&self.streamer)
            .chain(&self.replay)
    }

    fn save_clip(&mut self, path: &Path, seconds: u32) {
        if let Some(replay) = &self.replay {
            let worker = replay.save_clip(path, Duration::from_secs(seconds.into()));
            self.clips.push((path.to_owned(), worker));
        }
    }

    fn saved_clips(&mut self, wait: bool) -> Vec<Event> {
        self.clips
            .extract_if(.., |(_, worker)| wait || worker.is_finished())
            .map(|(path, worker)| match worker.join() {
                Ok(Ok(())) => Event::ClipSaved { path },
                Ok(Err(e)) => Event::ClipFailed {
                    path,
                    error: e.to_string(),
                },
                Err(_) => Event::ClipFailed {
                    path,
                    error: "the clip worker panicked".into(),
                },
            })
            .collect()
    }

    /// Ends `out` in the background, so finalizing a file never stalls a frame.
    fn finish(&mut self, out: Out, failure: Option<String>) {
        let recording_id =
            matches!(out, Out::Recording).then_some(self.show.outputs().recording_id);
        if let Some(encoder) = self.encoder(out).take() {
            self.finishing.push(Finalizer {
                recording_id,
                failure,
                worker: encoder.finish(),
            });
        }
    }

    fn reap(&mut self, shutdown: bool) {
        let mut index = 0;
        while index < self.finishing.len() {
            if !shutdown && !self.finishing[index].worker.is_finished() {
                index += 1;
                continue;
            }
            let Finalizer {
                recording_id,
                failure,
                worker,
            } = self.finishing.swap_remove(index);
            let error = match worker.join() {
                Ok(Ok(())) => failure,
                Ok(Err(e)) => Some(e.to_string()),
                Err(_) => Some("output worker panicked".into()),
            };
            if let Some(id) = recording_id {
                if shutdown && let Some(reason) = &error {
                    eprintln!("Recording {id} failed: {reason}");
                }
                if let Some(event) = self.show.finish_recording(id, error) {
                    self.publish(&[event]);
                }
            }
        }
    }

    /// Stops `out` after a failure and returns the event that tells clients why.
    fn fail(&mut self, out: Out, error: String) -> Event {
        let stop = match out {
            Out::Recording => Action::StopRecording,
            Out::Streaming => Action::StopStreaming,
            Out::Replay => Action::SetReplay { seconds: 0 },
        };
        let _ = self.show.apply(stop);
        self.finish(out, Some(error.clone()));
        let error = Some(error);
        match out {
            Out::Recording => Event::RecordingStopped {
                recording_id: self.show.outputs().recording_id,
                error,
            },
            Out::Streaming => Event::StreamingStopped { error },
            Out::Replay => Event::ReplayChanged { seconds: 0, error },
        }
    }

    fn queue_program(
        &mut self,
        program: &mixora_core::Composition,
        captured: Instant,
    ) -> Result<PendingOutput, RenderError> {
        let nv12 = self.encoders().any(Encoder::uses_nv12);
        let needs_rgba = self.encoders().any(|encoder| !encoder.uses_nv12());
        if !nv12 {
            let primary = self.renderer.submit_program(program, self.show.inputs());
            return Ok(PendingOutput {
                captured,
                primary,
                rgba: None,
            });
        }
        let rgba = if needs_rgba {
            Some(self.renderer.submit_program(program, self.show.inputs()))
        } else {
            self.renderer
                .render(Output::Program, program, self.show.inputs());
            None
        };
        let primary = self.renderer.submit_nv12().ok_or(RenderError::Readback)?;
        Ok(PendingOutput {
            captured,
            primary,
            rgba,
        })
    }

    fn flush_program(&mut self) {
        while let Some(output) = self.pending.pop_front() {
            self.deliver(output);
        }
    }

    /// Delivers finished frames in order. Waits for the GPU only once too many are queued.
    fn deliver_ready(&mut self) {
        while let Some(mut output) = self.pending.pop_front() {
            let ready = output.primary.is_ready()
                && output.rgba.as_mut().is_none_or(PendingFrame::is_ready);
            if !ready && self.pending.len() < MAX_PENDING {
                self.pending.push_front(output);
                return;
            }
            self.deliver(output);
        }
    }

    fn deliver(&mut self, output: PendingOutput) {
        let primary = output.primary.resolve();
        let rgba = output.rgba.map(PendingFrame::resolve);
        self.feed_outputs(&primary, rgba.as_ref(), output.captured);
    }

    /// Sends the rendered program frame to the recording and the stream.
    fn feed_outputs(
        &mut self,
        frame: &Result<mixora_render::ProgramFrame, RenderError>,
        rgba: Option<&Result<mixora_render::ProgramFrame, RenderError>>,
        captured: Instant,
    ) {
        if let Some(streamer) = &self.streamer {
            use mixora_core::DestinationStatus;
            let mut changes = Vec::new();
            for (index, error) in streamer.lost_destinations() {
                changes.extend(
                    self.show
                        .update_destination(index, DestinationStatus::Failed),
                );
                changes.push(Event::StreamDestinationLost {
                    destination: index,
                    error,
                });
            }
            for index in 0..self.show.outputs().destinations.len() {
                if self.show.outputs().destinations[index] == DestinationStatus::Connecting
                    && streamer.sending(index)
                {
                    changes.extend(
                        self.show
                            .update_destination(index, DestinationStatus::Transmitting),
                    );
                }
            }
            self.publish(&changes);
        }
        let mut failures = Vec::new();
        for out in [Out::Recording, Out::Streaming, Out::Replay] {
            let Some(encoder) = self.encoder(out).as_ref() else {
                continue;
            };
            let pixels = if encoder.uses_nv12() {
                frame
            } else {
                rgba.unwrap_or(frame)
            };
            let error = match pixels {
                Ok(rgba) => {
                    encoder.push_captured_frame(rgba.clone(), captured);
                    encoder.error()
                }
                Err(e) => Some(e.to_string()),
            };
            if let Some(error) = error {
                failures.push(self.fail(out, error));
            }
        }
        self.publish(&failures);
    }

    fn drop_source(&mut self, input: InputId) {
        self.titles.remove(&input);
        self.pending_seek.remove(&input);
        self.playlists.remove(input);
        self.release_source(input);
    }

    /// The old picture stays until the new source has one.
    fn change_source(&mut self, id: InputId) {
        self.drop_source(id);
        self.loader.forget(id);
        if matches!(
            self.show.input(id).map(|i| &i.source),
            Some(
                InputSource::Color { .. }
                    | InputSource::TestPattern { .. }
                    | InputSource::Mix { .. }
                    | InputSource::VirtualSet { .. }
            )
        ) {
            self.renderer.remove_frame(id);
            self.swapped.remove(&id);
            self.loaded.insert(id);
            return;
        }
        self.swapped.insert(id);
        self.load_media(id);
        if self.load_errors.contains_key(&id) {
            self.renderer.remove_frame(id);
        }
    }

    fn release_source(&mut self, input: InputId) {
        self.load_errors.remove(&input);
        self.loaded.remove(&input);
        self.retry_at.remove(&input);
        self.instant.forget(input);
        if let Some(player) = self.players.remove(&input) {
            self.loader.release(input, Media::Video(player));
        }
        if let Some(browser) = self.browsers.remove(&input) {
            self.loader.release(input, Media::Browser(browser));
        }
        for browser in self.graphics.remove(input) {
            self.loader.release(input, Media::Browser(browser));
        }
        if let Some(audio) = &self.audio {
            audio.remove(input.0);
            self.apply_audio();
        }
    }

    fn retry_devices(&mut self) {
        if self.load_errors.is_empty() {
            return;
        }
        let now = Instant::now();
        let due: Vec<_> = self
            .load_errors
            .keys()
            .copied()
            .filter(|&id| {
                let pause = match self.show.input(id).map(|i| &i.source) {
                    Some(
                        InputSource::Stream { .. }
                        | InputSource::Camera { .. }
                        | InputSource::AudioDevice { .. },
                    ) => 5,
                    // Whoever closed the system's question must not be asked again and again.
                    Some(InputSource::Screen { .. } | InputSource::Window { .. })
                        if !mixora_media::desktop_asks() =>
                    {
                        5
                    }
                    // Whoever left may be back at any moment.
                    Some(InputSource::Guest { .. }) => 1,
                    _ => return false,
                };
                !matches!(self.load_errors[&id], LoadError::NoAudio)
                    && now
                        >= *self
                            .retry_at
                            .entry(id)
                            .or_insert_with(|| now + Duration::from_secs(pause))
            })
            .collect();
        for input in due {
            let _ = self.apply(Action::RetryInput { input });
        }
    }

    fn load_media(&mut self, id: InputId) {
        let request = match self.show.input(id).map(|i| i.source.clone()) {
            Some(InputSource::Image { path }) => Request::Image(path),
            Some(InputSource::Pdf { path, page, .. }) => {
                let format = self.show.format();
                let size = (format.width, format.height);
                self.loader.page(id, path, page.get(), size);
                return;
            }
            Some(InputSource::Video { path, .. } | InputSource::Audio { path, .. }) => {
                Request::Video(path, self.strip(id))
            }
            Some(InputSource::Playlist { .. }) => {
                let Some(request) = self.open_item(id) else {
                    return;
                };
                request
            }
            Some(InputSource::ImageSequence { path, fps, .. }) => Request::Sequence(path, fps),
            Some(InputSource::Title { .. }) => {
                self.titles.remove(&id);
                self.draw_title(id);
                return;
            }
            Some(InputSource::Browser { url }) => {
                let format = self.show.format();
                Request::Browser(url, format.width, format.height)
            }
            Some(InputSource::Graphic { graphic }) => {
                self.graphics.want(id, &graphic);
                let format = self.show.format();
                Request::Graphic(graphic, format.width, format.height)
            }
            Some(InputSource::Stream { url }) => Request::Stream(url, self.strip(id)),
            Some(InputSource::Camera { device }) => Request::Camera(device),
            Some(InputSource::Screen { screen }) => Request::Desktop(DesktopTarget::Screen(screen)),
            Some(InputSource::Window { app, title }) => {
                Request::Desktop(DesktopTarget::Window(DesktopWindow { app, title }))
            }
            Some(InputSource::AudioDevice { device, channels }) => {
                let Some(feed) = self.strip(id) else {
                    self.load_errors.entry(id).or_insert(LoadError::NoAudio);
                    return;
                };
                let device = SoundDevice {
                    name: device,
                    channels,
                };
                Request::AudioDevice(device, feed)
            }
            Some(InputSource::Guest { key, .. }) => {
                Request::Guest(self.guests.clone(), key, self.strip(id))
            }
            _ => return,
        };
        self.loader.request(id, request);
    }

    fn is_graphic(&self, id: InputId) -> bool {
        matches!(
            self.show.input(id).map(|i| &i.source),
            Some(InputSource::Graphic { .. })
        )
    }

    fn change_graphic(&mut self, id: InputId, graphic: &Graphic) {
        let (change, unused) = self.graphics.want(id, graphic);
        if let Some(browser) = unused {
            self.loader.release(id, Media::Browser(browser));
        }
        match change {
            Change::None => {}
            Change::Open => self.load_media(id),
            Change::Back => {
                self.load_errors.remove(&id);
            }
        }
    }

    fn receive_graphics(&mut self) {
        for (id, graphic, on) in self.show.graphics() {
            let update = self.graphics.advance(id, graphic, on);
            for browser in update.unused {
                self.loader.release(id, Media::Browser(browser));
            }
            if update.replaced {
                self.load_errors.remove(&id);
                self.loaded.insert(id);
            }
            if let Some(error) = update.error {
                self.load_errors.insert(id, LoadError::Playback(error));
            }
            if let Some(frame) = update.frame
                && let Err(e) = self
                    .renderer
                    .set_frame(id, frame.width, frame.height, &frame.rgba)
            {
                self.load_errors.insert(id, e.into());
            }
        }
    }

    /// Draws a title again if it reads differently than before.
    fn draw_title(&mut self, id: InputId) {
        let Some(title) = self.show.title_at(id, self.time) else {
            return;
        };
        if self.titles.get(&id) == Some(&title) {
            return;
        }
        let format = self.show.format();
        self.loader
            .paint(id, title_parts(&title), format.width, format.height);
        self.titles.insert(id, title);
    }

    fn update_clocks(&mut self) {
        let now = self.wall_clock.now();
        let time = time_of_day(now);
        let before = std::mem::replace(&mut self.time, time);
        if (time.hour, time.minute) != (before.hour, before.minute) {
            self.publish(&[minute_started(now)]);
        }
        for id in self.show.live_titles().collect::<Vec<_>>() {
            self.draw_title(id);
        }
    }

    /// A mixer strip for `id` at its current gain, or `None` when audio is off or failed.
    fn strip(&mut self, id: InputId) -> Option<AudioFeed> {
        match self.audio.as_ref()?.add(id.0) {
            Ok(feed) => {
                self.apply_audio();
                Some(feed)
            }
            Err(e) => {
                self.load_errors.insert(id, e.into());
                None
            }
        }
    }

    fn apply_audio(&self) {
        if let Some(audio) = &self.audio {
            for (id, gain) in self.show.audio_gains() {
                audio.set_gain(id.0, gain);
            }
            for input in self.show.inputs() {
                audio.set_delay(input.id.0, input.audio.delay_ms);
                audio.set_effects(input.id.0, effects(&input.audio));
                let buses = self.show.buses_of(input).iter();
                audio.set_buses(input.id.0, buses.fold(0, |bits, b| bits | 1 << b as u32));
            }
        }
    }

    fn apply_buses(&self) {
        let Some(audio) = &self.audio else {
            return;
        };
        for bus in AudioBus::ALL {
            let settings = self.show.bus(bus);
            audio.set_bus_gain(bus as u32, settings.gain());
            let name = match settings.device {
                BusDevice::Auto => (bus == AudioBus::Master).then(String::new),
                BusDevice::Off => None,
                BusDevice::System => Some(String::new()),
                BusDevice::Named(name) => Some(name),
            };
            let channels = settings.channels;
            audio.set_device(bus as u32, name.map(|name| SoundDevice { name, channels }));
        }
    }

    fn receive_media(&mut self, program: &mixora_core::Composition, at: Instant) {
        let program_only = self.program_only;
        let offered = self.offered_inputs();
        let on_air = program.inputs();
        let recorded = self.input_recordings.keys().copied();
        let replay = self.show.instant_replay();
        let replayed = replay.cameras().iter().map(|camera| camera.input);
        let replayed = replayed.filter(|_| replay.is_recording());
        let shown = self
            .show
            .shown(on_air.chain(recorded).chain(replayed).chain(offered));
        let needed = |id| !program_only || shown.contains(&id);
        while let Some(loaded) = self.loader.try_next() {
            self.upload(loaded);
        }
        for (&id, player) in &self.players {
            if let Some(error) = player.error() {
                self.load_errors.insert(id, LoadError::Playback(error));
            } else if !needed(id) {
                player.advance(at);
            } else if let Some(Err(e)) = player.with_latest_frame(at, |width, height, rgba| {
                self.renderer.set_frame(id, width, height, rgba)
            }) {
                self.load_errors.insert(id, e.into());
            }
        }
        self.receive_graphics();
        for (&id, browser) in &self.browsers {
            if let Some(error) = browser.error() {
                self.load_errors.insert(id, LoadError::Playback(error));
            } else if needed(id)
                && let Some(frame) = browser.take_frame()
                && let Err(e) = self
                    .renderer
                    .set_frame(id, frame.width, frame.height, &frame.rgba)
            {
                self.load_errors.insert(id, e.into());
            }
        }
    }

    fn upload(&mut self, (id, result): Loaded) {
        let wanted = self.playlists.opened(id);
        if id == screens::LABELS {
            if let Ok(Media::Still(frame)) = result {
                let (width, height) = (frame.width, frame.height);
                let _ = self.renderer.set_frame(id, width, height, &frame.rgba);
            }
            return;
        }
        let Some(input) = self.show.input(id).filter(|_| wanted) else {
            if let Ok(media) = result {
                self.loader.release(id, media);
            }
            return;
        };
        let swapped = self.swapped.remove(&id);
        if swapped && result.is_err() {
            self.renderer.remove_frame(id);
        }
        let result = match result {
            Ok(Media::Still(frame)) => self
                .renderer
                .set_frame(id, frame.width, frame.height, &frame.rgba)
                .map_err(LoadError::from),
            Ok(Media::Page(frame, pages)) => {
                let shown = self
                    .renderer
                    .set_frame(id, frame.width, frame.height, &frame.rgba);
                if let Some(pages) = NonZeroUsize::new(pages) {
                    let events = self.show.count_pages(id, pages);
                    self.publish(&events);
                }
                shown.map_err(LoadError::from)
            }
            Ok(Media::Title(parts)) => self.renderer.set_parts(id, &parts).map_err(LoadError::from),
            Ok(Media::Video(player)) => {
                let source = input.source.clone();
                if swapped || self.is_playlist(id) {
                    self.show_first_frame(id, &player);
                }
                if let InputSource::Playlist { playback, .. } = source {
                    player.set_playing(playback.playing);
                } else if let InputSource::Video { playback, .. }
                | InputSource::ImageSequence { playback, .. }
                | InputSource::Audio { playback, .. } = source
                {
                    player.set_looping(playback.looping);
                    player.set_playing(playback.playing);
                }
                if let Some(ms) = self.pending_seek.remove(&id) {
                    player.seek(Duration::from_millis(ms));
                }
                self.players.insert(id, player);
                Ok(())
            }
            Ok(Media::Browser(browser)) => {
                self.browsers.insert(id, browser);
                Ok(())
            }
            Ok(Media::Graphic(browser, graphic)) => {
                if let Some(unused) = self.graphics.opened(id, browser, graphic) {
                    self.loader.release(id, Media::Browser(unused));
                }
                return;
            }
            Err(e) => Err(e.into()),
        };
        match result {
            Ok(()) => {
                self.load_errors.remove(&id);
                self.loaded.insert(id);
                if !self.players.contains_key(&id) {
                    self.time_picture(id);
                }
            }
            Err(e) => {
                self.load_errors.insert(id, e);
            }
        }
    }

    /// Announces inputs that stopped or started working since the last frame.
    fn report_inputs(&mut self) {
        let mut events = Vec::new();
        for (&input, error) in &self.load_errors {
            if self.failed.insert(input) {
                events.push(Event::InputFailed {
                    input,
                    error: error.to_string(),
                });
            }
        }
        self.failed.retain(|input| {
            if self.show.input(*input).is_none() {
                return false;
            }
            let works = !self.load_errors.contains_key(input)
                && self.loaded.contains(input)
                && self
                    .players
                    .get(input)
                    .is_none_or(VideoPlayer::is_delivering);
            if works {
                events.push(Event::InputRecovered { input: *input });
            }
            !works
        });
        if !events.is_empty() {
            self.show.set_failed(self.failed.iter().copied().collect());
        }
        self.publish(&events);
    }

    fn report_tallies(&mut self) {
        let tallies = self.show.tallies();
        for (input, player) in &self.players {
            let on = |list: &[InputId]| list.contains(input);
            player.set_tally(on(&tallies.preview), on(&tallies.program));
        }
        if self.tallies != tallies {
            self.tallies = tallies.clone();
            self.publish(&[Event::TallyChanged { tallies }]);
        }
        self.admit_guests();
    }

    /// Whoever is taken to air no longer waits.
    fn admit_guests(&mut self) {
        let waits = |input: &&Input| {
            matches!(input.source, InputSource::Guest { waiting: true, .. })
                && self.tallies.program.contains(&input.id)
        };
        let admitted = self.show.inputs().iter().filter(waits);
        let admitted: Vec<_> = admitted.map(|input| input.id).collect();
        for input in admitted {
            let waiting = false;
            let _ = self.apply(Action::SetGuestWaiting { input, waiting });
        }
    }

    /// Announces buses that stopped or started being heard on their sound devices.
    fn report_buses(&mut self) {
        let errors = self.bus_errors();
        let mut events = Vec::new();
        self.failed_buses.retain(|&bus| {
            let failing = errors.contains_key(&bus);
            if !failing {
                events.push(Event::BusRecovered { bus });
            }
            failing
        });
        for (bus, error) in errors {
            if self.failed_buses.insert(bus) {
                events.push(Event::BusFailed { bus, error });
            }
        }
        self.publish(&events);
    }

    fn bus_errors(&self) -> BTreeMap<AudioBus, String> {
        let mut errors = self
            .audio
            .as_ref()
            .map_or_default(|audio| audio.device_errors());
        AudioBus::ALL
            .into_iter()
            .filter_map(|bus| Some((bus, errors.remove(&(bus as u32))?)))
            .collect()
    }

    /// Renders program output in real time for `duration`.
    ///
    /// `tick` runs before each frame with the frame number, and is where callers
    /// inject actions. Frames that miss their slot are counted as dropped, and the
    /// show still advances for them so transitions keep wall-clock timing.
    pub fn run_for(
        &mut self,
        duration: Duration,
        mut tick: impl FnMut(u64, &mut Self),
    ) -> Result<FrameStats, RenderError> {
        self.run_frames(Some(duration), |frame, engine| {
            tick(frame, engine);
            ControlFlow::Continue(())
        })
    }

    /// Renders in real time until `tick` returns [`ControlFlow::Break`].
    pub fn run(
        &mut self,
        tick: impl FnMut(u64, &mut Self) -> ControlFlow<()>,
    ) -> Result<FrameStats, RenderError> {
        self.run_frames(None, tick)
    }

    fn run_frames(
        &mut self,
        duration: Option<Duration>,
        mut tick: impl FnMut(u64, &mut Self) -> ControlFlow<()>,
    ) -> Result<FrameStats, RenderError> {
        if self.program_only {
            self.renderer.warm_readback()?;
        }
        let start = Instant::now();
        let clock = FrameClock::new(self.show.format().frame_rate, start);
        let total = duration.map_or(u64::MAX, |d| clock.frame_at(start + d));
        self.stats = FrameStats::default();
        let mut frame = 0;
        while frame < total {
            FrameClock::wait_until(clock.deadline(frame));
            let awake = Instant::now();
            if tick(frame, self).is_break() {
                break;
            }
            self.report_inputs();
            self.report_buses();
            self.advance_playlists();
            self.receive_data();
            self.update_clocks();
            self.run_triggers();
            self.report_tallies();
            self.reap(false);
            let saved = self.snapshots.finished(false);
            self.publish(&saved);
            self.finish_files(false);
            self.receive_blenders(false);
            let failed = self.cameras.failures();
            self.publish(&failed);
            let clips = self.saved_clips(false);
            self.publish(&clips);
            let captured = Instant::now();
            let program = self.show.program_composition();
            self.receive_media(&program, clock.deadline(frame));
            self.show_replays();
            self.report_export(false);
            self.retry_devices();

            let ran = clock.deadline(frame) - start;
            // A short number stays exact, so moving effects run smoothly for days.
            let seconds = Duration::new(ran.as_secs() % 3600, ran.subsec_nanos());
            self.renderer.set_seconds(seconds.as_secs_f32());

            let began = Instant::now();
            let media = began.duration_since(captured);
            self.stats.media_total += media;
            self.stats.media_max = self.stats.media_max.max(media);
            let encoding = self.encoders().next().is_some();
            if self.program_only && encoding {
                let next = self.queue_program(&program, captured);
                match next {
                    Ok(pending) => {
                        self.pending.push_back(pending);
                        self.deliver_ready();
                    }
                    Err(error) => {
                        self.flush_program();
                        self.feed_outputs(&Err(error), None, captured);
                    }
                }
            } else {
                self.renderer
                    .render(Output::Program, &program, self.show.inputs());
                if !self.program_only {
                    self.renderer.render(
                        Output::Preview,
                        &self.show.preview_composition(),
                        self.show.inputs(),
                    );
                    self.draw_screens();
                }
                if encoding {
                    self.feed_outputs(&self.renderer.program_frame(), None, captured);
                } else {
                    self.renderer.wait()?;
                }
            }
            self.record_inputs(captured);
            self.record_replay();
            self.serve_guests(frame, captured);
            self.serve_omt(captured);
            self.snapshots.capture(&self.renderer);
            self.stats.record(began.elapsed());
            self.advance();

            let next = (frame + 1).max(clock.frame_at(Instant::now())).min(total);
            if next > frame + 1 {
                self.stats.record_misses(
                    frame + 1,
                    clock.frame_at(awake),
                    clock.frame_at(captured),
                    clock.frame_at(began),
                    next,
                );
            }
            for _ in frame + 1..next {
                self.advance();
            }
            frame = next;
        }
        self.flush_program();
        Ok(self.stats)
    }

    fn finish_files(&mut self, wait: bool) {
        for done in self.files.finished(wait) {
            let event = match done {
                files::Done::Told(event) => event,
                files::Done::Opened { name, title, path } => {
                    let source = InputSource::Title { title };
                    match self.apply(Action::AddInput { name, source }) {
                        Ok(_) => {
                            let input = self.show.inputs().last().expect("just added").id;
                            Event::TitleOpened { input, path }
                        }
                        Err(e) => Event::TitleFileFailed {
                            path,
                            error: e.to_string(),
                        },
                    }
                }
                files::Done::Searched { links, mut event } => {
                    if let Err(e) = self.apply(Action::RelinkFiles { files: links })
                        && let Event::FilesSearched { error, .. } = &mut event
                    {
                        *error = Some(e.to_string());
                    }
                    event
                }
            };
            self.publish(&[event]);
        }
    }

    fn guest_stats(&self) -> HashMap<InputId, GuestStats> {
        let guests = self.show.inputs().iter().filter_map(|input| {
            let InputSource::Guest { key, .. } = &input.source else {
                return None;
            };
            Some((input.id, self.guests.stats(key)?))
        });
        guests.collect()
    }

    fn serve_guests(&mut self, frame: u64, captured: Instant) {
        let rate = self.show.format().frame_rate;
        self.returns
            .capture(&mut self.renderer, &self.guests, rate, frame, captured);
        if let Some(audio) = &self.audio {
            returns::mix(&self.show, &self.guests, audio);
        }
    }

    fn advance(&mut self) {
        let moving = self.show.transition().is_some();
        let events = self.show.advance_frame();
        self.count_pictures();
        if moving {
            self.apply_audio();
        }
        self.react(&events);
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.flush_program();
        if self.recorder.is_some() {
            let _ = self.apply(Action::StopRecording);
        }
        for input in self.input_recordings.keys().copied().collect::<Vec<_>>() {
            let _ = self.apply(Action::StopInputRecording { input });
        }
        self.instant.finish();
        self.instant.wait();
        self.instant.stop_export();
        self.report_export(true);
        self.finish(Out::Streaming, None);
        self.replay = None;
        let clips = self.saved_clips(true);
        self.publish(&clips);
        self.reap(true);
        self.snapshots.capture(&self.renderer);
        let saved = self.snapshots.finished(true);
        self.publish(&saved);
        self.finish_files(true);
    }
}
