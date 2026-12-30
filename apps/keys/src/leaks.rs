//! **Check for leaked passwords…**: asks a list on the internet, after a click, with five letters of a checksum for each password. The service
//! compares the answers, so this never knows which one was meant. Package 9.

use crate::part::Part;

pub fn open() -> Option<Box<dyn Part>> {
    None
}
