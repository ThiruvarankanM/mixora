use std::collections::BTreeSet;

use mixora_core::Action;

/// Fails to compile when a new action is missing here, and to pass when it is missing from the list.
fn name(action: &Action) -> &'static str {
    match action {
        Action::UseTemplate { .. } => "use_template",
        Action::AddInput { .. } => "add_input",
        Action::RetryInput { .. } => "retry_input",
        Action::SetBackup { .. } => "set_backup",
        Action::SetPtz { .. } => "set_ptz",
        Action::Ptz { .. } => "ptz",
        Action::RemoveInput { .. } => "remove_input",
        Action::SetSource { .. } => "set_source",
        Action::RenameInput { .. } => "rename_input",
        Action::SetTransform { .. } => "set_transform",
        Action::MoveInput { .. } => "move_input",
        Action::SaveShot { .. } => "save_shot",
        Action::RecallShot { .. } => "recall_shot",
        Action::RemoveShot { .. } => "remove_shot",
        Action::AddShotInput { .. } => "add_shot_input",
        Action::SetColor { .. } => "set_color",
        Action::SetKey { .. } => "set_key",
        Action::SetLayers { .. } => "set_layers",
        Action::SetAudio { .. } => "set_audio",
        Action::SetTitle { .. } => "set_title",
        Action::SetGraphic { .. } => "set_graphic",
        Action::NextGraphicStep { .. } => "next_graphic_step",
        Action::StartTimer { .. } => "start_timer",
        Action::StopTimer { .. } => "stop_timer",
        Action::ResetTimer { .. } => "reset_timer",
        Action::SetPlayback { .. } => "set_playback",
        Action::Seek { .. } => "seek",
        Action::SetPlaylist { .. } => "set_playlist",
        Action::SetItem { .. } => "set_item",
        Action::NextItem { .. } => "next_item",
        Action::PreviousItem { .. } => "previous_item",
        Action::SetOverlay { .. } => "set_overlay",
        Action::SetOverlayEffect { .. } => "set_overlay_effect",
        Action::SetPreview { .. } => "set_preview",
        Action::SetProgram { .. } => "set_program",
        Action::Cut => "cut",
        Action::Transition { .. } => "transition",
        Action::SetTransitionButtons { .. } => "set_transition_buttons",
        Action::SetStinger { .. } => "set_stinger",
        Action::QuickPlay { .. } => "quick_play",
        Action::SetTransitionPosition { .. } => "set_transition_position",
        Action::SaveScene { .. } => "save_scene",
        Action::RecallScene { .. } => "recall_scene",
        Action::RemoveScene { .. } => "remove_scene",
        Action::SetTrigger { .. } => "set_trigger",
        Action::RemoveTrigger { .. } => "remove_trigger",
        Action::RunTrigger { .. } => "run_trigger",
        Action::CancelTriggers => "cancel_triggers",
        Action::SetRundown { .. } => "set_rundown",
        Action::StartRundownItem { .. } => "start_rundown_item",
        Action::NextRundownItem => "next_rundown_item",
        Action::StopRundown => "stop_rundown",
        Action::SetGuestWaiting { .. } => "set_guest_waiting",
        Action::SendGuestMessage { .. } => "send_guest_message",
        Action::SetVariable { .. } => "set_variable",
        Action::AddToVariable { .. } => "add_to_variable",
        Action::RemoveVariable { .. } => "remove_variable",
        Action::StartMacro { .. } => "start_macro",
        Action::StopMacro => "stop_macro",
        Action::SetDataSource { .. } => "set_data_source",
        Action::RemoveDataSource { .. } => "remove_data_source",
        Action::ReloadData { .. } => "reload_data",
        Action::SetDataRow { .. } => "set_data_row",
        Action::NextDataRow { .. } => "next_data_row",
        Action::PreviousDataRow { .. } => "previous_data_row",
        Action::SetBus { .. } => "set_bus",
        Action::ResetLoudness { .. } => "reset_loudness",
        Action::SetOutputBus { .. } => "set_output_bus",
        Action::SetScreen { .. } => "set_screen",
        Action::SetMultiview { .. } => "set_multiview",
        Action::StartRecording { .. } => "start_recording",
        Action::StopRecording => "stop_recording",
        Action::StartInputRecording { .. } => "start_input_recording",
        Action::StopInputRecording { .. } => "stop_input_recording",
        Action::Snapshot { .. } => "snapshot",
        Action::RelinkFiles { .. } => "relink_files",
        Action::FindFiles { .. } => "find_files",
        Action::SaveBundle { .. } => "save_bundle",
        Action::SetReplay { .. } => "set_replay",
        Action::SaveClip { .. } => "save_clip",
        Action::StartStreaming { .. } => "start_streaming",
        Action::SetDestinations { .. } => "set_destinations",
        Action::StopStreaming => "stop_streaming",
    }
}

#[test]
fn every_action_round_trips_as_text() {
    let actions: Vec<Action> = serde_json::from_str(include_str!("actions.json")).unwrap();
    let mut names = BTreeSet::new();
    for action in actions {
        let text = serde_json::to_value(&action).unwrap();
        assert_eq!(text["action"], name(&action));
        assert_eq!(serde_json::from_value::<Action>(text).unwrap(), action);
        names.insert(name(&action));
    }
    assert_eq!(names.len(), 83, "{names:?}");
}
