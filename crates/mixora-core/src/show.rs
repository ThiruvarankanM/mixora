use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::automation::{Macro, Waiting};
use crate::bus::{Buses, are_channels};
use crate::data::Data;
use crate::instant::InstantReplay;
use crate::output::is_stream_url;
use crate::overlay::Move;
use crate::playlist::Played;
use crate::script::Scripts;
use crate::shot::Glide;
use crate::stinger::can_sting;
use crate::timer::Progress;
use crate::transition::TransitionControl;
use crate::{
    Action, ActiveTransition, AudioChannel, Blend, ColorCorrection, Composition, Cover,
    CustomTransitions, Event, Feed, GuestMessage, Input, InputId, InputSource, Key, Layer,
    Multiview, OutputBuses, Outputs, OverlayEffect, Playback, Rundown, Scene, Screen, Screens,
    Stingers, Title, Transform, TransitionButton, TransitionKind, Trigger, Variable, VideoFormat,
};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ActionError {
    #[error("{0} does not exist")]
    UnknownInput(InputId),
    #[error("{0} is part of the running transition")]
    InputInUse(InputId),
    #[error("{0} is not a playlist or PDF")]
    NotAPlaylist(InputId),
    #[error("a playlist holds 1 to 1000 files, and pictures stay for 0.1 seconds to an hour")]
    InvalidPlaylist,
    #[error("there is no item {0}")]
    UnknownItem(usize),
    #[error("{0} is not a title")]
    NotATitle(InputId),
    #[error("the title has too much in it, or something is out of range")]
    InvalidTitle,
    #[error("{0} is not a graphic")]
    NotAGraphic(InputId),
    #[error("a graphic needs a page and may take at most 60000 ms to leave")]
    InvalidGraphic,
    #[error("a guest's key needs 16 to 64 letters, digits, - or _, and no other guest may have it")]
    InvalidGuest,
    #[error("pick one or two different channels of a sound device, from 1 to 64")]
    InvalidChannels,
    #[error("{0} is not a guest")]
    NotAGuest(InputId),
    #[error("{0} is on air, so the guest cannot go back to the waiting room")]
    GuestOnAir(InputId),
    #[error("a message needs 1 to 500 characters")]
    InvalidMessage,
    #[error("a template needs a show without inputs")]
    ShowNotEmpty,
    #[error("input name must not be empty")]
    EmptyName,
    #[error("an input cannot be its own backup")]
    InvalidBackup,
    #[error("a camera needs an address such as 192.168.1.50 or 192.168.1.50:5678")]
    InvalidPtzAddress,
    #[error("{0} has no camera to turn")]
    NoPtz(InputId),
    #[error("{0} is not a mix")]
    NotAMix(InputId),
    #[error("stingers and custom transitions work in the main switcher, not in a mix")]
    NotInMix,
    #[error("speeds go from -1 to 1 and presets from 1 to 255")]
    InvalidPtzCommand,
    #[error("this input has no failed load to retry")]
    RetryUnavailable,
    #[error("no input is selected in preview")]
    NothingInPreview,
    #[error("a transition is already running")]
    TransitionInProgress,
    #[error("transition position must be a finite number")]
    InvalidPosition,
    #[error("there can be up to 32 transition buttons of up to 60 seconds each")]
    InvalidTransitionButtons,
    #[error("a stinger slot is 1 to 8, lasts up to 60 seconds and changes the shot before its end")]
    InvalidStinger,
    #[error("stinger slot {0} is empty")]
    NoStinger(u8),
    #[error("a custom transition needs a slot from 1 to 8, a name and up to 64 KB of code")]
    InvalidCustomTransition,
    #[error("an effect needs a name, up to 64 KB of code and an amount from 0 to 1")]
    InvalidEffect,
    #[error("{0} has no effect")]
    NoEffect(InputId),
    #[error("custom transition slot {0} is empty")]
    NoCustomTransition(u8),
    #[error("{0} is not a video or image sequence")]
    NotAClip(InputId),
    #[error("a stinger runs by itself and cannot follow the T-bar")]
    StingerByHand,
    #[error("transform values are out of range")]
    InvalidTransform,
    #[error("overlay channel must be between 1 and 1000")]
    InvalidOverlay,
    #[error(
        "overlay effects may last up to 60 seconds and cannot be stingers or custom transitions"
    )]
    InvalidOverlayEffect,
    #[error("audio values are out of range")]
    InvalidAudio,
    #[error("colour values are out of range")]
    InvalidColor,
    #[error("key values are out of range")]
    InvalidKey,
    #[error("an input cannot be inside itself")]
    InvalidLayers,
    #[error("video format must have non-zero size and frame rate")]
    InvalidFormat,
    #[error("{0} is not a video input")]
    NotPlayable(InputId),
    #[error("there are 4 screens, and displays are counted from 1 to 16")]
    InvalidScreen,
    #[error("the multiview layout does not have that many places")]
    InvalidMultiview,
    #[error("already recording")]
    AlreadyRecording,
    #[error("a recording is still using this file")]
    FileBusy,
    #[error(
        "a bus fader goes from -96 to 12 dB, its device needs a name and at most two different channels, and only A to G can leave out an input of the show"
    )]
    InvalidBus,
    #[error("not recording")]
    NotRecording,
    #[error("a snapshot must be a .png or .jpg file")]
    InvalidSnapshot,
    #[error("a file name is empty")]
    InvalidFile,
    #[error("a replay can hold up to 300 seconds")]
    InvalidReplay,
    #[error("an instant replay records 1 to 8 different inputs")]
    InvalidReplayCameras,
    #[error("a replay input shows 1 to 4 cameras, counted from 1 to 8")]
    InvalidReplayAngles,
    #[error("the replay speed goes from -8 to 8 and is not zero")]
    InvalidReplaySpeed,
    #[error("a moment must end after it starts and inside what was recorded")]
    InvalidReplayEvent,
    #[error("there is no replay event {0}")]
    UnknownReplayEvent(u32),
    #[error("an export needs moments and a file that ends in .mp4, .mov or .mkv")]
    InvalidExport,
    #[error("moments are already being exported")]
    AlreadyExporting,
    #[error("no moments are being exported")]
    NotExporting,
    #[error("{0} is not a replay input")]
    NotAReplay(InputId),
    #[error("nothing has been recorded for instant replay yet")]
    NothingRecorded,
    #[error("mark where the moment begins first")]
    NoReplayMark,
    #[error("turn the replay on before saving a clip")]
    ReplayOff,
    #[error("a clip must be at least one second and end in .mp4, .mov or .mkv")]
    InvalidClip,
    #[error("already streaming")]
    AlreadyStreaming,
    #[error("not streaming")]
    NotStreaming,
    #[error(
        "a stream goes to an rtmp://, rtmps://, srt:// or https:// address, or to an .m3u8 file"
    )]
    InvalidDestination(String),
    #[error("a move can take up to 60 seconds")]
    InvalidMove,
    #[error("this input has no shot named {0}")]
    UnknownShot(String),
    #[error("there is no scene named {0}")]
    UnknownScene(String),
    #[error("there is no script named {0}")]
    UnknownScript(String),
    #[error("{0} is already running")]
    ScriptRunning(String),
    #[error("the script was stopped")]
    ScriptStopped,
    #[error("a script can have up to 64 KB of code")]
    ScriptTooLong,
    #[error("a show can have up to 100 scripts")]
    TooManyScripts,
    #[error("there is no trigger named {0}")]
    UnknownTrigger(String),
    #[error("there is no data source named {0}")]
    UnknownData(String),
    #[error("the data source has no row {0}")]
    UnknownRow(usize),
    #[error(
        "a data source needs a place to read and a name without dots, colons or braces, and there can be 32"
    )]
    InvalidData,
    #[error("a trigger must name a known event")]
    UnknownEvent,
    #[error("there is no variable named {0}")]
    UnknownVariable(String),
    #[error("the variable {0} is not a number")]
    NotANumber(String),
    #[error("above, below, at least and at most need a number")]
    InvalidCondition,
    #[error("a trigger can wait for up to 24 hours")]
    InvalidDelay,
    #[error("a trigger cannot hold stream destinations; leave them empty to use the last ones")]
    StreamKeyInTrigger,
    #[error(
        "a rundown holds up to 500 items of up to 24 hours, each with a name, and one that goes on by itself needs a length"
    )]
    InvalidRundown,
    #[error("a macro is already being recorded")]
    AlreadyRecordingMacro,
    #[error("no macro is being recorded")]
    NotRecordingMacro,
}

