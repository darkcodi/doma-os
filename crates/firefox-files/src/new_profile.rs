//! A Firefox profile for a computer on which Firefox was never open.
//!
//! What this has to do: all files but `profiles.ini`, from a [`Wish`] whose [`whole`](doma_firefox::look::Plan::whole) is everything that somebody
//! has chosen. Each writer makes a new file if there is none. What is only needed here comes on top, such as the line that keeps Firefox from putting
//! a button for importing onto the toolbar. Bookmarks come with the same import. Extensions follow at the next start.
//!
//! Recipe: `9-prove-small-files.md`, "What Firefox changes by itself" and "Exact recipes".

use crate::{Prepared, Trouble, Wish};

pub fn make(_wish: &Wish) -> Result<Prepared, Trouble> {
    Err(Trouble::UnknownForm)
}
