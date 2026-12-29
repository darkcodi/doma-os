//! The folders and devices that an app expects, in memory.

use std::ffi::CStr;
use std::fs::{self, DirBuilder, File, Permissions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, chown, symlink};
use std::path::{Path, PathBuf};

use doma_vm::{Inside, SHARED, USER};
use rustix::mount::{MountFlags, mount, mount_bind_recursive, mount_move, mount_remount};

/// Where the new root is put together.
const NEW: &str = "/new";

pub fn first_folders() -> io::Result<()> {
    for (kind, at) in [
        (c"devtmpfs", "/dev"),
        (c"proc", "/proc"),
        (c"sysfs", "/sys"),
    ] {
        fs::create_dir_all(at)?;
        put(kind, at, MountFlags::NOSUID, c"")?;
    }
    Ok(())
}

fn put(kind: &CStr, at: &str, flags: MountFlags, options: &CStr) -> io::Result<()> {
    mount(kind, at, kind, flags, options)
        .map_err(|e| io::Error::other(format!("{} at {at}: {e}", kind.to_string_lossy())))
}

/// Loads a part of the kernel. One that is there already is fine.
pub fn load(module: &Path) -> io::Result<()> {
    const COMPRESSED: libc::c_int = 4;
    let file = File::open(module)?;
    let flags = if module.extension().is_some_and(|end| end != "ko") {
        COMPRESSED
    } else {
        0
    };
    // SAFETY: the file is open, and the options are an empty text.
    let done = unsafe {
        libc::syscall(
            libc::SYS_finit_module,
            file.as_raw_fd(),
            c"".as_ptr(),
            flags,
        )
    };
    match done {
        0 => Ok(()),
        _ => match io::Error::last_os_error() {
            there if there.raw_os_error() == Some(libc::EEXIST) => Ok(()),
            other => Err(other),
        },
    }
}

/// A root of its own in memory, with what is shared from outside in it. The first one of the kernel can't be left with
/// `pivot_root`, and so browsers couldn't make their sandbox in it.
pub fn new_root(inside: &Inside) -> io::Result<()> {
    fs::create_dir_all(NEW)?;
    let options = std::ffi::CString::new(format!("mode=0755,size={}m", inside.files))?;
    mount(
        c"root",
        NEW,
        c"tmpfs",
        MountFlags::NODEV,
        options.as_c_str(),
    )?;
    let new = |path: &str| format!("{NEW}{path}");

    for at in [
        "/shared",
        "/dev",
        "/proc",
        "/sys",
        "/nix/store",
        "/app",
        "/etc",
        "/run",
        "/var/tmp",
    ] {
        fs::create_dir_all(new(at))?;
    }
    let shared = new("/shared");
    let tag = std::ffi::CString::new(SHARED)?;
    mount(
        tag.as_c_str(),
        shared.as_str(),
        c"virtiofs",
        MountFlags::RDONLY,
        c"dax=always",
    )?;
    let read_only = MountFlags::RDONLY | MountFlags::BIND | MountFlags::NOSUID | MountFlags::NODEV;
    for (from, to) in [("nix/store", "/nix/store"), ("app", "/app")] {
        let from = Path::new(&shared).join(from);
        if from.exists() {
            mount_bind_recursive(&from, new(to))?;
            mount_remount(new(to), read_only, c"")?;
        }
    }
    for (link, to) in &inside.links {
        fs::create_dir_all(Path::new(&new(link)).parent().unwrap_or(Path::new(NEW)))?;
        symlink(to, new(link))?;
    }
    if !inside.tree.is_empty() {
        usual_folders(inside, &new)?;
    }
    for at in ["/dev", "/proc", "/sys"] {
        mount_move(at, new(at))?;
    }

    std::env::set_current_dir(NEW)?;
    mount_move(".", "/")?;
    rustix::process::chroot(".")?;
    std::env::set_current_dir("/")?;

    let any = MountFlags::NOSUID | MountFlags::NODEV;
    for at in ["/dev/pts", "/dev/shm"] {
        fs::create_dir_all(at)?;
    }
    put(
        c"devpts",
        "/dev/pts",
        MountFlags::NOSUID,
        c"mode=0620,ptmxmode=0666",
    )?;
    put(c"tmpfs", "/dev/shm", any, c"mode=1777")?;
    for at in ["/tmp", "/var/tmp"] {
        fs::create_dir_all(at)?;
        fs::set_permissions(at, Permissions::from_mode(0o1777))?;
    }
    for (link, to) in [
        ("/dev/fd", "/proc/self/fd"),
        ("/dev/stdin", "/proc/self/fd/0"),
        ("/dev/stdout", "/proc/self/fd/1"),
        ("/dev/stderr", "/proc/self/fd/2"),
    ] {
        symlink(to, link)?;
    }
    devices()?;
    who_is_here()
}

