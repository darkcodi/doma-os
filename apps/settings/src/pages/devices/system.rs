//! What these pages need from the rest of the computer, beside the profile that all pages share.

use std::sync::Arc;

use doma_platform::network::Network;
use doma_profile::Display;
use zeroize::Zeroizing;

use crate::service::Answer;

/// Finds the services behind the pages. Each one starts when its page is opened for the first time, so that Settings opens at
/// once and nothing runs that nobody looks at. Every call returns at once.
pub trait System: Send + Sync + 'static {
    fn network(&self) -> Answer<Arc<dyn Network>>;

    /// Encrypts a password and puts it into the repository, as `secrets/<name>.age`.
    fn put_password(&self, name: String, password: Zeroizing<String>) -> Answer<()>;

    /// The layout in the hardware settings of this computer, with screens that aren't plugged in now.
    fn saved_displays(&self) -> Answer<Vec<Display>>;
}
