//! For tests, which have no program beside them that reads pictures. `doma_picture_reader::testing` is the other half.

use std::path::PathBuf;

/// What a reader writes before the first frame of a picture that moves, if a test has named it.
pub const MARK: u8 = 0;

/// Names the program that reads pictures, and the words before what is asked for.
pub fn read_with(program: PathBuf, words: Vec<String>) {
    let _ = crate::ask::READER.set((program, words));
}
