//! The machine itself: what it starts with, what it shares with this computer, and QEMU around it.
//!
//! The machine has no other way to its host than the folder /out. Whoever writes a command for QEMU into `/out/ask-NAME`, as
//! JSON and in one piece, finds the answer in `/out/answer-NAME`.

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{fs, io};

use doma_preview::qemu::{Control, Trouble, ready};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::Result;

/// Where this computer keeps its kernel and its programs.
struct Computer {
    kernel: PathBuf,
    /// The folder with the version of the kernel as its name.
    modules: PathBuf,
    /// /usr in the machine.
    usr: PathBuf,
    /// The system that runs, on NixOS and so on Doma. Nothing is in the usual folders there, and all programs need /nix.
    system: Option<PathBuf>,
}

impl Computer {
    fn this() -> Result<Computer> {
        let version = kernel();
        let usual = Path::new("/lib/modules").join(&version);
        if usual.exists() {
            return Ok(Computer {
                kernel: usual.join("vmlinuz"),
                modules: usual,
                usr: "/usr".into(),
                system: None,
            });
        }
        let system = Path::new("/run/booted-system").canonicalize()?;
        Ok(Computer {
            kernel: system.join("kernel").canonicalize()?,
            modules: system
                .join("kernel-modules/lib/modules")
                .join(version)
                .canonicalize()?,
            usr: system.join("sw").canonicalize()?,
            system: Some(system),
        })
    }
}

/// What it needs to get to the shared folders.
const TOOLS: [&str; 8] = [
    "bash",
    "chmod",
    "cp",
    "ln",
    "mkdir",
    "modprobe",
    "mount",
    "switch_root",
];
const MODULES: [&str; 3] = ["virtio_pci", "9p", "9pnet_virtio"];
/// How long QEMU may take for an answer, on a computer that has much to do.
const ANSWER: Duration = Duration::from_secs(30);

/// The folders that this computer and the machine have in common.
pub struct Shared {
    folder: TempDir,
    /// /work in the machine, which it can only read.
    work: PathBuf,
    /// /out in the machine.
    out: PathBuf,
    kept: bool,
}

impl Shared {
    pub fn new(keep: Option<&Path>) -> Result<Shared> {
        let folder = tempfile::Builder::new().prefix("doma-vm-").tempdir()?;
        let work = folder.path().join("work");
        fs::create_dir_all(work.join("etc"))?;
        let out = keep.map_or_else(|| folder.path().join("out"), Path::to_owned);
        fs::create_dir_all(&out)?;
        let out = out.canonicalize()?;
        for entry in fs::read_dir(&out)? {
            fs::remove_file(entry?.path())?;
        }
        // Whoever is signed in there writes into it, too.
        fs::set_permissions(&out, fs::Permissions::from_mode(0o777))?;
        Ok(Shared {
            folder,
            work,
            out,
            kept: keep.is_some(),
        })
    }

    /// For what belongs to QEMU alone.
    pub fn folder(&self) -> &Path {
        self.folder.path()
    }

    pub fn write(&self, name: impl AsRef<Path>, content: &str) -> io::Result<()> {
        write(&self.work.join(name), content)
    }

    pub fn copy(&self, from: impl AsRef<Path>, name: impl AsRef<Path>) -> Result {
        let from = from.as_ref();
        if let Some(folder) = name.as_ref().parent() {
            fs::create_dir_all(self.work.join(folder))?;
        }
        fs::copy(from, self.work.join(name)).map_err(|e| format!("{}: {e}", from.display()))?;
        Ok(())
    }

    pub fn link(&self, name: impl AsRef<Path>, target: &str) -> io::Result<()> {
        let name = self.work.join(name);
        if let Some(folder) = name.parent() {
            fs::create_dir_all(folder)?;
        }
        symlink(target, name)
    }

    /// The end of a file that came out, or nothing.
    fn said(&self, name: &str, most: usize) -> String {
        let bytes = fs::read(self.out.join(name)).unwrap_or_default();
        String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(most)..]).into_owned()
    }
}

fn write(path: &Path, content: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, content)?;
    let mode = if content.starts_with("#!") {
        0o755
    } else {
        0o644
    };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

pub struct Machine {
    computer: Computer,
    arguments: Vec<OsString>,
    ports: u32,
}