/// The complete live state of a production.
#[derive(Debug, Clone, PartialEq)]
pub struct Show {
    pub(crate) format: VideoFormat,
    pub(crate) inputs: Vec<Input>,
    pub(crate) preview: Option<InputId>,
    pub(crate) program: Option<InputId>,
    pub(crate) overlays: Vec<Option<InputId>>,
    pub(crate) overlay_effects: Vec<OverlayEffect>,
    pub(crate) overlay_moves: Vec<Move>,
    pub(crate) glides: Vec<Glide>,
    /// Inputs that do not work now.
    pub(crate) failed: BTreeSet<InputId>,
    pub(crate) next_id: u32,
    pub(crate) buses: Buses,
    pub(crate) output_buses: OutputBuses,
    pub(crate) screens: Screens,
    pub(crate) omt_outputs: Vec<Feed>,
    pub(crate) multiview: Multiview,
    pub(crate) transition_buttons: Vec<TransitionButton>,
    pub(crate) stingers: Stingers,
    pub(crate) custom_transitions: CustomTransitions,
    /// Clips that may not be at their start any more.
    pub(crate) uncued: BTreeSet<InputId>,
    pub(crate) scenes: Vec<Scene>,
    pub(crate) triggers: Vec<Trigger>,
    pub(crate) scripts: Scripts,
    pub(crate) variables: BTreeMap<String, Variable>,
    pub(crate) guest_messages: BTreeMap<InputId, Vec<GuestMessage>>,
    pub(crate) rundown: Rundown,
    pub(crate) data: Vec<Data>,
    pub(crate) waiting: Vec<Waiting>,
    pub(crate) recording_macro: Option<Macro>,
    pub(crate) timers: BTreeMap<InputId, Progress>,
    /// How far each title on air has come on.
    pub(crate) title_frames: BTreeMap<InputId, u32>,
    /// Frames each title with a ticker has been on air.
    pub(crate) ticker_frames: BTreeMap<InputId, u64>,
    pub(crate) played: BTreeMap<InputId, Played>,
    pub(crate) seed: u64,
    pub(crate) instant: InstantReplay,
    transition: Option<ActiveTransition>,
    pub(crate) outputs: Outputs,
}

impl Show {
    pub fn new(format: VideoFormat) -> Result<Self, ActionError> {
        if !format.is_valid() {
            return Err(ActionError::InvalidFormat);
        }
        Ok(Self {
            format,
            inputs: Vec::new(),
            preview: None,
            program: None,
            overlays: vec![None; OverlayEffect::CHANNELS],
            overlay_effects: vec![OverlayEffect::default(); OverlayEffect::CHANNELS],
            overlay_moves: Vec::new(),
            glides: Vec::new(),
            failed: BTreeSet::new(),
            next_id: 1,
            buses: Buses::default(),
            output_buses: OutputBuses::default(),
            screens: Screens::default(),
            omt_outputs: Vec::new(),
            multiview: Multiview::default(),
            transition_buttons: Vec::new(),
            stingers: Stingers::default(),
            custom_transitions: CustomTransitions::default(),
            uncued: BTreeSet::new(),
            scenes: Vec::new(),
            triggers: Vec::new(),
            scripts: Scripts::default(),
            variables: BTreeMap::new(),
            guest_messages: BTreeMap::new(),
            rundown: Rundown::default(),
            data: Vec::new(),
            waiting: Vec::new(),
            recording_macro: None,
            timers: BTreeMap::new(),
            title_frames: BTreeMap::new(),
            ticker_frames: BTreeMap::new(),
            played: BTreeMap::new(),
            seed: 0,
            instant: InstantReplay::default(),
            transition: None,
            outputs: Outputs::default(),
        })
    }

    pub fn format(&self) -> VideoFormat {
        self.format
    }

    pub fn inputs(&self) -> &[Input] {
        &self.inputs
    }

    /// Amplitude factor per input after fader, mute, solo and audio-follows-video.
    pub fn audio_gains(&self) -> Vec<(InputId, f32)> {
        let on_air = self.on_air();
        let any_solo = self.inputs.iter().any(|i| i.audio.solo);
        self.inputs
            .iter()
            .map(|i| {
                let waiting = matches!(i.source, InputSource::Guest { waiting: true, .. });
                let heard = !waiting && !i.audio.muted && (!any_solo || i.audio.solo);
                let on_air = if i.audio.follow_video {
                    on_air.get(&i.id).copied().unwrap_or(0.0)
                } else {
                    1.0
                };
                let gain = i.audio.fader_gain() * on_air;
                (i.id, if heard { gain } else { 0.0 })
            })
            .collect()
    }

    /// How much of an input is on air by itself: 0 to 1, moving with a transition.
    pub(crate) fn on_program(&self, id: InputId) -> f32 {
        let program = match &self.transition {
            None => f32::from(u8::from(self.program == Some(id))),
            Some(t) => match (t.from == Some(id), t.to == id) {
                (true, true) => 1.0,
                (true, false) => 1.0 - t.changed(),
                (false, true) => t.changed(),
                (false, false) => f32::from(u8::from(self.cover_input() == Some(id))),
            },
        };
        program.max(self.on_overlay(id))
    }

    pub fn input(&self, id: InputId) -> Option<&Input> {
        self.inputs.iter().find(|i| i.id == id)
    }

    pub fn preview(&self) -> Option<InputId> {
        self.preview
    }

    pub fn program(&self) -> Option<InputId> {
        self.program
    }

    pub fn transition(&self) -> Option<&ActiveTransition> {
        self.transition.as_ref()
    }

    pub fn transition_buttons(&self) -> &[TransitionButton] {
        &self.transition_buttons
    }

    pub fn outputs(&self) -> &Outputs {
        &self.outputs
    }

