//! What a finished program has in place of the made-up laptop. On a virtual screen it shows a computer with nothing in it, and never the
//! real one.

use crate::Files;
use crate::devices::Beside;
use std::io;
use std::path::Path;

pub fn thinkpad(root: &Path) -> io::Result<Files> {
    Ok(Files::new(root))
}

pub fn mouse(_: &Path) -> io::Result<()> {
    Ok(())
}

pub fn beside() -> Beside {
    Beside::default()
}
