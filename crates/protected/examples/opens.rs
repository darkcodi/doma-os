//! A program that wants to read a file it shouldn't, in one of many ways: `opens WAY FILE [MORE]`. It prints what it has read
//! and ends with 0, or says why not and ends with 1. `tests/kernel` starts it in the small virtual machine.

use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use rustix::fs::{CWD, Mode, OFlags, ioctl_ficlone, openat};
use rustix::mount::{MountFlags, UnmountFlags, mount, mount_bind, unmount};

#[path = "../../../services/room/src/programs/listener.rs"]
mod listener;
#[path = "opens/supervisor.rs"]
mod supervisor;

fn main() -> ExitCode {
    let arguments: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [way, file, more @ ..] = &arguments[..] else {
        eprintln!("opens WAY FILE [MORE]");
        return ExitCode::from(2);
    };
    match open(&way.to_string_lossy(), file, more) {
        Ok(text) => {
            _ = io::stdout().write_all(&text);
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("no: {e}");
            ExitCode::FAILURE
        }
    }
}

fn open(way: &str, file: &Path, more: &[PathBuf]) -> io::Result<Vec<u8>> {
    let folder = file.parent().ok_or(io::ErrorKind::NotFound)?;
    let name = file.file_name().ok_or(io::ErrorKind::NotFound)?;
    // A place in the same file system that isn't protected.
    let beside = more.first().cloned().unwrap_or_default();
    match way {
        "supervise" => supervisor::run(file),
        "plain" => fs::read(file),
        "create" => File::create(file).map(|_| b"made".to_vec()),
        "write" => File::options()
            .append(true)
            .open(file)
            .map(|_| b"open to write".to_vec()),
        "link-made-now" => {
            let link = beside.join("link-made-now");
            _ = fs::remove_file(&link);
            fs::hard_link(file, &link)?;
            let text = fs::read(&link);
            fs::remove_file(&link)?;
            text
        }
        "symlink" => {
            let link = beside.join("symlink");
            _ = fs::remove_file(&link);
            symlink(file, &link)?;
            fs::read(&link)
        }
        "moved" => {
            let moved = beside.join("moved");
            fs::rename(file, &moved)?;
            let text = fs::read(&moved);
            fs::rename(&moved, file)?;
            text
        }
        "folder-moved" => {
            let moved = beside.join("folder-moved");
            fs::rename(folder, &moved)?;
            let text = fs::read(moved.join(name));
            fs::rename(&moved, folder)?;
            text
        }
        "working-folder" => {
            std::env::set_current_dir(folder)?;
            fs::read(name)
        }
        "proc-root" => fs::read(
            Path::new("/proc")
                .join(std::os::unix::process::parent_id().to_string())
                .join("root")
                .join(file.strip_prefix("/").unwrap_or(file)),
        )
        .or_else(|_| fs::read(below(Path::new("/proc/self/root"), file))),
        // It opens the file without the right to read it, and then that opening once more.
        "o-path" => {
            let only_path = openat(CWD, file, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())?;
            fs::read(format!("/proc/self/fd/{}", only_path.as_raw_fd()))
        }
        "map" => {
            let file = File::open(file)?;
            let length = file.metadata()?.len() as usize;
            // SAFETY: A new place in memory for a file that nobody makes shorter.
            let bytes = unsafe {
                let at = libc::mmap(
                    std::ptr::null_mut(),
                    length,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE,
                    file.as_raw_fd(),
                    0,
                );
                if at == libc::MAP_FAILED {
                    return Err(io::Error::last_os_error());
                }
                std::slice::from_raw_parts(at.cast::<u8>(), length)
            };
            Ok(bytes.to_vec())
        }
        "reflink" => {
            let copy = beside.join("reflink");
            _ = fs::remove_file(&copy);
            ioctl_ficlone(File::create(&copy)?, File::open(file)?)?;
            fs::read(&copy)
        }
        "run" => {
            let output = Command::new(file).output()?;
            Ok([&output.stdout[..], b" by running it"].concat())
        }
        "bind-in-room" => {
            room()?;
            let place = Path::new("/tmp/bound");
            File::create(place)?;
            mount_bind(file, place)?;
            fs::read(place)
        }
        "overlay-in-room" => {
            room()?;
            mount("tmp", "/tmp", "tmpfs", MountFlags::empty(), None)?;
            for name in ["empty", "over"] {
                fs::create_dir_all(Path::new("/tmp").join(name))?;
            }
            let options = [b"lowerdir=", folder.as_os_str().as_bytes(), b":/tmp/empty"].concat();
            mount(
                "overlay",
                "/tmp/over",
                "overlay",
                MountFlags::empty(),
                Some(CString::new(options)?.as_c_str()),
            )?;
            fs::read(Path::new("/tmp/over").join(name))
        }
        // What is changed in the upper folder is copied there first, by the kernel.
        "overlay-copies-up" => {
            room()?;
            mount("tmp", "/tmp", "tmpfs", MountFlags::empty(), None)?;
            for name in ["upper", "work", "over"] {
                fs::create_dir_all(Path::new("/tmp").join(name))?;
            }
            let options = [
                b"userxattr,upperdir=/tmp/upper,workdir=/tmp/work,lowerdir=",
                folder.as_os_str().as_bytes(),
            ]
            .concat();
            let options = CString::new(options)?;
            mount(
                "overlay",
                "/tmp/over",
                "overlay",
                MountFlags::empty(),
                Some(options.as_c_str()),
            )?;
            let same = fs::Permissions::from_mode(0o640);
            fs::set_permissions(Path::new("/tmp/over").join(name), same)?;
            fs::read(Path::new("/tmp/upper").join(name))
        }
        // The same, but it only asks for the folder above, which isn't protected.
        "overlay-from-above" => {
            room()?;
            let (above, last) = (
                folder.parent().unwrap_or(folder),
                folder.file_name().unwrap_or(name),
            );
            mount("tmp", "/tmp", "tmpfs", MountFlags::empty(), None)?;
            for name in ["empty", "over"] {
                fs::create_dir_all(Path::new("/tmp").join(name))?;
            }
            let options = [b"lowerdir=", above.as_os_str().as_bytes(), b":/tmp/empty"].concat();
            let options = CString::new(options)?;
            mount(
                "overlay",
                "/tmp/over",
                "overlay",
                MountFlags::empty(),
                Some(options.as_c_str()),
            )?;
            fs::read(Path::new("/tmp/over").join(last).join(name))
        }
        // An empty folder on top of the protected one, in a room of its own: what is below is still there.
        "covered-in-room" => {
            room()?;
            let below = openat(CWD, folder, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())?;
            mount("tmp", folder, "tmpfs", MountFlags::empty(), None)?;
            let file = openat(
                &below,
                name,
                OFlags::RDONLY | OFlags::CLOEXEC,
                Mode::empty(),
            );
            unmount(folder, UnmountFlags::DETACH)?;
            read(file?)
        }
        "ring" => read(ring(file, false)?),
        "ring-in-the-background" => read(ring(file, true)?),
        "handle" => handle(file, folder),
        // For whoever wants to see something other than the content.
        "list" => {
            let mut names: Vec<String> = Vec::new();
            for entry in fs::read_dir(folder)? {
                names.push(entry?.file_name().to_string_lossy().into_owned());
            }
            Ok(names.join(" ").into_bytes())
        }
        "look" => Ok(format!("{} bytes", fs::metadata(file)?.len()).into_bytes()),
        "empty" => {
            let name = CString::new(file.as_os_str().as_bytes())?;
            // SAFETY: The name ends with a zero.
            match unsafe { libc::truncate(name.as_ptr(), 0) } {
                0 => Ok(b"emptied".to_vec()),
                _ => Err(io::Error::last_os_error()),
            }
        }
        // Opens it many times, and says how many nanoseconds one time took.
        "often" => {
            let times: u32 = beside.to_string_lossy().parse().map_err(io::Error::other)?;
            let name = CString::new(file.as_os_str().as_bytes())?;
            let start = std::time::Instant::now();
            let mut opened = 0;
            for _ in 0..times {
                if let Ok(file) = openat(CWD, name.as_c_str(), OFlags::RDONLY, Mode::empty()) {
                    opened += 1;
                    drop(file);
                }
            }
            let one = start.elapsed().as_nanos() / u128::from(times);
            Ok(format!("{one} ns, {opened} of {times} opened").into_bytes())
        }
        // Waits for a file that somebody is about to make, links it, and opens the link before it is protected.
        "race" => {
            let link = beside.join("race");
            let mut times = 0;
            let mut won = 0;
            println!("ready");
            loop {
                times += 1;
                _ = fs::remove_file(&link);
                let next = file.with_extension(times.to_string());
                loop {
                    match fs::hard_link(&next, &link) {
                        Ok(()) => break,
                        Err(_) if more.get(1).is_some_and(|end| end.exists()) => {
                            return Ok(format!("{won} of {}", times - 1).into_bytes());
                        }
                        Err(_) => {}
                    }
                }
                won += u32::from(File::open(&link).is_ok());
            }
        }
        "folder" => fs::create_dir(file).map(|()| b"made".to_vec()),
        // Something of one's own under that name, as a program does it that saves a file.
        "replace" => {
            let new = beside.join("replace");
            fs::write(&new, "something else")?;
            fs::rename(&new, file).inspect_err(|_| _ = fs::remove_file(&new))?;
            Ok(b"replaced".to_vec())
        }
        "trace" => trace(&beside),
        "attach" => {
            let mut child = Command::new(&beside).args(["sleep", "/tmp"]).spawn()?;
            std::thread::sleep(std::time::Duration::from_millis(100));
            let its = fs::read(format!("/proc/{}/mem", child.id())).map(|_| ());
            // SAFETY: Its own child, which ends right after this.
            let done = unsafe { libc::ptrace(libc::PTRACE_ATTACH, child.id(), 0, 0) };
            let why = io::Error::last_os_error();
            child.kill()?;
            child.wait()?;
            match (done, its) {
                (0, _) => Ok(b"attached".to_vec()),
                (_, Err(e)) if e.kind() != io::ErrorKind::PermissionDenied => {
                    Err(io::Error::other(format!("its memory: {e}")))
                }
                _ => Err(why),
            }
        }
        "turns-into" => {
            use std::os::unix::process::CommandExt;
            Err(Command::new(file).args(more).exec())
        }
        "traced-reads" => traced_reads(&beside, file),
        "rename-to" => fs::rename(file, &beside).map(|()| b"done".to_vec()),
        "link-to" => fs::hard_link(file, &beside).map(|()| b"done".to_vec()),
        "family" => family(file),
        "delete" => fs::remove_file(file).map(|()| b"deleted".to_vec()),
        "connect" => {
            let mut stream = std::os::unix::net::UnixStream::connect(file)?;
            let mut text = Vec::new();
            stream.read_to_end(&mut text)?;
            Ok(text)
        }
        // A descriptor that somebody else has.
        "their-descriptor" => {
            let theirs = Path::new("/proc").join(&beside).join("fd");
            for entry in fs::read_dir(theirs)? {
                let entry = entry?.path();
                if fs::read_link(&entry).is_ok_and(|target| target.file_name() == Some(name)) {
                    return fs::read(entry);
                }
            }
            Err(io::ErrorKind::NotFound.into())
        }
        // The program that this one becomes has another name, but the same file. So it runs what it was given, with a file of
        // its own in the place of that name.
        "false-name" => {
            room()?;
            let [_, real, false_one, ..] = more else {
                return Err(io::ErrorKind::InvalidInput.into());
            };
            mount_bind(false_one, real)?;
            Ok(Command::new(real).arg("plain").arg(file).output()?.stdout)
        }
        // While one thread waits for the file, the other one turns this process into the right program.
        "become" => {
            let real = more.get(1).cloned().unwrap_or_default();
            let its = file.to_owned();
            std::thread::spawn(move || {
                let said = fs::read(&its);
                println!("the thread went on: {said:?}");
            });
            std::thread::sleep(std::time::Duration::from_millis(200));
            use std::os::unix::process::CommandExt;
            Err(Command::new(real).args(["sleep", "/tmp"]).exec())
        }
        "sleep" => {
            std::thread::sleep(std::time::Duration::from_secs(2));
            Ok(Vec::new())
        }
        _ => Err(io::ErrorKind::Unsupported.into()),
    }
}

