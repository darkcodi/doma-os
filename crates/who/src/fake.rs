//! A made-up `/proc`, program by program.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

/// One process as it should look.
#[derive(Debug, Clone)]
pub struct Made<'a> {
    pub pid: i32,
    pub parent: i32,
    /// What the kernel calls it. Empty for the name of the file.
    pub name: &'a str,
    /// Empty for a program whose file nobody may know.
    pub file: &'a str,
    pub words: &'a [&'a str],
    pub folder: &'a str,
    /// 0 for none.
    pub terminal: i32,
    /// Its job. 0 for one of its own.
    pub group: i32,
    /// The first process in its terminal. 0 for itself.
    pub session: i32,
    pub foreground: i32,
    pub start: u64,
    pub unit: &'a str,
    /// How many bytes it may have in message queues.
    pub limit: u64,
    pub environment: &'a [&'a str],
    /// 0 for root.
    pub user: u32,
}

impl Default for Made<'_> {
    fn default() -> Self {
        Made {
            pid: 0,
            parent: 1,
            name: "",
            file: "",
            words: &[],
            folder: "/home/sam",
            terminal: 0,
            group: 0,
            session: 0,
            foreground: -1,
            start: 0,
            unit: "session-3.scope",
            limit: 819_200,
            environment: &[],
            user: 1000,
        }
    }
}

pub fn write(proc: &Path, all: &[Made<'_>]) {
    for made in all {
        let folder = proc.join(made.pid.to_string());
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let name = match made.name {
            "" => Path::new(made.file).file_name().unwrap().to_str().unwrap(),
            name => name,
        };
        let name: String = name.chars().take(15).collect();
        let or = |number: i32, other: i32| if number == 0 { other } else { number };
        let start = if made.start == 0 {
            made.pid as u64
        } else {
            made.start
        };
        let stat = format!(
            "{} ({name}) S {} {} {} {} {} 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0",
            made.pid,
            made.parent,
            or(made.group, made.pid),
            or(made.session, made.pid),
            made.terminal,
            made.foreground,
        );
        fs::write(folder.join("stat"), stat).unwrap();
        let users = format!("Name:\t{name}\nUid:\t{0}\t{0}\t{0}\t{0}\n", made.user);
        fs::write(folder.join("status"), users).unwrap();
        let words: String = made.words.iter().map(|word| format!("{word}\0")).collect();
        fs::write(folder.join("cmdline"), words).unwrap();
        let lines: String = made
            .environment
            .iter()
            .map(|line| format!("{line}\0"))
            .collect();
        fs::write(folder.join("environ"), lines).unwrap();
        fs::write(
            folder.join("cgroup"),
            format!("0::/user.slice/{}\n", made.unit),
        )
        .unwrap();
        let limits = format!(
            "Max msgqueue size         {0}               {0}               bytes     \n",
            made.limit
        );
        fs::write(folder.join("limits"), limits).unwrap();
        if !made.file.is_empty() {
            symlink(made.file, folder.join("exe")).unwrap();
        }
        symlink(made.folder, folder.join("cwd")).unwrap();
    }
}

/// The number of a terminal such as `/dev/pts/0`.
pub const TERMINAL: i32 = 34816;
/// Doma's session, where everything on the desktop comes from.
pub const SESSION: i32 = 2235;
/// The shell in a tab of Terminal. A command in it has [`TERMINAL`], and itself as the job with the keyboard.
pub const SHELL: i32 = 2925;

/// From the start of the computer to a shell in Terminal, whose keyboard the job `foreground` has.
pub fn terminal(foreground: i32) -> Vec<Made<'static>> {
    vec![
        Made {
            pid: 1719,
            name: "greetd",
            user: 0,
            ..Made::default()
        },
        Made {
            pid: 2155,
            parent: 1719,
            name: "greetd",
            user: 0,
            ..Made::default()
        },
        Made {
            pid: SESSION,
            parent: 2155,
            file: "/nix/store/x-doma/bin/doma-session-manager",
            words: &["doma-session-manager"],
            ..Made::default()
        },
        Made {
            pid: 2923,
            parent: SESSION,
            file: "/nix/store/x-doma/bin/doma-terminal",
            words: &["doma-terminal"],
            unit: "app-doma-terminal-2923.scope",
            ..Made::default()
        },
        Made {
            pid: SHELL,
            parent: 2923,
            file: "/nix/store/b-bash/bin/bash",
            words: &["bash"],
            folder: "/home/sam/Projects/doma-os",
            terminal: TERMINAL,
            foreground,
            ..Made::default()
        },
    ]
}

/// Claude Code in that shell, and `sudo` that it runs with this number.
pub fn claude(sudo: i32) -> Vec<Made<'static>> {
    let made = |pid, parent, file, words| Made {
        pid,
        parent,
        file,
        words,
        folder: "/home/sam/Projects/doma-os",
        ..Made::default()
    };
    let mut all = terminal(CLAUDE);
    all.push(Made {
        terminal: TERMINAL,
        foreground: CLAUDE,
        ..made(
            CLAUDE,
            SHELL,
            "/nix/store/c-claude-code-2.1.331/bin/.claude-wrapped",
            &["claude"],
        )
    });
    let shell = CLAUDE + 1;
    all.push(made(
        shell,
        CLAUDE,
        "/nix/store/b-bash/bin/bash",
        &["bash", "-c", "sudo systemctl restart tailscaled"],
    ));
    all.push(made(
        sudo,
        shell,
        "/run/wrappers/bin/sudo",
        &["sudo", "systemctl", "restart", "tailscaled"],
    ));
    all
}

/// Claude Code in [`claude`].
pub const CLAUDE: i32 = 3100;

/// A folder with these processes.
pub fn proc(folder: &Path, all: &[Made<'_>]) -> PathBuf {
    let proc = folder.join("proc");
    write(&proc, all);
    proc
}

/// Puts a process into a user namespace, such as `user:[4026531837]`. Without that, the kernel doesn't say.
pub fn namespace(proc: &Path, process: &str, name: &str) {
    let place = proc.join(process).join("ns");
    fs::create_dir_all(&place).unwrap();
    symlink(name, place.join("user")).unwrap();
}
