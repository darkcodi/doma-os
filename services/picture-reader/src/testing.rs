//! For the tests of others. They have no program beside them that reads pictures, so a test program is its own reader.

use std::process::exit;

use doma_pictures::testing::{MARK as BEGIN, read_with};

const MARK: &str = "--read-a-picture";

/// Has this test program read the pictures of its tests. `name` is that of a test in it that does nothing but call
/// [`reader`], with its modules. Call this before the first picture is asked for.
pub fn read_here(name: &str) {
    let own = std::env::current_exe().expect("a test program has a path");
    let words = [
        "--exact",
        name,
        "--nocapture",
        "--test-threads=1",
        "--",
        MARK,
    ];
    read_with(own, words.map(String::from).to_vec());
}

/// Reads a picture, if that is what this program was started for. In a test run it does nothing.
pub fn reader() {
    let words: Vec<String> = std::env::args().collect();
    let Some(at) = words.iter().position(|word| word == MARK) else {
        return;
    };
    // The test harness has written a line already.
    let out = std::io::stdout();
    let _ = rustix::fs::ftruncate(&out, 0);
    if rustix::fs::seek(&out, rustix::fs::SeekFrom::Start(0)).is_err() {
        // A pipe can't go back.
        let _ = rustix::io::write(&out, &[BEGIN]);
    }
    let code = crate::run(&words[at + 1..]);
    exit(i32::from(code != std::process::ExitCode::SUCCESS));
}
