use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Action;

/// What part of the show an operator may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Everything.
    Director,
    /// The sound of inputs and buses.
    Audio,
    /// Titles, graphics, timers, data rows and overlays.
    Graphics,
    /// Nothing; only watches.
    Viewer,
}

impl Role {
    /// A new action is only for directors until it is listed here.
    pub fn allows(self, action: &Action) -> bool {
        match self {
            Self::Director => true,
            Self::Viewer => false,
            Self::Audio => matches!(
                action,
                Action::SetAudio { .. }
                    | Action::SetBus { .. }
                    | Action::SetOutputBus { .. }
                    | Action::ResetLoudness { .. }
            ),
            Self::Graphics => matches!(
                action,
                Action::SetTitle { .. }
                    | Action::SetGraphic { .. }
                    | Action::NextGraphicStep { .. }
                    | Action::StartTimer { .. }
                    | Action::StopTimer { .. }
                    | Action::ResetTimer { .. }
                    | Action::SetOverlay { .. }
                    | Action::SetOverlayEffect { .. }
                    | Action::ReloadData { .. }
                    | Action::SetDataRow { .. }
                    | Action::NextDataRow { .. }
                    | Action::PreviousDataRow { .. }
            ),
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Director => "director",
            Self::Audio => "audio",
            Self::Graphics => "graphics",
            Self::Viewer => "viewer",
        })
    }
}
