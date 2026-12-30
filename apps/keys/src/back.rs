//! **Put everything back…**: writes SSH keys, tokens and `.env` values into the files that they came from, and takes out what a move has
//! changed there. Package 7.

use crate::part::Part;

pub fn open() -> Option<Box<dyn Part>> {
    None
}
