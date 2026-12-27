use std::collections::BTreeSet;

use mixora_core::{Action, Role};

/// Fails to compile when a new action is missing here, and to pass when it is missing from the list.
#[expect(clippy::too_many_lines, reason = "one line for each action")]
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
        Action::SetEffect { .. } => "set_effect",
        Action::SetEffectAmount { .. } => "set_effect_amount",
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
        Action::SetCustomTransition { .. } => "set_custom_transition",
        Action::QuickPlay { .. } => "quick_play",
        Action::SetTransitionPosition { .. } => "set_transition_position",
        Action::SetMixPreview { .. } => "set_mix_preview",
        Action::SetMixProgram { .. } => "set_mix_program",
        Action::CutMix { .. } => "cut_mix",
        Action::MixTransition { .. } => "mix_transition",
        Action::SetMixPosition { .. } => "set_mix_position",
        Action::SaveScene { .. } => "save_scene",
        Action::RecallScene { .. } => "recall_scene",
        Action::RemoveScene { .. } => "remove_scene",
        Action::SetTrigger { .. } => "set_trigger",
        Action::RemoveTrigger { .. } => "remove_trigger",
        Action::SetScript { .. } => "set_script",
        Action::RemoveScript { .. } => "remove_script",
        Action::RunScript { .. } => "run_script",
        Action::StopScript { .. } => "stop_script",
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
        Action::SetOmtOutput { .. } => "set_omt_output",
        Action::SetMultiview { .. } => "set_multiview",
        Action::StartRecording { .. } => "start_recording",
        Action::StopRecording => "stop_recording",
        Action::StartInputRecording { .. } => "start_input_recording",
        Action::StopInputRecording { .. } => "stop_input_recording",
        Action::Snapshot { .. } => "snapshot",
        Action::RelinkFiles { .. } => "relink_files",
        Action::FindFiles { .. } => "find_files",
        Action::SaveBundle { .. } => "save_bundle",
        Action::SaveTitle { .. } => "save_title",
        Action::OpenTitle { .. } => "open_title",
        Action::SetReplay { .. } => "set_replay",
        Action::SaveClip { .. } => "save_clip",
        Action::StartInstantReplay { .. } => "start_instant_replay",
        Action::StopInstantReplay => "stop_instant_replay",
        Action::MarkReplayIn { .. } => "mark_replay_in",
        Action::MarkReplayOut { .. } => "mark_replay_out",
        Action::AddReplayEvent { .. } => "add_replay_event",
        Action::SetReplayEvent { .. } => "set_replay_event",
        Action::MoveReplayEvent { .. } => "move_replay_event",
        Action::RemoveReplayEvent { .. } => "remove_replay_event",
        Action::PlayReplayEvents { .. } => "play_replay_events",
        Action::ExportReplayEvents { .. } => "export_replay_events",
        Action::StopReplayExport => "stop_replay_export",
        Action::SetReplayAngles { .. } => "set_replay_angles",
        Action::SetReplaySpeed { .. } => "set_replay_speed",
        Action::SetReplayPlaying { .. } => "set_replay_playing",
        Action::StepReplay { .. } => "step_replay",
        Action::FollowReplay { .. } => "follow_replay",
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
    assert_eq!(names.len(), 114, "{names:?}");
}

#[test]
fn roles_allow_only_their_own_actions() {
    let actions: Vec<Action> = serde_json::from_str(include_str!("actions.json")).unwrap();
    let allowed = |role: Role| {
        let allowed = actions.iter().filter(|action| role.allows(action));
        allowed.map(name).collect::<BTreeSet<_>>()
    };
    assert_eq!(allowed(Role::Director).len(), 114);
    assert_eq!(allowed(Role::Viewer), BTreeSet::new());
    let audio = ["reset_loudness", "set_audio", "set_bus", "set_output_bus"];
    assert_eq!(allowed(Role::Audio), BTreeSet::from(audio));
    let graphics = [
        "next_data_row",
        "next_graphic_step",
        "previous_data_row",
        "reload_data",
        "reset_timer",
        "set_data_row",
        "set_graphic",
        "set_overlay",
        "set_overlay_effect",
        "set_title",
        "start_timer",
        "stop_timer",
    ];
    assert_eq!(allowed(Role::Graphics), BTreeSet::from(graphics));
}
