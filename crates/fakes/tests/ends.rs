//! What the tests of several crates start ends with them. `common/ends.rs` sees to that.

#[path = "common/ends.rs"]
mod ends;

use ends::{Bus, Gate};
use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Starts everything that a test can start, and says so.
fn start_all(folder: PathBuf) -> (Bus, Gate, Child) {
    let config = folder.join("bus.conf");
    let text = format!(
        "<busconfig><type>session</type><listen>unix:path={}/bus</listen></busconfig>",
        folder.display()
    );
    fs::write(&config, text).unwrap();
    let bus = Bus::start(&config, |_| {});
    let gate = Gate::at(folder.join("gate"));
    let mut waits = Command::new("sh");
    waits
        .args(["-c", "echo 'all there'; read -r _ <gate"])
        .current_dir(folder);
    let waits = waits.spawn().unwrap();
    (bus, gate, waits)
}

/// Runs this test once more as a program of its own, and kills that.
#[test]
fn nothing_is_left_of_a_test_that_was_killed() {
    const PLACE: &str = "DOMA_TEST_THAT_IS_KILLED";
    if let Some(folder) = std::env::var_os(PLACE) {
        let _all = start_all(folder.into());
        loop {
            std::thread::park();
        }
    }
    let folder = tempfile::tempdir().unwrap();
    let mut test = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "nothing_is_left_of_a_test_that_was_killed"])
        .arg("--nocapture")
        .env(PLACE, folder.path())
        .stdin(Stdio::null())
        // Everybody in there has this open, so its end is the end of all of them.
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut said = test.stdout.take().unwrap();
    let mut text = String::new();
    while !text.contains("all there") {
        let mut some = [0; 200];
        let many = said.read(&mut some).unwrap();
        assert!(many > 0, "{text}");
        text += std::str::from_utf8(&some[..many]).unwrap();
    }
    let bus = std::os::unix::net::UnixStream::connect(folder.path().join("bus")).unwrap();
    test.kill().unwrap();
    test.wait().unwrap();
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = said.read_to_end(&mut Vec::new());
        let _ = (&bus).read_to_end(&mut Vec::new());
        tell.send(())
    });
    let gone = told.recv_timeout(Duration::from_secs(20));
    gone.expect("something of the test is still there");
}
