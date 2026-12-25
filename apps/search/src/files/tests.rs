//! With real folders, because the kernel's part in this can't be made up.

use super::*;
use std::fs;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

struct Disk {
    folder: tempfile::TempDir,
    files: Files,
    answers: Receiver<Found>,
    request: u64,
}

impl Disk {
    fn new(paths: &[&str], limits: Limits) -> Disk {
        let folder = tempfile::tempdir().unwrap();
        for path in paths {
            make(folder.path(), path);
        }
        let (tell, answers) = channel();
        let files = Files::start(folder.path().into(), limits, move |found| {
            let _ = tell.send(found);
        })
        .unwrap();
        Disk {
            folder,
            files,
            answers,
            request: 0,
        }
    }

    /// Asks and waits until the answer is this one.
    fn expect(&mut self, typed: &str, paths: &[&str]) {
        self.request += 1;
        self.files
            .ask(self.request, Query::new(typed), HashMap::new());
        self.wait_for(paths);
    }

    fn wait_for(&mut self, paths: &[&str]) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut last = None;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.answers.recv_timeout(left) {
                Ok(found) if found.request == self.request => {
                    let mut now: Vec<String> = found.hits.into_iter().map(|h| h.path).collect();
                    now.sort();
                    if found.complete && now == paths {
                        return;
                    }
                    last = Some(now);
                }
                Ok(_) => {}
                Err(_) => panic!("wanted {paths:?}, got {last:?}"),
            }
        }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }
}

/// `a/b/` is a folder, `a/b` a file.
fn make(home: &Path, path: &str) {
    let full = home.join(path);
    if path.ends_with('/') {
        fs::create_dir_all(full).unwrap();
    } else {
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, "").unwrap();
    }
}

#[test]
fn finds_what_is_there() {
    let mut disk = Disk::new(
        &[
            "Projects/blocks.blend",
            "Projects/film/robot.blend",
            "Projects/blueprints/",
            "notes.txt",
        ],
        Limits::default(),
    );
    disk.expect(
        "bl",
        &[
            "~/Projects/blocks.blend",
            "~/Projects/blueprints",
            "~/Projects/film/robot.blend",
        ],
    );
    disk.expect("nothing like it", &[]);
}

#[test]
fn leaves_out_what_nobody_looks_for() {
    let mut disk = Disk::new(
        &[
            ".config/secret-app/apple.toml",
            ".apple",
            "web/node_modules/apple/index.js",
            "code/target/CACHEDIR.TAG",
            "code/target/debug/apple",
            "apple.txt",
        ],
        Limits::default(),
    );
    disk.expect("apple", &["~/.apple", "~/apple.txt"]);
    disk.expect("target", &["~/code/target"]);
    disk.expect(".config", &["~/.config"]);
}

#[test]
fn follows_changes() {
    let mut disk = Disk::new(&["a/one.txt"], Limits::default());
    disk.expect("one", &["~/a/one.txt"]);

    // The same question gets a new answer by itself.
    make(disk.folder.path(), "a/b/c/one-more.txt");
    disk.wait_for(&["~/a/b/c/one-more.txt", "~/a/one.txt"]);

    fs::rename(disk.path("a/b"), disk.path("moved")).unwrap();
    disk.wait_for(&["~/a/one.txt", "~/moved/c/one-more.txt"]);

    // The moved folder is still followed.
    fs::write(disk.path("moved/c/one-again"), "").unwrap();
    disk.wait_for(&[
        "~/a/one.txt",
        "~/moved/c/one-again",
        "~/moved/c/one-more.txt",
    ]);

    fs::remove_dir_all(disk.path("moved")).unwrap();
    fs::remove_file(disk.path("a/one.txt")).unwrap();
    disk.wait_for(&[]);

    // A file where a folder was.
    fs::write(disk.path("moved"), "").unwrap();
    disk.expect("moved", &["~/moved"]);
}

#[test]
fn a_folder_that_becomes_a_cache_is_emptied() {
    let mut disk = Disk::new(&["build/apple"], Limits::default());
    disk.expect("apple", &["~/build/apple"]);
    fs::write(
        disk.path("build/CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55",
    )
    .unwrap();
    disk.wait_for(&[]);
    disk.expect("build", &["~/build"]);
}

#[test]
fn many_changes_at_once_are_all_seen() {
    let mut disk = Disk::new(&["x"], Limits::default());
    disk.expect("last", &[]);
    for n in 0..3000 {
        fs::write(disk.path(&format!("file-{n}")), "").unwrap();
    }
    for n in 0..3000 {
        fs::remove_file(disk.path(&format!("file-{n}"))).unwrap();
    }
    fs::write(disk.path("last-one"), "").unwrap();
    disk.expect("last", &["~/last-one"]);
    disk.expect("file", &[]);
}

#[test]
fn a_limit_leaves_out_the_deepest() {
    let mut disk = Disk::new(
        &[
            "apple-1",
            "one/apple-2",
            "one/two/apple-3",
            "one/two/three/apple-4",
        ],
        Limits { names: 7, hits: 9 },
    );
    disk.expect(
        "apple",
        &["~/apple-1", "~/one/apple-2", "~/one/two/apple-3"],
    );
}

#[test]
fn links_are_found_but_not_followed() {
    let disk = tempfile::tempdir().unwrap();
    make(disk.path(), "outside/apple.txt");
    let mut home = Disk::new(&["pears/apple.txt"], Limits::default());
    std::os::unix::fs::symlink(home.path("pears"), home.path("link-to-pears")).unwrap();
    std::os::unix::fs::symlink(".", home.path("pears/circle")).unwrap();
    std::os::unix::fs::symlink(disk.path().join("outside"), home.path("outside")).unwrap();
    home.expect("circle", &["~/pears/circle"]);
    home.expect("apple", &["~/pears/apple.txt"]);
    home.expect("outside", &["~/outside"]);
}

#[test]
fn what_was_chosen_before_comes_first() {
    let disk = Disk::new(&["bla.txt", "a/b/c/blend.txt"], Limits::default());
    let chosen = HashMap::from([("~/a/b/c/blend.txt".to_string(), 300)]);
    disk.files.ask(7, Query::new("bl"), chosen);
    let found = std::iter::repeat_with(|| disk.answers.recv_timeout(Duration::from_secs(20)))
        .find_map(|found| Some(found.unwrap()).filter(|f| f.complete))
        .unwrap();
    assert_eq!(found.request, 7);
    assert_eq!(found.hits[0].path, "~/a/b/c/blend.txt");
}

#[test]
fn it_ends_when_nobody_needs_it() {
    let disk = Disk::new(&["a"], Limits::default());
    drop(disk.files);
    // The thread is gone once its end of the channel is.
    while disk.answers.recv_timeout(Duration::from_secs(20)).is_ok() {}
    assert!(matches!(
        disk.answers.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Disconnected)
    ));
}
