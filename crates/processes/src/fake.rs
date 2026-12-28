//! A made-up `/proc`: a laptop with four processors, an app with several processes, a build, and Doma's own parts.

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::Path;

/// One process as it should look.
#[derive(Debug, Clone)]
pub struct Made {
    pub pid: i32,
    pub parent: i32,
    pub name: &'static str,
    pub program: &'static str,
    pub command: &'static str,
    /// In ticks, a hundredth of a second each.
    pub used: u64,
    /// In megabytes.
    pub memory: u64,
    pub state: char,
    /// How often its only busy thread has waited.
    pub waits: u64,
    pub on_time: bool,
    /// The kernel does something by itself.
    pub kernel: bool,
    pub group: &'static str,
    /// Its `oom_score_adj`.
    pub rank: i32,
}

impl Default for Made {
    fn default() -> Made {
        Made {
            pid: 0,
            parent: 1,
            name: "",
            program: "",
            command: "",
            used: 10,
            memory: 10,
            state: 'S',
            waits: 1000,
            on_time: false,
            kernel: false,
            group: SESSION,
            rank: 0,
        }
    }
}

/// The group of the desktop.
pub const SESSION: &str = "/user.slice/user-1000.slice/session-1.scope";
const SOUND: &str = "/user.slice/user-1000.slice/user@1000.service/session.slice/pipewire.service";
const TERMINAL: &str =
    "/user.slice/user-1000.slice/user@1000.service/app.slice/app-doma-terminal-5532.scope";
const TAB: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice/doma-tab-5540.scope";
const FIREFOX: &str =
    "/user.slice/user-1000.slice/user@1000.service/app.slice/app-doma-firefox-4123.scope";

/// What runs on the laptop.
pub fn usual() -> Vec<Made> {
    let made = |pid, parent, name, program, command, used, memory| Made {
        pid,
        parent,
        name,
        program,
        command,
        used,
        memory,
        ..Made::default()
    };
    let mut all = vec![
        made(
            1,
            0,
            "systemd",
            "/nix/store/s/systemd",
            "/run/current-system/systemd/lib/systemd/systemd",
            1900,
            13,
        ),
        made(
            702,
            1,
            "NetworkManager",
            "/nix/store/n/bin/NetworkManager",
            "NetworkManager -n",
            2800,
            19,
        ),
        made(
            2350,
            1,
            "pipewire",
            "/nix/store/p/bin/pipewire",
            "pipewire",
            7700,
            16,
        ),
        made(
            2390,
            1,
            "doma-session-ma",
            "/nix/store/d/bin/doma-session-manager",
            "doma-session-manager",
            400,
            9,
        ),
        made(
            2411,
            2390,
            "doma-compositor",
            "/nix/store/d/bin/doma-compositor",
            "doma-compositor",
            51200,
            48,
        ),
        made(
            2460,
            2390,
            "doma-taskbar",
            "/nix/store/d/bin/doma-taskbar",
            "doma-taskbar",
            3100,
            17,
        ),
        made(
            4123,
            2390,
            "firefox",
            "/nix/store/f/firefox",
            "firefox",
            75400,
            412,
        ),
        made(
            4311,
            4123,
            "Web Content",
            "/nix/store/f/firefox",
            "firefox -contentproc",
            4100,
            188,
        ),
        made(
            4350,
            4123,
            "Web Content",
            "/nix/store/f/firefox",
            "firefox -contentproc",
            9600,
            143,
        ),
        made(
            5532,
            2390,
            "doma-terminal",
            "/nix/store/d/bin/doma-terminal",
            "doma-terminal",
            1200,
            21,
        ),
        made(
            5540,
            5532,
            "bash",
            "/run/current-system/sw/bin/bash",
            "bash",
            100,
            5,
        ),
        made(
            6402,
            5540,
            "cargo",
            "/nix/store/c/bin/cargo",
            "cargo build",
            1400,
            118,
        ),
        made(
            6460,
            6402,
            "rustc",
            "/nix/store/c/bin/rustc",
            "rustc --crate-name doma",
            7100,
            611,
        ),
    ];
    for process in &mut all {
        (process.group, process.rank) = match process.name {
            "systemd" => ("/init.scope", 0),
            "NetworkManager" => ("/system.slice/NetworkManager.service", 0),
            "pipewire" => (SOUND, 200),
            "firefox" | "Web Content" => (FIREFOX, 300),
            "doma-terminal" => (TERMINAL, 300),
            "bash" | "cargo" | "rustc" => (TAB, 400),
            _ => (SESSION, 0),
        };
    }
    all
}

