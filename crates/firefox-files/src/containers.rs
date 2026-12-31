//! Containers: `containers.json`, versions 6 and 9. **A mistake here costs sign-ins:** the cookies of a container hang on its number, and if
//! Firefox can't read the file, it deletes those of all containers.
//!
//! What this has to do:
//!
//! - **Read:** only `"public": true`. One of the usual four without a name and with its color and icon is absent, and one that is missing is
//!   [`Gone`](doma_firefox::Container::Gone). The order is there only if it isn't the one of the numbers.
//! - **Write:** change only what is meant. Never raise `version`, keep the inner containers behind the others, keep `siteAssociations`.
//!   `lastUserContextId` never goes down. All numbers are those of this Firefox. It takes out what the changes say, and the rules see to it that
//!   this never is a container with cookies that only the profile has lost.
//!
//! Recipe: `9-prove-small-files.md`, "containers.json" and "Normalization" 6. What can go wrong: `7-containers-sites-files-toolbar.md` (a).

use crate::{Trouble, Wish};
use doma_firefox::{Known, Part};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundContainers {
    pub known: Known,
    /// `lastUserContextId`.
    pub last: Option<u32>,
}

pub fn read(_file: Option<&[u8]>) -> FoundContainers {
    FoundContainers {
        known: Known::unknown(Part::Containers),
        last: None,
    }
}

pub fn write(_file: Option<&[u8]>, _wish: &Wish) -> Result<Vec<u8>, Trouble> {
    Err(Trouble::UnknownForm)
}
