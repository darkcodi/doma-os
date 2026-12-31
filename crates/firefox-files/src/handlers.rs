//! What happens to kinds of files and links: `handlers.json`. The file has no number for its form, so each entry that doesn't look as expected
//! is unknown by itself.
//!
//! What this has to do:
//!
//! - **Read:** `action` 0 save, 1 ask, 2 an app or a website, 3 Firefox, 4 the system, and `ask: true` wins. `stubEntry` is absent. An app with
//!   a `path` or a `command` is unknown.
//! - **Write:** the chosen one comes first in `handlers`, and the others stay on offer. For a link that goes back to how it was, `stubEntry` with
//!   what is on offer, or the offer of Gmail is gone for good. PDF, WebP, AVIF and JPEG XL need a line in `prefs.js`, or a new Firefox writes
//!   over them. Without `defaultHandlersVersion`, Firefox ignores the whole file.
//!
//! Recipe: `9-prove-small-files.md`, "handlers.json" and "Normalization" 7. The fields: `7-containers-sites-files-toolbar.md` (c).

use crate::{Trouble, Wish, Written};
use doma_firefox::{Known, Part};

pub fn read(_file: Option<&[u8]>) -> Known {
    Known::unknown(Part::Kinds)
}

pub fn write(_file: Option<&[u8]>, _wish: &Wish) -> Result<Written, Trouble> {
    Err(Trouble::UnknownForm)
}