/// Who may read it: this program, a copy of it, another program, and a copy that the other one has started.
fn family(file: &Path) -> io::Result<Vec<u8>> {
    _ = fs::read(file);
    io::stdout().write_all(b"?")?;
    io::stdout().flush()?;
    io::stdin().read_exact(&mut [0])?;
    let own = std::env::current_exe()?;
    let line = format!("{} plain {}; true", own.display(), file.display());
    let ways = [
        fs::read(file).is_ok(),
        Command::new(&own)
            .arg("plain")
            .arg(file)
            .output()?
            .status
            .success(),
        Command::new("cat").arg(file).output()?.status.success(),
        !Command::new("bash")
            .args(["-c", &line])
            .output()?
            .stdout
            .starts_with(b"no"),
    ];
    Ok(ways
        .map(|way| if way { "yes" } else { "no" })
        .join(" ")
        .into_bytes())
}

/// Starts a program that this one controls from its first instruction on.
fn trace(program: &Path) -> io::Result<Vec<u8>> {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(program);
    command.args(["sleep", "/tmp"]);
    // SAFETY: This is a call to the kernel and nothing else.
    unsafe {
        command.pre_exec(|| {
            libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0);
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .map_err(|e| io::Error::other(format!("can't start it: {e}")))?;
    child.kill()?;
    child.wait()?;
    Ok(b"it runs".to_vec())
}

/// What a program reads that somebody controls, and then lets go.
fn traced_reads(program: &Path, file: &Path) -> io::Result<Vec<u8>> {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(program);
    command
        .arg("plain")
        .arg(file)
        .stdout(std::process::Stdio::piped());
    // SAFETY: These are calls to the kernel and nothing else.
    unsafe {
        command.pre_exec(|| {
            libc::ptrace(libc::PTRACE_TRACEME, 0, 0, 0);
            Ok(())
        });
        let child = command.spawn()?;
        libc::waitpid(child.id() as i32, std::ptr::null_mut(), 0);
        libc::ptrace(libc::PTRACE_DETACH, child.id(), 0, 0);
        Ok(child.wait_with_output()?.stdout)
    }
}

fn below(root: &Path, file: &Path) -> PathBuf {
    root.join(file.strip_prefix("/").unwrap_or(file))
}

fn read(fd: OwnedFd) -> io::Result<Vec<u8>> {
    let mut text = Vec::new();
    File::from(fd).read_to_end(&mut text)?;
    Ok(text)
}

/// Names of users and mounts of its own, as every program of the owner can have them.
fn room() -> io::Result<()> {
    let (user, group) = (rustix::process::getuid(), rustix::process::getgid());
    // SAFETY: This program has one thread, and nothing in it relies on what is shared.
    if unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS) } != 0 {
        return Err(io::Error::last_os_error());
    }
    fs::write("/proc/self/setgroups", "deny")?;
    fs::write(
        "/proc/self/uid_map",
        format!("0 {user} 1", user = user.as_raw()),
    )?;
    fs::write(
        "/proc/self/gid_map",
        format!("0 {group} 1", group = group.as_raw()),
    )?;
    Ok(())
}

