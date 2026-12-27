use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{
    AudioBus, AudioChannel, AudioOutput, BusSet, BusSettings, Codec, ColorCorrection, CustomEffect,
    CustomTransition, DataSource, Feed, Graphic, InputId, InputLayer, InputSource, Key, Multiview,
    OverlayEffect, Playback, PtzCamera, PtzCommand, ReplayCamera, ReplayEvent, RundownItem,
    ScreenSource, Script, Sender, Stinger, Template, Title, Transform, TransitionButton,
    TransitionKind, Trigger, Variable,
};

/// A request to change the show. Every UI control, shortcut, API call,
/// trigger and script produces actions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    /// Fills an empty show.
    UseTemplate {
        template: Template,
    },
    AddInput {
        name: String,
        source: InputSource,
    },
    RetryInput {
        input: InputId,
    },
    /// Names the input that takes over on air when this one fails.
    SetBackup {
        input: InputId,
        backup: Option<InputId>,
    },
    /// Says how to reach the camera behind an input, to turn it from here.
    SetPtz {
        input: InputId,
        camera: Option<PtzCamera>,
    },
    /// Turns, zooms or focuses the camera, or uses its presets.
    Ptz {
        input: InputId,
        command: PtzCommand,
    },
    RemoveInput {
        input: InputId,
    },
    /// Shows something else on an input, which keeps its name, place, look and sound settings.
    SetSource {
        input: InputId,
        source: InputSource,
    },
    RenameInput {
        input: InputId,
        name: String,
    },
    /// Places the input on the output: position, size, rotation and crop.
    SetTransform {
        input: InputId,
        transform: Transform,
    },
    /// Glides the input from where it is to another placement.
    MoveInput {
        input: InputId,
        transform: Transform,
        duration_ms: u32,
    },
    /// Saves the input's placement under a name, replacing a shot with that name.
    SaveShot {
        input: InputId,
        name: String,
    },
    /// Glides the input to a saved shot. Zero milliseconds is a cut.
    RecallShot {
        input: InputId,
        name: String,
        #[serde(default)]
        duration_ms: u32,
    },
    RemoveShot {
        input: InputId,
        name: String,
    },
    /// Adds an input that shows a saved shot of this one, to cut between shots of one camera.
    AddShotInput {
        input: InputId,
        shot: String,
        name: String,
    },
    /// Adjusts the input's brightness, contrast, saturation, gamma and white balance.
    SetColor {
        input: InputId,
        color: ColorCorrection,
    },
    /// Makes a colour or brightness range of the input transparent.
    SetKey {
        input: InputId,
        key: Key,
    },
    /// Changes the input's picture with a shader, or takes the effect away.
    SetEffect {
        input: InputId,
        effect: Option<CustomEffect>,
    },
    /// How much of its effect the input has, from 0 to 1.
    SetEffectAmount {
        input: InputId,
        amount: f32,
    },
    /// Replaces the inputs drawn on top of this input's picture, bottom to top.
    SetLayers {
        input: InputId,
        layers: Vec<InputLayer>,
    },
    /// Sets the input's fader, mute, solo, delay and whether it follows video.
    SetAudio {
        input: InputId,
        audio: AudioChannel,
    },
    /// Replaces the text and boxes of a title input.
    SetTitle {
        input: InputId,
        title: Title,
    },
    /// Replaces the page, the data or the leaving time of a graphic input.
    SetGraphic {
        input: InputId,
        graphic: Graphic,
    },
    /// Calls the `next` function of a graphic's page.
    NextGraphicStep {
        input: InputId,
    },
    /// Starts or continues the timer of a title input.
    StartTimer {
        input: InputId,
    },
    /// Holds the timer where it is.
    StopTimer {
        input: InputId,
    },
    /// Stops the timer and puts it back to its start.
    ResetTimer {
        input: InputId,
    },
    /// Plays, pauses or sets looping on a video input.
    SetPlayback {
        input: InputId,
        playback: Playback,
    },
    /// Jumps a video input to a position from its start.
    Seek {
        input: InputId,
        position_ms: u64,
    },
    /// Replaces the files of a playlist. The file that is playing goes on if it is still there.
    SetPlaylist {
        input: InputId,
        files: Vec<PathBuf>,
        #[serde(default)]
        shuffle: bool,
        /// How long a picture stays.
        #[serde(default = "crate::playlist::still_ms")]
        still_ms: u32,
    },
    /// Starts a file of a playlist or shows a page of a PDF, counted from one.
    SetItem {
        input: InputId,
        item: usize,
    },
    /// Goes to the next file of a playlist, or a shuffled one, or the next page of a PDF.
    NextItem {
        input: InputId,
    },
    /// Goes back to the file that played before, or a page of a PDF.
    PreviousItem {
        input: InputId,
    },
    /// One-based program overlay channel. None takes it off air.
    SetOverlay {
        channel: usize,
        input: Option<InputId>,
    },
    /// How inputs come onto and go off a one-based overlay channel.
    SetOverlayEffect {
        channel: usize,
        effect: OverlayEffect,
    },
    SetPreview {
        input: InputId,
    },
    /// Puts an input straight on program, keeping preview unchanged.
    SetProgram {
        input: InputId,
    },
    /// Swaps preview and program instantly.
    Cut,
    /// Starts an automatic transition from program to preview.
    Transition {
        kind: TransitionKind,
        duration_ms: u32,
    },
    /// Replaces the row of saved transition buttons.
    SetTransitionButtons {
        buttons: Vec<TransitionButton>,
    },
    /// Fills one of the 8 stinger slots, or empties it.
    SetStinger {
        slot: usize,
        stinger: Option<Stinger>,
    },
    /// Fills one of the 8 slots for custom transitions, or empties it.
    SetCustomTransition {
        slot: usize,
        transition: Option<CustomTransition>,
    },
    /// Plays an input from its start while taking it to program.
    QuickPlay {
        input: InputId,
        kind: TransitionKind,
        duration_ms: u32,
    },
    /// Moves the T-bar. Reaching 1.0 completes the transition.
    SetTransitionPosition {
        kind: TransitionKind,
        position: f32,
    },
    /// Puts an input in the preview of a mix.
    SetMixPreview {
        mix: InputId,
        input: InputId,
    },
    /// Shows an input in a mix at once.
    SetMixProgram {
        mix: InputId,
        input: InputId,
    },
    /// Swaps preview and program of a mix instantly.
    CutMix {
        mix: InputId,
    },
    /// Starts an automatic transition inside a mix.
    MixTransition {
        mix: InputId,
        kind: TransitionKind,
        duration_ms: u32,
    },
    /// Moves the T-bar of a mix. Reaching 1.0 completes the transition.
    SetMixPosition {
        mix: InputId,
        kind: TransitionKind,
        position: f32,
    },
    /// Saves what is on air and in preview under a name, replacing a scene with that name.
    SaveScene {
        name: String,
        /// Overlay channels that recalling the scene must not touch.
        #[serde(default)]
        keep_overlays: Vec<usize>,
    },
    /// Puts a saved scene on air at once.
    RecallScene {
        name: String,
    },
    RemoveScene {
        name: String,
    },
    /// Saves a trigger, replacing the one with the same name.
    SetTrigger {
        trigger: Trigger,
    },
    RemoveTrigger {
        name: String,
    },
    /// Runs a trigger now, after its delay.
    RunTrigger {
        name: String,
    },
    /// Stops every trigger that is waiting to run.
    CancelTriggers,
    /// Replaces the order of the show.
    SetRundown {
        items: Vec<RundownItem>,
    },
    /// Starts an item of the rundown, counted from one.
    StartRundownItem {
        item: usize,
    },
    /// Starts the next item of the rundown, or the first one.
    NextRundownItem,
    StopRundown,
    /// Keeps a value for the conditions of triggers.
    SetVariable {
        name: String,
        value: Variable,
    },
    /// Adds a script, or replaces the one with its name. A run goes on with the old code.
    SetScript {
        script: Script,
    },
    /// Stops it too.
    RemoveScript {
        name: String,
    },
    RunScript {
        name: String,
    },
    StopScript {
        name: String,
    },
    /// Lets a guest in from the waiting room, or sends them back to it.
    SetGuestWaiting {
        input: InputId,
        waiting: bool,
    },
    /// Writes to a guest, or to the producer when it is `from` the guest.
    SendGuestMessage {
        input: InputId,
        #[serde(default)]
        from: Sender,
        text: String,
    },
    /// Counts a variable up, or down with a negative amount.
    AddToVariable {
        name: String,
        amount: f64,
    },
    RemoveVariable {
        name: String,
    },
    /// Records what the operator does as a trigger that runs by hand.
    StartMacro {
        name: String,
    },
    StopMacro,
    /// Adds a table for titles to read, or replaces the one with its name.
    SetDataSource {
        source: DataSource,
    },
    RemoveDataSource {
        name: String,
    },
    /// Reads a data source again now.
    ReloadData {
        name: String,
    },
    /// Shows a row of a data source, counted from one.
    SetDataRow {
        name: String,
        row: usize,
    },
    NextDataRow {
        name: String,
    },
    PreviousDataRow {
        name: String,
    },
    /// Sets the fader of a bus and where it is played.
    SetBus {
        bus: AudioBus,
        settings: BusSettings,
    },
    /// Measures the loudness of a bus from now on.
    ResetLoudness {
        bus: AudioBus,
    },
    /// Picks the buses an output takes its sound from, the next time it starts.
    SetOutputBus {
        output: AudioOutput,
        bus: BusSet,
    },
    /// Fills a display with a picture. The one-based screen is off without a display.
    SetScreen {
        screen: usize,
        source: ScreenSource,
        #[serde(default)]
        display: Option<usize>,
    },
    /// Offers a picture of the show to other programs on the network over OMT, or stops.
    SetOmtOutput {
        feed: Feed,
        on: bool,
    },
    /// Replaces the layout of the multiview and what its places show.
    SetMultiview {
        multiview: Multiview,
    },
    /// Records program with its audio. The file extension picks the container: mp4, mov or mkv.
    StartRecording {
        path: PathBuf,
        #[serde(default)]
        codec: Codec,
    },
    StopRecording,
    /// Records one input to a file of its own: its picture alone, and its sound before its fader.
    StartInputRecording {
        input: InputId,
        path: PathBuf,
        #[serde(default)]
        codec: Codec,
    },
    StopInputRecording {
        input: InputId,
    },
    /// Saves the next program frame as a .png or .jpg file, replacing one with the same name.
    Snapshot {
        path: PathBuf,
    },
    /// Uses other media files in place of missing ones: from the path in the show to the new one.
    RelinkFiles {
        files: BTreeMap<PathBuf, PathBuf>,
    },
    /// Relinks missing media to files with the same names in a folder and the folders in it.
    /// Without a folder it only tells which files are missing.
    FindFiles {
        #[serde(default)]
        folder: Option<PathBuf>,
    },
    /// Saves the show with a copy of its media in a new folder.
    SaveBundle {
        folder: PathBuf,
    },
    /// Saves the design of a title with its pictures as a `.mixora-title` file to share.
    SaveTitle {
        input: InputId,
        path: PathBuf,
    },
    /// Adds the title in a `.mixora-title` file as an input.
    OpenTitle {
        path: PathBuf,
    },
    /// Keeps the last seconds of program in memory for `SaveClip`. Zero turns it off.
    SetReplay {
        seconds: u32,
    },
    /// Saves the last seconds of program, already played, as an mp4, mov or mkv file.
    SaveClip {
        path: PathBuf,
        seconds: u32,
    },
    /// Records inputs for instant replay until stopped. A new recording forgets the marked moments.
    StartInstantReplay {
        folder: PathBuf,
        cameras: Vec<ReplayCamera>,
    },
    StopInstantReplay,
    /// Remembers where a moment begins: at the picture of a replay input, or now.
    MarkReplayIn {
        #[serde(default)]
        input: Option<InputId>,
    },
    /// Keeps the moment that began at the mark.
    MarkReplayOut {
        #[serde(default)]
        input: Option<InputId>,
    },
    /// Keeps the last seconds as a moment.
    AddReplayEvent {
        seconds: u32,
        #[serde(default)]
        input: Option<InputId>,
    },
    /// Changes the moment with the same id.
    SetReplayEvent {
        event: ReplayEvent,
    },
    /// Moves a moment to another place in the list, counted from one.
    MoveReplayEvent {
        id: u32,
        place: usize,
    },
    /// Takes a moment off the list. Its pictures stay.
    RemoveReplayEvent {
        id: u32,
    },
    /// Plays moments one after another.
    PlayReplayEvents {
        input: InputId,
        events: Vec<u32>,
    },
    /// Writes moments one after another to a video file. Those without a camera of their own
    /// show the angles of the replay input, or the first camera.
    ExportReplayEvents {
        path: PathBuf,
        events: Vec<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<InputId>,
    },
    /// Gives up the export; no file is left.
    StopReplayExport,
    /// Shows one camera of the replay, or up to four at once.
    SetReplayAngles {
        input: InputId,
        angles: Vec<usize>,
    },
    /// 1 is normal, 0.5 is half as fast and -1 is backwards.
    SetReplaySpeed {
        input: InputId,
        speed: f32,
    },
    SetReplayPlaying {
        input: InputId,
        playing: bool,
    },
    /// Goes some frames forwards, or backwards, and holds that picture.
    StepReplay {
        input: InputId,
        frames: i32,
    },
    /// Shows what is being recorded now.
    FollowReplay {
        input: InputId,
    },
    /// Streams program with its audio to every RTMP, RTMPS, SRT or WHIP destination at once.
    /// A WHIP one is a web address, and after a space the token it asks for.
    /// A path that ends in `.m3u8` becomes HLS files for a web server.
    /// An empty list uses the previous destinations again.
    StartStreaming {
        destinations: Vec<String>,
    },
    StopStreaming,
    /// Remembers where the next stream goes, for a start without destinations. Never saved.
    SetDestinations {
        destinations: Vec<String>,
    },
}