    /// Applies an action. On error the show is left unchanged.
    #[expect(clippy::too_many_lines, reason = "one line for each action")]
    pub fn apply(&mut self, action: Action) -> Result<Vec<Event>, ActionError> {
        match action {
            Action::UseTemplate { template } => self.use_template(template),
            Action::AddInput { name, source } => self.add_input(name, source),
            Action::RetryInput { input } => {
                self.ensure_exists(input)?;
                Ok(vec![Event::InputRetryRequested { input }])
            }
            Action::SetBackup { input, backup } => self.set_backup(input, backup),
            Action::SetPtz { input, camera } => self.set_ptz(input, camera),
            Action::Ptz { input, command } => self.command_ptz(input, command),
            Action::RemoveInput { input } => self.remove_input(input),
            Action::SetSource { input, source } => self.set_source(input, source),
            Action::RenameInput { input, name } => self.rename_input(input, name),
            Action::SetTransform { input, transform } => self.set_transform(input, transform),
            Action::MoveInput {
                input,
                transform,
                duration_ms,
            } => self.move_input(input, transform, duration_ms),
            Action::SaveShot { input, name } => self.save_shot(input, name),
            Action::RecallShot {
                input,
                name,
                duration_ms,
            } => self.recall_shot(input, &name, duration_ms),
            Action::RemoveShot { input, name } => self.remove_shot(input, &name),
            Action::AddShotInput { input, shot, name } => self.add_shot_input(input, &shot, name),
            Action::SetColor { input, color } => self.set_color(input, color),
            Action::SetKey { input, key } => self.set_key(input, key),
            Action::SetEffect { input, effect } => self.set_effect(input, effect),
            Action::SetEffectAmount { input, amount } => self.set_effect_amount(input, amount),
            Action::SetLayers { input, layers } => self.set_layers(input, layers),
            Action::SetAudio { input, audio } => self.set_audio(input, audio),
            Action::SetTitle { input, title } => self.set_title(input, title),
            Action::SetGraphic { input, graphic } => self.set_graphic(input, graphic),
            Action::NextGraphicStep { input } => self.step_graphic(input),
            Action::StartTimer { input } => self.start_timer(input),
            Action::StopTimer { input } => self.stop_timer(input),
            Action::ResetTimer { input } => self.reset_timer(input),
            Action::SetPlayback { input, playback } => self.set_playback(input, playback),
            Action::Seek { input, position_ms } => self.seek(input, position_ms),
            Action::SetPlaylist {
                input,
                files,
                shuffle,
                still_ms,
            } => self.set_playlist(input, files, shuffle, still_ms),
            Action::SetItem { input, item } => self.set_item(input, item),
            Action::NextItem { input } => self.next_item(input),
            Action::PreviousItem { input } => self.previous_item(input),
            Action::SetOverlay { channel, input } => self.set_overlay(channel, input),
            Action::SetOverlayEffect { channel, effect } => {
                self.set_overlay_effect(channel, effect)
            }
            Action::SetPreview { input } => self.set_preview(input),
            Action::SetProgram { input } => self.set_program(input),
            Action::Cut => self.cut(),
            Action::Transition { kind, duration_ms } => self.start_auto(kind, duration_ms),
            Action::SetTransitionButtons { buttons } => self.set_transition_buttons(buttons),
            Action::SetStinger { slot, stinger } => self.set_stinger(slot, stinger),
            Action::SetCustomTransition { slot, transition } => {
                self.set_custom_transition(slot, transition)
            }
            Action::QuickPlay {
                input,
                kind,
                duration_ms,
            } => self.quick_play(input, kind, duration_ms),
            Action::SetTransitionPosition { kind, position } => {
                self.set_transition_position(kind, position)
            }
            Action::SetMixPreview { mix, input } => self.set_mix_preview(mix, input),
            Action::SetMixProgram { mix, input } => self.set_mix_program(mix, input),
            Action::CutMix { mix } => self.cut_mix(mix),
            Action::MixTransition {
                mix,
                kind,
                duration_ms,
            } => self.start_mix_transition(mix, kind, duration_ms),
            Action::SetMixPosition {
                mix,
                kind,
                position,
            } => self.set_mix_position(mix, kind, position),
            Action::SaveScene {
                name,
                keep_overlays,
            } => self.save_scene(name, &keep_overlays),
            Action::RecallScene { name } => self.recall_scene(name),
            Action::RemoveScene { name } => self.remove_scene(name),
            Action::SetTrigger { trigger } => self.set_trigger(trigger),
            Action::RemoveTrigger { name } => self.remove_trigger(name),
            Action::RunTrigger { name } => self.run_trigger(&name),
            Action::SetScript { script } => self.set_script(script),
            Action::RemoveScript { name } => self.remove_script(name),
            Action::RunScript { name } => self.run_script(name),
            Action::StopScript { name } => self.stop_script(name),
            Action::SetRundown { items } => self.set_rundown(items),
            Action::StartRundownItem { item } => self.start_rundown_item(item),
            Action::NextRundownItem => self.next_rundown_item(),
            Action::StopRundown => Ok(self.stop_rundown()),
            Action::CancelTriggers => Ok(self.cancel_triggers()),
            Action::SetGuestWaiting { input, waiting } => self.set_guest_waiting(input, waiting),
            Action::SendGuestMessage { input, from, text } => {
                self.send_guest_message(input, from, &text)
            }
            Action::SetVariable { name, value } => self.set_variable(name, value),
            Action::AddToVariable { name, amount } => self.add_to_variable(name, amount),
            Action::RemoveVariable { name } => self.remove_variable(name),
            Action::StartMacro { name } => self.start_macro(name),
            Action::StopMacro => self.stop_macro(),
            Action::SetDataSource { source } => self.set_data_source(source),
            Action::RemoveDataSource { name } => self.remove_data_source(&name),
            Action::ReloadData { name } => self.reload_data(&name),
            Action::SetDataRow { name, row } => self.set_data_row(&name, row),
            Action::NextDataRow { name } => self.next_data_row(&name),
            Action::PreviousDataRow { name } => self.previous_data_row(&name),
            Action::SetBus { bus, settings } => self.set_bus(bus, settings),
            Action::ResetLoudness { bus } => Ok(vec![Event::LoudnessReset { bus }]),
            Action::SetOutputBus { output, bus } => Ok(self.set_output_bus(output, bus)),
            Action::SetScreen {
                screen,
                source,
                display,
            } => self.set_screen(screen, Screen { source, display }),
            Action::SetOmtOutput { feed, on } => self.set_omt_output(feed, on),
            Action::SetMultiview { multiview } => self.set_multiview(multiview),
            Action::StartRecording { path, codec } => self.start_recording(path, codec),
            Action::StopRecording => self.stop_recording(),
            Action::StartInputRecording { input, path, codec } => {
                self.start_input_recording(input, path, codec)
            }
            Action::StopInputRecording { input } => self
                .stop_input_recording(input)
                .map(|event| vec![event])
                .ok_or(ActionError::NotRecording),
            Action::Snapshot { path } => snapshot(path),
            Action::RelinkFiles { files } => self.relink(&files),
            Action::FindFiles { folder } => Ok(vec![Event::FilesRequested { folder }]),
            Action::SaveBundle { folder } if folder.file_name().is_none() => {
                Err(ActionError::InvalidFile)
            }
            Action::SaveBundle { folder } => Ok(vec![Event::BundleRequested { folder }]),
            Action::SaveTitle { input, path } => self.save_title(input, path),
            Action::OpenTitle { path } => Ok(vec![Event::TitleOpenRequested { path }]),
            Action::SetReplay { seconds } => self.set_replay(seconds),
            Action::SaveClip { path, seconds } => self.save_clip(path, seconds),
            Action::StartInstantReplay { folder, cameras } => {
                self.start_instant_replay(folder, cameras)
            }
            Action::StopInstantReplay => self.stop_instant_replay(None),
            Action::MarkReplayIn { input } => self.mark_replay_in(input),
            Action::MarkReplayOut { input } => self.mark_replay_out(input),
            Action::AddReplayEvent { seconds, input } => self.add_replay_event(seconds, input),
            Action::SetReplayEvent { event } => self.set_replay_event(event),
            Action::MoveReplayEvent { id, place } => self.move_replay_event(id, place),
            Action::RemoveReplayEvent { id } => self.remove_replay_event(id),
            Action::PlayReplayEvents { input, events } => self.play_replay_events(input, events),
            Action::ExportReplayEvents {
                path,
                events,
                input,
            } => self.export_replay_events(path, events, input),
            Action::StopReplayExport => self.stop_replay_export(),
            Action::SetReplayAngles { input, angles } => self.set_replay_angles(input, angles),
            Action::SetReplaySpeed { input, speed } => self.set_replay_speed(input, speed),
            Action::SetReplayPlaying { input, playing } => self.set_replay_playing(input, playing),
            Action::StepReplay { input, frames } => self.step_replay(input, frames),
            Action::FollowReplay { input } => self.follow_replay(input),
            Action::StartStreaming { destinations } => self.start_streaming(destinations),
            Action::SetDestinations { destinations } => self.set_destinations(destinations),
            Action::StopStreaming => self.stop_streaming(),
        }
    }

    fn set_replay(&mut self, seconds: u32) -> Result<Vec<Event>, ActionError> {
        if seconds > Outputs::MAX_REPLAY_SECONDS {
            return Err(ActionError::InvalidReplay);
        }
        if self.outputs.replay_seconds == seconds {
            return Ok(Vec::new());
        }
        self.outputs.replay_seconds = seconds;
        Ok(vec![Event::ReplayChanged {
            seconds,
            error: None,
        }])
    }

    fn save_title(&self, input: InputId, path: PathBuf) -> Result<Vec<Event>, ActionError> {
        self.title(input)?;
        if !has_extension(&path, &[Title::FILE]) {
            return Err(ActionError::InvalidFile);
        }
        Ok(vec![Event::TitleSaveRequested { input, path }])
    }

    fn save_clip(&self, path: PathBuf, seconds: u32) -> Result<Vec<Event>, ActionError> {
        if self.outputs.replay_seconds == 0 {
            return Err(ActionError::ReplayOff);
        }
        if seconds == 0 || !is_film(&path) {
            return Err(ActionError::InvalidClip);
        }
        if self.outputs.is_busy(&path) {
            return Err(ActionError::FileBusy);
        }
        Ok(vec![Event::ClipRequested { path, seconds }])
    }

    pub fn update_destination(
        &mut self,
        destination: usize,
        status: crate::DestinationStatus,
    ) -> Option<Event> {
        let current = self.outputs.destinations.get_mut(destination)?;
        if *current == status || *current == crate::DestinationStatus::Failed {
            return None;
        }
        *current = status;
        Some(Event::DestinationChanged {
            destination,
            status,
        })
    }

    fn start_streaming(
        &mut self,
        mut destinations: Vec<String>,
    ) -> Result<Vec<Event>, ActionError> {
        if !self.outputs.streaming.is_empty() {
            return Err(ActionError::AlreadyStreaming);
        }
        if destinations.is_empty() {
            destinations.clone_from(&self.outputs.last_streaming);
        }
        if destinations.is_empty() {
            return Err(ActionError::InvalidDestination(String::new()));
        }
        check_destinations(&destinations)?;
        let count = destinations.len();
        self.outputs.destinations = vec![crate::DestinationStatus::Connecting; count];
        self.outputs.last_streaming.clone_from(&destinations);
        self.outputs.streaming = destinations;
        Ok(vec![Event::StreamingStarted {
            destinations: count,
        }])
    }

    fn set_destinations(&mut self, destinations: Vec<String>) -> Result<Vec<Event>, ActionError> {
        check_destinations(&destinations)?;
        let count = destinations.len();
        self.outputs.last_streaming = destinations;
        Ok(vec![Event::DestinationsSet {
            destinations: count,
        }])
    }

    fn stop_streaming(&mut self) -> Result<Vec<Event>, ActionError> {
        if self.outputs.streaming.is_empty() {
            return Err(ActionError::NotStreaming);
        }
        self.outputs.streaming.clear();
        self.outputs.destinations.clear();
        Ok(vec![Event::StreamingStopped { error: None }])
    }

    /// Advances time by one output frame. Called by the engine clock.
    pub fn advance_frame(&mut self) -> Vec<Event> {
        self.advance_triggers();
        let mut events = self.advance_rundown();
        events.extend(self.advance_timers());
        self.advance_titles();
        events.extend(self.advance_data());
        events.extend(self.advance_overlays());
        events.extend(self.advance_glides());
        events.extend(self.advance_backups());
        events.extend(self.advance_replays());
        events.extend(self.advance_mixes());
        let Some(t) = self.transition.as_mut() else {
            return events;
        };
        if let TransitionControl::Auto {
            total_frames,
            elapsed_frames,
        } = &mut t.control
        {
            *elapsed_frames = (*elapsed_frames + 1).min(*total_frames);
        }
        if t.is_complete() {
            events.extend(self.finish_transition());
        }
        events
    }

    pub fn overlays(&self) -> &[Option<InputId>] {
        &self.overlays
    }

    pub fn program_composition(&self) -> Composition {
        let mut program = self.background();
        program.layers.extend(self.overlay_layers());
        program.moving = self.moving_titles();
        program.running = self.running_titles();
        program
    }

