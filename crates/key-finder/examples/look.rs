//! Looks through folders and prints what it finds, without the keys, and how long that took.
//!
//! `tests/queue.sh cargo run --release -p doma-key-finder --example look -- [--unsure] FOLDER...`

use doma_key_finder::{Sure, find};
use std::time::{Duration, Instant};

fn main() {
    let mut folders: Vec<String> = std::env::args().skip(1).collect();
    let unsure = folders.iter().any(|a| a == "--unsure");
    folders.retain(|a| a != "--unsure");
    let (mut bytes, mut files, mut shown, mut time) = (0, 0, 0, Duration::ZERO);
    for folder in &folders {
        let is_git = |entry: &walkdir::DirEntry| {
            entry.file_name() == ".git" || entry.file_name() == "target"
        };
        let all = walkdir::WalkDir::new(folder)
            .into_iter()
            .filter_entry(|entry| !is_git(entry))
            .flatten();
        for entry in all.filter(|entry| entry.file_type().is_file()) {
            let Ok(content) = std::fs::read(entry.path()) else {
                continue;
            };
            let path = entry
                .path()
                .strip_prefix(folder)
                .unwrap_or(entry.path())
                .to_string_lossy()
                .into_owned();
            let start = Instant::now();
            let found = find(&path, &content);
            time += start.elapsed();
            bytes += content.len();
            files += 1;
            for key in found.iter().filter(|key| unsure || key.sure > Sure::Unsure) {
                shown += 1;
                println!(
                    "{:?}\t{}\t{path}:{}:{}\t{}",
                    key.sure,
                    key.kind.name(),
                    key.line,
                    key.column,
                    key.shown
                );
            }
        }
    }
    eprintln!(
        "{shown} keys in {files} files, {} MB, {} ms",
        bytes / 1_000_000,
        time.as_millis()
    );
}