impl Machine {
    /// `words` are more of them for the kernel.
    pub fn new(words: &str) -> Result<Machine> {
        let computer = Computer::this()?;
        let mut machine = Machine {
            computer,
            arguments: Vec::new(),
            ports: 0,
        };
        machine.add([
            "-enable-kvm",
            "-cpu",
            "host",
            "-m",
            "1536",
            "-smp",
            "2",
            "-machine",
            "q35",
        ]);
        machine.add([
            "-nodefaults",
            "-no-user-config",
            "-no-reboot",
            "-display",
            "none",
            "-vga",
            "none",
        ]);
        let kernel = machine.computer.kernel.clone();
        machine.add(["-kernel".as_ref(), kernel.as_os_str()]);
        let words = format!("console=ttyS0 quiet selinux=0 audit=0 panic=-1 {words}");
        machine.add(["-append", &words]);
        Ok(machine)
    }

    pub fn add<T: AsRef<OsStr>>(&mut self, arguments: impl IntoIterator<Item = T>) {
        let arguments = arguments
            .into_iter()
            .map(|argument| argument.as_ref().to_owned());
        self.arguments.extend(arguments);
    }

    /// A device in a port of its own can say that it remembers everything while the machine sleeps. The drivers of the shared
    /// folders and of the display would otherwise come back to a device that knows nothing any more.
    pub fn plug(&mut self, device: &str) {
        self.ports += 1;
        let number = self.ports;
        let keeps = match device.starts_with("virtio-") {
            true => ",x-pcie-pm-no-soft-reset=on",
            false => "",
        };
        self.add([
            "-device",
            &format!("pcie-root-port,id=port{number},chassis={number},slot={number}"),
        ]);
        self.add(["-device", &format!("{device},bus=port{number}{keeps}")]);
    }

    pub fn share_folder(&mut self, tag: &str, path: &Path, only_to_read: bool) {
        let mut folder = OsString::from(format!(
            "local,id={tag},security_model=none,multidevs=remap,path="
        ));
        folder.push(path);
        folder.push(if only_to_read { ",readonly=on" } else { "" });
        self.add(["-fsdev".as_ref(), folder.as_os_str()]);
        self.plug(&format!("virtio-9p-pci,fsdev={tag},mount_tag={tag}"));
    }

    /// Everything that every machine has.
    pub fn share(&mut self, shared: &Shared) -> Result {
        let usr = self.computer.usr.clone();
        self.share_folder("usr", &usr, true);
        if let Some(system) = &self.computer.system {
            shared.write("has-nix", "")?;
            shared.write("system", &system.to_string_lossy())?;
            self.share_folder("nix", Path::new("/nix"), true);
        }
        self.share_folder("work", &shared.work, true);
        self.share_folder("out", &shared.out, false);
        Ok(())
    }

    /// Runs until the machine turns itself off, and prints what its tests said. `true` if all of them passed.
    pub fn run(mut self, shared: Shared, seconds: u64, wakes: bool) -> Result<bool> {
        let (control, console) = (shared.folder().join("control"), shared.out.join("console"));
        let listener = UnixListener::bind(&control)?;
        self.add([
            "-initrd".as_ref(),
            first_disk(&self.computer, shared.folder())?.as_os_str(),
        ]);
        self.add([
            "-chardev",
            &format!("socket,id=control,path={}", control.display()),
        ]);
        self.add(["-mon", "chardev=control,mode=control"]);
        self.add(["-serial", &format!("file:{}", console.display())]);

        let end = Instant::now() + Duration::from_secs(seconds);
        let asked = Asked::watch(&shared.out)?;
        let mut qemu = Qemu(
            Command::new("qemu-system-x86_64")
                .args(&self.arguments)
                .spawn()?,
        );
        let watched = watch(&mut qemu.0, &listener, &asked, end, wakes);
        drop(qemu);

        print!("{}", shared.said("words", 30_000));
        let code = shared.said("code", 5);
        if code.is_empty() {
            println!(
                "{}\n{}",
                shared.said("console", 6000),
                shared.said("journal", 6000)
            );
            println!("The machine didn't get to the end.");
        }
        let passed = code.trim() == "0";
        // What came out of a failure stays for a look.
        if !passed && !shared.kept {
            println!("More is in {}.", shared.folder.keep().join("out").display());
        }
        watched?;
        Ok(passed)
    }
}

/// Ends with this program.
struct Qemu(Child);

