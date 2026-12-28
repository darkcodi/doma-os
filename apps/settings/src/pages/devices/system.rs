//! What these pages and Date and time need from the rest of the computer, beside the profile that all pages share.

use std::sync::Arc;

use doma_hardware::devices::Device;
use doma_platform::bluetooth::Bluetooth;
use doma_platform::keyboard_light::KeyboardLight;
use doma_platform::network::Network;
use doma_platform::power::{Power, PowerControl};
use doma_platform::region::Region;
use doma_platform::sound::Sound;
use doma_platform::tailscale::Tailscale;
use doma_profile::Display;
use tokio::sync::watch;
use zeroize::Zeroizing;

use super::screens::Screens;
use crate::pages::sound::Part;
use crate::service::Answer;

/// Finds the services behind the pages. Each one starts when its page is opened for the first time, so that Control Panel opens at
/// once and nothing runs that nobody looks at. Every call returns at once.
pub trait System: Send + Sync + 'static {
    fn network(&self) -> Answer<Arc<dyn Network>>;

    fn bluetooth(&self) -> Answer<Arc<dyn Bluetooth>>;

    /// The clock and its time zone.
    fn region(&self) -> Answer<Arc<dyn Region>>;

    /// The private network.
    fn tailscale(&self) -> Answer<Arc<dyn Tailscale>>;

    /// The batteries, and whether the computer is plugged in.
    fn power(&self) -> Answer<Arc<dyn Power>>;

    /// What the session manager does with power.
    fn power_control(&self) -> Answer<Arc<dyn PowerControl>>;

    /// Loudspeakers, microphones, and what plays.
    fn sound(&self) -> Answer<Arc<dyn Sound>>;

    /// The sound devices of this computer, as Device Manager knows them.
    fn sound_parts(&self) -> Answer<Vec<Part>>;

    /// What is plugged in to type on and to point with, now and after every change.
    fn inputs(&self) -> Answer<watch::Receiver<Vec<Device>>>;

    /// The light of the keys, which not every keyboard has.
    fn keyboard_light(&self) -> Answer<Arc<dyn KeyboardLight>>;

    /// What there is to type on, by the names that Device Manager has.
    fn keyboards(&self) -> Answer<Vec<Device>>;

    /// Shows a web page in the browser.
    fn open_page(&self, address: String) -> Answer<()>;

    /// A new connection to the compositor.
    fn screens(&self) -> Answer<Arc<dyn Screens>>;

    /// Whether a recovery key has to be made before anything can be encrypted.
    fn needs_recovery_key(&self) -> Answer<bool>;

    /// Encrypts a password and puts it into the repository, as `secrets/<name>.age`.
    fn put_password(&self, name: String, password: Zeroizing<String>) -> Answer<()>;

    /// The layout in the hardware settings of this computer, with screens that aren't plugged in now.
    fn saved_displays(&self) -> Answer<Vec<Display>>;
}
