use std::collections::BTreeSet;

use mixora_core::{Action, ActionError, Event, Show, VideoFormat};
use serde_json::{Value, json};

/// Fails to compile when a new event is missing here, and to pass when it is missing from the list.
#[expect(clippy::too_many_lines, reason = "one line for each event")]
fn name(event: &Event) -> &'static str {
    match event {
        Event::InputAdded { .. } => "input_added",
        Event::InputRetryRequested { .. } => "input_retry_requested",
        Event::InputFailed { .. } => "input_failed",
        Event::InputRecovered { .. } => "input_recovered",
        Event::BackupChanged { .. } => "backup_changed",
        Event::BackupTookOver { .. } => "backup_took_over",
        Event::PtzChanged { .. } => "ptz_changed",
        Event::PtzRequested { .. } => "ptz_requested",
        Event::PtzFailed { .. } => "ptz_failed",
        Event::InputRemoved { .. } => "input_removed",
        Event::SourceChanged { .. } => "source_changed",
        Event::InputRenamed { .. } => "input_renamed",
        Event::TransformChanged { .. } => "transform_changed",
        Event::InputMoving { .. } => "input_moving",
        Event::ShotsChanged { .. } => "shots_changed",
        Event::ColorChanged { .. } => "color_changed",
        Event::KeyChanged { .. } => "key_changed",
        Event::EffectChanged { .. } => "effect_changed",
        Event::EffectAmountChanged { .. } => "effect_amount_changed",
        Event::EffectFailed { .. } => "effect_failed",
        Event::LayersChanged { .. } => "layers_changed",
        Event::AudioChanged { .. } => "audio_changed",
        Event::PlaybackChanged { .. } => "playback_changed",
        Event::TitleChanged { .. } => "title_changed",
        Event::GraphicChanged { .. } => "graphic_changed",
        Event::GraphicStepped { .. } => "graphic_stepped",
        Event::TimerStarted { .. } => "timer_started",
        Event::TimerStopped { .. } => "timer_stopped",
        Event::TimerReset { .. } => "timer_reset",
        Event::TimerTicked { .. } => "timer_ticked",
        Event::TimerEnded { .. } => "timer_ended",
        Event::MinuteStarted { .. } => "minute_started",
        Event::Seeked { .. } => "seeked",
        Event::PlaylistChanged { .. } => "playlist_changed",
        Event::PlaylistItemChanged { .. } => "playlist_item_changed",
        Event::PageChanged { .. } => "page_changed",
        Event::PlaylistEnded { .. } => "playlist_ended",
        Event::OverlayChanged { .. } => "overlay_changed",
        Event::OverlayEffectChanged { .. } => "overlay_effect_changed",
        Event::OverlayEntered { .. } => "overlay_entered",
        Event::OverlayLeft { .. } => "overlay_left",
        Event::PreviewChanged { .. } => "preview_changed",
        Event::ProgramChanged { .. } => "program_changed",
        Event::TransitionStarted { .. } => "transition_started",
        Event::TransitionPositionChanged { .. } => "transition_position_changed",
        Event::TransitionCancelled { .. } => "transition_cancelled",
        Event::TransitionCompleted { .. } => "transition_completed",
        Event::MixPreviewChanged { .. } => "mix_preview_changed",
        Event::MixProgramChanged { .. } => "mix_program_changed",
        Event::MixTransitionStarted { .. } => "mix_transition_started",
        Event::MixTransitionPositionChanged { .. } => "mix_transition_position_changed",
        Event::MixTransitionCancelled { .. } => "mix_transition_cancelled",
        Event::MixTransitionCompleted { .. } => "mix_transition_completed",
        Event::TransitionButtonsChanged { .. } => "transition_buttons_changed",
        Event::StingerChanged { .. } => "stinger_changed",
        Event::CustomTransitionChanged { .. } => "custom_transition_changed",
        Event::CustomTransitionFailed { .. } => "custom_transition_failed",
        Event::SceneSaved { .. } => "scene_saved",
        Event::SceneRecalled { .. } => "scene_recalled",
        Event::SceneRemoved { .. } => "scene_removed",
        Event::TriggerSaved { .. } => "trigger_saved",
        Event::TriggerRemoved { .. } => "trigger_removed",
        Event::ScriptSaved { .. } => "script_saved",
        Event::ScriptRemoved { .. } => "script_removed",
        Event::ScriptStarted { .. } => "script_started",
        Event::ScriptStopped { .. } => "script_stopped",
        Event::ScriptLogged { .. } => "script_logged",
        Event::TriggerRan { .. } => "trigger_ran",
        Event::TriggerCancelled { .. } => "trigger_cancelled",
        Event::TriggerSkipped { .. } => "trigger_skipped",
        Event::GuestWaitingChanged { .. } => "guest_waiting_changed",
        Event::GuestMessage { .. } => "guest_message",
        Event::VariableChanged { .. } => "variable_changed",
        Event::RundownChanged { .. } => "rundown_changed",
        Event::RundownItemStarted { .. } => "rundown_item_started",
        Event::RundownTicked { .. } => "rundown_ticked",
        Event::RundownEnded => "rundown_ended",
        Event::MacroStarted { .. } => "macro_started",
        Event::MacroStopped { .. } => "macro_stopped",
        Event::TriggerFailed { .. } => "trigger_failed",
        Event::DataSourceSaved { .. } => "data_source_saved",
        Event::DataSourceRemoved { .. } => "data_source_removed",
        Event::DataReloadRequested { .. } => "data_reload_requested",
        Event::DataChanged { .. } => "data_changed",
        Event::DataRowChanged { .. } => "data_row_changed",
        Event::DataFailed { .. } => "data_failed",
        Event::DataRecovered { .. } => "data_recovered",
        Event::BusChanged { .. } => "bus_changed",
        Event::LoudnessReset { .. } => "loudness_reset",
        Event::OutputBusChanged { .. } => "output_bus_changed",
        Event::BusFailed { .. } => "bus_failed",
        Event::BusRecovered { .. } => "bus_recovered",
        Event::ScreenChanged { .. } => "screen_changed",
        Event::OmtOutputChanged { .. } => "omt_output_changed",
        Event::MultiviewChanged { .. } => "multiview_changed",
        Event::TallyChanged { .. } => "tally_changed",
        Event::RecordingFinalized { .. } => "recording_finalized",
        Event::RecordingStarted { .. } => "recording_started",
        Event::RecordingStopped { .. } => "recording_stopped",
        Event::InputRecordingStarted { .. } => "input_recording_started",
        Event::InputRecordingStopped { .. } => "input_recording_stopped",
        Event::SnapshotRequested { .. } => "snapshot_requested",
        Event::SnapshotSaved { .. } => "snapshot_saved",
        Event::SnapshotFailed { .. } => "snapshot_failed",
        Event::FilesRelinked { .. } => "files_relinked",
        Event::FilesRequested { .. } => "files_requested",
        Event::FilesSearched { .. } => "files_searched",
        Event::BundleRequested { .. } => "bundle_requested",
        Event::BundleSaved { .. } => "bundle_saved",
        Event::BundleFailed { .. } => "bundle_failed",
        Event::TitleSaveRequested { .. } => "title_save_requested",
        Event::TitleSaved { .. } => "title_saved",
        Event::TitleOpenRequested { .. } => "title_open_requested",
        Event::TitleOpened { .. } => "title_opened",
        Event::TitleFileFailed { .. } => "title_file_failed",
        Event::ReplayChanged { .. } => "replay_changed",
        Event::ClipRequested { .. } => "clip_requested",
        Event::ClipSaved { .. } => "clip_saved",
        Event::ClipFailed { .. } => "clip_failed",
        Event::InstantReplayStarted { .. } => "instant_replay_started",
        Event::InstantReplayStopped { .. } => "instant_replay_stopped",
        Event::ReplayCameraFailed { .. } => "replay_camera_failed",
        Event::ReplayMarked { .. } => "replay_marked",
        Event::ReplayEventSaved { .. } => "replay_event_saved",
        Event::ReplayEventMoved { .. } => "replay_event_moved",
        Event::ReplayEventRemoved { .. } => "replay_event_removed",
        Event::ReplayExportStarted { .. } => "replay_export_started",
        Event::ReplayExportProgressed { .. } => "replay_export_progressed",
        Event::ReplayExported { .. } => "replay_exported",
        Event::ReplayExportStopped { .. } => "replay_export_stopped",
        Event::ReplayPlayerChanged { .. } => "replay_player_changed",
        Event::ReplayTicked { .. } => "replay_ticked",
        Event::ReplayEnded { .. } => "replay_ended",
        Event::DestinationChanged { .. } => "destination_changed",
        Event::DestinationsSet { .. } => "destinations_set",
        Event::StreamingStarted { .. } => "streaming_started",
        Event::StreamingStopped { .. } => "streaming_stopped",
        Event::StreamDestinationLost { .. } => "stream_destination_lost",
    }
}

