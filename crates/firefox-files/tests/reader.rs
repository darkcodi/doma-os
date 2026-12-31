//! The program that reads Firefox's files, from the outside. This test program is its own reader, with the same rights as the real one, which is in
//! `services/profile-service` and has only one line.

use doma_firefox_files::reader::{Open, ended_in_order, look, testing};
use doma_firefox_files::{File, Place, Trouble};
use std::io::{Seek, Write};

#[test]
fn itself() {
    testing::reader();
}

fn file(content: &[u8]) -> std::fs::File {
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(content).unwrap();
    file.rewind().unwrap();
    file
}

#[test]
fn it_answers_what_it_was_asked() {
    testing::read_here("itself");
    let is = |text: &str| ended_in_order(&file(text.as_bytes()));
    assert_eq!(is("{\"profile-before-change\":true}"), Ok(true));
    assert_eq!(is("{\"profile-after-change\":true}"), Ok(false));
    assert_eq!(is("["), Ok(false));
}

#[test]
fn a_look_takes_many_files_at_once() {
    testing::read_here("itself");
    let version = file(b"[Compatibility]\nLastVersion=162.0.2_1/1\n");
    let others: Vec<(File, std::fs::File)> = File::SETTINGS
        .into_iter()
        .filter(|one| *one != File::Compatibility)
        .map(|one| (one, file(b"")))
        .collect();
    let mut files: Open = others.iter().map(|(name, open)| (*name, open)).collect();
    files.insert(File::Compatibility, &version);
    let found = look(&files, &Place::default()).unwrap();
    assert_eq!(found.last_version.as_deref(), Some("162.0.2_1/1"));
}

#[test]
fn a_file_that_is_too_large_is_never_read() {
    testing::read_here("itself");
    let large = file(b"");
    // It takes no room on the disk.
    large.set_len(File::Checkpoints.most() as u64 + 1).unwrap();
    assert_eq!(ended_in_order(&large), Err(Trouble::TooLarge));
}
