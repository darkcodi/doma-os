//! A home folder as Doma has it, and a service that answers.

use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, chown};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use doma_fanotify::{Answer, Group, Opening};
use rustix::event::{PollFd, PollFlags, poll};

pub const SECRET: &str = "the secret key";
/// The owner, who also runs everything that attacks.
pub const AMBER: u32 = 1000;

/// These tests change the computer they run on, so nothing but the small machine may run them.
pub fn drives() -> Vec<PathBuf> {
    if std::env::var_os("DOMA_TEST_VM").is_none() {
        eprintln!("This runs only in doma-small-vm.");
        return Vec::new();
    }
    let drives = std::env::var_os("DOMA_TEST_DRIVES").expect("no drives");
    let mut drives: Vec<PathBuf> = fs::read_dir(drives)
        .expect("no drives")
        .map(|drive| drive.expect("no drive").path())
        .collect();
    drives.sort();
    drives
}

/// The name of the file system.
pub fn sort(drive: &Path) -> String {
    drive
        .file_name()
        .expect("no name")
        .to_string_lossy()
        .into_owned()
}

pub fn run(program: &str, arguments: &[&str]) {
    let done = Command::new(program)
        .args(arguments)
        .status()
        .expect(program);
    assert!(done.success(), "{program} {arguments:?}");
}

/// The folder `.ssh` of somebody. It is in persistent storage and shows up in the home folder, as `doma-folder-helper` does it.
pub struct Home {
    /// The drive as a whole.
    pub drive: PathBuf,
    /// `/persistent`, a subvolume of its own on Btrfs.
    pub persistent: PathBuf,
    /// Where the owner sees the folder.
    pub ssh: PathBuf,
    /// The same folder in persistent storage.
    pub kept: PathBuf,
    /// Not protected, and in the same file system.
    pub beside: PathBuf,
}

impl Home {
    pub fn new(drive: &Path, name: &str) -> Home {
        let sort = sort(drive);
        let (inside, persistent) = (
            drive.join(name),
            PathBuf::from(format!("/run/{sort}-{name}")),
        );
        fs::create_dir_all(&persistent).unwrap();
        let shown = persistent.to_str().unwrap();
        if sort == "btrfs" {
            run(
                "btrfs",
                &["-q", "subvolume", "create", inside.to_str().unwrap()],
            );
            let device = format!("/dev/disk-{sort}");
            fs::copy("/proc/self/mounts", "/tmp/mounts").unwrap();
            let mounts = fs::read_to_string("/tmp/mounts").unwrap();
            let source = mounts
                .lines()
                .find_map(|line| line.split_once(&format!(" {} ", drive.display())))
                .map_or(device, |(source, _)| source.to_owned());
            let options = format!("subvol={name}");
            run("mount", &["-t", "btrfs", "-o", &options, &source, shown]);
        } else {
            fs::create_dir_all(&inside).unwrap();
            run("mount", &["--bind", inside.to_str().unwrap(), shown]);
        }
        let kept = persistent.join("home/amber/.ssh");
        let beside = persistent.join("home/amber/beside");
        let ssh = PathBuf::from(format!("/home/{sort}-{name}/.ssh"));
        for folder in [&kept, &beside, &ssh, &kept.join("below")] {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(kept.join("id"), SECRET).unwrap();
        fs::write(kept.join("below/id"), SECRET).unwrap();
        let program = kept.join("program");
        fs::write(&program, format!("#!/usr/bin/bash\necho {SECRET}\n")).unwrap();
        fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
        let home = persistent.join("home/amber");
        run("chown", &["-R", "1000:1000", home.to_str().unwrap()]);
        chown(ssh.parent().unwrap(), Some(AMBER), Some(AMBER)).unwrap();
        run(
            "mount",
            &["--bind", kept.to_str().unwrap(), ssh.to_str().unwrap()],
        );
        Home {
            drive: drive.into(),
            persistent,
            ssh,
            kept,
            beside,
        }
    }

    /// The same folder in the drive as a whole, which is a third way to it.
    pub fn whole(&self) -> PathBuf {
        let name = self.persistent.file_name().unwrap().to_string_lossy();
        let name = name.split_once('-').unwrap().1.to_owned();
        self.drive.join(name).join("home/amber/.ssh")
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        for place in [&self.ssh, &self.persistent] {
            _ = Command::new("umount").arg("-l").arg(place).status();
        }
    }
}

/// A thread that answers until this is gone.
pub struct Guard {
    pub group: Arc<Group>,
    /// The process and what it opened, for each answer.
    pub asked: Arc<Mutex<Vec<(i32, PathBuf, Answer)>>>,
    end: Option<std::io::PipeWriter>,
    thread: Option<JoinHandle<()>>,
}

impl Guard {
    /// This process itself may always.
    pub fn start(policy: impl Fn(&Opening) -> Answer + Send + 'static) -> Guard {
        Guard::with(Group::new().expect("no group"), policy)
    }

    pub fn with(group: Group, policy: impl Fn(&Opening) -> Answer + Send + 'static) -> Guard {
        Guard::with_own(group, |_, _| {}, policy)
    }

    fn with_own(
        group: Group,
        own_opening: impl Fn(&Group, &Opening) + Send + 'static,
        policy: impl Fn(&Opening) -> Answer + Send + 'static,
    ) -> Guard {
        let (ends, end) = std::io::pipe().unwrap();
        let group = Arc::new(group);
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (its, note) = (group.clone(), asked.clone());
        let own = std::process::id() as i32;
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
                for opening in its.read().unwrap_or_default() {
                    if opening.pid == own {
                        own_opening(&its, &opening);
                        _ = its.answer(opening.number(), Answer::Allow);
                        continue;
                    }
                    let answer = policy(&opening);
                    _ = its.answer(opening.number(), answer);
                    let name = fs::read_link(format!("/proc/self/fd/{}", opening.number()));
                    let name = name.unwrap_or_default();
                    // Its descriptor is still open here, so the kernel gave its number to nothing else.
                    note.lock().unwrap().push((opening.pid, name, answer));
                }
            }
        });
        Guard {
            group,
            asked,
            end: Some(end),
            thread: Some(thread),
        }
    }

    /// Refuses everybody else, and marks whatever this process opens before it goes on.
    pub fn start_marking(marks: bool) -> Guard {
        Guard::with_own(
            Group::new().expect("no group"),
            move |group, opening| {
                if marks {
                    _ = group.mark_open(&opening.file, doma_fanotify::FILE);
                }
            },
            |_| Answer::Refuse,
        )
    }

    pub fn protect(&self, folder: &Path) -> doma_fanotify::Marked {
        doma_fanotify::mark_all(&self.group, None, rustix::fs::CWD, folder).expect("no marks")
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        // Another thread may have the group, too, and nobody answers any more.
        _ = self.group.unmark_all();
        drop(self.end.take());
        self.thread.take().map(JoinHandle::join);
    }
}

/// Starts `opens` as somebody. What it read, or why not.
pub fn opens(user: u32, way: &str, file: &Path, more: &[&Path]) -> Result<String, String> {
    let program = Path::new(&std::env::var_os("DOMA_TEST_PROGRAMS").unwrap()).join("opens");
    let output = Command::new("timeout")
        .args(["-s", "KILL", "20"])
        .arg(program)
        .arg(way)
        .arg(file)
        .args(more)
        .uid(user)
        .gid(user)
        .current_dir("/")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    match output.status.success() {
        true => Ok(said),
        false if said.is_empty() => Err(format!("{:?}", output.status)),
        false => Err(said.trim_start_matches("no: ").to_owned()),
    }
}