/// What programs from elsewhere look for at the top: `/usr`, `/lib64`, `/etc/fonts` and so on. `nix/rooms/fhs.nix` makes the tree.
fn usual_folders(inside: &Inside, new: &dyn Fn(&str) -> String) -> io::Result<()> {
    let tree = Path::new(&inside.tree);
    let below = |path: &Path| Path::new(NEW).join(path.strip_prefix("/").unwrap_or(path));
    // From here, the paths of the store are below the new root.
    let names = |folder: &Path| -> io::Result<Vec<String>> {
        let all = fs::read_dir(below(folder))?;
        all.map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect()
    };
    // Whatever is there already wins: what `doma-vm` wants, then the package, then the usual Linux.
    let link = |to: PathBuf, at: String| match fs::symlink_metadata(new(&at)) {
        Ok(_) => Ok(()),
        Err(_) => symlink(to, new(&at)),
    };
    if fs::exists(new("/shared/usr"))? {
        link("/shared/usr".into(), "/usr".into())?;
    }
    if inside.is_package {
        for name in names(Path::new("/app/etc")).unwrap_or_default() {
            link(Path::new("/app/etc").join(&name), format!("/etc/{name}"))?;
        }
        for name in names(Path::new("/app"))? {
            if !["usr", "etc", "bin", "sbin", "lib", "lib64", "tmp", "home"].contains(&&*name) {
                link(Path::new("/app").join(&name), format!("/{name}"))?;
            }
        }
    }
    for name in names(&tree.join("etc")).unwrap_or_default() {
        link(tree.join("etc").join(&name), format!("/etc/{name}"))?;
    }
    for name in names(tree)? {
        if !["etc", "ld-etc", "nix-support"].contains(&&*name) {
            link(tree.join(&name), format!("/{name}"))?;
        }
    }
    // The programs of nixpkgs look for the list of all libraries beside their own linker.
    if let Ok(linker) = fs::read_link(below(&tree.join("ld-etc"))) {
        mount(
            c"linker",
            below(&linker),
            c"tmpfs",
            MountFlags::NODEV,
            c"mode=0755,size=64k",
        )?;
        for name in ["ld.so.cache", "ld.so.conf"] {
            symlink(format!("/etc/{name}"), below(&linker).join(name))?;
        }
    }
    Ok(())
}

/// The devices that programs without any rights may use, as udev would leave them.
fn devices() -> io::Result<()> {
    let folder = match fs::read_dir("/dev/dri") {
        Ok(folder) => folder,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    for device in folder {
        let device = device?.path();
        // The proxy for the windows takes the whole card, and not only the part that draws.
        fs::set_permissions(&device, Permissions::from_mode(0o666))?;
    }
    Ok(())
}

/// Replaces what the tree says about it.
pub fn write(path: &str, text: &str) -> io::Result<()> {
    let _ = fs::remove_file(path);
    fs::write(path, text)
}

fn who_is_here() -> io::Result<()> {
    write(
        "/etc/passwd",
        &format!("root:x:0:0::/:/bin/sh\nuser:x:{USER}:{USER}::{HOME}:/bin/sh\n"),
    )?;
    write("/etc/group", &format!("root:x:0:\nuser:x:{USER}:\n"))?;
    write("/etc/hosts", "127.0.0.1 localhost vm\n::1 localhost vm\n")?;
    write("/etc/machine-id", "0123456789abcdef0123456789abcdef\n")?;
    rustix::system::sethostname(b"vm")?;
    for at in [HOME, RUNTIME] {
        DirBuilder::new().recursive(true).mode(0o755).create(at)?;
        fs::set_permissions(at, Permissions::from_mode(0o700))?;
        chown(at, Some(USER), Some(USER))?;
    }
    Ok(())
}

pub const HOME: &str = "/home/user";
pub const RUNTIME: &str = "/run/user/1000";

/// Nothing in here has to be saved, so there is nothing to wait for.
pub fn turn_off() {
    let _ = rustix::system::reboot(rustix::system::RebootCommand::PowerOff);
}
