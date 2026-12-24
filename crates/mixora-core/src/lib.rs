//! Mixora show model.
//!
//! All state changes go through [`Show::apply`], a pure reducer that turns an
//! [`Action`] into [`Event`]s. See `docs/adr/0003-actions-and-events.md`.

mod action;
mod audio;
mod automation;
mod backup;
mod bus;
mod composition;
mod data;
mod event;
mod files;
mod format;
mod graphic;
mod input;
mod layers;
mod look;
mod motion;
mod multiview;
mod output;
mod overlay;
mod pdf;
mod playlist;
mod rundown;
mod screen;
mod shot;
mod show;
mod show_file;
mod stinger;
mod tally;
mod template;
mod timer;
mod title;
mod transform;
mod transition;

pub use action::Action;
pub use audio::{AudioChannel, Compressor, Equalizer};
pub use automation::{Due, Look, Scene, Step, Trigger};
pub use bus::{AudioBus, AudioOutput, BusDevice, BusSet, BusSettings, OutputBuses};
pub use composition::{Composition, Layer};
pub use data::{Data, DataKind, DataSource, Table};
pub use event::Event;
pub use files::file_name;
pub use format::{FrameRate, VideoFormat};
pub use graphic::Graphic;
pub use input::{Input, InputId, InputSource, Playback, Rgba, TestPattern};
pub use layers::InputLayer;
pub use look::{ColorCorrection, Key};
pub use motion::{Motion, MotionEffect, MotionStep};
pub use multiview::{Multiview, MultiviewLayout, Tile, View};
pub use output::{Codec, DestinationStatus, InputRecording, Outputs, RecordingResult};
pub use overlay::OverlayEffect;
pub use playlist::Playlist;
pub use rundown::{Rundown, RundownItem};
pub use screen::{Screen, ScreenSource, Screens};
pub use shot::Shot;
pub use show::{ActionError, Show};
pub use show_file::{SHOW_FILE_VERSION, ShowFileError};
pub use stinger::{Cover, Stinger, Stingers};
pub use tally::{Tallies, Tally};
pub use template::Template;
pub use timer::{Count, TimeOfDay, Timer, TimerState};
pub use title::{Align, Ticker, Title, TitleItem};
pub use transform::{Rect, Transform};
pub use transition::{ActiveTransition, TransitionButton, TransitionKind};
