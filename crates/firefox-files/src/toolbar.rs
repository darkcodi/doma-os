//! The rows of buttons: `browser.uiCustomization.state` and the two lines for the other direction of the tabs, all in `prefs.js`. **A damaged
//! layout means a Firefox without a window,** so everything is checked before it goes in there.
//!
//! What this has to do:
//!
//! - **Read:** the areas as [`Row`](doma_firefox::Row)s, without `vertical-spacer`, without the numbers of the spaces, and without `import-button`
//!   while Firefox would take that away itself. [`tidy`](doma_firefox::tidy()) takes the
//!   [button of Doma Keys](doma_firefox::DOMA_KEYS_BUTTON) out. While the tabs are at the side, the row with the address field for tabs above is
//!   unknown. What Firefox has shown once (`seen`) and has in no row now is [`ToolbarKnown`](doma_firefox::Key::ToolbarKnown), without the five
//!   of the recipe.
//! - **Write:** change only the areas and `seen` of what is there, with numbers for the spaces, for both directions, and keep the button of Doma
//!   Keys where it is. The version stays the one that is there. In a new Firefox, two more lines keep it from changing the layout.
//!
//! Recipe: `9-prove-small-files.md`, "Toolbar" and "Normalization" 5. The rest: `7-containers-sites-files-toolbar.md` (d).

use crate::prefs::Prefs;
use crate::{Lines, Trouble, Wish};
use doma_firefox::{Known, Part};

pub fn read(_prefs: &Prefs) -> Known {
    Known::unknown(Part::Toolbar)
}

/// Also for a change of [`VERTICAL_TABS`](doma_firefox::list::VERTICAL_TABS), because the layout moves with it.
pub fn lines(_prefs: &Prefs, _wish: &Wish) -> Result<Lines, Trouble> {
    Err(Trouble::UnknownForm)
}
