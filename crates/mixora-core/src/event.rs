use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{
    AudioBus, AudioChannel, AudioOutput, BusSet, BusSettings, Codec, ColorCorrection, Feed,
    Graphic, InputId, InputLayer, Key, Multiview, OverlayEffect, Playback, Playlist, PtzCamera,
    PtzCommand, ReplayCamera, ReplayEvent, ReplayPlayer, ReplayPosition, ScreenSource, Sender,
    Shot, Stinger, Tallies, Title, Transform, TransitionButton, TransitionKind, Variable,
};

/// A state change that happened. Automation and controllers subscribe to events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    InputAdded {
        input: InputId,
    },
    InputRetryRequested {
        input: InputId,
    },
    /// Sent once per outage, however often the source is retried.
    InputFailed {
        input: InputId,
        error: String,
    },
    /// A failed input delivers again.
    InputRecovered {
        input: InputId,
    },
    BackupChanged {
        input: InputId,
        backup: Option<InputId>,
    },
    /// An input failed on air, and its backup is on air instead.
    BackupTookOver {
        input: InputId,
        backup: InputId,
    },
    PtzChanged {
        input: InputId,
        camera: Option<PtzCamera>,
    },
    PtzRequested {
        input: InputId,
        command: PtzCommand,
    },
    /// A command did not reach the camera, or the camera refused it.
    PtzFailed {
        input: InputId,
        error: String,
    },
    InputRemoved {
        input: InputId,
    },
    SourceChanged {
        input: InputId,
    },
    InputRenamed {
        input: InputId,
        name: String,
    },
    TransformChanged {
        input: InputId,
        transform: Transform,
    },
    /// The input started to glide; `TransformChanged` follows when it is there.
    InputMoving {
        input: InputId,
        transform: Transform,
        duration_ms: u32,
    },
    ShotsChanged {
        input: InputId,
        shots: Vec<Shot>,
    },
    ColorChanged {
        input: InputId,
        color: ColorCorrection,
    },
    KeyChanged {
        input: InputId,
        key: Key,
    },
    EffectChanged {
        input: InputId,
        name: Option<String>,
    },
    EffectAmountChanged {
        input: InputId,
        amount: f32,
    },
    /// Its shader does not work, so the input is shown without it.
    EffectFailed {
        input: InputId,
        error: String,
    },
    LayersChanged {
        input: InputId,
        layers: Vec<InputLayer>,
    },
    AudioChanged {
        input: InputId,
        audio: AudioChannel,
    },
    TitleChanged {
        input: InputId,
        title: Title,
    },
    GraphicChanged {
        input: InputId,
        graphic: Graphic,
    },
    GraphicStepped {
        input: InputId,
    },
    TimerStarted {
        input: InputId,
    },
    TimerStopped {
        input: InputId,
    },
    TimerReset {
        input: InputId,
    },
    /// A running timer shows a new number of seconds.
    TimerTicked {
        input: InputId,
        seconds: u64,
    },
    TimerEnded {
        input: InputId,
    },
    /// A new minute of the local time began, such as `19:30` on `2026-12-31`, a `thursday`.
    MinuteStarted {
        time: String,
        date: String,
        weekday: String,
    },
    PlaybackChanged {
        input: InputId,
        playback: Playback,
    },
    Seeked {
        input: InputId,
        position_ms: u64,
    },
    PlaylistChanged {
        input: InputId,
        playlist: Playlist,
    },
    /// Another file of a playlist started, counted from one.
    PlaylistItemChanged {
        input: InputId,
        item: usize,
    },
    /// A PDF shows another page, or its number of pages is now known.
    PageChanged {
        input: InputId,
        page: usize,
        pages: usize,
    },
    /// The last file of a playlist that does not loop ended.
    PlaylistEnded {
        input: InputId,
    },
    OverlayChanged {
        channel: usize,
        input: Option<InputId>,
    },
    OverlayEffectChanged {
        channel: usize,
        effect: OverlayEffect,
    },
    /// The effect that brought an input onto a channel ended.
    OverlayEntered {
        channel: usize,
        input: InputId,
    },
    /// The effect that took an input off a channel ended.
    OverlayLeft {
        channel: usize,
        input: InputId,
    },
    PreviewChanged {
        from: Option<InputId>,
        to: Option<InputId>,
    },
    ProgramChanged {
        from: Option<InputId>,
        to: Option<InputId>,
    },
    TransitionStarted {
        kind: TransitionKind,
        from: Option<InputId>,
        to: InputId,
    },
    TransitionPositionChanged {
        position: f32,
    },
    TransitionCancelled {
        kind: TransitionKind,
    },
    TransitionCompleted {
        kind: TransitionKind,
    },
    MixPreviewChanged {
        mix: InputId,
        from: Option<InputId>,
        to: Option<InputId>,
    },
    MixProgramChanged {
        mix: InputId,
        from: Option<InputId>,
        to: Option<InputId>,
    },
    MixTransitionStarted {
        mix: InputId,
        kind: TransitionKind,
        from: Option<InputId>,
        to: InputId,
    },
    MixTransitionPositionChanged {
        mix: InputId,
        position: f32,
    },
    MixTransitionCancelled {
        mix: InputId,
        kind: TransitionKind,
    },
    MixTransitionCompleted {
        mix: InputId,
        kind: TransitionKind,
    },
    TransitionButtonsChanged {
        buttons: Vec<TransitionButton>,
    },
    StingerChanged {
        slot: usize,
        stinger: Option<Stinger>,
    },
    CustomTransitionChanged {
        slot: usize,
        name: Option<String>,
    },
    /// Its shader does not work, so it is shown as a fade.
    CustomTransitionFailed {
        slot: usize,
        error: String,
    },
    SceneSaved {
        name: String,
    },
    SceneRecalled {
        name: String,
    },
    SceneRemoved {
        name: String,
    },
    ScriptSaved {
        name: String,
    },
    ScriptRemoved {
        name: String,
    },
    ScriptStarted {
        name: String,
        /// Tells this run from earlier ones.
        run: u64,
    },
    /// `error` says why, when it failed rather than being stopped or coming to its end.
    ScriptStopped {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    ScriptLogged {
        name: String,
        text: String,
    },
    TriggerSaved {
        name: String,
    },
    TriggerRemoved {
        name: String,
    },
    TriggerRan {
        name: String,
    },
    TriggerCancelled {
        name: String,
    },
    /// Its wait is over, but a condition does not hold.
    TriggerSkipped {
        name: String,
    },
    GuestWaitingChanged {
        input: InputId,
        waiting: bool,
    },
    GuestMessage {
        input: InputId,
        from: Sender,
        text: String,
    },
    VariableChanged {
        name: String,
        from: Option<Variable>,
        to: Option<Variable>,
    },
    RundownChanged {
        items: usize,
    },
    /// Items are counted from one.
    RundownItemStarted {
        item: usize,
        name: String,
    },
    /// The running item has been going for a new number of seconds.
    RundownTicked {
        item: usize,
        seconds: u64,
    },
    /// The last item is over, or the rundown was stopped.
    RundownEnded,
    MacroStarted {
        name: String,
    },
    /// Followed by `TriggerSaved` unless nothing was recorded.
    MacroStopped {
        name: String,
    },
    /// One action of a trigger failed; its other actions still run.
    TriggerFailed {
        name: String,
        error: String,
    },
    DataSourceSaved {
        name: String,
    },
    DataSourceRemoved {
        name: String,
    },
    DataReloadRequested {
        name: String,
    },
    /// Something else was read from a data source.
    DataChanged {
        name: String,
        rows: usize,
    },
    /// A data source is on another row, counted from one.
    DataRowChanged {
        name: String,
        row: usize,
    },
    /// Sent once per outage. The last good rows stay.
    DataFailed {
        name: String,
        error: String,
    },
    DataRecovered {
        name: String,
    },
    BusChanged {
        bus: AudioBus,
        settings: BusSettings,
    },
    LoudnessReset {
        bus: AudioBus,
    },
    OutputBusChanged {
        output: AudioOutput,
        bus: BusSet,
    },
    /// The sound device of a bus cannot be used; the bus itself carries on.
    BusFailed {
        bus: AudioBus,
        error: String,
    },
    BusRecovered {
        bus: AudioBus,
    },
    ScreenChanged {
        screen: usize,
        source: ScreenSource,
        display: Option<usize>,
    },
    /// `error` says why, when the output failed rather than being turned off.
    OmtOutputChanged {
        feed: Feed,
        on: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    MultiviewChanged {
        multiview: Multiview,
    },
    /// Other inputs are on air or up next than a frame ago.
    TallyChanged {
        #[serde(flatten)]
        tallies: Tallies,
    },
    RecordingFinalized {
        result: crate::RecordingResult,
    },
    RecordingStarted {
        #[serde(default)]
        recording_id: u64,
        path: PathBuf,
        #[serde(default)]
        codec: Codec,
    },
    /// `error` says why, when the recording failed rather than being stopped.
    RecordingStopped {
        #[serde(default)]
        recording_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    InputRecordingStarted {
        input: InputId,
        recording_id: u64,
        path: PathBuf,
        #[serde(default)]
        codec: Codec,
    },
    /// `error` says why, when the recording failed rather than being stopped.
    InputRecordingStopped {
        input: InputId,
        recording_id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Followed by `SnapshotSaved` or `SnapshotFailed` once the file is written.
    SnapshotRequested {
        path: PathBuf,
    },
    SnapshotSaved {
        path: PathBuf,
    },
    SnapshotFailed {
        path: PathBuf,
        error: String,
    },
    /// How often a file was replaced by another one.
    FilesRelinked {
        files: usize,
    },
    /// Followed by `FilesSearched`.
    FilesRequested {
        folder: Option<PathBuf>,
    },
    /// `missing` lists the media that still cannot be found.
    FilesSearched {
        found: usize,
        missing: Vec<PathBuf>,
        #[serde(default)]
        error: Option<String>,
    },
    /// Followed by `BundleSaved` or `BundleFailed` once everything is copied.
    BundleRequested {
        folder: PathBuf,
    },
    /// `missing` lists the media that could not be included.
    BundleSaved {
        folder: PathBuf,
        missing: Vec<PathBuf>,
    },
    BundleFailed {
        folder: PathBuf,
        error: String,
    },
    /// Followed by `TitleSaved` or `TitleFileFailed`.
    TitleSaveRequested {
        input: InputId,
        path: PathBuf,
    },
    /// `missing` lists the pictures that could not be included.
    TitleSaved {
        input: InputId,
        path: PathBuf,
        missing: Vec<PathBuf>,
    },
    /// Followed by `TitleOpened` or `TitleFileFailed`.
    TitleOpenRequested {
        path: PathBuf,
    },
    TitleOpened {
        input: InputId,
        path: PathBuf,
    },
    TitleFileFailed {
        path: PathBuf,
        error: String,
    },
    /// `error` says why, when the replay failed rather than being turned off.
    ReplayChanged {
        seconds: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Followed by `ClipSaved` or `ClipFailed` once the file is written.
    ClipRequested {
        path: PathBuf,
        seconds: u32,
    },
    ClipSaved {
        path: PathBuf,
    },
    ClipFailed {
        path: PathBuf,
        error: String,
    },
    InstantReplayStarted {
        folder: PathBuf,
        cameras: Vec<ReplayCamera>,
    },
    /// `error` says why, when the recording failed rather than being stopped.
    InstantReplayStopped {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// One camera, counted from one, is no longer recorded; the others go on.
    ReplayCameraFailed {
        camera: usize,
        error: String,
    },
    ReplayMarked {
        position_ms: u64,
    },
    /// A moment was added or changed.
    ReplayEventSaved {
        #[serde(rename = "moment")]
        event: ReplayEvent,
    },
    ReplayEventMoved {
        id: u32,
        place: usize,
    },
    ReplayEventRemoved {
        id: u32,
    },
    ReplayPlayerChanged {
        input: InputId,
        player: ReplayPlayer,
    },
    /// Sent four times a second while the replay records or plays.
    ReplayTicked {
        length_ms: u64,
        positions: Vec<ReplayPosition>,
    },
    /// The last moment, or the recording, has played to its end.
    ReplayEnded {
        input: InputId,
    },
    /// Followed by `ReplayExported` or `ReplayExportStopped`.
    ReplayExportStarted {
        path: PathBuf,
        moments: Vec<u32>,
        /// The cameras of moments without one of their own.
        angles: Vec<usize>,
    },
    ReplayExportProgressed {
        percent: u8,
    },
    ReplayExported {
        path: PathBuf,
    },
    /// `error` says why, when the export failed rather than being stopped.
    ReplayExportStopped {
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Only the count: destination URLs hold stream keys.
    DestinationChanged {
        destination: usize,
        status: crate::DestinationStatus,
    },
    DestinationsSet {
        destinations: usize,
    },
    StreamingStarted {
        destinations: usize,
    },
    /// `error` says why, when the stream failed rather than being stopped.
    StreamingStopped {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// One destination, by its place in the list, failed; the others stream on.
    StreamDestinationLost {
        destination: usize,
        error: String,
    },
}