    pub(crate) fn background(&self) -> Composition {
        if let Some(t) = &self.transition {
            if let Some(cover) = t.cover {
                let shot = if t.changed() > 0.0 {
                    Some(t.to)
                } else {
                    t.from
                };
                let layers = shot.into_iter().chain([cover.input]);
                return Composition {
                    layers: layers.map(|id| self.layer(id)).collect(),
                    ..Composition::default()
                };
            }
            let from = t.from.map(|id| self.layer(id));
            if let TransitionKind::Custom(slot) = t.kind {
                return Composition {
                    blend: Some(Blend {
                        slot,
                        progress: t.progress(),
                        from,
                        to: self.layer(t.to),
                    }),
                    ..Composition::default()
                };
            }
            return Composition {
                layers: t.kind.layers(from, self.layer(t.to), t.progress()),
                ..Composition::default()
            };
        }
        self.single(self.program)
    }

    pub fn preview_composition(&self) -> Composition {
        self.single(self.preview)
    }

    pub(crate) fn layer(&self, id: InputId) -> Layer {
        Layer {
            transform: self.input(id).map_or(Transform::IDENTITY, Input::placement),
            ..Layer::new(id)
        }
    }

    pub(crate) fn single(&self, input: Option<InputId>) -> Composition {
        Composition {
            layers: input.map(|id| self.layer(id)).into_iter().collect(),
            ..Composition::default()
        }
    }

    pub(crate) fn ensure_exists(&self, id: InputId) -> Result<(), ActionError> {
        self.input(id)
            .map(|_| ())
            .ok_or(ActionError::UnknownInput(id))
    }

    pub(crate) fn input_mut(&mut self, id: InputId) -> Result<&mut Input, ActionError> {
        self.inputs
            .iter_mut()
            .find(|i| i.id == id)
            .ok_or(ActionError::UnknownInput(id))
    }

    pub(crate) fn ensure_idle(&self) -> Result<(), ActionError> {
        match self.transition {
            Some(_) => Err(ActionError::TransitionInProgress),
            None => Ok(()),
        }
    }

    pub(crate) fn add_input(
        &mut self,
        name: String,
        source: InputSource,
    ) -> Result<Vec<Event>, ActionError> {
        let name = valid_name(name)?;
        check_source(&source)?;
        self.check_guest(None, &source)?;
        let id = InputId(self.next_id);
        self.next_id += 1;
        let shots = source.first_shots();
        self.inputs.push(Input {
            id,
            name,
            source,
            transform: Transform::IDENTITY,
            color: ColorCorrection::NEUTRAL,
            key: Key::None,
            effect: None,
            audio: AudioChannel::UNITY,
            layers: Vec::new(),
            shots,
            backup: None,
            ptz: None,
        });
        if let Err(error) = self.check_mix(id) {
            self.inputs.pop();
            self.next_id = id.0;
            return Err(error);
        }
        Ok(vec![Event::InputAdded { input: id }])
    }

    fn remove_input(&mut self, id: InputId) -> Result<Vec<Event>, ActionError> {
        self.ensure_exists(id)?;
        if let Some(t) = &self.transition
            && (t.from == Some(id) || t.to == id || self.cover_input() == Some(id))
        {
            return Err(ActionError::InputInUse(id));
        }
        if self.is_moving_in_a_mix(id) {
            return Err(ActionError::InputInUse(id));
        }
        let mut events = Vec::new();
        if self.preview == Some(id) {
            self.preview = None;
            events.push(Event::PreviewChanged {
                from: Some(id),
                to: None,
            });
        }
        if self.program == Some(id) {
            self.program = None;
            events.push(Event::ProgramChanged {
                from: Some(id),
                to: None,
            });
        }
        for (index, slot) in self.overlays.iter_mut().enumerate() {
            if *slot == Some(id) {
                *slot = None;
                events.push(Event::OverlayChanged {
                    channel: index + 1,
                    input: None,
                });
            }
        }
        self.inputs.retain(|i| i.id != id);
        self.forget_progress(id);
        self.overlay_moves.retain(|m| m.input != id);
        self.stop_glide(id);
        events.extend(self.clear_stingers_of(id));
        events.extend(self.drop_layers_of(id));
        events.extend(self.clear_mixes_of(id));
        events.extend(self.blank_screens_of(id));
        events.extend(self.end_omt_output(Feed::Input { input: id }, None));
        events.extend(self.clear_views_of(id));
        events.extend(self.end_mixes_without(id));
        events.extend(self.drop_backup(id));
        events.extend(self.stop_input_recording(id));
        events.push(Event::InputRemoved { input: id });
        Ok(events)
    }

    fn set_source(&mut self, id: InputId, source: InputSource) -> Result<Vec<Event>, ActionError> {
        check_source(&source)?;
        self.check_guest(Some(id), &source)?;
        let covers = self.cover_input() == Some(id);
        let is_stinger = self.stingers.iter().flatten().any(|s| s.input == id);
        let input = self.input_mut(id)?;
        if input.source == source {
            return Ok(Vec::new());
        }
        if let InputSource::Guest { key, waiting } = &source
            && input.source.guest_key() == Some(key)
        {
            return self.set_guest_waiting(id, *waiting);
        }
        if covers {
            return Err(ActionError::InputInUse(id));
        }
        if is_stinger && !can_sting(&source) {
            return Err(ActionError::NotAClip(id));
        }
        let old = std::mem::replace(&mut input.source, source);
        if let Err(error) = self.check_mix(id) {
            self.input_mut(id)?.source = old;
            return Err(error);
        }
        self.forget_progress(id);
        let mut events = vec![Event::SourceChanged { input: id }];
        if is_stinger {
            events.extend(self.cue(id));
        }
        Ok(events)
    }

    /// A key opens one input only.
    fn check_guest(&self, id: Option<InputId>, source: &InputSource) -> Result<(), ActionError> {
        let key = source.guest_key();
        let mut others = self.inputs.iter().filter(|input| Some(input.id) != id);
        if key.is_some() && others.any(|input| input.source.guest_key() == key) {
            return Err(ActionError::InvalidGuest);
        }
        Ok(())
    }

    fn forget_progress(&mut self, id: InputId) {
        self.timers.remove(&id);
        self.title_frames.remove(&id);
        self.ticker_frames.remove(&id);
        self.played.remove(&id);
        self.uncued.remove(&id);
        self.guest_messages.remove(&id);
        self.instant.forget(id);
    }

    fn rename_input(&mut self, id: InputId, name: String) -> Result<Vec<Event>, ActionError> {
        let name = valid_name(name)?;
        let input = self.input_mut(id)?;
        if input.name == name {
            return Ok(Vec::new());
        }
        input.name.clone_from(&name);
        Ok(vec![Event::InputRenamed { input: id, name }])
    }

    fn set_audio(&mut self, id: InputId, audio: AudioChannel) -> Result<Vec<Event>, ActionError> {
        if !audio.is_valid() {
            return Err(ActionError::InvalidAudio);
        }
        let input = self.input_mut(id)?;
        if input.audio == audio {
            return Ok(Vec::new());
        }
        input.audio = audio;
        Ok(vec![Event::AudioChanged { input: id, audio }])
    }

    fn set_title(&mut self, id: InputId, title: Title) -> Result<Vec<Event>, ActionError> {
        if !title.is_valid() {
            return Err(ActionError::InvalidTitle);
        }
        let InputSource::Title { title: current } = &mut self.input_mut(id)?.source else {
            return Err(ActionError::NotATitle(id));
        };
        if *current == title {
            return Ok(Vec::new());
        }
        current.clone_from(&title);
        Ok(vec![Event::TitleChanged { input: id, title }])
    }

    pub(crate) fn playback_mut(&mut self, id: InputId) -> Result<&mut Playback, ActionError> {
        let input = self.input_mut(id)?;
        match &mut input.source {
            InputSource::Video { playback, .. }
            | InputSource::ImageSequence { playback, .. }
            | InputSource::Audio { playback, .. }
            | InputSource::Playlist { playback, .. } => Ok(playback),
            _ => Err(ActionError::NotPlayable(id)),
        }
    }

    pub(crate) fn set_playback(
        &mut self,
        id: InputId,
        playback: Playback,
    ) -> Result<Vec<Event>, ActionError> {
        let current = self.playback_mut(id)?;
        if *current == playback {
            return Ok(Vec::new());
        }
        *current = playback;
        self.uncued.insert(id);
        let mut events = vec![Event::PlaybackChanged {
            input: id,
            playback,
        }];
        if playback.playing {
            events.extend(self.start_over(id)?);
        }
        Ok(events)
    }

    pub(crate) fn set_transform(
        &mut self,
        id: InputId,
        transform: Transform,
    ) -> Result<Vec<Event>, ActionError> {
        if !transform.is_valid() {
            return Err(ActionError::InvalidTransform);
        }
        self.stop_glide(id);
        let input = self.input_mut(id)?;
        if input.transform == transform {
            return Ok(Vec::new());
        }
        input.transform = transform;
        Ok(vec![Event::TransformChanged {
            input: id,
            transform,
        }])
    }

    pub(crate) fn set_color(
        &mut self,
        id: InputId,
        color: ColorCorrection,
    ) -> Result<Vec<Event>, ActionError> {
        if !color.is_valid() {
            return Err(ActionError::InvalidColor);
        }
        let input = self.input_mut(id)?;
        if input.color == color {
            return Ok(Vec::new());
        }
        input.color = color;
        Ok(vec![Event::ColorChanged { input: id, color }])
    }

    pub(crate) fn set_key(&mut self, id: InputId, key: Key) -> Result<Vec<Event>, ActionError> {
        if !key.is_valid() {
            return Err(ActionError::InvalidKey);
        }
        let input = self.input_mut(id)?;
        if input.key == key {
            return Ok(Vec::new());
        }
        input.key = key;
        Ok(vec![Event::KeyChanged { input: id, key }])
    }