fn events() -> Vec<Event> {
    serde_json::from_str(include_str!("events.json")).unwrap()
}

fn set_trigger(when: &Value, actions: &[Value]) -> Action {
    serde_json::from_value(json!({
        "action": "set_trigger",
        "trigger": { "name": "Test", "when": when, "actions": actions },
    }))
    .unwrap()
}

#[test]
fn every_event_can_run_every_action() {
    let mut steps: Vec<Value> = serde_json::from_str(include_str!("actions.json")).unwrap();
    for step in &mut steps {
        // Triggers may not hold stream keys; an empty list reuses the last destinations.
        if step.get("destinations").is_some() {
            step["destinations"] = json!([]);
        }
    }
    let wanted: Vec<Action> = steps
        .iter()
        .map(|step| serde_json::from_value(step.clone()).unwrap())
        .collect();

    let mut names = BTreeSet::new();
    for event in events() {
        let whole = serde_json::to_value(&event).unwrap();
        assert_eq!(whole["event"], name(&event));
        names.insert(name(&event));
        for when in [json!({ "event": name(&event) }), whole] {
            let mut show = Show::new(VideoFormat::default()).unwrap();
            show.apply(set_trigger(&when, &steps)).unwrap();
            show.observe(std::slice::from_ref(&event));
            let due = show.take_due_actions();
            assert_eq!(due.len(), 1, "{when}");
            assert_eq!(due[0].actions, wanted, "{when}");
        }
    }
    assert_eq!(names.len(), 138, "{names:?}");
}

#[test]
fn an_event_runs_only_the_triggers_that_name_it() {
    for wanted in events() {
        let mut show = Show::new(VideoFormat::default()).unwrap();
        let when = json!({ "event": name(&wanted) });
        show.apply(set_trigger(&when, &[json!({ "action": "cut" })]))
            .unwrap();
        for event in events() {
            show.observe(std::slice::from_ref(&event));
            assert_eq!(
                show.take_due_actions().len(),
                usize::from(name(&event) == name(&wanted)),
                "{when} on {event:?}"
            );
        }
    }
}

#[test]
fn stream_keys_are_refused_in_triggers() {
    let mut show = Show::new(VideoFormat::default()).unwrap();
    for action in ["start_streaming", "set_destinations"] {
        let step = json!({ "action": action, "destinations": ["rtmp://a/live/key"] });
        let error = show.apply(set_trigger(&json!({ "event": "input_added" }), &[step]));
        assert!(matches!(error, Err(ActionError::StreamKeyInTrigger)));
    }
}
