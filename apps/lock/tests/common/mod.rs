//! What several tests of the lock screen share.

use std::path::{Path, PathBuf};

/// A program from `examples/` that stands in for a real one. Cargo puts it into a folder beside the programs. The test itself
/// can run from somewhere else, because the build server keeps what Cargo makes on the way in a folder of its own.
pub fn example(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_BIN_EXE_doma-lock"))
        .with_file_name("examples")
        .join(name);
    assert!(
        path.exists(),
        "{} is missing. With --test, Cargo makes no examples. Run cargo test -p doma-lock -- --exact NAME.",
        path.display()
    );
    path
}
