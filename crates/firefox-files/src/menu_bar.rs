//! Whether the menu bar shows: `xulstore.json`. The file has no number for its form.
//!
//! What this has to do:
//!
//! - **Read:** `autohide` of `toolbar-menubar` in `chrome://browser/content/browser.xhtml`. A text that begins with `-moz-missing` is *shown*, and so
//!   is a missing entry, **because Doma shows it from the start** (`DisplayMenuBar` in `nix/modules/firefox.nix`). Everything else is *hidden*.
//! - **Write:** an empty text for hidden, and `-moz-missing` with a line feed for shown. Firefox does what that policy says once for each profile,
//!   also in a new one in which we have hidden the bar. The line `browser.policies.runOncePerModification.displayMenuBar` with the text `false`
//!   says that it has done so. That is from its source, and nobody has tried it.
//!
//! Recipe: `7-containers-sites-files-toolbar.md` (d), "Other bars". It was written without Doma's policy, where hidden is as Firefox comes.

use crate::{Trouble, Wish, Written};
use doma_firefox::{Known, Part};

pub fn read(_file: Option<&[u8]>) -> Known {
    Known::unknown(Part::MenuBar)
}

pub fn write(_file: Option<&[u8]>, _wish: &Wish) -> Result<Written, Trouble> {
    Err(Trouble::UnknownForm)
}
