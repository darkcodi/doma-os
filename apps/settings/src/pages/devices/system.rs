//! What these pages need from the rest of the computer, beside the profile that all pages share.

use std::sync::Arc;

use doma_platform::bluetooth::Bluetooth;
use doma_platform::network::Network;
use doma_profile::Display;
use doma_toolkit::Picture;
use zeroize::Zeroizing;

use super::screens::Screens;
use crate::service::Answer;

/// Finds the services behind the pages. Each one starts when its page is opened for the first time, so that Settings opens at
/// once and nothing runs that nobody looks at. Every call returns at once.
pub trait System: Send + Sync + 'static {
    fn network(&self) -> Answer<Arc<dyn Network>>;

    fn bluetooth(&self) -> Answer<Arc<dyn Bluetooth>>;

    /// A new connection to the compositor.
    fn screens(&self) -> Answer<Arc<dyn Screens>>;

    /// Whether a recovery key has to be made before anything can be encrypted.
    fn needs_recovery_key(&self) -> Answer<bool>;

    /// Encrypts a password and puts it into the repository, as `secrets/<name>.age`.
    fn put_password(&self, name: String, password: Zeroizing<String>) -> Answer<()>;

    /// The layout in the hardware settings of this computer, with screens that aren't plugged in now.
    fn saved_displays(&self) -> Answer<Vec<Display>>;

    /// A small picture of a wallpaper, by its name in the profile, or of the one that every desktop starts with. Blocks.
    fn wallpaper(&self, file: Option<&str>) -> Option<Arc<Picture>>;
}
