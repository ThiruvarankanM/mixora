use serde::{Deserialize, Serialize};

use crate::{ActionError, Event, InputId, Show};

/// How to reach a camera that can turn and zoom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PtzCamera {
    /// A name or IP address, with a port if it is not the protocol's usual one.
    pub address: String,
    #[serde(default)]
    pub protocol: PtzProtocol,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PtzProtocol {
    /// VISCA over IP as Sony defines it, with numbered messages over UDP.
    #[default]
    ViscaIp,
    /// Plain VISCA messages over UDP.
    ViscaUdp,
    /// Plain VISCA messages over TCP.
    ViscaTcp,
}

impl PtzProtocol {
    pub fn usual_port(self) -> u16 {
        match self {
            Self::ViscaIp => 52381,
            Self::ViscaUdp => 1259,
            Self::ViscaTcp => 5678,
        }
    }
}

impl PtzCamera {
    /// The host and port to connect to, or none if the address makes no sense.
    pub fn target(&self) -> Option<(&str, u16)> {
        let address = self.address.trim();
        let usual = self.protocol.usual_port();
        let (host, port) = match address.strip_prefix('[') {
            Some(rest) => match rest.split_once(']')? {
                (host, "") => (host, usual),
                (host, port) => (host, port.strip_prefix(':')?.parse().ok()?),
            },
            // More than one colon is an IPv6 address without a port.
            None if address.matches(':').count() == 1 => {
                let (host, port) = address.split_once(':')?;
                (host, port.parse().ok()?)
            }
            None => (address, usual),
        };
        let plain = |c: char| c.is_alphanumeric() || "-._:%".contains(c);
        (!host.is_empty() && host.chars().all(plain) && port != 0).then_some((host, port))
    }
}

/// Something for a camera to do.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PtzCommand {
    /// Keeps moving until the next move. All zeros stop it.
    Move(PtzMove),
    Home,
    Focus(PtzFocus),
    /// Presets are kept in the camera and counted from one.
    SavePreset(u8),
    RecallPreset(u8),
}

/// Speeds from -1 to 1: right, up and closer are positive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PtzMove {
    pub pan: f32,
    pub tilt: f32,
    pub zoom: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PtzFocus {
    Auto,
    Manual,
    /// Both keep going until `Stop`, and turn automatic focus off.
    Near,
    Far,
    Stop,
}

impl PtzCommand {
    fn is_valid(self) -> bool {
        match self {
            Self::Move(PtzMove { pan, tilt, zoom }) => {
                [pan, tilt, zoom].iter().all(|v| (-1.0..=1.0).contains(v))
            }
            Self::SavePreset(preset) | Self::RecallPreset(preset) => preset > 0,
            Self::Home | Self::Focus(_) => true,
        }
    }
}

impl Show {
    pub(crate) fn set_ptz(
        &mut self,
        id: InputId,
        camera: Option<PtzCamera>,
    ) -> Result<Vec<Event>, ActionError> {
        let input = self.input_mut(id)?;
        if camera.as_ref().is_some_and(|c| c.target().is_none()) {
            return Err(ActionError::InvalidPtzAddress);
        }
        if input.ptz == camera {
            return Ok(Vec::new());
        }
        input.ptz.clone_from(&camera);
        Ok(vec![Event::PtzChanged { input: id, camera }])
    }

    pub(crate) fn command_ptz(
        &mut self,
        id: InputId,
        command: PtzCommand,
    ) -> Result<Vec<Event>, ActionError> {
        if self.input_mut(id)?.ptz.is_none() {
            return Err(ActionError::NoPtz(id));
        }
        if !command.is_valid() {
            return Err(ActionError::InvalidPtzCommand);
        }
        Ok(vec![Event::PtzRequested { input: id, command }])
    }
}
