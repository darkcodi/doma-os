//! The app catalog, and newer versions of what is installed.
//!
//! [`Catalog`] is one compact file with everything there is in nixpkgs, made from the package list that belongs to the
//! locked version. Software and Search read it, and every sentence about an app gets its title from there.
//!
//! [`updates`] looks for a newer package set or Doma build, says what would change in plain words, tries the new
//! versions out, and only then proposes them: as an ordinary change to the profile, which is a new `flake.lock`.
//!
//! | Feature | What it brings |
//! | --- | --- |
//! | none | Reading and searching a catalog. Enough for an app |
//! | `make` | Making one, and the program `doma-catalog` |
//! | `updates` | Everything else. On by default, for the profile service |

pub mod catalog;
#[cfg(feature = "updates")]
pub mod flathub;
#[cfg(feature = "updates")]
pub mod updates;

pub use catalog::{App, Catalog};