impl Drop for Qemu {
    fn drop(&mut self) {
        _ = self.0.kill();
        _ = self.0.wait();
    }
}

/// Does what the machine asks for, and wakes it when it sleeps if it can't do that by itself.
fn watch(
    qemu: &mut Child,
    listener: &UnixListener,
    asked: &Asked,
    end: Instant,
    wakes: bool,
) -> Result {
    let off = pidfd_open(Pid::from_child(qemu), PidfdFlags::empty())?;
    wait(
        [
            PollFd::new(listener, PollFlags::IN),
            PollFd::new(&off, PollFlags::IN),
        ],
        end,
    )?;
    if ready(&off, Some(Instant::now())) {
        return Err("QEMU doesn't start".into());
    }
    let control = Control::open(listener.accept()?.0, Instant::now() + ANSWER);
    let mut control = control.map_err(|trouble| trouble.to_string())?;
    loop {
        asked.answer(&mut control)?;
        while let Some(event) = control.events.pop_front() {
            if wakes && event["event"] == "SUSPEND" {
                // If it is refused, something else was faster.
                _ = control.call("system_wakeup", json!({}), None, Instant::now() + ANSWER);
            }
        }
        if control.is_closed() || Instant::now() >= end {
            return Ok(());
        }
        let [_, says, _] = wait(
            [
                PollFd::new(&asked.changes, PollFlags::IN),
                PollFd::new(control.socket(), PollFlags::IN),
                PollFd::new(&off, PollFlags::IN),
            ],
            end,
        )?;
        if says {
            control.listen();
        }
    }
}

/// Waits until one of them has something to say, and says which.
fn wait<const N: usize>(mut these: [PollFd; N], end: Instant) -> Result<[bool; N]> {
    let left = end.saturating_duration_since(Instant::now());
    let left = Timespec {
        tv_sec: left.as_secs() as _,
        tv_nsec: left.subsec_nanos() as _,
    };
    match poll(&mut these, Some(&left)) {
        Ok(_) | Err(rustix::io::Errno::INTR) => {}
        Err(e) => return Err(e.into()),
    }
    Ok(these.map(|one| !one.revents().is_empty()))
}

/// What the machine asks for with files.
struct Asked {
    out: PathBuf,
    changes: rustix::fd::OwnedFd,
}

impl Asked {
    fn watch(out: &Path) -> Result<Asked> {
        let changes =
            inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC)?;
        // A question is written under another name first.
        inotify::add_watch(&changes, out, inotify::WatchFlags::MOVED_TO)?;
        Ok(Asked {
            out: out.into(),
            changes,
        })
    }

    fn answer(&self, control: &mut Control) -> Result {
        // Only that there was something counts.
        while rustix::io::read(&self.changes, &mut [0_u8; 4096]).is_ok_and(|length| length > 0) {}
        let mut names: Vec<String> = Vec::new();
        for entry in fs::read_dir(&self.out)? {
            names.extend(entry?.file_name().into_string());
        }
        names.retain(|name| name.starts_with("ask-") && !name.ends_with(".new"));
        names.sort_unstable();
        for name in names {
            let path = self.out.join(&name);
            let mut request: Value = serde_json::from_slice(&fs::read(&path)?)?;
            let mut arguments = request["arguments"].take();
            if arguments.is_null() {
                arguments = json!({});
            }
            // Pictures belong into the same folder, whatever it is called in there.
            if let Some(file) = arguments["filename"]
                .as_str()
                .and_then(|file| Path::new(file).file_name())
            {
                arguments["filename"] = json!(self.out.join(file));
            }
            let command = request["execute"].as_str().unwrap_or_default();
            let answer = match control.call(command, arguments, None, Instant::now() + ANSWER) {
                Ok(answer) => json!({"return": answer}),
                Err(Trouble::Refused(why)) => json!({"error": {"desc": why}}),
                Err(Trouble::Silent) => json!({"error": "the machine is off"}),
            };
            fs::remove_file(&path)?;
            let reply = self.out.join(name.replacen("ask-", "answer-", 1));
            let new = reply.with_added_extension("new");
            fs::write(&new, answer.to_string())?;
            fs::rename(&new, &reply)?;
        }
        Ok(())
    }
}

/// The version of the kernel that runs here.
fn kernel() -> String {
    rustix::system::uname()
        .release()
        .to_string_lossy()
        .into_owned()
}

