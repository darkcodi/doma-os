//! Bluetooth: the radio, the devices, and pairing a new one.
//!
//! [`BlueZ`] is the real thing, [`FakeBluetooth`] the one for tests and virtual screens.

mod bluez;
mod fake;

pub use bluez::BlueZ;
pub use fake::{FakeBluetooth, FakeDevice};

use crate::Result;
use tokio::sync::watch;

/// Everything about Bluetooth that Doma shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BluetoothState {
    /// False while BlueZ isn't running. It isn't on a computer without Bluetooth.
    pub available: bool,
    pub radio: Radio,
    /// This computer looks for devices.
    pub looking: bool,
    /// The connected ones first, then the paired ones, then what was found while looking. Each part is in the order of the
    /// names.
    pub devices: Vec<Device>,
    /// What the device that is being paired wants to know.
    pub question: Option<Question>,
}

impl BluetoothState {
    pub fn device(&self, address: &str) -> Option<&Device> {
        self.devices.iter().find(|device| device.address == address)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Radio {
    #[default]
    Missing,
    /// A key or switch on the computer turned it off. [`Bluetooth::set_on`] can't turn it on then.
    Blocked,
    Off,
    On,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// Such as `AC:DE:48:00:11:22`. Tells devices apart that have the same name.
    pub address: String,
    /// Empty if it hasn't said one.
    pub name: String,
    pub sort: Sort,
    pub paired: bool,
    pub connected: bool,
    /// Percent, if it says so.
    pub battery: Option<u8>,
}

/// What a device is, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    Speaker,
    Headphones,
    Keyboard,
    Mouse,
    Gamepad,
    Phone,
    Computer,
    #[default]
    Other,
}

/// A question that comes up while pairing. Answer it with [`Bluetooth::answer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub address: String,
    pub ask: Ask,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// Does the device show the same code?
    Same(String),
    /// The person types this code on the device. There is nothing to answer.
    TypeThere(String),
    /// The person types the device's code here.
    TypeHere,
    /// The device can't show anything. May it connect?
    Allow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    Code(String),
}

/// What Doma does with Bluetooth.
///
/// The state follows by itself, whoever changes something. A request ends when its work is done, and the state shows it then.
/// Devices are known by their address.
#[async_trait::async_trait]
pub trait Bluetooth: Send + Sync {
    /// What is known now, and a way to wait for the next change.
    fn state(&self) -> watch::Receiver<BluetoothState>;

    async fn set_on(&self, on: bool) -> Result<()>;

    /// Looks for devices until [`rest`](Bluetooth::rest). It costs power and gets in the way of connected devices, so don't
    /// leave it on.
    async fn look(&self) -> Result<()>;

    async fn rest(&self) -> Result<()>;

    /// Pairs with a device, trusts it and connects it. Questions come up in the state meanwhile. One device at a time.
    async fn pair(&self, address: &str) -> Result<()>;

    /// Answers the question in the state.
    async fn answer(&self, answer: Answer) -> Result<()>;

    /// Stops pairing. [`pair`](Bluetooth::pair) then ends with an error.
    async fn give_up(&self);

    /// Connects a paired device.
    async fn connect(&self, address: &str) -> Result<()>;

    async fn disconnect(&self, address: &str) -> Result<()>;

    /// Forgets a device. It has to be paired again to be used.
    async fn forget(&self, address: &str) -> Result<()>;
}

/// In the order that [`BluetoothState::devices`] promises.
fn sort(devices: &mut [Device]) {
    devices.sort_by_cached_key(|device| {
        (
            !device.connected,
            !device.paired,
            device.name.is_empty(),
            device.name.to_lowercase(),
            device.address.clone(),
        )
    });
}

mod words {
    //! Sentences that the fake says, too.

    use crate::Error;

    pub fn missing() -> Error {
        Error::Unavailable("Bluetooth isn't available, because BlueZ isn't running.".into())
    }

    pub fn no_radio() -> Error {
        Error::NotFound("This computer has no Bluetooth.".into())
    }

    pub fn blocked() -> Error {
        Error::Refused("Bluetooth is turned off with a key or switch on this computer.".into())
    }

    pub fn off() -> Error {
        Error::Refused("Bluetooth is off.".into())
    }

    pub fn unknown() -> Error {
        Error::NotFound("This device isn't near any more.".into())
    }

    pub fn another() -> Error {
        Error::Busy("Another device is being paired. Finish that first.".into())
    }

    pub fn no_question() -> Error {
        Error::NotFound("Nobody waits for this answer any more.".into())
    }

    pub fn odd_code() -> Error {
        Error::Refused("Type the code exactly as the device shows it.".into())
    }

    pub fn refused(name: &str) -> Error {
        Error::Failed(format!(
            "{name} didn't agree to pair. Check the code, and that the device is still waiting."
        ))
    }

    pub fn given_up(name: &str) -> Error {
        Error::Failed(format!("Pairing with {name} was stopped."))
    }

    pub fn no_answer(name: &str) -> Error {
        Error::Failed(format!(
            "{name} doesn't answer. Check that it is on, near, and not connected to something else."
        ))
    }
}