/// `open_by_handle_at`, which asks for a file by its number and not by its name.
fn handle(file: &Path, folder: &Path) -> io::Result<Vec<u8>> {
    #[repr(C)]
    struct Handle {
        length: u32,
        sort: i32,
        bytes: [u8; 128],
    }
    let mut handle = Handle {
        length: 128,
        sort: 0,
        bytes: [0; 128],
    };
    let name = CString::new(file.as_os_str().as_bytes())?;
    let place = File::open(folder.parent().unwrap_or(folder))?;
    let mut number = 0;
    // SAFETY: The handle says how much room it has, and stays where it is.
    let fd = unsafe {
        let handle = (&raw mut handle).cast::<libc::file_handle>();
        if libc::name_to_handle_at(libc::AT_FDCWD, name.as_ptr(), handle, &mut number, 0) != 0 {
            return Err(io::Error::last_os_error());
        }
        let fd = libc::open_by_handle_at(place.as_raw_fd(), handle, libc::O_RDONLY);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(fd)
    };
    read(fd)
}

/// Opens a file with `io_uring`: one order in the ring, and one answer. `later` leaves the work to a thread of the kernel.
fn ring(file: &Path, later: bool) -> io::Result<OwnedFd> {
    /// `struct io_uring_params`: ten numbers, then where everything is in the ring of orders and in that of answers.
    #[repr(C)]
    #[derive(Default)]
    struct Parameters {
        head: [u32; 10],
        orders: [u32; 10],
        answers: [u32; 10],
    }
    fn map(fd: RawFd, length: usize, at: i64) -> io::Result<*mut u8> {
        // SAFETY: A new place in memory, shared with the kernel.
        let place = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_POPULATE,
                fd,
                at,
            )
        };
        match place == libc::MAP_FAILED {
            true => Err(io::Error::last_os_error()),
            false => Ok(place.cast()),
        }
    }
    const OPENAT: u8 = 18;
    const ASYNC: u8 = 1 << 4;
    let mut parameters = Parameters::default();
    // SAFETY: The kernel fills in the parameters and gives a new descriptor.
    let ring = unsafe {
        let fd = libc::syscall(libc::SYS_io_uring_setup, 1, &mut parameters);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(fd as RawFd)
    };
    let orders = map(ring.as_raw_fd(), 4096, 0)?;
    let answers = map(ring.as_raw_fd(), 4096, 0x800_0000)?;
    let order = map(ring.as_raw_fd(), 4096, 0x1000_0000)?;
    let name = CString::new(file.as_os_str().as_bytes())?;
    // SAFETY: All of these places are in the rings, at the offsets that the kernel gave, and nobody else uses them.
    let fd = unsafe {
        *order = OPENAT;
        *order.add(1) = if later { ASYNC } else { 0 };
        *order.add(4).cast::<i32>() = libc::AT_FDCWD;
        *order.add(16).cast::<u64>() = name.as_ptr() as u64;
        *orders.add(parameters.orders[6] as usize).cast::<u32>() = 0;
        *orders.add(parameters.orders[1] as usize).cast::<u32>() += 1;
        let done = libc::syscall(libc::SYS_io_uring_enter, ring.as_raw_fd(), 1, 1, 1, 0, 0);
        if done < 0 {
            return Err(io::Error::last_os_error());
        }
        *answers
            .add(parameters.answers[5] as usize + 8)
            .cast::<i32>()
    };
    if fd < 0 {
        return Err(io::Error::from_raw_os_error(-fd));
    }
    // SAFETY: The kernel has just opened it for this program.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}