/// What the machine starts with: just enough to reach the shared folders.
fn first_disk(computer: &Computer, folder: &Path) -> Result<PathBuf> {
    let root = folder.join("first");
    for name in [
        "proc",
        "sys",
        "dev",
        "run",
        "new",
        "tmp",
        "usr/bin",
        "usr/sbin",
        "usr/lib64",
    ] {
        fs::create_dir_all(root.join(name))?;
    }
    symlink("usr/lib64", root.join("lib64"))?;
    symlink("usr/lib", root.join("lib"))?;
    for tool in TOOLS {
        let paths = ["bin", "sbin"].map(|folder| computer.usr.join(folder).join(tool));
        let path = paths
            .iter()
            .find(|path| path.exists())
            .ok_or_else(|| format!("{tool} isn't there"))?;
        let target = root.join("usr/bin").join(tool);
        fs::copy(path, &target)?;
        // Not the rights of its owner, who would be nobody there.
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755))?;
        for library in output("ldd", [path])?
            .split_whitespace()
            .filter(|word| word.starts_with('/'))
        {
            let library = Path::new(library);
            let name = library.file_name().ok_or("a library without a name")?;
            let mut targets = vec![root.join("usr/lib64").join(name)];
            // A program of Nix asks for each one by its whole path.
            if library.starts_with("/nix") {
                targets.push(root.join(library.strip_prefix("/")?));
            }
            for target in targets {
                copied(library, &target)?;
            }
        }
    }
    let kernel = kernel();
    let modules = Path::new("usr/lib/modules").join(&kernel);
    fs::create_dir_all(root.join(&modules))?;
    for entry in fs::read_dir(&computer.modules)? {
        let name = entry?.file_name();
        if name.as_encoded_bytes().starts_with(b"modules.") {
            fs::copy(
                computer.modules.join(&name),
                root.join(&modules).join(&name),
            )?;
        }
    }
    let from = computer
        .system
        .as_deref()
        .map_or("/".into(), |system| system.join("kernel-modules"));
    let from = from.to_string_lossy();
    let real = computer.modules.canonicalize()?;
    for module in MODULES {
        let listed = output(
            "modprobe",
            ["-d", &from, "-S", &kernel, "--show-depends", module],
        )?;
        for path in listed
            .lines()
            .filter_map(|line| line.strip_prefix("insmod "))
        {
            let path = Path::new(path.split(' ').next().unwrap_or_default()).canonicalize()?;
            let target = root.join(&modules).join(path.strip_prefix(&real)?);
            copied(&path, &target)?;
        }
    }
    write(&root.join("init"), include_str!("first.sh"))?;
    let names = Command::new("find")
        .args([".", "-print0"])
        .current_dir(&root)
        .output()?
        .stdout;
    let disk = folder.join("first.cpio");
    let mut cpio = Command::new("cpio");
    cpio.args(["-0", "-o", "-H", "newc", "-R", "0:0", "--quiet"])
        .current_dir(&root);
    fed(&mut cpio, &names, fs::File::create(&disk)?.into())?;
    Ok(disk)
}

/// Several tools need the same file, and in the store of Nix nobody may write to it.
fn copied(from: &Path, to: &Path) -> Result {
    if !to.exists() {
        fs::create_dir_all(to.parent().ok_or("a file without a folder")?)?;
        fs::copy(from, to)?;
    }
    Ok(())
}

/// What a program says.
pub fn output<T: AsRef<OsStr>>(
    program: &str,
    arguments: impl IntoIterator<Item = T>,
) -> Result<String> {
    let mut command = Command::new(program);
    let output = command
        .args(arguments)
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !output.status.success() {
        return Err(format!("{program} failed").into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Runs a program that gets this to read.
pub fn give<T: AsRef<OsStr>>(
    program: &str,
    arguments: impl IntoIterator<Item = T>,
    input: &[u8],
    to: Stdio,
) -> Result {
    fed(Command::new(program).args(arguments), input, to)
}

fn fed(command: &mut Command, input: &[u8], to: Stdio) -> Result {
    let failed = format!("{} failed", command.get_program().display());
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(to)
        .spawn()
        .map_err(|e| format!("{failed}: {e}"))?;
    child
        .stdin
        .take()
        .ok_or("nothing to write to")?
        .write_all(input)?;
    if !child.wait()?.success() {
        return Err(failed.into());
    }
    Ok(())
}
