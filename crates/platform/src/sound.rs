//! Loudspeakers, headphones and microphones.
//!
//! [`PipeWire`] is the real thing, [`FakeSound`] the one for tests and virtual screens.

mod fake;
mod pipewire;
mod playing;
mod wire;

pub use fake::FakeSound;
pub use pipewire::PipeWire;
pub use playing::Playing;

use crate::Result;
use tokio::sync::watch;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SoundState {
    /// False while PipeWire isn't running. The lists are empty then.
    pub available: bool,
    /// Loudspeakers and headphones, in the order of their names.
    pub outputs: Vec<SoundDevice>,
    /// Microphones, in the order of their names.
    pub inputs: Vec<SoundDevice>,
}

impl SoundState {
    /// Where the sound comes out.
    pub fn output(&self) -> Option<&SoundDevice> {
        self.outputs.iter().find(|device| device.chosen)
    }

    /// The microphone in use.
    pub fn input(&self) -> Option<&SoundDevice> {
        self.inputs.iter().find(|device| device.chosen)
    }

    pub fn device(&self, id: &str) -> Option<&SoundDevice> {
        let mut devices = self.outputs.iter().chain(&self.inputs);
        devices.find(|device| device.id == id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundDevice {
    /// Stays the same when the device comes back.
    pub id: String,
    pub name: String,
    /// The socket or part of it that is in use, such as `Headphones`, if it has several.
    pub port: Option<String>,
    pub sort: Sort,
    /// 100 is as loud as it gets without distortion. More is possible.
    pub percent: u8,
    pub muted: bool,
    /// Everything goes there unless an app says otherwise.
    pub chosen: bool,
}

/// What a device is, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    Speaker,
    Headphones,
    /// The loudspeakers of a screen.
    Screen,
    Microphone,
}

/// The loudest that can be asked for.
pub const LOUDEST: u8 = 150;

/// What Doma does with sound.
///
/// The state follows by itself, whoever changes something. A request ends when its work is done, and the state shows it then.
/// PipeWire remembers all of it for each device.
#[async_trait::async_trait]
pub trait Sound: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<SoundState>;

    /// 0 to [`LOUDEST`]. A device with a few steps takes the nearest one. The balance between left and right stays.
    async fn set_volume(&self, id: &str, percent: u8) -> Result<()>;

    async fn set_muted(&self, id: &str, muted: bool) -> Result<()>;

    /// Uses this loudspeaker or microphone from now on.
    async fn choose(&self, id: &str) -> Result<()>;
}

fn sort(devices: &mut [SoundDevice]) {
    devices.sort_by_cached_key(|device| (device.name.to_lowercase(), device.id.clone()));
}

mod words {
    //! Sentences that the fake says, too.

    use crate::Error;

    pub fn missing() -> Error {
        Error::Unavailable("Sound isn't available, because PipeWire isn't running.".into())
    }

    pub fn gone() -> Error {
        Error::NotFound("This sound device isn't there any more.".into())
    }
}