    fn quick_play(
        &mut self,
        id: InputId,
        kind: TransitionKind,
        duration_ms: u32,
    ) -> Result<Vec<Event>, ActionError> {
        self.ensure_exists(id)?;
        self.ensure_idle()?;
        if self.program != Some(id) {
            self.stinger(kind, id)?;
            self.check_custom(kind)?;
        }
        let mut events = Vec::new();
        if let Ok(&mut playback) = self.playback_mut(id) {
            events.push(Event::Seeked {
                input: id,
                position_ms: 0,
            });
            let playing = Playback {
                playing: true,
                ..playback
            };
            events.extend(self.set_playback(id, playing)?);
        }
        if self.program != Some(id) {
            events.extend(self.set_preview(id)?);
            events.extend(self.start_auto(kind, duration_ms)?);
        }
        Ok(events)
    }

    fn set_preview(&mut self, id: InputId) -> Result<Vec<Event>, ActionError> {
        self.ensure_exists(id)?;
        self.ensure_idle()?;
        if self.preview == Some(id) {
            return Ok(Vec::new());
        }
        let from = self.preview.replace(id);
        Ok(vec![Event::PreviewChanged { from, to: Some(id) }])
    }

    fn set_program(&mut self, id: InputId) -> Result<Vec<Event>, ActionError> {
        self.ensure_exists(id)?;
        self.ensure_idle()?;
        if self.program == Some(id) {
            return Ok(Vec::new());
        }
        let from = self.program.replace(id);
        Ok(vec![Event::ProgramChanged { from, to: Some(id) }])
    }

    fn cut(&mut self) -> Result<Vec<Event>, ActionError> {
        self.ensure_idle()?;
        let to = self.preview.ok_or(ActionError::NothingInPreview)?;
        Ok(self.swap_preview_program(to))
    }

    fn swap_preview_program(&mut self, to: InputId) -> Vec<Event> {
        let old_program = self.program.replace(to);
        self.preview = old_program;
        vec![
            Event::ProgramChanged {
                from: old_program,
                to: Some(to),
            },
            Event::PreviewChanged {
                from: Some(to),
                to: old_program,
            },
        ]
    }

    fn start(
        &mut self,
        kind: TransitionKind,
        control: TransitionControl,
    ) -> Result<Event, ActionError> {
        self.check_custom(kind)?;
        let to = self.preview.ok_or(ActionError::NothingInPreview)?;
        let from = self.program;
        self.transition = Some(ActiveTransition {
            kind,
            from,
            to,
            control,
            cover: None,
        });
        Ok(Event::TransitionStarted { kind, from, to })
    }

    fn start_auto(
        &mut self,
        kind: TransitionKind,
        duration_ms: u32,
    ) -> Result<Vec<Event>, ActionError> {
        self.ensure_idle()?;
        let to = self.preview.ok_or(ActionError::NothingInPreview)?;
        let stinger = self.stinger(kind, to)?;
        let duration_ms = stinger.map_or(duration_ms, |s| s.duration_ms);
        let control = TransitionControl::Auto {
            total_frames: self.format.frame_rate.frames_for_millis(duration_ms),
            elapsed_frames: 0,
        };
        let mut events = vec![self.start(kind, control)?];
        if let Some(stinger) = stinger {
            events.extend(self.play_cued(stinger.input));
            let cut_frame = self.format.frame_rate.frames_for_millis(stinger.cut_ms);
            if let Some(t) = &mut self.transition {
                t.cover = Some(Cover {
                    input: stinger.input,
                    cut_frame,
                });
            }
        }
        Ok(events)
    }

    fn set_transition_buttons(
        &mut self,
        buttons: Vec<TransitionButton>,
    ) -> Result<Vec<Event>, ActionError> {
        if !TransitionButton::all_valid(&buttons) {
            return Err(ActionError::InvalidTransitionButtons);
        }
        if self.transition_buttons == buttons {
            return Ok(Vec::new());
        }
        self.transition_buttons.clone_from(&buttons);
        Ok(vec![Event::TransitionButtonsChanged { buttons }])
    }

    fn set_transition_position(
        &mut self,
        kind: TransitionKind,
        position: f32,
    ) -> Result<Vec<Event>, ActionError> {
        if !position.is_finite() {
            return Err(ActionError::InvalidPosition);
        }
        if matches!(kind, TransitionKind::Stinger(_)) {
            return Err(ActionError::StingerByHand);
        }
        let position = position.clamp(0.0, 1.0);
        let mut events = Vec::new();
        match &mut self.transition {
            Some(ActiveTransition {
                control: TransitionControl::Auto { .. },
                ..
            }) => return Err(ActionError::TransitionInProgress),
            Some(t) if position == 0.0 => {
                let kind = t.kind;
                self.transition = None;
                return Ok(vec![Event::TransitionCancelled { kind }]);
            }
            Some(t) => {
                let control = TransitionControl::Manual { position };
                if t.control == control {
                    return Ok(events);
                }
                t.control = control;
                if position < 1.0 {
                    events.push(Event::TransitionPositionChanged { position });
                }
            }
            None if position == 0.0 => return Ok(events),
            None => events.push(self.start(kind, TransitionControl::Manual { position })?),
        }
        if self
            .transition
            .as_ref()
            .is_some_and(ActiveTransition::is_complete)
        {
            events.extend(self.finish_transition());
        }
        Ok(events)
    }

    fn finish_transition(&mut self) -> Vec<Event> {
        let Some(t) = self.transition.take() else {
            return Vec::new();
        };
        let mut events = vec![Event::TransitionCompleted { kind: t.kind }];
        events.extend(self.swap_preview_program(t.to));
        if let Some(cover) = t.cover {
            events.extend(self.cue(cover.input));
        }
        events
    }
}

fn snapshot(path: PathBuf) -> Result<Vec<Event>, ActionError> {
    if !has_extension(&path, &["png", "jpg", "jpeg"]) {
        return Err(ActionError::InvalidSnapshot);
    }
    Ok(vec![Event::SnapshotRequested { path }])
}

fn check_source(source: &InputSource) -> Result<(), ActionError> {
    match source {
        InputSource::Title { title } if !title.is_valid() => Err(ActionError::InvalidTitle),
        InputSource::Graphic { graphic } if !graphic.is_valid() => Err(ActionError::InvalidGraphic),
        InputSource::Playlist { playlist, .. } if !playlist.is_valid() => {
            Err(ActionError::InvalidPlaylist)
        }
        InputSource::Guest { key, .. } if !InputSource::is_valid_guest_key(key) => {
            Err(ActionError::InvalidGuest)
        }
        InputSource::Replay { angles } if !InstantReplay::are_angles(angles) => {
            Err(ActionError::InvalidReplayAngles)
        }
        InputSource::AudioDevice { channels, .. } if !are_channels(channels) => {
            Err(ActionError::InvalidChannels)
        }
        _ => Ok(()),
    }
}

pub(crate) fn is_film(path: &Path) -> bool {
    has_extension(path, &["mp4", "mov", "mkv"])
}

fn has_extension(path: &Path, known: &[&str]) -> bool {
    path.extension()
        .is_some_and(|found| known.iter().any(|name| found.eq_ignore_ascii_case(name)))
}

pub(crate) fn valid_name(name: String) -> Result<String, ActionError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(ActionError::EmptyName);
    }
    Ok(if trimmed.len() == name.len() {
        name
    } else {
        trimmed.to_owned()
    })
}

