//! `prefs.js`: the lines of the settings page, and the lines that the other parts need. `user.js` has the same form.
//!
//! A line is `user_pref("name", value);`. Only `"`, `\`, a line feed and a carriage return are escaped, and everything else is UTF-8 as it is, a
//! tab, too. Firefox sorts the lines itself.
//!
//! What this has to do:
//!
//! - **Read:** only names of the [closed list](doma_firefox::list), each with [`is_usual`](doma_firefox::list::Preference::is_usual) and without
//!   what [follows from another one](doma_firefox::list::Preference::along). The parts of tracking protection count only with `custom`, and then
//!   all 21. [`CLEAR_FORMS`](doma_firefox::list::CLEAR_FORMS) is the other way round, and unknown without its mark. The folder for downloads
//!   becomes `~/…`. If it isn't for the profile, [the line that turns it on](doma_firefox::list::DOWNLOAD_PLACE) is unknown, too. A name that
//!   stands in `user.js` is unknown.
//! - **Write:** the lines of the wishes with everything that goes along. With the category, all 21 parts, and `standard` instead of no line. With
//!   anything about clearing, the mark and `formdata`.
//!
//! Recipe: `9-prove-small-files.md`, "Normalization" 1 to 4 and "prefs.js". The form of a line: `4-mechanism.md` (d).

use crate::{Lines, Place, Trouble, Wish};
use doma_firefox::look::Sync;
use doma_firefox::{Known, Part, Value};
use std::collections::BTreeMap;

/// All lines of the file, also those that nobody asks about.
pub type Prefs = BTreeMap<String, Value>;

/// `None` and an empty file are a Firefox without a line.
pub fn parse(_file: Option<&[u8]>) -> Result<Prefs, Trouble> {
    Err(Trouble::UnknownForm)
}

/// The settings page. `user` are the lines of `user.js`.
pub fn read(_prefs: &Prefs, _user: &Prefs, _place: &Place) -> Known {
    Known::unknown(Part::Preferences)
}

/// What Firefox Sync takes along: an account in `services.sync.username`, `services.sync.engine.*`, `services.sync.declinedEngines`.
pub fn sync(_prefs: &Prefs) -> Sync {
    Sync::default()
}

/// The lines for the wishes about the settings page.
pub fn lines(_prefs: &Prefs, _wish: &Wish) -> Lines {
    Lines::new()
}

/// The file with these lines and all others as they are. `None`: a new one.
pub fn write(_file: Option<&[u8]>, _lines: &Lines) -> Result<Vec<u8>, Trouble> {
    Err(Trouble::UnknownForm)
}
