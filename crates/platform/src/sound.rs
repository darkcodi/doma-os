//! Loudspeakers, headphones and microphones.
//!
//! [`PipeWire`] is the real thing, [`FakeSound`] the one for tests and virtual screens.

mod apps;
mod chime;
mod clip;
mod fake;
mod level;
mod link;
mod pipewire;
mod playing;
mod wire;

pub use clip::{Clip, LONGEST_CLIP, Unreadable, loudspeaker_within};
pub use fake::FakeSound;
pub use pipewire::PipeWire;
pub use playing::Playing;

use crate::Result;
use crate::follow::Task;
use std::sync::Arc;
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
    /// It is a part of the computer, and not plugged in.
    pub built_in: bool,
    /// It has no cable. Listening to its microphone can make what it plays sound worse, because Bluetooth can only do one of
    /// them well.
    pub bluetooth: bool,
}

impl SoundDevice {
    /// What to call it on screen. What is built in has the name of a chip, which nobody knows.
    pub fn title(&self) -> String {
        match (self.built_in, self.sort, &self.port) {
            (true, Sort::Speaker, _) => "Built-in loudspeakers".into(),
            (true, Sort::Headphones, _) => "Headphones".into(),
            (true, Sort::Microphone, _) => "Built-in microphone".into(),
            // The socket for a cable is a part of the same chip.
            (false, Sort::Microphone, Some(port)) if !self.bluetooth => port.clone(),
            _ => self.name.clone(),
        }
    }
}

/// An app that can be heard. All its sounds together are one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundApp {
    /// The same for as long as it plays, and also the next time.
    pub id: String,
    pub name: String,
    /// What its icon may be called, the best name first.
    pub icons: Vec<String>,
    /// What it plays, if it says so and it is one thing.
    pub title: Option<String>,
    /// 100 leaves its sound as it is.
    pub percent: u8,
    pub muted: bool,
}

/// Something that is only looked at while this value is there.
#[derive(Debug, Clone)]
pub struct Follow<T> {
    state: watch::Receiver<T>,
    _task: Option<Arc<Task>>,
}

impl<T: Clone> Follow<T> {
    /// What is known now.
    pub fn now(&self) -> T {
        self.state.borrow().clone()
    }

    /// Waits for something new. `None` if nothing will come any more.
    pub async fn next(&mut self) -> Option<T> {
        self.state.changed().await.ok()?;
        Some(self.state.borrow_and_update().clone())
    }

    /// Waits until it is as described.
    pub async fn until(&mut self, what: impl FnMut(&T) -> bool) -> Option<T> {
        self.state.wait_for(what).await.ok().map(|now| now.clone())
    }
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

    /// What can be heard right now, app by app, in the order in which they began. Nobody looks once the answer is dropped.
    fn apps(&self) -> Follow<Vec<SoundApp>>;

    /// As for a device. The app has to be in a list that somebody follows.
    async fn set_app_volume(&self, id: &str, percent: u8) -> Result<()>;

    async fn set_app_muted(&self, id: &str, muted: bool) -> Result<()>;

    /// How loud it is at this microphone, from 0 to 100, a few times a second. The microphone is on until the answer is
    /// dropped. `None` while nothing comes from it.
    fn level(&self, id: &str) -> Follow<Option<u8>>;

    /// Plays a short sound on this loudspeaker, and ends with it.
    async fn test(&self, id: &str) -> Result<()>;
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

    pub fn silent() -> Error {
        Error::NotFound("This app doesn't play anything any more.".into())
    }
}