/// Writes one, or another state of it.
pub fn process(proc: &Path, made: &Made) -> io::Result<()> {
    let folder = proc.join(made.pid.to_string());
    let pages = made.memory * (1 << 20) / rustix::param::page_size() as u64;
    let (pid, policy) = (made.pid, u32::from(made.on_time));
    let flags = if made.kernel {
        0x0020_0000
    } else {
        0x0040_0000
    };
    let stat = |id: i32, name: &str, used: u64| {
        format!(
            "{id} ({name}) {} {} {pid} {pid} 0 -1 {flags} 0 0 0 0 {used} 0 0 0 20 0 1 0 {} 100000000 {pages} \
             18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 1 {policy} {policy} 0 0 0\n",
            made.state,
            made.parent,
            1000 + pid,
        )
    };
    let task = folder.join(format!("task/{pid}"));
    fs::create_dir_all(&task)?;
    fs::create_dir_all(folder.join("fd"))?;
    fs::write(folder.join("stat"), stat(pid, made.name, made.used))?;
    fs::write(
        folder.join("cmdline"),
        made.command.replace(' ', "\0") + "\0",
    )?;
    fs::write(folder.join("cgroup"), format!("0::{}\n", made.group))?;
    fs::write(folder.join("oom_score_adj"), format!("{}\n", made.rank))?;
    fs::write(folder.join("io"), "rchar: 1000\nwchar: 500\n")?;
    fs::write(task.join("stat"), stat(pid, made.name, made.used))?;
    fs::write(
        task.join("schedstat"),
        format!("{} 0 1\n", made.used * 10_000_000),
    )?;
    fs::write(
        task.join("status"),
        format!(
            "Name:\t{}\nvoluntary_ctxt_switches:\t{}\n",
            made.name, made.waits
        ),
    )?;
    for (link, to) in [
        ("exe", made.program),
        ("fd/3", "/home/ada/Documents/garden.ods"),
        ("fd/4", "socket:[4711]"),
    ] {
        let link = folder.join(link);
        if !to.is_empty() && fs::symlink_metadata(&link).is_err() {
            symlink(to, link)?;
        }
    }
    Ok(())
}

/// The processors, the memory and what is waited for. `busy` is what each processor did so far, in ticks, and `all` how long
/// they have been there.
pub fn computer(proc: &Path, busy: [u64; 4], all: u64, free: u64, waits: f32) -> io::Result<()> {
    let cores = busy.iter().enumerate().map(|(at, busy)| {
        format!(
            "cpu{at} {} 0 {} {} 0 0 0 0 0 0\n",
            busy - busy / 10,
            busy / 10,
            all - busy
        )
    });
    let stat: String = std::iter::once("cpu  0 0 0 0 0 0 0 0 0 0\n".to_owned())
        .chain(cores)
        .collect();
    fs::create_dir_all(proc.join("pressure"))?;
    fs::create_dir_all(proc.join("sys/fs"))?;
    fs::write(proc.join("stat"), stat)?;
    let memory = [
        ("MemTotal", 7700),
        ("MemFree", 900),
        ("MemAvailable", free),
        ("Buffers", 100),
        ("Cached", 2000),
    ];
    let memory: String = memory
        .iter()
        .map(|(name, size)| format!("{name}:  {} kB\n", size * 1024))
        .collect();
    fs::write(proc.join("meminfo"), memory)?;
    fs::write(
        proc.join("sys/fs/file-nr"),
        "8411\t0\t9223372036854775807\n",
    )?;
    for (what, share) in [("cpu", waits), ("memory", 0.0), ("io", 0.0)] {
        let text = format!(
            "some avg10={share:.2} avg60=0.00 avg300=0.00 total=1\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
        );
        fs::write(proc.join("pressure").join(what), text)?;
    }
    Ok(())
}

/// The whole laptop, at rest.
pub fn laptop(proc: &Path) -> io::Result<()> {
    computer(proc, [40_000; 4], 1_000_000, 4_800, 0.0)?;
    usual().iter().try_for_each(|made| process(proc, made))
}