fn check_destinations(destinations: &[String]) -> Result<(), ActionError> {
    match destinations.iter().find(|d| !is_stream_url(d)) {
        Some(bad) => Err(ActionError::InvalidDestination(bad.clone())),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Codec, FrameRate, Rgba};

    const NO_EVENTS: Vec<Event> = Vec::new();

    fn color(show: &mut Show, name: &str) -> InputId {
        let events = show
            .apply(Action::AddInput {
                name: name.into(),
                source: InputSource::Color { color: Rgba::BLACK },
            })
            .unwrap();
        match events[..] {
            [Event::InputAdded { input }] => input,
            _ => panic!("unexpected events {events:?}"),
        }
    }

    #[test]
    fn only_real_channels_of_a_sound_device_can_be_picked() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let add = |channels| Action::AddInput {
            name: "Desk".into(),
            source: InputSource::AudioDevice {
                device: "Interface".into(),
                channels,
            },
        };
        for bad in [vec![0], vec![65], vec![3, 3], vec![1, 2, 3]] {
            assert_eq!(show.apply(add(bad)), Err(ActionError::InvalidChannels));
        }
        show.apply(add(vec![7, 8])).unwrap();
        let file = show.to_show_file();
        assert_eq!(Show::from_show_file(&file).unwrap(), show);
        show.inputs[0].source = InputSource::AudioDevice {
            device: String::new(),
            channels: vec![9, 9],
        };
        assert!(matches!(
            Show::from_show_file(&show.to_show_file()),
            Err(crate::ShowFileError::InvalidChannels(InputId(1)))
        ));
    }

    #[test]
    fn a_guest_key_is_long_plain_and_used_once() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let guest = |key: &str| InputSource::Guest {
            key: key.into(),
            waiting: false,
        };
        let add = |key| Action::AddInput {
            name: "Ada".into(),
            source: guest(key),
        };
        let long = "a".repeat(65);
        for bad in ["", "short", "0123456789abcde/", &long] {
            assert_eq!(show.apply(add(bad)), Err(ActionError::InvalidGuest));
        }
        show.apply(add("0123456789abc-_Z")).unwrap();
        assert_eq!(
            show.apply(add("0123456789abc-_Z")),
            Err(ActionError::InvalidGuest)
        );
        let plain = color(&mut show, "Cam 1");
        let set = |input, key| Action::SetSource {
            input,
            source: guest(key),
        };
        assert_eq!(
            show.apply(set(plain, "0123456789abc-_Z")),
            Err(ActionError::InvalidGuest)
        );
        let same = set(InputId(1), "0123456789abc-_Z");
        assert_eq!(show.apply(same), Ok(NO_EVENTS));

        let file = show.to_show_file();
        assert_eq!(Show::from_show_file(&file).unwrap().inputs(), show.inputs());
        assert!(Show::from_show_file(&file.replace("0123456789abc-_Z", "guess")).is_err());
    }

    #[test]
    fn titles_change_once_and_only_on_title_inputs() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let plain = color(&mut show, "Cam 1");
        let add = |title| Action::AddInput {
            name: "Name".into(),
            source: InputSource::Title { title },
        };
        show.apply(add(Title::default())).unwrap();
        let input = InputId(2);
        let title = Title::lower_third("Ada", "Engineer");
        let set = |input, title: &Title| Action::SetTitle {
            input,
            title: title.clone(),
        };
        assert_eq!(
            show.apply(set(input, &title)),
            Ok(vec![Event::TitleChanged {
                input,
                title: title.clone()
            }])
        );
        assert_eq!(show.apply(set(input, &title)), Ok(NO_EVENTS));
        assert_eq!(
            show.apply(set(plain, &title)),
            Err(ActionError::NotATitle(plain))
        );
        let reloaded = Show::from_show_file(&show.to_show_file()).unwrap();
        assert_eq!(reloaded.inputs(), show.inputs());

        let long = Title::lower_third(&"a".repeat(Title::MAX_TEXT + 1), "");
        assert_eq!(
            show.apply(set(input, &long)),
            Err(ActionError::InvalidTitle)
        );
        assert_eq!(show.apply(add(long)), Err(ActionError::InvalidTitle));
    }

    fn show_with_two() -> (Show, InputId, InputId) {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let a = color(&mut show, "Cam 1");
        let b = color(&mut show, "Cam 2");
        show.apply(Action::SetProgram { input: a }).unwrap();
        show.apply(Action::SetPreview { input: b }).unwrap();
        (show, a, b)
    }

    #[test]
    fn transition_buttons_are_saved_and_checked() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let button = |duration_ms| TransitionButton {
            kind: TransitionKind::Wipe,
            duration_ms,
        };
        let buttons = vec![button(300), button(TransitionButton::MAX_DURATION_MS)];
        let set = |buttons: &[TransitionButton]| Action::SetTransitionButtons {
            buttons: buttons.to_vec(),
        };
        assert_eq!(
            show.apply(set(&buttons)).unwrap(),
            [Event::TransitionButtonsChanged {
                buttons: buttons.clone()
            }]
        );
        assert_eq!(show.apply(set(&buttons)).unwrap(), NO_EVENTS);
        for bad in [
            vec![button(TransitionButton::MAX_DURATION_MS + 1)],
            vec![button(300); TransitionButton::MAX_COUNT + 1],
        ] {
            assert_eq!(
                show.apply(set(&bad)),
                Err(ActionError::InvalidTransitionButtons)
            );
        }
        let file = show.to_show_file();
        let reloaded = Show::from_show_file(&file).unwrap();
        assert_eq!(reloaded.transition_buttons(), buttons);
        assert!(Show::from_show_file(&file.replace("60000", "60001")).is_err());
    }

    #[test]
    fn clips_need_a_replay_and_a_free_video_file() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let clip = |path: &str, seconds| Action::SaveClip {
            path: path.into(),
            seconds,
        };
        assert_eq!(show.apply(clip("a.mp4", 5)), Err(ActionError::ReplayOff));
        assert_eq!(
            show.apply(Action::SetReplay { seconds: 301 }),
            Err(ActionError::InvalidReplay)
        );
        let on = Action::SetReplay { seconds: 30 };
        assert_eq!(show.apply(on.clone()).unwrap().len(), 1);
        assert_eq!(show.apply(on).unwrap(), NO_EVENTS);
        assert_eq!(show.apply(clip("a.gif", 5)), Err(ActionError::InvalidClip));
        assert_eq!(show.apply(clip("a.mp4", 0)), Err(ActionError::InvalidClip));
        assert_eq!(
            show.apply(clip("a.MP4", 5)).unwrap(),
            [Event::ClipRequested {
                path: "a.MP4".into(),
                seconds: 5
            }]
        );
        show.apply(Action::StartRecording {
            path: "a.mp4".into(),
            codec: Codec::H264,
        })
        .unwrap();
        assert_eq!(show.apply(clip("a.mp4", 5)), Err(ActionError::FileBusy));
        show.apply(Action::StopRecording).unwrap();
        assert_eq!(show.apply(clip("a.mp4", 5)), Err(ActionError::FileBusy));
    }

    #[test]
    fn overlays_survive_switches_and_reload_and_clear_on_removal() {
        let (mut show, _, _) = show_with_two();
        let logo = color(&mut show, "Logo");
        let assign = |channel| Action::SetOverlay {
            channel,
            input: Some(logo),
        };
        for channel in [0, 1001] {
            assert_eq!(
                show.apply(assign(channel)),
                Err(ActionError::InvalidOverlay)
            );
        }
        show.apply(assign(8)).unwrap();
        assert_eq!(show.apply(assign(8)).unwrap(), NO_EVENTS);
        let mut show = Show::from_show_file(&show.to_show_file()).unwrap();
        show.apply(Action::Cut).unwrap();
        show.apply(fade(500)).unwrap();
        assert_eq!(show.program_composition().layers[2].input, logo);
        assert_eq!(show.preview_composition().layers.len(), 1);
        let events = show.apply(Action::RemoveInput { input: logo }).unwrap();
        assert_eq!(
            events[0],
            Event::OverlayChanged {
                channel: 8,
                input: None
            }
        );
        assert_eq!(show.overlays(), [None; 8]);
    }

    fn fade(ms: u32) -> Action {
        Action::Transition {
            kind: TransitionKind::Fade,
            duration_ms: ms,
        }
    }

    #[test]
    fn rejects_invalid_format() {
        let format = VideoFormat {
            width: 0,
            ..VideoFormat::default()
        };
        assert_eq!(Show::new(format), Err(ActionError::InvalidFormat));
    }

    #[test]
    fn input_ids_are_never_reused() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let a = color(&mut show, "A");
        show.apply(Action::RemoveInput { input: a }).unwrap();
        let b = color(&mut show, "B");
        assert_ne!(a, b);
    }

    #[test]
    fn input_count_has_no_fixed_cap() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        for n in 0..2000 {
            color(&mut show, &format!("Input {n}"));
        }
        assert_eq!(show.inputs().len(), 2000);
    }

    #[test]
    fn names_are_trimmed_and_must_not_be_empty() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let a = color(&mut show, "  Cam 1 ");
        assert_eq!(show.input(a).unwrap().name, "Cam 1");
        let err = show.apply(Action::RenameInput {
            input: a,
            name: "   ".into(),
        });
        assert_eq!(err, Err(ActionError::EmptyName));
    }

    #[test]
    fn cut_swaps_preview_and_program() {
        let (mut show, a, b) = show_with_two();
        let events = show.apply(Action::Cut).unwrap();
        assert_eq!(show.program(), Some(b));
        assert_eq!(show.preview(), Some(a));
        assert_eq!(
            events,
            vec![
                Event::ProgramChanged {
                    from: Some(a),
                    to: Some(b)
                },
                Event::PreviewChanged {
                    from: Some(b),
                    to: Some(a)
                },
            ]
        );
    }

    #[test]
    fn cut_without_preview_fails_and_changes_nothing() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let before = show.clone();
        assert_eq!(show.apply(Action::Cut), Err(ActionError::NothingInPreview));
        assert_eq!(show, before);
    }

    #[test]
    fn auto_fade_completes_after_exact_frame_count() {
        let (mut show, a, b) = show_with_two();
        show.apply(fade(500)).unwrap();
        for _ in 0..29 {
            assert_eq!(show.advance_frame(), NO_EVENTS);
        }
        let events = show.advance_frame();
        assert_eq!(
            events[0],
            Event::TransitionCompleted {
                kind: TransitionKind::Fade
            }
        );
        assert_eq!(show.program(), Some(b));
        assert_eq!(show.preview(), Some(a));
        assert!(show.transition().is_none());
    }

    #[test]
    fn fade_composition_blends_from_and_to() {
        let (mut show, a, b) = show_with_two();
        show.apply(fade(1000)).unwrap();
        for _ in 0..15 {
            show.advance_frame();
        }
        let layers = show.program_composition().layers;
        assert_eq!(layers.len(), 2);
        assert_eq!(layers[0], Layer::new(a));
        assert_eq!(layers[1].input, b);
        assert!((layers[1].opacity - 0.25).abs() < 1e-6);
    }

    #[test]
    fn ntsc_rate_transition_length_uses_exact_rate() {
        let format = VideoFormat {
            frame_rate: FrameRate::FPS_29_97,
            ..VideoFormat::default()
        };
        let mut show = Show::new(format).unwrap();
        let a = color(&mut show, "A");
        show.apply(Action::SetPreview { input: a }).unwrap();
        show.apply(fade(1000)).unwrap();
        let frames = std::iter::repeat_with(|| show.advance_frame())
            .take_while(Vec::is_empty)
            .count();
        assert_eq!(frames + 1, 30);
    }

    #[test]
    fn switching_is_blocked_while_transition_runs() {
        let (mut show, a, _) = show_with_two();
        show.apply(fade(1000)).unwrap();
        assert_eq!(
            show.apply(Action::Cut),
            Err(ActionError::TransitionInProgress)
        );
        assert_eq!(
            show.apply(Action::SetPreview { input: a }),
            Err(ActionError::TransitionInProgress)
        );
        assert_eq!(show.apply(fade(10)), Err(ActionError::TransitionInProgress));
        assert_eq!(
            show.apply(Action::RemoveInput { input: a }),
            Err(ActionError::InputInUse(a))
        );
    }

    #[test]
    fn t_bar_drives_and_completes_transition() {
        let (mut show, a, b) = show_with_two();
        let set = |p| Action::SetTransitionPosition {
            kind: TransitionKind::Fade,
            position: p,
        };
        assert_eq!(show.apply(set(0.0)).unwrap(), NO_EVENTS);
        let started = show.apply(set(0.4)).unwrap();
        assert!(matches!(started[..], [Event::TransitionStarted { .. }]));
        assert_eq!(
            show.advance_frame(),
            NO_EVENTS,
            "manual transitions ignore the clock"
        );
        let done = show.apply(set(1.5)).unwrap();
        assert_eq!(
            done[0],
            Event::TransitionCompleted {
                kind: TransitionKind::Fade
            }
        );
        assert_eq!((show.program(), show.preview()), (Some(b), Some(a)));
    }

    #[test]
    fn returning_to_zero_cancels_once_and_releases_switching() {
        let (mut show, a, b) = show_with_two();
        let set = |position| Action::SetTransitionPosition {
            kind: TransitionKind::Fade,
            position,
        };
        show.apply(set(0.5)).unwrap();
        assert_eq!(
            show.apply(set(0.25)).unwrap(),
            [Event::TransitionPositionChanged { position: 0.25 }]
        );
        assert_eq!(
            show.apply(set(0.0)).unwrap(),
            [Event::TransitionCancelled {
                kind: TransitionKind::Fade
            }]
        );
        assert_eq!(show.apply(set(0.0)).unwrap(), NO_EVENTS);
        assert_eq!((show.program(), show.preview()), (Some(a), Some(b)));
        show.apply(Action::Cut).unwrap();
        assert_eq!(show.program(), Some(b));
    }

    #[test]
    fn t_bar_rejects_nan_and_cannot_take_over_auto() {
        let (mut show, _, _) = show_with_two();
        let set = |p| Action::SetTransitionPosition {
            kind: TransitionKind::Fade,
            position: p,
        };
        assert_eq!(show.apply(set(f32::NAN)), Err(ActionError::InvalidPosition));
        show.apply(fade(1000)).unwrap();
        assert_eq!(show.apply(set(0.5)), Err(ActionError::TransitionInProgress));
    }

    #[test]
    fn a_new_source_keeps_everything_else() {
        let (mut show, a, b) = show_with_two();
        show.apply(Action::SetOverlay {
            channel: 1,
            input: Some(b),
        })
        .unwrap();
        let audio = AudioChannel {
            muted: true,
            ..AudioChannel::UNITY
        };
        show.apply(Action::SetAudio { input: b, audio }).unwrap();
        let set = |source| Action::SetSource { input: b, source };
        let title = InputSource::Title {
            title: Title::countdown(),
        };
        let changed = vec![Event::SourceChanged { input: b }];
        assert_eq!(show.apply(set(title.clone())).unwrap(), changed);
        assert_eq!(show.apply(set(title.clone())).unwrap(), []);
        show.apply(Action::StartTimer { input: b }).unwrap();
        assert!(!show.timers.is_empty());

        let mut bad = Title::countdown();
        bad.items.resize(65, bad.items[0].clone());
        let before = show.clone();
        let bad = set(InputSource::Title { title: bad });
        assert_eq!(show.apply(bad), Err(ActionError::InvalidTitle));
        let input = InputId(9);
        let unknown = Action::SetSource {
            input,
            source: title,
        };
        assert_eq!(show.apply(unknown), Err(ActionError::UnknownInput(input)));
        assert_eq!(show, before);

        let camera = InputSource::Camera {
            device: String::new(),
        };
        assert_eq!(show.apply(set(camera.clone())).unwrap(), changed);
        assert!(show.timers.is_empty());
        let input = show.input(b).unwrap();
        assert_eq!((&input.source, input.audio), (&camera, audio));
        assert_eq!(show.overlays()[0], Some(b));
        assert!(show.input(a).is_some());
    }

    #[test]
    fn removing_live_input_clears_program() {
        let (mut show, a, _) = show_with_two();
        let events = show.apply(Action::RemoveInput { input: a }).unwrap();
        assert_eq!(show.program(), None);
        assert_eq!(
            events,
            vec![
                Event::ProgramChanged {
                    from: Some(a),
                    to: None
                },
                Event::InputRemoved { input: a },
            ]
        );
    }

    #[test]
    fn unknown_inputs_are_rejected() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let ghost = InputId(42);
        assert_eq!(
            show.apply(Action::SetProgram { input: ghost }),
            Err(ActionError::UnknownInput(ghost))
        );
    }

    #[test]
    fn transforms_apply_to_compositions_and_are_validated() {
        let (mut show, a, b) = show_with_two();
        let pip = Transform {
            x: 0.3,
            y: -0.3,
            scale: 0.25,
            ..Transform::IDENTITY
        };
        let events = show
            .apply(Action::SetTransform {
                input: b,
                transform: pip,
            })
            .unwrap();
        assert_eq!(
            events,
            vec![Event::TransformChanged {
                input: b,
                transform: pip
            }]
        );
        assert_eq!(show.preview_composition().layers[0].transform, pip);
        assert_eq!(
            show.program_composition().layers[0].transform,
            Transform::IDENTITY
        );
        let bad = Transform {
            scale: -1.0,
            ..Transform::IDENTITY
        };
        assert_eq!(
            show.apply(Action::SetTransform {
                input: a,
                transform: bad
            }),
            Err(ActionError::InvalidTransform)
        );
    }

    #[test]
    fn actions_round_trip_through_json() {
        let action = fade(750);
        let json = serde_json::to_string(&action).unwrap();
        assert_eq!(
            json,
            r#"{"action":"transition","kind":"fade","duration_ms":750}"#
        );
        assert_eq!(serde_json::from_str::<Action>(&json).unwrap(), action);
    }

    #[test]
    fn mute_and_solo_decide_who_is_heard() {
        let (mut show, a, b) = show_with_two();
        let set =
            |show: &mut Show, input, audio| show.apply(Action::SetAudio { input, audio }).unwrap();
        let quiet = AudioChannel {
            gain_db: -6.0,
            ..AudioChannel::UNITY
        };
        assert_eq!(
            set(&mut show, a, quiet),
            vec![Event::AudioChanged {
                input: a,
                audio: quiet
            }]
        );
        assert_eq!(set(&mut show, a, quiet), vec![]);
        let gains = show.audio_gains();
        assert!((gains[0].1 - 0.501).abs() < 1e-3 && (gains[1].1 - 1.0).abs() < 1e-6);

        let solo = AudioChannel {
            solo: true,
            ..quiet
        };
        set(&mut show, a, solo);
        assert_eq!(show.audio_gains()[1], (b, 0.0));

        let muted_solo = AudioChannel {
            muted: true,
            ..solo
        };
        set(&mut show, a, muted_solo);
        assert_eq!(show.audio_gains(), vec![(a, 0.0), (b, 0.0)]);
    }

    #[test]
    fn audio_follows_video_through_cuts_fades_and_overlays() {
        let (mut show, a, b) = show_with_two();
        let audio = AudioChannel {
            follow_video: true,
            ..AudioChannel::UNITY
        };
        for input in [a, b] {
            show.apply(Action::SetAudio { input, audio }).unwrap();
        }
        assert_eq!(show.audio_gains(), vec![(a, 1.0), (b, 0.0)]);
        show.apply(Action::SetTransitionPosition {
            kind: TransitionKind::Fade,
            position: 0.25,
        })
        .unwrap();
        assert_eq!(show.audio_gains(), vec![(a, 0.75), (b, 0.25)]);
        show.apply(Action::SetTransitionPosition {
            kind: TransitionKind::Fade,
            position: 1.0,
        })
        .unwrap();
        assert_eq!(show.audio_gains(), vec![(a, 0.0), (b, 1.0)]);
        show.apply(Action::SetOverlay {
            channel: 1,
            input: Some(a),
        })
        .unwrap();
        assert_eq!(show.audio_gains(), vec![(a, 1.0), (b, 1.0)]);
    }

    #[test]
    fn quick_play_restarts_a_clip_and_takes_it_to_program() {
        let (mut show, a, b) = show_with_two();
        show.apply(Action::AddInput {
            name: "Clip".into(),
            source: InputSource::Video {
                path: "clip.mp4".into(),
                playback: Playback {
                    playing: false,
                    looping: true,
                },
            },
        })
        .unwrap();
        let clip = InputId(3);
        let go = |input| Action::QuickPlay {
            input,
            kind: TransitionKind::Fade,
            duration_ms: 0,
        };
        let playback = Playback {
            playing: true,
            looping: true,
        };
        let restart = Event::Seeked {
            input: clip,
            position_ms: 0,
        };
        assert_eq!(
            show.apply(go(clip)).unwrap(),
            vec![
                restart.clone(),
                Event::PlaybackChanged {
                    input: clip,
                    playback
                },
                Event::PreviewChanged {
                    from: Some(b),
                    to: Some(clip)
                },
                Event::TransitionStarted {
                    kind: TransitionKind::Fade,
                    from: Some(a),
                    to: clip
                },
            ]
        );
        assert_eq!(show.apply(go(b)), Err(ActionError::TransitionInProgress));
        show.advance_frame();
        assert_eq!((show.program(), show.preview()), (Some(clip), Some(a)));
        assert_eq!(show.apply(go(clip)).unwrap(), vec![restart]);
        show.apply(go(b)).unwrap();
        assert_eq!(
            show.apply(go(InputId(9))),
            Err(ActionError::UnknownInput(InputId(9)))
        );
    }

    #[test]
    fn looks_change_once_and_reject_bad_values() {
        let (mut show, a, _) = show_with_two();
        let color = ColorCorrection {
            contrast: 1.5,
            ..ColorCorrection::NEUTRAL
        };
        let key = Key::GREEN_SCREEN;
        assert_eq!(
            show.apply(Action::SetColor { input: a, color }).unwrap(),
            vec![Event::ColorChanged { input: a, color }]
        );
        assert_eq!(
            show.apply(Action::SetKey { input: a, key }).unwrap(),
            vec![Event::KeyChanged { input: a, key }]
        );
        assert_eq!(
            show.apply(Action::SetKey { input: a, key }).unwrap(),
            NO_EVENTS
        );
        let color = ColorCorrection {
            contrast: -1.0,
            ..color
        };
        assert_eq!(
            show.apply(Action::SetColor { input: a, color }),
            Err(ActionError::InvalidColor)
        );
        let key = Key::Luma {
            low: 1.0,
            high: 0.0,
            smoothness: 0.0,
        };
        assert_eq!(
            show.apply(Action::SetKey { input: a, key }),
            Err(ActionError::InvalidKey)
        );
    }

    #[test]
    fn audio_files_play_like_video() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        show.apply(Action::AddInput {
            name: "Music".into(),
            source: InputSource::Audio {
                path: "bed.mp3".into(),
                playback: Playback::default(),
            },
        })
        .unwrap();
        let playing = Playback {
            playing: true,
            looping: false,
        };
        assert_eq!(
            show.apply(Action::SetPlayback {
                input: InputId(1),
                playback: playing
            })
            .unwrap(),
            vec![Event::PlaybackChanged {
                input: InputId(1),
                playback: playing
            }]
        );
    }

    #[test]
    fn recording_starts_and_stops_once() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let path = std::path::PathBuf::from("show.mp4");
        assert_eq!(
            show.apply(Action::StartRecording {
                path: path.clone(),
                codec: Codec::ProRes
            })
            .unwrap(),
            vec![Event::RecordingStarted {
                recording_id: 1,
                path: path.clone(),
                codec: Codec::ProRes
            }]
        );
        assert_eq!(show.outputs().recording, Some(path.clone()));
        assert_eq!(
            show.apply(Action::StartRecording {
                path,
                codec: Codec::H264
            }),
            Err(ActionError::AlreadyRecording)
        );
        assert_eq!(
            show.apply(Action::StopRecording).unwrap(),
            vec![Event::RecordingStopped {
                recording_id: 1,
                error: None
            }]
        );
        assert_eq!(
            show.apply(Action::StopRecording),
            Err(ActionError::NotRecording)
        );
    }

    #[test]
    fn a_snapshot_needs_an_image_extension() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let before = show.clone();
        for name in ["a.png", "a.JPG", "a.jpeg"] {
            let path = std::path::PathBuf::from(name);
            assert_eq!(
                show.apply(Action::Snapshot { path: path.clone() }),
                Ok(vec![Event::SnapshotRequested { path }])
            );
        }
        for name in ["a", "a.gif", ".png"] {
            assert_eq!(
                show.apply(Action::Snapshot { path: name.into() }),
                Err(ActionError::InvalidSnapshot)
            );
        }
        assert_eq!(show, before);
    }

    #[test]
    fn late_failure_belongs_to_the_original_recording() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let start = |path: &str| Action::StartRecording {
            path: path.into(),
            codec: Codec::H264,
        };
        show.apply(start("a.mp4")).unwrap();
        show.apply(Action::StopRecording).unwrap();
        assert_eq!(show.apply(start("a.mp4")), Err(ActionError::FileBusy));
        show.apply(start("b.mp4")).unwrap();
        assert!(show.finish_recording(1, Some("disk full".into())).is_some());
        assert!(show.finish_recording(1, None).is_none());
        assert_eq!(show.outputs().recording, Some("b.mp4".into()));
        assert_eq!(
            show.outputs()
                .last_recording
                .as_ref()
                .unwrap()
                .error
                .as_deref(),
            Some("disk full")
        );
    }

    #[test]
    fn destinations_can_be_given_before_the_stream() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let set = |url: &str| Action::SetDestinations {
            destinations: vec![url.into()],
        };
        assert_eq!(
            show.apply(set("ftp://b")),
            Err(ActionError::InvalidDestination("ftp://b".into()))
        );
        assert!(!show.outputs().has_destinations());
        assert_eq!(
            show.apply(set("rtmp://a/live/key")).unwrap(),
            [Event::DestinationsSet { destinations: 1 }]
        );
        assert!(show.outputs().has_destinations());
        assert!(!show.to_show_file().contains("rtmp"));
        let start = Action::StartStreaming {
            destinations: Vec::new(),
        };
        show.apply(start).unwrap();
        assert_eq!(show.outputs().streaming, ["rtmp://a/live/key"]);
    }

    #[test]
    fn streaming_needs_valid_destinations() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        assert_eq!(
            show.apply(Action::StartStreaming {
                destinations: Vec::new()
            }),
            Err(ActionError::InvalidDestination(String::new()))
        );
        assert_eq!(
            show.apply(Action::StartStreaming {
                destinations: vec!["rtmp://a/live".into(), "ftp://b".into()]
            }),
            Err(ActionError::InvalidDestination("ftp://b".into()))
        );
        assert_eq!(show.outputs().streaming, Vec::<String>::new());

        let destinations = vec!["rtmp://a/live/key".into(), "RTMPS://b/app".into()];
        assert_eq!(
            show.apply(Action::StartStreaming {
                destinations: destinations.clone()
            })
            .unwrap(),
            vec![Event::StreamingStarted { destinations: 2 }]
        );
        assert_eq!(show.outputs().streaming, destinations);
        assert_eq!(
            show.apply(Action::StartStreaming { destinations }),
            Err(ActionError::AlreadyStreaming)
        );
        assert_eq!(
            show.apply(Action::StopStreaming).unwrap(),
            vec![Event::StreamingStopped { error: None }]
        );
        assert_eq!(
            show.apply(Action::StopStreaming),
            Err(ActionError::NotStreaming)
        );
    }

    #[test]
    fn video_playback_and_seek() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        show.apply(Action::AddInput {
            name: "Clip".into(),
            source: InputSource::Video {
                path: "clip.mp4".into(),
                playback: Playback::default(),
            },
        })
        .unwrap();
        let clip = InputId(1);
        let playing = Playback {
            playing: true,
            looping: true,
        };
        let set = Action::SetPlayback {
            input: clip,
            playback: playing,
        };
        assert_eq!(
            show.apply(set.clone()).unwrap(),
            vec![Event::PlaybackChanged {
                input: clip,
                playback: playing
            }]
        );
        assert_eq!(show.apply(set).unwrap(), Vec::new());
        assert_eq!(
            show.apply(Action::Seek {
                input: clip,
                position_ms: 1500
            })
            .unwrap(),
            vec![Event::Seeked {
                input: clip,
                position_ms: 1500
            }]
        );

        let still = color(&mut show, "Still");
        let before = show.clone();
        assert_eq!(
            show.apply(Action::Seek {
                input: still,
                position_ms: 0
            }),
            Err(ActionError::NotPlayable(still))
        );
        assert_eq!(show, before);
    }

    #[test]
    fn audio_is_validated() {
        let (mut show, a, _) = show_with_two();
        let loud = AudioChannel {
            gain_db: 20.0,
            ..AudioChannel::UNITY
        };
        assert_eq!(
            show.apply(Action::SetAudio {
                input: a,
                audio: loud
            }),
            Err(ActionError::InvalidAudio)
        );
        assert_eq!(
            show.apply(Action::SetAudio {
                input: InputId(99),
                audio: AudioChannel::UNITY
            }),
            Err(ActionError::UnknownInput(InputId(99)))
        );
    }
}
