//! Temporary places for screens, and ways to wait for what they do.
#![allow(dead_code)]

use doma_screens::{Compositor, Create, Fixture, SandboxMode, ScreenInfo, Screens};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::inotify;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tempfile::TempDir;

pub struct Place {
    pub folder: TempDir,
    pub screens: Screens,
    pub programs: PathBuf,
}

pub fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn fixture(name: &str) -> Fixture {
    Fixture::named(&repository().join("tests/fixtures"), name).unwrap()
}

pub fn compositor() -> Compositor {
    Compositor {
        command: vec![env!("CARGO_BIN_EXE_doma-fake-screen").into()],
        owner_socket: true,
        session: false,
    }
}

impl Place {
    pub fn new() -> Place {
        // Sockets have short paths, and the temporary folder of a test run can be deep.
        let folder = tempfile::Builder::new()
            .prefix("ds-")
            .rand_bytes(5)
            .tempdir()
            .unwrap();
        let programs = folder.path().join("bin");
        fs::create_dir(&programs).unwrap();
        // The fake screen draws the windows of this one. What counts is that there is a process.
        write_program(&programs.join("doma-explorer"), "exec sleep 1000000");
        Place {
            screens: Screens::at(folder.path().join("r"), folder.path().join("s")),
            programs,
            folder,
        }
    }

    pub fn create(&self, name: &str, fixture_name: &str) -> Create {
        let mut create = Create::new(name, fixture(fixture_name), compositor());
        create.programs.push(self.programs.clone());
        create.sandbox = SandboxMode::Required;
        create
    }

    /// Nothing of any screen is left.
    pub fn is_empty(&self) {
        for name in ["r", "s"] {
            let path = self.folder.path().join(name);
            assert!(
                !path.exists(),
                "{} is still there: {:?}",
                path.display(),
                fs::read_dir(&path)
            );
        }
    }
}

/// A test that fails leaves its screens open. They must not outlive it.
impl Drop for Place {
    fn drop(&mut self) {
        for screen in self.screens.list().unwrap_or_default() {
            let _ = self.screens.destroy(&screen.name);
        }
    }
}

pub fn write_program(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Reads a file as soon as it has been moved into place.
pub fn wait_for_file(path: &Path) -> String {
    let watch = inotify::init(inotify::CreateFlags::CLOEXEC).unwrap();
    inotify::add_watch(
        &watch,
        path.parent().unwrap(),
        inotify::WatchFlags::MOVED_TO,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(text) = fs::read_to_string(path) {
            return text;
        }
        wait(&watch, deadline, &format!("{} never came", path.display()));
        let mut buffer = [std::mem::MaybeUninit::uninit(); 4096];
        let _ = inotify::Reader::new(&watch, &mut buffer).next();
    }
}

pub fn wait_for_end(info: &ScreenInfo) {
    let pid = rustix::process::Pid::from_raw(info.pid.cast_signed()).unwrap();
    if let Ok(process) = rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()) {
        wait(
            &process,
            Instant::now() + Duration::from_secs(30),
            "the screen didn't end",
        );
    }
}

fn wait(fd: &impl std::os::fd::AsFd, deadline: Instant, otherwise: &str) {
    let left = deadline.saturating_duration_since(Instant::now());
    let limit = rustix::time::Timespec {
        tv_sec: left.as_secs().cast_signed(),
        tv_nsec: 0,
    };
    let ready = poll(&mut [PollFd::new(fd, PollFlags::IN)], Some(&limit)).unwrap();
    assert_eq!(ready, 1, "{otherwise}");
}

/// How many processes have this in their environment.
pub fn processes_with(entry: &str) -> usize {
    fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| fs::read(e.path().join("environ")).ok())
        .filter(|environment| {
            environment
                .split(|b| *b == 0)
                .any(|e| e == entry.as_bytes())
        })
        .count()
}
