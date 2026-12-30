//! How long a new file is without a mark of its own, and whether somebody can use that.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, PipeWriter, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use doma_fanotify::{Arrivals, FILE, FOLDER, mark_all};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::CWD;

use crate::common::{AMBER, Guard, Home, SECRET, drives, opens, sort};

const TIMES: usize = 500;

/// Marks what is new as soon as it is told, and says when. It ends with this, because marks without somebody who answers would
/// hold everybody.
struct Watch {
    arrivals: Arc<Arrivals>,
    done: Arc<Mutex<HashMap<String, Instant>>>,
    end: Option<PipeWriter>,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    fn start(guard: &Guard, home: &Home) -> Watch {
        let place = File::open(&home.persistent).unwrap();
        let arrivals = Arc::new(Arrivals::new(place.into()).expect("no arrivals"));
        let done = Arc::new(Mutex::new(HashMap::new()));
        let (ends, end) = std::io::pipe().unwrap();
        let (its, note, group) = (arrivals.clone(), done.clone(), guard.group.clone());
        let thread = std::thread::spawn(move || {
            loop {
                let mut wait = [
                    PollFd::new(&*its, PollFlags::IN),
                    PollFd::new(&ends, PollFlags::IN),
                ];
                poll(&mut wait, None).unwrap();
                if !wait[1].revents().is_empty() {
                    return;
                }
                for arrival in its.read().unwrap_or_default() {
                    _ = mark_all(
                        &group,
                        Some(&its),
                        &arrival.folder,
                        Path::new(&arrival.name),
                    );
                    let name = arrival.name.to_string_lossy().into_owned();
                    note.lock().unwrap().insert(name, Instant::now());
                }
            }
        });
        Watch {
            arrivals,
            done,
            end: Some(end),
            thread: Some(thread),
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        drop(self.end.take());
        self.thread.take().map(JoinHandle::join);
    }
}

fn median(mut times: Vec<Duration>) -> String {
    times.sort();
    match times[..] {
        [] => "nothing".to_owned(),
        _ => format!(
            "median {:?}, 99 % within {:?}, longest {:?}",
            times[times.len() / 2],
            times[times.len() * 99 / 100],
            times[times.len() - 1]
        ),
    }
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn new_files_and_folders() {
    for drive in drives() {
        let home = Home::new(&drive, "new");
        println!("\n{}", sort(&drive));
        for (marks_on_opening, arrivals) in
            [(false, false), (false, true), (true, false), (true, true)]
        {
            let guard = Guard::start_marking(marks_on_opening);
            let watched = arrivals.then(|| Watch::start(&guard, &home));
            let its = watched.as_ref().map(|watch| &*watch.arrivals);
            mark_all(&guard.group, its, CWD, &home.ssh).unwrap();

            let end = home.beside.join("end");
            let program = Path::new(&std::env::var_os("DOMA_TEST_PROGRAMS").unwrap()).join("opens");
            let mut racer = Command::new(program)
                .arg("race")
                .arg(home.kept.join("race"))
                .arg(&home.beside)
                .arg(&end)
                .uid(AMBER)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut said = BufReader::new(racer.stdout.take().unwrap());
            said.read_line(&mut String::new()).unwrap();
            let mut made = HashMap::new();
            for time in 1..=TIMES {
                let name = format!("race.{time}");
                let mut file = File::create(home.kept.join(&name)).unwrap();
                made.insert(name, Instant::now());
                file.write_all(SECRET.as_bytes()).unwrap();
                std::thread::sleep(Duration::from_millis(3));
            }
            fs::write(&end, "").unwrap();
            let mut won = String::new();
            said.read_to_string(&mut won).unwrap();
            racer.wait().unwrap();
            fs::remove_file(&end).unwrap();
            println!("  marks on opening: {marks_on_opening}, told of new files: {arrivals}");
            println!("    whoever was waiting for the file opened {}", won.trim());
            if let Some(watch) = &watched {
                let done = watch.done.lock().unwrap();
                let times = made
                    .iter()
                    .filter_map(|(name, made)| done.get(name).map(|done| *done - *made));
                println!("    a mark after {}", median(times.collect()));
                // Folders in folders, made by somebody else and in one go. The last one comes from outside.
                fs::create_dir_all(home.kept.join("a/b/c")).unwrap();
                fs::write(home.kept.join("a/b/c/id"), SECRET).unwrap();
                fs::create_dir_all(home.beside.join("outside/below")).unwrap();
                fs::write(home.beside.join("outside/below/id"), SECRET).unwrap();
                fs::rename(home.beside.join("outside"), home.kept.join("outside")).unwrap();
                fs::write(home.beside.join("other"), SECRET).unwrap();
                fs::rename(home.beside.join("other"), home.kept.join("id")).unwrap();
                drop(done);
                std::thread::sleep(Duration::from_millis(300));
                for (name, way) in [
                    ("a/b/c/id", "link-made-now"),
                    ("outside/below/id", "plain"),
                    ("id", "moved"),
                ] {
                    let said = opens(AMBER, way, &home.kept.join(name), &[&home.beside]);
                    println!("    {name}, {way}: {said:?}");
                    assert!(said.is_err());
                }
                for name in ["a", "outside"] {
                    fs::remove_dir_all(home.kept.join(name)).unwrap();
                }
            }
            for time in 1..=TIMES {
                fs::remove_file(home.kept.join(format!("race.{time}"))).unwrap();
            }
        }
    }
}

/// Marks on mounts would cost nothing at all, but somebody else's mounts have none.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_mark_on_a_mount_is_not_enough() {
    for drive in drives() {
        let home = Home::new(&drive, "mount");
        let guard = Guard::start(|_| doma_fanotify::Answer::Refuse);
        guard.group.mark_mount(&home.ssh, FILE).unwrap();
        let said = |way, file: &Path| opens(AMBER, way, file, &[&home.beside]);
        println!("\n{}, one mark on the mount", sort(&drive));
        for (name, way, file) in [
            ("by its name", "plain", home.ssh.join("below/id")),
            ("in persistent storage", "plain", home.kept.join("below/id")),
            (
                "covered in a room",
                "covered-in-room",
                home.ssh.join("below/id"),
            ),
        ] {
            println!("  {name:30} {:?}", said(way, &file));
        }
    }
}

/// A folder has a mark, and its files have none.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn marks_only_on_folders() {
    for drive in drives() {
        let home = Home::new(&drive, "folders");
        let guard = Guard::start(|_| doma_fanotify::Answer::Refuse);
        for folder in [&home.ssh, &home.ssh.join("below")] {
            guard.group.mark(CWD, folder, FOLDER).unwrap();
        }
        println!("\n{}, marks on folders only", sort(&drive));
        for (name, way, file) in [
            ("by its name", "plain", home.ssh.join("id")),
            ("in persistent storage", "plain", home.kept.join("id")),
            ("a new link", "link-made-now", home.kept.join("id")),
            ("moved away first", "moved", home.kept.join("id")),
            (
                "a new link, home folder",
                "link-made-now",
                home.ssh.join("id"),
            ),
            ("moved away, home folder", "moved", home.ssh.join("id")),
            (
                "the same within the mount",
                "moved",
                home.ssh.join("below/id"),
            ),
            (
                "its folder moved away",
                "folder-moved",
                home.kept.join("id"),
            ),
            ("covered in a room", "covered-in-room", home.ssh.join("id")),
            (
                "overlayfs in a room",
                "overlay-in-room",
                home.ssh.join("id"),
            ),
            (
                "overlayfs that copies up",
                "overlay-copies-up",
                home.ssh.join("id"),
            ),
        ] {
            println!(
                "  {name:30} {:?}",
                opens(AMBER, way, &file, &[&home.beside])
            );
        }
    }
}
