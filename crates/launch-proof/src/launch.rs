//! The trusted catalog supplies the app ID, path and digest together.
mod mounts;
#[cfg(feature = "nested-proof")]
mod notification;
mod runtime;
pub use runtime::check_runtime;
mod xdg;
pub use xdg::Xdg;
#[cfg(feature = "build-proof")]
pub use xdg::display_graphics;
mod display;
pub use display::Display;
#[cfg(feature = "build-proof")]
mod callback;
#[cfg(feature = "build-proof")]
mod startup;
#[cfg(feature = "build-proof")]
pub use callback::Callback;
#[cfg(feature = "build-proof")]
pub use startup::Startup;

use super::{group::Group, protected, refused};
use doma_limits::{
    Call::{Any, FirstThree, SetSocketInt, With},
    ChildCalls,
};
use doma_permissions::{From, Request};
use sha2::{Digest, Sha256};
use std::{
    ffi::{CString, OsString},
    fs::File,
    io::{self, Read},
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::{FileExt, MetadataExt},
            net::UnixDatagram,
        },
    },
    path::{Path, PathBuf},
};

/// Hash the open file, never a second lookup of a package name.
pub fn digest(mut file: impl Read) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut block = [0u8; 65536];
    loop {
        let n = file.read(&mut block)?;
        if n == 0 {
            break;
        }
        hash.update(&block[..n]);
    }
    let bytes: [u8; 32] = hash.finalize().into();
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn verify(file: impl Read, sha256: &str) -> io::Result<()> {
    if digest(file)? != sha256 {
        return Err(io::Error::other("wrong package"));
    }
    Ok(())
}

/// Pin a protected ELF executable. The trusted caller must select its path.
pub fn image(path: &Path) -> io::Result<File> {
    let info = protected(path)?;
    if !info.is_file() || info.mode() & 0o111 == 0 || info.mode() & 0o6000 != 0 {
        return Err(refused());
    }
    let file = File::open(path)?;
    let opened = file.metadata()?;
    if opened.dev() != info.dev()
        || opened.ino() != info.ino()
        || opened.mode() != info.mode()
        || opened.uid() != 0
    {
        return Err(refused());
    }
    let mut magic = [0; 6];
    file.read_exact_at(&mut magic, 0)?;
    if &magic != b"\x7fELF\x02\x01" {
        return Err(refused());
    }
    Ok(file)
}

pub struct Verified {
    #[cfg(feature = "nested-proof")]
    nested: bool,
    runtime: Option<runtime::Runtime>,
    app: String,
    path: PathBuf,
    file: File,
}

#[cfg(feature = "build-proof")]
fn managed_guest() -> bool {
    std::env::current_exe().is_ok_and(|path| path == Path::new("/opt/proof/managed"))
        && std::env::var("DOMA_TEST_VM").as_deref() == Ok("yes")
        && rustix::process::geteuid().is_root()
}

/// The signed guest independently checks the version, publisher and digest.
#[cfg(feature = "build-proof")]
pub const SIGNED_GUEST_APP: &str = "download.debian.6350c927f86aad234addda4d1e631c02";

#[cfg(feature = "nested-proof")]
fn signed_probe(app: &str, signed: bool, sample: bool, guest: bool) -> bool {
    signed && sample && app == SIGNED_GUEST_APP && guest
}

impl Verified {
    pub fn open(app: &str, path: &Path, sha256: &str) -> io::Result<Self> {
        if !doma_permissions::is_app(app) {
            return Err(refused());
        }
        let file = image(path)?;
        verify(&file, sha256)?;
        Ok(Self {
            #[cfg(feature = "nested-proof")]
            nested: false,
            app: app.to_owned(),
            runtime: None,
            path: path.into(),
            file,
        })
    }

    /// No caller-selected executable, argument or package can opt into this
    /// check. The guest has installed its own copy of the managed example.
    #[cfg(feature = "nested-proof")]
    pub fn nested_guest(sha256: &str) -> io::Result<Self> {
        let path = Path::new("/opt/proof/managed");
        if !managed_guest() {
            return Err(refused());
        }
        let mut image = Self::open(&format!("proof.{sha256}"), path, sha256)?;
        image.nested = true;
        Ok(image)
    }

    pub fn for_app(&self, app: &str) -> io::Result<&File> {
        if self.app != app {
            return Err(refused());
        }
        Ok(&self.file)
    }
}

/// Only canonical catalog entries, never a name or alias supplied by the app.
pub struct Tool {
    path: PathBuf,
    file: File,
}

impl Tool {
    /// The guest installs the Cargo launcher and its independent host digest
    /// before starting any app. Neither path can come from the caller.
    #[cfg(feature = "build-proof")]
    pub const GUEST_CARGO: &str = "/opt/proof/bin/cargo";

    #[cfg(feature = "build-proof")]
    pub fn guest_cargo() -> io::Result<Self> {
        let path = Path::new(Self::GUEST_CARGO);
        let sum = Path::new("/opt/proof/cargo.sha256");
        let info = protected(sum)?;
        if !info.is_file() || info.len() != 64 || info.mode() & 0o222 != 0 {
            return Err(refused());
        }
        let file = image(path)?;
        if file.metadata()?.mode() & 0o222 != 0 {
            return Err(refused());
        }
        verify(&file, &std::fs::read_to_string(sum)?)?;
        Ok(Self {
            path: path.into(),
            file,
        })
    }

    #[cfg(feature = "build-proof")]
    pub fn is_guest_cargo(&self) -> bool {
        self.path == Path::new(Self::GUEST_CARGO)
    }

    #[cfg(feature = "push-proof")]
    pub fn is_installed_as(&self, name: &str) -> bool {
        matches!(name, "git" | "ssh")
            && self.path.file_name().is_some_and(|file| file == name)
            && Path::new("/run/current-system/sw/bin")
                .join(name)
                .canonicalize()
                .is_ok_and(|path| path == self.path)
    }

    pub fn installed(path: &Path) -> io::Result<Self> {
        if !path.starts_with("/nix/store")
            || path.canonicalize()? != path
            || path
                .parent()
                .and_then(Path::file_name)
                .is_none_or(|name| name != "bin")
            || path
                .to_str()
                .is_none_or(|s| s.chars().any(char::is_whitespace))
        {
            return Err(refused());
        }
        Ok(Self {
            path: path.into(),
            file: image(path)?,
        })
    }

    pub fn request(&self) -> Request {
        Request::Program {
            program: self
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            from: From::YourApps,
            command: self.path.display().to_string(),
        }
    }

    pub fn file(&self) -> &File {
        &self.file
    }
}

/// Start directly in the nondelegated group and return a pidfd.
///
/// # Safety
/// The callback must not unwind. In a threaded launcher it must use only
/// async-signal-safe operations. It must drop rights before executing code.
pub unsafe fn clone_in(group: &Group, child: impl FnOnce()) -> io::Result<(i32, OwnedFd)> {
    let folder = File::open(group.folder())?;
    let mut exit = -1i32;
    // SAFETY: fork-like clone with independent memory and descriptors.
    // The kernel fills in the pidfd synchronously in the parent.
    unsafe {
        let mut args: libc::clone_args = std::mem::zeroed();
        args.flags = libc::CLONE_INTO_CGROUP | libc::CLONE_PIDFD as u64;
        args.cgroup = folder.as_raw_fd() as u64;
        args.exit_signal = libc::SIGCHLD as u64;
        args.pidfd = (&raw mut exit) as u64;
        match libc::syscall(libc::SYS_clone3, &args, size_of_val(&args)) {
            -1 => Err(io::Error::last_os_error()),
            0 => {
                child();
                libc::_exit(121);
            }
            pid => Ok((pid as i32, OwnedFd::from_raw_fd(exit))),
        }
    }
}

#[cfg(test)]
fn calls(wayland: Option<i32>, build: bool, signed: bool) -> io::Result<ChildCalls> {
    child_calls(
        wayland,
        Streams {
            build,
            ..Streams::default()
        },
        signed,
        false,
        false,
        None,
    )
}

#[derive(Default)]
struct Streams {
    build: bool,
    ssh: bool,
    capture: bool,
    native: Option<i32>,
    pixels: bool,
}

fn base_calls() -> Vec<doma_limits::Call> {
    // No cross-process access, namespace changes, group changes, io_uring
    // or connections to desktop services.
    let mut calls = [
        libc::SYS_openat,
        libc::SYS_newfstatat,
        libc::SYS_fstat,
        libc::SYS_statx,
        libc::SYS_pread64,
        libc::SYS_readlink,
        libc::SYS_readlinkat,
        libc::SYS_access,
        libc::SYS_faccessat,
        libc::SYS_fcntl,
        libc::SYS_set_tid_address,
        libc::SYS_getuid,
        libc::SYS_geteuid,
        libc::SYS_getgid,
        libc::SYS_getegid,
        libc::SYS_getppid,
        libc::SYS_getgroups,
        libc::SYS_execveat,
        libc::SYS_execve,
        libc::SYS_getcwd,
        libc::SYS_getdents64,
        libc::SYS_uname,
        libc::SYS_poll,
        libc::SYS_wait4,
        libc::SYS_connect,
        libc::SYS_sendto,
        libc::SYS_recvfrom,
        libc::SYS_bind,
        libc::SYS_getsockname,
        libc::SYS_renameat2,
        libc::SYS_renameat,
        libc::SYS_unlinkat,
        libc::SYS_fsync,
    ]
    .map(Any)
    .to_vec();
    #[cfg(target_arch = "x86_64")]
    calls.push(Any(libc::SYS_arch_prctl));
    calls.extend([
        With(libc::SYS_prlimit64, 0, 0),
        With(libc::SYS_socket, 0, libc::AF_INET as u32),
        With(libc::SYS_socket, 0, libc::AF_INET6 as u32),
    ]);
    calls
}

fn child_rules(
    wayland: Option<i32>,
    streams: Streams,
    signed: bool,
    cargo: bool,
    push: bool,
    callback: Option<i32>,
) -> io::Result<Vec<doma_limits::Call>> {
    let mut calls = base_calls();
    if let Some(fd) = callback {
        if fd < 3
            || wayland == Some(fd)
            || signed
            || streams.build
            || streams.ssh
            || streams.capture
        {
            return Err(refused());
        }
        calls.push(With(libc::SYS_accept4, 0, fd as u32));
    }
    if streams.build || streams.ssh || streams.capture {
        // Even a signed package must never get an unconnected packet socket.
        // The kernel restricts streams to this group's pinned listeners.
        for flags in [
            0,
            libc::SOCK_CLOEXEC,
            libc::SOCK_NONBLOCK,
            libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK,
        ] {
            calls.push(FirstThree(
                libc::SYS_socket,
                [libc::AF_UNIX as u32, (libc::SOCK_STREAM | flags) as u32, 0],
            ));
        }
    }
    if let Some(fd) = streams.native {
        if fd < 3
            || !streams.capture
            || streams.build
            || streams.ssh
            || wayland.is_some_and(|display| display < 3 || display == fd)
            || signed
            || cargo
            || push
            || callback.is_some()
        {
            return Err(refused());
        }
        // Only inherited clients can receive control data. Each needs
        // its own socket cookie and file checks, even after FD reuse.
        calls.extend([
            With(libc::SYS_sendmsg, 0, fd as u32),
            With(libc::SYS_recvmsg, 0, fd as u32),
            FirstThree(
                libc::SYS_getsockopt,
                [fd as u32, libc::SOL_SOCKET as u32, libc::SO_ERROR as u32],
            ),
            With(libc::SYS_epoll_create1, 0, libc::EPOLL_CLOEXEC as u32),
            Any(libc::SYS_epoll_ctl),
            Any(libc::SYS_epoll_wait),
            With(
                libc::SYS_eventfd2,
                1,
                (libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) as u32,
            ),
            With(
                libc::SYS_eventfd2,
                1,
                (libc::EFD_CLOEXEC | libc::EFD_SEMAPHORE) as u32,
            ),
            With(
                libc::SYS_memfd_create,
                1,
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING | libc::MFD_NOEXEC_SEAL,
            ),
            Any(libc::SYS_ftruncate),
        ]);
    }
    if cargo {
        if !streams.build || signed {
            return Err(refused());
        }
        // Only with the verified Cargo tool and its listener. The kernel still
        // checks every open, both names of a rename and every attribute change.
        calls.extend([
            Any(libc::SYS_openat2),
            Any(libc::SYS_mkdirat),
            Any(libc::SYS_flock),
            Any(libc::SYS_fchmod),
        ]);
        #[cfg(target_arch = "x86_64")]
        calls.extend([
            Any(libc::SYS_mkdir),
            Any(libc::SYS_rename),
            Any(libc::SYS_unlink),
        ]);
    }
    if push {
        if !cfg!(feature = "push-proof") || !streams.ssh || wayland.is_none() || signed {
            return Err(refused());
        }
        // Git forks ssh and pack-objects with ordinary pipes. The display
        // hooks still require private pipefs and check the socket itself
        // before allowing control messages, independent of the fd number.
        calls.extend([
            With(libc::SYS_pipe2, 1, 0),
            Any(libc::SYS_dup),
            Any(libc::SYS_chdir),
            Any(libc::SYS_getpeername),
            With(libc::SYS_getsockopt, 2, libc::SO_ERROR as u32),
        ]);
        #[cfg(target_arch = "x86_64")]
        calls.extend([Any(libc::SYS_dup2), Any(libc::SYS_pipe)]);
    }
    if signed {
        // Let the sandbox check the saved IDs as well as the real and
        // effective IDs. No call to change any of them is available.
        calls.extend([Any(libc::SYS_getresuid), Any(libc::SYS_getresgid)]);
        // Chromium asks the kernel to identify the sender on receipt.
        // The socket and descriptor transfer checks still apply.
        calls.push(SetSocketInt {
            level: libc::SOL_SOCKET,
            name: libc::SO_PASSCRED,
        });
        for flags in [0, libc::SOCK_CLOEXEC] {
            calls.push(FirstThree(
                libc::SYS_socketpair,
                [
                    libc::AF_UNIX as u32,
                    (libc::SOCK_SEQPACKET | flags) as u32,
                    0,
                ],
            ));
        }
        // Chromium makes its sandbox channel one-way. The child owns its
        // endpoints. The file hooks never admit another process's sockets.
        calls.extend([
            With(libc::SYS_shutdown, 1, libc::SHUT_RD as u32),
            With(libc::SYS_shutdown, 1, libc::SHUT_WR as u32),
        ]);
        // The display policy already checks pipefs and admits O_CLOEXEC
        // below. No packet, notification or unknown flags at creation.
        if wayland.is_some() {
            for flags in [0, libc::O_NONBLOCK, libc::O_NONBLOCK | libc::O_CLOEXEC] {
                calls.push(With(libc::SYS_pipe2, 1, flags as u32));
            }
        }
    } else {
        // glibc enables IPv4 error reporting before it connects a UDP
        // resolver socket. This cannot change its mark or routing.
        calls.push(SetSocketInt {
            level: libc::IPPROTO_IP,
            name: libc::IP_RECVERR,
        });
    }
    if let Some(fd) = wayland {
        calls.extend([
            Any(libc::SYS_ppoll),
            // A paste offers only the write end of a new private pipe.
            With(libc::SYS_pipe2, 1, libc::O_CLOEXEC as u32),
            With(libc::SYS_sendmsg, 0, fd as u32),
            With(libc::SYS_recvmsg, 0, fd as u32),
        ]);
    }
    Ok(calls)
}

fn child_calls(
    wayland: Option<i32>,
    streams: Streams,
    signed: bool,
    cargo: bool,
    push: bool,
    callback: Option<i32>,
) -> io::Result<ChildCalls> {
    let native = streams.native.is_some();
    let display_only = wayland.is_some()
        && !streams.build
        && !streams.ssh
        && !streams.capture
        && callback.is_none();
    let pixels = streams.pixels;
    if pixels && (!display_only || signed || native || cargo || push) {
        return Err(refused());
    }
    let mut calls = child_rules(wayland, streams, signed, cargo, push, callback)?;
    if signed || native {
        ChildCalls::threads_only(&calls)
    } else if push {
        ChildCalls::threads_and_fork(&calls)
    } else if display_only {
        if pixels {
            // No executable memfds, hugetlb or descriptors inherited on exec.
            // BPF restricts ftruncate to this client's anonymous buffers.
            let flags = libc::MFD_CLOEXEC | libc::MFD_NOEXEC_SEAL;
            for value in [flags, flags | libc::MFD_ALLOW_SEALING] {
                calls.push(With(libc::SYS_memfd_create, 1, value));
            }
            calls.push(Any(libc::SYS_ftruncate));
            // This XDG launch has the project hooks on all changes of
            // names, including both parents of an atomic replacement.
            // renameat, renameat2 and unlinkat are already in base_calls.
            calls.push(Any(libc::SYS_mkdirat));
            #[cfg(target_arch = "x86_64")]
            calls.extend([
                Any(libc::SYS_mkdir),
                Any(libc::SYS_rename),
                Any(libc::SYS_unlink),
                Any(libc::SYS_rmdir),
            ]);
        }
        // GLib's wakeup pipe is private and close-on-exec, like the
        // paste pipe. Both ends must be nonblocking from creation.
        calls.push(With(
            libc::SYS_pipe2,
            1,
            (libc::O_CLOEXEC | libc::O_NONBLOCK) as u32,
        ));
        if pixels {
            ChildCalls::display_buffers(&calls)
        } else {
            ChildCalls::threads_and_bare_fork(&calls)
        }
    } else {
        calls.push(With(libc::SYS_clone, 0, libc::SIGCHLD as u32));
        ChildCalls::prepare(&calls)
    }
}

// The signed guest's pinned socket hooks check the pair at creation,
// its lifetime, sender and control data. No other launch gets these
// extra forms of sendmsg and recvmsg, including the namespace worker.
#[cfg(feature = "nested-proof")]
fn private_messages(rules: &mut Vec<doma_limits::Call>) {
    for flags in [0, libc::MSG_DONTWAIT] {
        for send in [flags, flags | libc::MSG_NOSIGNAL] {
            rules.push(With(libc::SYS_sendmsg, 2, send as u32));
        }
        for recv in [flags, flags | libc::MSG_CMSG_CLOEXEC] {
            rules.push(With(libc::SYS_recvmsg, 2, recv as u32));
        }
    }
}

fn install_callback(slot: Option<i32>) -> bool {
    #[cfg(feature = "build-proof")]
    if let Some(slot) = slot {
        return callback::install(slot);
    }
    slot.is_none()
}

// An AF_UNIX datagram pair can be reconnected or used with sendto to
// reach unrelated services. A sequenced packet pair keeps a fixed peer.
fn channel() -> io::Result<(UnixDatagram, OwnedFd)> {
    use rustix::net::{AddressFamily, SocketFlags, SocketType, socketpair};
    let (server, child) = socketpair(
        AddressFamily::UNIX,
        SocketType::SEQPACKET,
        SocketFlags::CLOEXEC,
        None,
    )?;
    Ok((server.into(), child))
}

/// Supplied by the trusted launcher. The build and capture listeners belong
/// to this group. The SSH listener must come from Doma Keys.
#[derive(Default)]
pub struct Channels<'a> {
    #[cfg(feature = "build-proof")]
    pub callback: Option<&'a Callback>,
    #[cfg(feature = "build-proof")]
    pub startup: Option<&'a Startup>,
    pub display: Option<&'a Display>,
    #[cfg(feature = "build-proof")]
    pub projects: Option<&'a mut doma_protected::projects::Projects>,
    #[cfg(feature = "build-proof")]
    pub build: Option<&'a std::os::unix::net::UnixListener>,
    #[cfg(feature = "build-proof")]
    pub ssh: Option<&'a std::os::unix::net::UnixListener>,
    #[cfg(feature = "build-proof")]
    pub capture: Option<&'a std::os::unix::net::UnixListener>,
    #[cfg(feature = "build-proof")]
    pub capture_daemon: Option<&'a OwnedFd>,
    #[cfg(feature = "build-proof")]
    pub cargo: Option<&'a Tool>,
    #[cfg(feature = "build-proof")]
    pub push: Option<[&'a Tool; 2]>,
    #[cfg(feature = "build-proof")]
    pub package: Option<&'a File>,
}

#[cfg(feature = "build-proof")]
enum Service {
    Build,
    Ssh,
    Capture,
}

#[cfg(feature = "build-proof")]
fn service_setting(
    service: Service,
    listener: &std::os::unix::net::UnixListener,
) -> io::Result<CString> {
    let address = listener.local_addr()?;
    let path = address
        .as_pathname()
        .filter(|p| p.is_absolute())
        .ok_or_else(refused)?;
    // Catch a swapped Doma Keys endpoint. Only the kernel cookie of
    // the supplied listener grants a connection, never this address.
    let name: &[u8] = match service {
        Service::Build => b"DOMA_ROOM_BUILDS=",
        Service::Ssh if path.ends_with("doma-keys/ssh") => b"SSH_AUTH_SOCK=",
        Service::Capture if path.ends_with("capture") => b"PIPEWIRE_REMOTE=",
        Service::Ssh | Service::Capture => return Err(refused()),
    };
    Ok(CString::new(
        [name, path.as_os_str().as_encoded_bytes()].concat(),
    )?)
}

/// Only after installing the group's file, execution and network policies.
/// FD 0 is a private status channel. No session, project or network
/// descriptor from the launcher reaches the program.
pub fn start(
    group: &Group,
    image: &Verified,
    gid: u32,
    home: &Path,
    args: &[OsString],
    profile: Option<Xdg<'_>>,
    channels: Channels<'_>,
) -> io::Result<(OwnedFd, UnixDatagram)> {
    let display = channels.display;
    let uid = group.owner();
    let file = image.for_app(&group.identity().app)?;
    let directory = File::open(home)?;
    if gid == 0
        || display.is_some_and(|display| display.owner != uid)
        || gid == u32::MAX
        || uid == 0
        || uid == u32::MAX
        || !home.is_absolute()
        || directory.metadata()?.uid() != uid
        || home.canonicalize()? != home
    {
        return Err(refused());
    }
    let null = File::options().read(true).write(true).open("/dev/null")?;
    let errors = null.as_raw_fd();
    #[cfg(feature = "build-proof")]
    let errors = match channels.startup {
        Some(check)
            if display.is_some()
                && profile.is_some()
                && (image.runtime.is_some()
                    || (image.app == "galculator"
                        && image.path.starts_with("/nix/store")
                        && image.path.ends_with("bin/galculator")
                        && args.is_empty()
                        && managed_guest())) =>
        {
            check.writer.as_raw_fd()
        }
        Some(_) => return Err(refused()),
        None => errors,
    };
    let (server, mut child) = channel()?;
    let setup = display.map(Display::prepare).transpose()?;
    let signed = image.runtime.is_some();
    #[cfg(feature = "nested-proof")]
    let nested = image.nested
        || signed_probe(
            &image.app,
            signed,
            channels.startup.is_some(),
            managed_guest(),
        );
    #[cfg(all(feature = "build-proof", not(feature = "nested-proof")))]
    let nested = false;
    if signed && (!image.app.starts_with("download.debian.") || !args.is_empty()) {
        return Err(refused());
    }
    #[cfg(feature = "push-proof")]
    let push = match channels.push {
        Some([git, ssh])
            if git.is_installed_as("git")
                && ssh.is_installed_as("ssh")
                && channels.ssh.is_some() =>
        {
            true
        }
        Some(_) => return Err(refused()),
        None => false,
    };
    #[cfg(not(feature = "push-proof"))]
    let push = false;
    #[cfg(all(feature = "build-proof", not(feature = "push-proof")))]
    if channels.push.is_some() {
        return Err(refused());
    }
    #[cfg(feature = "build-proof")]
    let (build, ssh, capture, native, runtime_dir) = {
        if signed != channels.package.is_some() {
            return Err(refused());
        }
        let build = channels
            .build
            .map(|fd| service_setting(Service::Build, fd))
            .transpose()?;
        let ssh = channels
            .ssh
            .map(|fd| service_setting(Service::Ssh, fd))
            .transpose()?;
        let capture = channels
            .capture
            .map(|fd| service_setting(Service::Capture, fd))
            .transpose()?;
        let mut native = None;
        let mut runtime_dir = None;
        let pixels = profile.is_some()
            && setup.is_some()
            && !signed
            && !nested
            && build.is_none()
            && ssh.is_none()
            && capture.is_none()
            && channels.callback.is_none()
            && channels.cargo.is_none();
        if channels.capture_daemon.is_some() && capture.is_none() {
            return Err(refused());
        }
        if signed
            || build.is_some()
            || ssh.is_some()
            || capture.is_some()
            || nested
            || setup.is_some()
        {
            let projects = channels.projects.ok_or_else(refused)?;
            let wayland = setup.as_ref().map(|setup| setup.socket.as_fd());
            if nested {
                if capture.is_some() {
                    return Err(refused());
                }
                #[cfg(feature = "nested-proof")]
                projects.nested_guest(
                    group.identity().group,
                    wayland.ok_or_else(refused)?,
                    channels.package,
                )?;
            } else {
                projects.channels(
                    group.identity().group,
                    channels.build.map(AsFd::as_fd),
                    channels.ssh.map(AsFd::as_fd),
                    channels.capture.map(AsFd::as_fd),
                    wayland,
                    channels.package,
                )?;
                if pixels {
                    xdg::prepare_runtime()?;
                    runtime_dir = Some(mounts::Detached(projects.display_runtime(
                        group.identity().group,
                        wayland.ok_or_else(refused)?,
                        display.ok_or_else(refused)?.nodes(),
                        uid,
                        gid,
                    )?));
                }
                if let Some(daemon) = channels.capture_daemon {
                    let pid = display::installed(daemon, "pipewire", uid)?;
                    native = Some(projects.capture_stream(
                        group.identity().group,
                        pid,
                        setup.as_ref().map(|_| child.as_fd()),
                    )?);
                    if display::installed(daemon, "pipewire", uid)? != pid {
                        return Err(refused());
                    }
                }
            }
            #[cfg(feature = "push-proof")]
            if push {
                projects.guest_ssh_files()?;
            }
        }
        (build, ssh, capture, native, runtime_dir)
    };
    #[cfg(not(feature = "build-proof"))]
    let (build, ssh, capture, native, runtime_dir): (
        Option<CString>,
        Option<CString>,
        Option<CString>,
        Option<OwnedFd>,
        Option<mounts::Detached>,
    ) = if signed {
        return Err(refused());
    } else {
        (None, None, None, None, None)
    };
    let arguments = std::iter::once(image.path.as_os_str())
        .chain(args.iter().map(|s| s.as_os_str()))
        .map(|s| CString::new(s.as_encoded_bytes()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut argv: Vec<_> = arguments.iter().map(|s| s.as_ptr()).collect();
    argv.push(std::ptr::null());
    let settings = profile
        .as_ref()
        .map(|p| p.settings(group, home, &directory))
        .transpose()?
        .unwrap_or_default();
    let machine = profile
        .as_ref()
        .map(|p| mounts::Detached::new(p.machine))
        .transpose()?;
    // Clone only the newly created private tmpfs, never the system's
    // shared memory. Both names must attach or exec fails.
    let shared_memory = runtime_dir
        .as_ref()
        .map(|tree| mounts::Detached::new(tree.0.as_fd()))
        .transpose()?;
    let libraries = image
        .runtime
        .as_ref()
        .map(|r| mounts::Detached::new(r.libraries.as_fd()))
        .transpose()?;
    let home = CString::new([b"HOME=".as_slice(), home.as_os_str().as_encoded_bytes()].concat())?;
    let mut env = vec![home.as_ptr(), c"LC_ALL=C".as_ptr()];
    let wayland = display.map(|_| child.as_raw_fd());
    let socket = wayland.map(|fd| CString::new(format!("WAYLAND_SOCKET={fd}")).unwrap());
    if let Some(socket) = &socket {
        env.extend([socket.as_ptr(), c"XDG_SESSION_TYPE=wayland".as_ptr()]);
    }
    if runtime_dir.is_some() {
        env.push(c"XDG_RUNTIME_DIR=/run/doma-launch/runtime".as_ptr());
    }
    // Only display-only XDG launches have this private runtime mount.
    #[cfg(feature = "build-proof")]
    let graphics = if runtime_dir.is_some() {
        env.push(c"TMPDIR=/run/doma-launch/runtime".as_ptr());
        display_graphics()?
            .into_iter()
            .map(|(name, path)| CString::new(format!("{name}={}", path.display())))
            .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };
    #[cfg(feature = "build-proof")]
    env.extend(graphics.iter().map(|item| item.as_ptr()));
    env.extend(settings.iter().map(|item| item.as_ptr()));
    env.extend(build.iter().map(|item| item.as_ptr()));
    env.extend(ssh.iter().map(|item| item.as_ptr()));
    env.extend(capture.iter().map(|item| item.as_ptr()));
    let native_number = native.as_ref().map(AsRawFd::as_raw_fd);
    let setting = native_number.map(|fd| CString::new(format!("DOMA_PIPEWIRE_FD={fd}")).unwrap());
    env.extend(setting.iter().map(|item| item.as_ptr()));
    env.extend(image.runtime.iter().map(|r| r.setting.as_ptr()));
    env.push(std::ptr::null());
    #[cfg(feature = "build-proof")]
    let cargo = channels.cargo.is_some_and(Tool::is_guest_cargo);
    #[cfg(not(feature = "build-proof"))]
    let cargo = false;
    let streams = Streams {
        build: build.is_some(),
        ssh: ssh.is_some(),
        capture: capture.is_some(),
        native: native_number,
        pixels: runtime_dir.is_some(),
    };
    #[cfg(feature = "build-proof")]
    let slot = match channels.callback {
        Some(slot) if slot.belongs_to(group) => Some(slot.number()),
        Some(_) => return Err(refused()),
        None => None,
    };
    #[cfg(not(feature = "build-proof"))]
    let slot = None;
    let normal_calls = || child_calls(wayland, streams, signed, cargo, push, slot);
    #[cfg(feature = "nested-proof")]
    let notify = channels.startup.filter(|_| signed && nested);
    let install_listener = || {
        #[cfg(feature = "nested-proof")]
        if notify.is_some() {
            return notification::install();
        }
        true
    };
    #[cfg(feature = "nested-proof")]
    let calls = if nested {
        if wayland.is_none()
            || build.is_some()
            || ssh.is_some()
            || slot.is_some()
            || cargo
            || push
            || (!signed && args != [OsString::from("--nested-worker")])
        {
            return Err(refused());
        }
        let mut rules = child_rules(wayland, Streams::default(), true, false, false, None)?;
        if notify.is_some() {
            private_messages(&mut rules);
            ChildCalls::signed_map_probe(&rules)?
        } else {
            ChildCalls::nested_guest(&rules, false)?
        }
    } else {
        normal_calls()?
    };
    #[cfg(not(feature = "nested-proof"))]
    let calls = normal_calls()?;
    let parent = std::process::id() as i32;
    let normal = null.as_raw_fd();
    let status = child.as_raw_fd();
    let program = file.as_raw_fd();
    if [normal, errors, status, program].iter().any(|&fd| fd < 3) {
        return Err(refused());
    }
    // SAFETY: all memory and filters were prepared above. Use raw credential
    // syscalls since libc's wrappers try to coordinate with other threads.
    let (_, exit) = unsafe {
        clone_in(group, || {
            if libc::setsid() < 0
                // Let unshare translate the pinned working directory into
                // the private mount tree along with the root.
                || libc::fchdir(directory.as_raw_fd()) != 0
                || (machine.is_some() || libraries.is_some() || runtime_dir.is_some())
                    && !mounts::private_mounts()
                || libraries.as_ref().is_some_and(|tree| !tree.attach(c"/lib64"))
                || machine.as_ref().is_some_and(|id| !xdg::bind_machine(id))
                || runtime_dir.as_ref().is_some_and(|tree| !tree.attach(xdg::RUNTIME))
                || shared_memory.as_ref().is_some_and(|tree| !tree.attach(xdg::SHM))
                || libc::syscall(libc::SYS_setgroups, 0, std::ptr::null::<u32>()) != 0
                || libc::syscall(libc::SYS_setresgid, gid, gid, gid) != 0
                || libc::syscall(libc::SYS_setresuid, uid, uid, uid) != 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                || libc::getppid() != parent
                || libc::syscall(
                    libc::SYS_close_range,
                    0u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) != 0
                || libc::dup2(status, 0) != 0
                || libc::dup2(normal, 1) != 1
                || libc::dup2(errors, 2) != 2
                || setup.as_ref().is_some_and(|setup| {
                    libc::close(server.as_raw_fd()) != 0 || setup.install(&mut child).is_err()
                })
                || !install_callback(slot)
                || native_number.is_some_and(|fd| libc::fcntl(fd, libc::F_SETFD, 0) != 0)
                || !install_listener()
                || !calls.install()
            {
                libc::_exit(120);
            }
            libc::execveat(
                program,
                c"".as_ptr(),
                argv.as_ptr().cast(),
                env.as_ptr().cast(),
                libc::AT_EMPTY_PATH,
            );
        })?
    };
    drop(child);
    drop(native);
    let verified = setup.map_or(Ok(()), |setup| setup.verify(server.as_fd()));
    #[cfg(feature = "nested-proof")]
    let verified = verified.and_then(|()| match notify {
        Some(startup) => notification::receive(startup, &server, &exit),
        None => Ok(()),
    });
    if let Err(error) = verified {
        use rustix::process::{Signal, WaitId, WaitIdOptions, pidfd_send_signal, waitid};
        let _ = pidfd_send_signal(&exit, Signal::KILL);
        let _ = waitid(WaitId::PidFd(exit.as_fd()), WaitIdOptions::EXITED);
        return Err(error.into());
    }
    Ok((exit, server))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "nested-proof")]
    #[test]
    fn only_the_selected_signed_guest_can_request_the_probe() {
        let app = SIGNED_GUEST_APP;
        assert!(signed_probe(app, true, true, true));
        assert!(!signed_probe("download.debian.other", true, true, true));
        assert!(!signed_probe(app, false, true, true));
        assert!(!signed_probe(app, true, false, true));
        assert!(!signed_probe(app, true, true, false));
    }

    #[cfg(feature = "nested-proof")]
    #[test]
    fn private_packet_messages_can_use_kernel_credentials_but_not_peek() -> io::Result<()> {
        use rustix::net::{
            AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendFlags,
            SocketFlags, SocketType, recvmsg, sendmsg, socketpair, sockopt::set_socket_passcred,
        };
        use std::{
            io::{IoSlice, IoSliceMut},
            mem::MaybeUninit,
        };

        let mut rules = child_rules(Some(77), Streams::default(), true, false, false, None)?;
        private_messages(&mut rules);
        let filter = ChildCalls::nested_guest(&rules, true)?;
        std::thread::spawn(move || -> io::Result<()> {
            assert!(filter.install());
            let (a, b) = socketpair(
                AddressFamily::UNIX,
                SocketType::SEQPACKET,
                SocketFlags::CLOEXEC,
                None,
            )?;
            set_socket_passcred(&b, true)?;
            sendmsg(
                &a,
                &[IoSlice::new(b"p")],
                &mut Default::default(),
                SendFlags::NOSIGNAL,
            )?;
            let mut data = [0];
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmCredentials(1))];
            let mut control = RecvAncillaryBuffer::new(&mut space);
            assert_eq!(
                recvmsg(&b, &mut [], &mut control, RecvFlags::PEEK).unwrap_err(),
                rustix::io::Errno::PERM
            );
            let flags = RecvFlags::DONTWAIT | RecvFlags::CMSG_CLOEXEC;
            recvmsg(&b, &mut [IoSliceMut::new(&mut data)], &mut control, flags)?;
            assert_eq!(&data, b"p");
            let mut messages = control.drain();
            let Some(RecvAncillaryMessage::ScmCredentials(sender)) = messages.next() else {
                panic!("missing kernel credentials");
            };
            assert_eq!(sender.pid, rustix::process::getpid());
            assert_eq!(sender.uid, rustix::process::geteuid());
            assert_eq!(sender.gid, rustix::process::getegid());
            assert!(messages.next().is_none());
            Ok(())
        })
        .join()
        .unwrap()
    }

    #[cfg(feature = "nested-proof")]
    #[test]
    fn the_nested_fixture_refuses_other_clone_flags_and_ordinary_images() -> io::Result<()> {
        assert!(Verified::nested_guest("fake").is_err());
        let prepared = ChildCalls::nested_guest(&base_calls(), false)?;
        std::thread::spawn(move || {
            assert!(prepared.install());
            let probe = (libc::CLONE_NEWUSER | libc::SIGCHLD) as u64;
            for flags in [
                libc::SIGCHLD as u64,
                probe | libc::CLONE_NEWNS as u64,
                probe | libc::CLONE_NEWCGROUP as u64,
                probe | (1 << 40),
            ] {
                // SAFETY: independent address space. Never let an unexpected
                // child return to the test harness.
                unsafe {
                    let pid = libc::syscall(libc::SYS_clone, flags, 0, 0, 0, 0);
                    if pid == 0 {
                        libc::_exit(1);
                    } else if pid > 0 {
                        libc::waitpid(pid as i32, std::ptr::null_mut(), 0);
                    }
                    assert_eq!(pid, -1);
                    assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
                }
            }
        })
        .join()
        .unwrap();
        Ok(())
    }

    #[test]
    #[cfg(all(feature = "nested-proof", target_arch = "x86_64"))]
    fn only_the_signed_guest_can_fork_with_glibc_and_its_child_stays_filtered() -> io::Result<()> {
        let rules = base_calls();
        for (prepared, allowed) in [
            (ChildCalls::threads_only(&rules)?, false),
            (ChildCalls::nested_guest(&rules, false)?, false),
            (ChildCalls::nested_guest(&rules, true)?, true),
        ] {
            std::thread::spawn(move || {
                assert!(prepared.install());
                let fork = 0x1200011u64;
                for flags in [
                    libc::SIGCHLD as u64,
                    fork | libc::CLONE_NEWNS as u64,
                    fork | libc::CLONE_NEWUSER as u64,
                    fork | libc::CLONE_NEWCGROUP as u64,
                    fork | (1 << 40),
                    fork,
                ] {
                    let mut tid = 0i32;
                    // SAFETY: An independent address space, a live child TID
                    // slot and only raw syscalls before the child exits.
                    unsafe {
                        let pid = libc::syscall(libc::SYS_clone, flags, 0, 0, &raw mut tid, 0);
                        if pid == 0 {
                            let restricted = tid == libc::gettid()
                                && libc::syscall(libc::SYS_unshare, 0) == -1
                                && libc::syscall(libc::SYS_setgid, libc::getgid()) == -1
                                && libc::syscall(libc::SYS_kill, libc::getppid(), 0) == -1;
                            libc::_exit(if restricted { 0 } else { 1 });
                        }
                        if pid > 0 {
                            let mut status = 0;
                            assert_eq!(libc::waitpid(pid as i32, &mut status, 0), pid as i32);
                            assert_eq!(status, 0);
                        } else {
                            assert_eq!(
                                io::Error::last_os_error().raw_os_error(),
                                Some(libc::EPERM)
                            );
                        }
                        assert_eq!(pid > 0, allowed && flags == fork);
                    }
                }
            })
            .join()
            .unwrap();
        }
        Ok(())
    }

    #[test]
    fn unix_clients_need_a_build_policy_and_cannot_create_socket_pairs() -> io::Result<()> {
        use rustix::net::{AddressFamily, SocketType, socket};
        use std::os::unix::net::UnixStream;
        for (wayland, build) in [
            (None, false),
            (Some(77), false),
            (None, true),
            (Some(77), true),
        ] {
            let prepared = calls(wayland, build, false)?;
            std::thread::spawn(move || {
                assert!(prepared.install());
                assert_eq!(
                    socket(AddressFamily::UNIX, SocketType::STREAM, None).is_ok(),
                    build
                );
                assert_eq!(
                    UnixStream::pair().unwrap_err().raw_os_error(),
                    Some(libc::EPERM)
                );
            })
            .join()
            .unwrap();
        }
        Ok(())
    }

    #[test]
    fn only_ordinary_clients_can_enable_ipv4_dns_errors_without_changing_the_mark() -> io::Result<()>
    {
        use libc::{IP_RECVERR, IPPROTO_IP, SOL_SOCKET};
        use rustix::net::{AddressFamily, SocketType, socket};
        let int = size_of::<libc::c_int>() as libc::socklen_t;
        for signed in [false, true] {
            let prepared = calls(Some(77), false, signed)?;
            let udp = std::thread::spawn(move || -> io::Result<_> {
                assert!(prepared.install());
                let udp = socket(AddressFamily::INET, SocketType::DGRAM, None)?;
                let set = |level, name, len| {
                    let data = [1i32, 0];
                    // SAFETY: Every tested length fits in data.
                    let rc = unsafe {
                        libc::setsockopt(udp.as_raw_fd(), level, name, data.as_ptr().cast(), len)
                    };
                    if rc == 0 {
                        None
                    } else {
                        io::Error::last_os_error().raw_os_error()
                    }
                };
                assert_eq!(
                    set(IPPROTO_IP, IP_RECVERR, int),
                    signed.then_some(libc::EPERM)
                );
                for (level, name, len) in [
                    (SOL_SOCKET, libc::SO_MARK, int),
                    (SOL_SOCKET, IP_RECVERR, int),
                    (IPPROTO_IP, libc::IP_TTL, int),
                    (libc::IPPROTO_IPV6, libc::IPV6_RECVERR, int),
                    (IPPROTO_IP, IP_RECVERR, int - 1),
                    (IPPROTO_IP, IP_RECVERR, int + 1),
                ] {
                    assert_eq!(set(level, name, len), Some(libc::EPERM));
                }
                Ok(udp)
            })
            .join()
            .unwrap()?;
            // Inspect the same, unconnected socket outside the filter. The
            // worker itself needs no additional getsockopt permission.
            let (mut enabled, mut len) = (0i32, int);
            // SAFETY: enabled has room for the requested integer.
            let rc = unsafe {
                libc::getsockopt(
                    udp.as_raw_fd(),
                    IPPROTO_IP,
                    IP_RECVERR,
                    (&raw mut enabled).cast(),
                    &mut len,
                )
            };
            assert_eq!((rc, len, enabled), (0, int, i32::from(!signed)));
        }
        Ok(())
    }

    #[test]
    fn only_signed_clients_can_request_sender_credentials_and_no_other_option() -> io::Result<()> {
        use libc::{SO_PASSCRED, SOL_SOCKET};
        use rustix::net::sockopt::{set_socket_passcred, socket_passcred};
        for signed in [false, true] {
            let (socket, _peer) = channel()?;
            let local = socket.try_clone()?;
            assert!(!socket_passcred(&socket)?);
            let prepared = calls(Some(77), false, signed)?;
            std::thread::spawn(move || {
                assert!(prepared.install());
                let result = set_socket_passcred(&local, true);
                if signed {
                    result.unwrap();
                } else {
                    assert_eq!(result, Err(rustix::io::Errno::PERM));
                }
                let int = size_of::<libc::c_int>() as libc::socklen_t;
                for (level, name, len) in [
                    (libc::IPPROTO_IP, SO_PASSCRED, int),
                    (libc::IPPROTO_TCP, SO_PASSCRED, int),
                    (SOL_SOCKET, SO_PASSCRED, int - 1),
                    (SOL_SOCKET, SO_PASSCRED, int + 1),
                    (SOL_SOCKET, libc::SO_MARK, int),
                    (SOL_SOCKET, libc::SO_ATTACH_BPF, int),
                    (SOL_SOCKET, libc::SO_BINDTODEVICE, int),
                    (SOL_SOCKET, libc::SO_RCVBUFFORCE, int),
                    (SOL_SOCKET, libc::SO_KEEPALIVE, int),
                ] {
                    let value = [1i32, 0];
                    // SAFETY: Every tested length fits in value.
                    let result = unsafe {
                        libc::setsockopt(local.as_raw_fd(), level, name, value.as_ptr().cast(), len)
                    };
                    assert_eq!(result, -1);
                    assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
                }
            })
            .join()
            .unwrap();
            assert_eq!(socket_passcred(&socket)?, signed);
        }
        Ok(())
    }

    #[test]
    fn only_signed_clients_get_private_packet_pairs_with_optional_cloexec() -> io::Result<()> {
        use libc::{
            AF_INET, AF_UNIX, SOCK_CLOEXEC, SOCK_DGRAM, SOCK_NONBLOCK, SOCK_SEQPACKET, SOCK_STREAM,
        };
        use rustix::io::{FdFlags, fcntl_getfd};
        use rustix::net::{
            AddressFamily, RecvFlags, SendFlags, SocketType, recvmsg, sendmsg, socket,
        };
        let pair = |domain, kind, protocol| -> io::Result<[OwnedFd; 2]> {
            let mut sockets = [-1; 2];
            // SAFETY: socketpair writes two owned descriptors only on success.
            if unsafe { libc::socketpair(domain, kind, protocol, sockets.as_mut_ptr()) } != 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: Each descriptor has one owner and is closed after this case.
            Ok(sockets.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) }))
        };
        for (build, signed) in [(false, false), (true, false), (false, true), (true, true)] {
            let prepared = calls(Some(77), build, signed)?;
            std::thread::spawn(move || {
                assert!(prepared.install());
                for (domain, kind, protocol) in [
                    (AF_INET, SOCK_SEQPACKET, 0),
                    (AF_UNIX, SOCK_DGRAM, 0),
                    (AF_UNIX, SOCK_STREAM, 0),
                    (AF_UNIX, SOCK_SEQPACKET | SOCK_NONBLOCK, 0),
                    (AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC | SOCK_NONBLOCK, 0),
                    (AF_UNIX, SOCK_SEQPACKET | 0x40000000, 0),
                    (AF_UNIX, SOCK_SEQPACKET, 1),
                    (AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 1),
                ] {
                    assert_eq!(
                        pair(domain, kind, protocol).unwrap_err().raw_os_error(),
                        Some(libc::EPERM)
                    );
                }
                for kind in [SocketType::DGRAM, SocketType::SEQPACKET] {
                    assert_eq!(
                        socket(AddressFamily::UNIX, kind, None).unwrap_err(),
                        rustix::io::Errno::PERM
                    );
                }
                for flags in [0, SOCK_CLOEXEC] {
                    let result = pair(AF_UNIX, SOCK_SEQPACKET | flags, 0);
                    if !signed {
                        assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::EPERM));
                        continue;
                    }
                    let [one, two] = result.unwrap();
                    for end in [&one, &two] {
                        assert_eq!(
                            fcntl_getfd(end).unwrap().contains(FdFlags::CLOEXEC),
                            flags == SOCK_CLOEXEC
                        );
                    }
                    assert_eq!(rustix::io::write(&one, b"a").unwrap(), 1);
                    assert_eq!(rustix::io::read(&two, &mut [0; 1]).unwrap(), 1);
                    assert_eq!(
                        sendmsg(&one, &[], &mut Default::default(), SendFlags::empty()),
                        Err(rustix::io::Errno::PERM)
                    );
                    assert_eq!(
                        recvmsg(&two, &mut [], &mut Default::default(), RecvFlags::DONTWAIT)
                            .unwrap_err(),
                        rustix::io::Errno::PERM
                    );
                }
            })
            .join()
            .unwrap();
        }
        Ok(())
    }

    #[test]
    fn only_a_display_buffer_launch_gets_non_executable_close_on_exec_memfds() -> io::Result<()> {
        use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
        let buffers = || Streams {
            pixels: true,
            ..Streams::default()
        };
        for service in [
            Streams {
                ssh: true,
                ..buffers()
            },
            Streams {
                build: true,
                ..buffers()
            },
            Streams {
                capture: true,
                ..buffers()
            },
        ] {
            assert!(child_calls(Some(77), service, false, false, false, None).is_err());
        }
        assert!(child_calls(None, buffers(), false, false, false, None).is_err());
        assert!(child_calls(Some(77), buffers(), true, false, false, None).is_err());
        assert!(child_calls(Some(77), buffers(), false, false, false, Some(78)).is_err());
        for pixels in [false, true] {
            let prepared = child_calls(
                Some(77),
                Streams {
                    pixels,
                    ..Streams::default()
                },
                false,
                false,
                false,
                None,
            )?;
            std::thread::spawn(move || {
                assert!(prepared.install());
                let flags = MemfdFlags::CLOEXEC | MemfdFlags::NOEXEC_SEAL;
                for request in [flags, flags | MemfdFlags::ALLOW_SEALING] {
                    let file = memfd_create("bitmap", request);
                    if pixels {
                        ftruncate(file.unwrap(), 4096).unwrap();
                    } else {
                        assert_eq!(file.unwrap_err(), rustix::io::Errno::PERM);
                    }
                }
                for bad in [
                    MemfdFlags::empty(),
                    MemfdFlags::CLOEXEC,
                    MemfdFlags::NOEXEC_SEAL,
                    MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
                    flags | MemfdFlags::HUGETLB,
                ] {
                    assert_eq!(
                        memfd_create("bitmap", bad).unwrap_err(),
                        if pixels && bad == MemfdFlags::CLOEXEC {
                            rustix::io::Errno::NOSYS
                        } else {
                            rustix::io::Errno::PERM
                        }
                    );
                }
                let flags = (1_u64 << 32) | u64::from(libc::MFD_CLOEXEC);
                // SAFETY: live C string and a scalar flags word.
                let result =
                    unsafe { libc::syscall(libc::SYS_memfd_create, c"bitmap".as_ptr(), flags) };
                assert_eq!(result, -1);
                assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
            })
            .join()
            .unwrap();
        }
        Ok(())
    }

    #[test]
    fn only_display_buffers_get_the_wayland_ftruncate_fallback() -> io::Result<()> {
        use rustix::fs::{MemfdFlags, SealFlags, fcntl_add_seals, fstat, ftruncate, memfd_create};
        let display = child_calls(
            Some(77),
            Streams {
                pixels: true,
                ..Streams::default()
            },
            false,
            false,
            false,
            None,
        )?;
        for (prepared, expected) in [
            (display, libc::EINVAL),
            (calls(None, false, false)?, libc::EPERM),
            (calls(Some(77), false, false)?, libc::EPERM),
            (calls(Some(77), true, false)?, libc::EPERM),
            (calls(Some(77), false, true)?, libc::EPERM),
        ] {
            let file = memfd_create(
                "cursor",
                MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING | MemfdFlags::NOEXEC_SEAL,
            )?;
            std::thread::spawn(move || -> io::Result<()> {
                assert!(prepared.install());
                assert_eq!(
                    memfd_create("gtk", MemfdFlags::CLOEXEC).unwrap_err(),
                    if expected == libc::EINVAL {
                        rustix::io::Errno::NOSYS
                    } else {
                        rustix::io::Errno::PERM
                    }
                );
                fcntl_add_seals(&file, SealFlags::SHRINK | SealFlags::SEAL)?;
                let fd = file.as_raw_fd();
                // SAFETY: live descriptor, scalar arguments only.
                let result = unsafe { libc::posix_fallocate(fd, 0, 4096) };
                assert_eq!(result, expected);
                assert_eq!(fstat(&file)?.st_size, 0);
                for mode in [libc::FALLOC_FL_KEEP_SIZE as u64, 1_u64 << 32] {
                    // SAFETY: pass the entire mode word to the filter.
                    let result =
                        unsafe { libc::syscall(libc::SYS_fallocate, fd, mode, 0_u64, 4096_u64) };
                    assert_eq!(result, -1);
                    assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
                }
                if result == libc::EINVAL {
                    ftruncate(&file, 4096)?;
                    assert_eq!(fstat(&file)?.st_size, 4096);
                }
                Ok(())
            })
            .join()
            .unwrap()?;
        }
        Ok(())
    }

    #[test]
    fn a_display_only_xdg_launch_can_create_settings_folders_and_replace_files() -> io::Result<()> {
        use rustix::fs::{AtFlags, Mode, fchmod, mkdirat, renameat, unlinkat};
        use std::fs;

        for pixels in [false, true] {
            let root = tempfile::tempdir()?;
            let path = root.path().to_owned();
            let dir = File::open(&path)?;
            let prepared = child_calls(
                Some(77),
                Streams {
                    pixels,
                    ..Streams::default()
                },
                false,
                false,
                false,
                None,
            )?;
            std::thread::spawn(move || -> io::Result<()> {
                assert!(prepared.install());
                let create = mkdirat(&dir, "settings", Mode::RWXU);
                if !pixels {
                    assert_eq!(create, Err(rustix::io::Errno::PERM));
                    assert_eq!(
                        fs::create_dir(path.join("folder"))
                            .unwrap_err()
                            .raw_os_error(),
                        Some(libc::EPERM)
                    );
                    return Ok(());
                }
                create?;
                let file = path.join("settings/menu");
                fs::write(&file, "old")?;
                fs::write(path.join("new"), "saved")?;
                renameat(&dir, "new", &dir, "settings/menu")?;
                assert_eq!(fs::read(&file)?, b"saved");
                assert_eq!(fchmod(&dir, Mode::RWXU), Err(rustix::io::Errno::PERM));
                assert!(fs::hard_link(&file, path.join("link")).is_err());
                assert!(std::os::unix::fs::symlink(&file, path.join("alias")).is_err());
                fs::create_dir(path.join("folder"))?;
                let moved = path.join("folder/moved");
                fs::rename(file, &moved)?;
                fs::remove_file(moved)?;
                fs::remove_dir(path.join("folder"))?;
                unlinkat(&dir, "settings", AtFlags::REMOVEDIR)?;
                Ok(())
            })
            .join()
            .unwrap()?;
        }
        Ok(())
    }

    #[test]
    fn only_signed_display_clients_get_ordinary_pipe_flags() -> io::Result<()> {
        use libc::{O_CLOEXEC, O_DIRECT, O_EXCL, O_NONBLOCK};
        let pipe = |flags| -> io::Result<[OwnedFd; 2]> {
            let mut ends = [-1; 2];
            // SAFETY: pipe2 writes two descriptors on success only.
            if unsafe { libc::pipe2(ends.as_mut_ptr(), flags) } != 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: No other owner has received either descriptor.
            Ok(ends.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) }))
        };
        for display in [None, Some(77)] {
            for (build, signed) in [(false, false), (true, false), (false, true)] {
                let prepared = calls(display, build, signed)?;
                std::thread::spawn(move || {
                    assert!(prepared.install());
                    for flags in [0, O_CLOEXEC, O_NONBLOCK, O_CLOEXEC | O_NONBLOCK] {
                        let result = pipe(flags);
                        let wakeup = !build && flags == O_CLOEXEC | O_NONBLOCK;
                        if display.is_some() && (signed || flags == O_CLOEXEC || wakeup) {
                            let [reader, writer] = result.unwrap();
                            if flags & O_NONBLOCK != 0 {
                                assert_eq!(
                                    rustix::io::read(&reader, &mut [0; 1]),
                                    Err(rustix::io::Errno::AGAIN)
                                );
                            }
                            assert_eq!(rustix::io::write(&writer, b"a").unwrap(), 1);
                            assert_eq!(rustix::io::read(&reader, &mut [0; 1]).unwrap(), 1);
                        } else {
                            assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::EPERM));
                        }
                        // O_EXCL is Linux's O_NOTIFICATION_PIPE for pipe2.
                        for special in [O_EXCL, O_DIRECT, libc::O_APPEND, i32::MIN] {
                            assert_eq!(
                                pipe(flags | special).unwrap_err().raw_os_error(),
                                Some(libc::EPERM)
                            );
                        }
                    }
                })
                .join()
                .unwrap();
            }
        }
        Ok(())
    }

    #[test]
    fn only_the_signed_runtime_can_half_close_its_sandbox_channel() -> io::Result<()> {
        use rustix::net::{Shutdown, shutdown};
        for (build, signed) in [(false, false), (true, false), (false, true), (true, true)] {
            let (sender, receiver) = channel()?;
            let prepared = calls(Some(77), build, signed)?;
            std::thread::spawn(move || {
                assert!(prepared.install());
                let denied = Err(rustix::io::Errno::PERM);
                assert_eq!(shutdown(&sender, Shutdown::Both), denied);
                let expected = if signed { Ok(()) } else { denied };
                assert_eq!(shutdown(&sender, Shutdown::Read), expected);
                assert_eq!(shutdown(&receiver, Shutdown::Write), expected);
                assert_eq!(rustix::io::write(&sender, b"a").unwrap(), 1);
                assert_eq!(rustix::io::read(&receiver, &mut [0; 1]).unwrap(), 1);
            })
            .join()
            .unwrap();
        }
        Ok(())
    }

    #[test]
    #[cfg(feature = "build-proof")]
    fn cargo_gets_only_the_address_of_the_bound_listener() -> io::Result<()> {
        use std::os::{
            linux::net::SocketAddrExt,
            unix::net::{SocketAddr, UnixListener},
        };
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("build.sock");
        let listener = UnixListener::bind(&path)?;
        assert_eq!(
            service_setting(Service::Build, &listener)?.to_bytes(),
            format!("DOMA_ROOM_BUILDS={}", path.display()).as_bytes()
        );
        let unnamed = SocketAddr::from_abstract_name([])?;
        assert!(service_setting(Service::Build, &UnixListener::bind_addr(&unnamed)?).is_err());
        Ok(())
    }

    #[test]
    #[cfg(feature = "build-proof")]
    fn native_capture_allows_only_separate_media_and_display_descriptors() -> io::Result<()> {
        use rustix::net::{RecvFlags, SendFlags, recvmsg, sendmsg};
        use std::os::unix::net::UnixStream;
        let (pinned, other) = UnixStream::pair()?;
        let fd = pinned.as_raw_fd();
        let native = || Streams {
            capture: true,
            native: Some(fd),
            ..Streams::default()
        };
        for invalid in [
            Streams {
                capture: false,
                ..native()
            },
            Streams {
                native: Some(2),
                ..native()
            },
            Streams {
                build: true,
                ..native()
            },
            Streams {
                ssh: true,
                ..native()
            },
        ] {
            assert!(child_calls(None, invalid, false, false, false, None).is_err());
        }
        assert!(child_calls(Some(fd), native(), false, false, false, None).is_err());
        assert!(child_calls(Some(1), native(), false, false, false, None).is_err());
        let (display, _server) = UnixStream::pair()?;
        let wayland = Some(display.as_raw_fd());
        assert!(child_calls(wayland, native(), false, false, false, Some(77)).is_err());
        assert!(child_calls(None, native(), true, false, false, None).is_err());
        assert!(child_calls(None, native(), false, false, false, Some(77)).is_err());
        let prepared = child_calls(wayland, native(), false, false, false, None)?;
        std::thread::spawn(move || {
            assert!(prepared.install());
            assert!(sendmsg(&display, &[], &mut Default::default(), SendFlags::NOSIGNAL).is_ok());
            assert!(sendmsg(&pinned, &[], &mut Default::default(), SendFlags::NOSIGNAL).is_ok());
            assert_eq!(
                sendmsg(&other, &[], &mut Default::default(), SendFlags::NOSIGNAL).unwrap_err(),
                rustix::io::Errno::PERM
            );
            assert_eq!(
                recvmsg(
                    &other,
                    &mut [],
                    &mut Default::default(),
                    RecvFlags::DONTWAIT
                )
                .unwrap_err(),
                rustix::io::Errno::PERM
            );
            assert_eq!(rustix::net::sockopt::socket_error(&pinned), Ok(Ok(())));
            assert_eq!(
                rustix::net::sockopt::socket_error(&other),
                Err(rustix::io::Errno::PERM)
            );
        })
        .join()
        .unwrap();
        Ok(())
    }

    #[test]
    #[cfg(feature = "build-proof")]
    fn capture_gets_only_its_relay_without_control_messages_or_tool_rights() -> io::Result<()> {
        use rustix::net::{RecvFlags, SendFlags, recvmsg, sendmsg};
        use std::os::unix::net::{UnixListener, UnixStream};
        let root = tempfile::tempdir()?;
        let path = root.path().join("capture");
        let listener = UnixListener::bind(&path)?;
        assert_eq!(
            service_setting(Service::Capture, &listener)?.to_bytes(),
            format!("PIPEWIRE_REMOTE={}", path.display()).as_bytes()
        );
        let server = UnixListener::bind(root.path().join("pipewire-0"))?;
        assert!(service_setting(Service::Capture, &server).is_err());
        let relay = || Streams {
            capture: true,
            ..Streams::default()
        };
        assert!(child_calls(None, relay(), false, true, false, None).is_err());
        assert!(child_calls(Some(77), relay(), false, false, true, None).is_err());
        assert!(child_calls(None, relay(), false, false, false, Some(72)).is_err());
        let prepared = child_calls(None, relay(), false, false, false, None)?;
        std::thread::spawn(move || {
            assert!(prepared.install());
            let client = UnixStream::connect(path).unwrap();
            assert_eq!(
                UnixStream::pair().unwrap_err().raw_os_error(),
                Some(libc::EPERM)
            );
            assert_eq!(
                sendmsg(&client, &[], &mut Default::default(), SendFlags::NOSIGNAL).unwrap_err(),
                rustix::io::Errno::PERM
            );
            assert_eq!(
                recvmsg(
                    &client,
                    &mut [],
                    &mut Default::default(),
                    RecvFlags::DONTWAIT
                )
                .unwrap_err(),
                rustix::io::Errno::PERM
            );
        })
        .join()
        .unwrap();
        Ok(())
    }

    #[test]
    #[cfg(feature = "build-proof")]
    fn only_the_supplied_ssh_listener_sets_the_agent_address() -> io::Result<()> {
        use std::os::unix::net::UnixListener;
        let directory = tempfile::tempdir()?;
        let keys = directory.path().join("doma-keys");
        std::fs::create_dir(&keys)?;
        let path = keys.join("ssh");
        let listener = UnixListener::bind(&path)?;
        assert_eq!(
            service_setting(Service::Ssh, &listener)?.to_bytes(),
            format!("SSH_AUTH_SOCK={}", path.display()).as_bytes()
        );
        for wrong in [
            keys.join("secret"),
            directory.path().join("ssh"),
            directory.path().join("build.sock"),
        ] {
            assert!(service_setting(Service::Ssh, &UnixListener::bind(wrong)?).is_err());
        }
        Ok(())
    }

    #[test]
    fn cargo_file_calls_require_both_the_verified_tool_and_its_listener() -> io::Result<()> {
        use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
        for ssh in [false, true] {
            assert!(
                child_calls(
                    None,
                    Streams {
                        ssh,
                        ..Streams::default()
                    },
                    false,
                    true,
                    false,
                    None
                )
                .is_err()
            );
            assert!(
                child_calls(
                    None,
                    Streams {
                        build: true,
                        ssh,
                        ..Streams::default()
                    },
                    true,
                    true,
                    false,
                    None
                )
                .is_err()
            );
        }
        for (build, ssh, signed, cargo) in [
            (false, false, false, false),
            (false, true, false, false),
            (true, false, false, false),
            (true, false, true, false),
            (true, false, false, true),
            (true, true, false, true),
        ] {
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("new");
            let prepared = child_calls(
                None,
                Streams {
                    build,
                    ssh,
                    ..Streams::default()
                },
                signed,
                cargo,
                false,
                None,
            )?;
            std::thread::spawn(move || {
                assert!(prepared.install());
                assert_eq!(
                    std::os::unix::net::UnixDatagram::unbound()
                        .unwrap_err()
                        .raw_os_error(),
                    Some(libc::EPERM)
                );
                assert_eq!(
                    rustix::net::socket(
                        rustix::net::AddressFamily::UNIX,
                        rustix::net::SocketType::STREAM,
                        None
                    )
                    .is_ok(),
                    build || ssh
                );
                assert_eq!(std::fs::create_dir(&path).is_ok(), cargo);
                let opened = openat2(
                    CWD,
                    path.parent().unwrap(),
                    OFlags::DIRECTORY | OFlags::RDONLY,
                    Mode::empty(),
                    ResolveFlags::NO_SYMLINKS,
                );
                assert_eq!(opened.is_ok(), cargo);
                assert!(std::os::unix::fs::symlink("elsewhere", path.join("link")).is_err());
            })
            .join()
            .unwrap();
        }
        Ok(())
    }

    #[cfg(feature = "push-proof")]
    #[test]
    fn git_needs_the_agent_and_display_and_cannot_open_another_channel() -> io::Result<()> {
        let prepare = |wayland, ssh, signed, push| {
            child_calls(
                wayland,
                Streams {
                    build: true,
                    ssh,
                    ..Streams::default()
                },
                signed,
                false,
                push,
                None,
            )
        };
        assert!(prepare(None, true, false, true).is_err());
        assert!(prepare(Some(77), false, false, true).is_err());
        assert!(prepare(Some(77), true, true, true).is_err());
        for push in [false, true] {
            let calls = prepare(Some(77), true, false, push)?;
            std::thread::spawn(move || {
                assert!(calls.install());
                let check = || {
                    assert!(std::os::unix::net::UnixStream::pair().is_err());
                    assert!(UnixDatagram::unbound().is_err());
                    // SAFETY: these calls have no pointer arguments and
                    // must fail before changing the calling thread.
                    unsafe {
                        assert_eq!(libc::unshare(libc::CLONE_NEWNET), -1);
                        assert_eq!(libc::kill(libc::getppid(), 0), -1);
                    }
                };
                check();
                let thread = std::thread::Builder::new().spawn(check);
                assert_eq!(thread.is_ok(), push);
                if let Ok(thread) = thread {
                    thread.join().unwrap();
                }
            })
            .join()
            .unwrap();
        }
        Ok(())
    }

    #[test]
    fn signed_clients_can_read_saved_ids_but_setters_stay_blocked() -> io::Result<()> {
        let read = |call| -> io::Result<[u32; 3]> {
            let mut ids = [0; 3];
            let [real, effective, saved] = &mut ids;
            // SAFETY: getresuid and getresgid each fill three distinct u32s.
            if unsafe { libc::syscall(call, real, effective, saved) } != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(ids)
        };
        for signed in [false, true] {
            let prepared = calls(Some(77), false, signed)?;
            std::thread::spawn(move || -> io::Result<()> {
                let uid = read(libc::SYS_getresuid)?;
                let gid = read(libc::SYS_getresgid)?;
                assert!(prepared.install());
                for (get, set, ids) in [
                    (libc::SYS_getresuid, libc::SYS_setresuid, uid),
                    (libc::SYS_getresgid, libc::SYS_setresgid, gid),
                ] {
                    if signed {
                        assert_eq!(read(get)?, ids);
                    } else {
                        assert_eq!(read(get).unwrap_err().raw_os_error(), Some(libc::EPERM));
                    }
                    // SAFETY: Ask only for the thread's unchanged IDs.
                    let [real, effective, saved] = ids;
                    assert_eq!(unsafe { libc::syscall(set, real, effective, saved) }, -1);
                    assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
                }
                Ok(())
            })
            .join()
            .unwrap()?;
        }
        Ok(())
    }

    #[test]
    fn signed_threads_inherit_the_filter_and_cannot_fork_or_change_groups() -> io::Result<()> {
        check_threads(true)
    }

    #[test]
    fn display_threads_inherit_the_filter_and_keep_only_the_bare_fork() -> io::Result<()> {
        check_threads(false)
    }

    fn check_threads(signed: bool) -> io::Result<()> {
        let prepared = calls(Some(77), false, signed)?;
        std::thread::spawn(move || -> io::Result<()> {
            assert!(prepared.install());
            let parent = rustix::thread::gettid();
            let process = std::process::id();
            std::thread::Builder::new()
                .spawn(move || {
                    assert_ne!(rustix::thread::gettid(), parent);
                    assert_eq!(std::process::id(), process);
                    let refused = |result, errno| {
                        assert_eq!(result, -1);
                        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(errno));
                    };
                    // SAFETY: No valid namespace or cgroup descriptor, no new
                    // identity, and signal zero. The clone3 arguments live through the call.
                    unsafe {
                        let mut args: libc::clone_args = std::mem::zeroed();
                        args.flags = libc::CLONE_INTO_CGROUP;
                        args.cgroup = u64::MAX;
                        refused(
                            libc::syscall(libc::SYS_clone3, &args, size_of_val(&args)),
                            libc::ENOSYS,
                        );
                        refused(
                            libc::syscall(libc::SYS_setns, -1, libc::CLONE_NEWUSER),
                            libc::EPERM,
                        );
                        refused(libc::syscall(libc::SYS_unshare, 0), libc::EPERM);
                        refused(libc::syscall(libc::SYS_setgid, libc::getgid()), libc::EPERM);
                        refused(
                            libc::syscall(libc::SYS_tgkill, process, parent.as_raw_pid(), 0),
                            libc::EPERM,
                        );
                        // A thread with no shared signal table is invalid even without the filter.
                        for extra in [
                            0,
                            libc::CLONE_NEWCGROUP,
                            libc::CLONE_NEWNS,
                            libc::CLONE_NEWUSER,
                        ] {
                            refused(
                                libc::syscall(
                                    libc::SYS_clone,
                                    libc::CLONE_THREAD | extra,
                                    0,
                                    0,
                                    0,
                                    0,
                                ),
                                libc::EPERM,
                            );
                        }
                        // The ordinary display client kept just the bare fork.
                        // Never share memory. Collect even an unexpected child.
                        let fork = libc::SIGCHLD as u64;
                        for flags in [
                            fork,
                            fork | (libc::CLONE_CHILD_SETTID | libc::CLONE_CHILD_CLEARTID) as u64,
                            fork | libc::CLONE_NEWUSER as u64,
                            fork | libc::CLONE_NEWNS as u64,
                            fork | libc::CLONE_NEWCGROUP as u64,
                            fork | (1 << 40),
                        ] {
                            let pid = libc::syscall(libc::SYS_clone, flags, 0, 0, 0, 0);
                            if pid == 0 {
                                libc::_exit(0);
                            } else if pid > 0 {
                                let mut status = 0;
                                assert_eq!(libc::waitpid(pid as i32, &mut status, 0), pid as i32);
                                assert_eq!(status, 0);
                            } else {
                                refused(pid, libc::EPERM);
                            }
                            assert_eq!(pid > 0, !signed && flags == fork);
                        }
                    }
                })?
                .join()
                .unwrap();
            Ok(())
        })
        .join()
        .unwrap()
    }

    #[test]
    fn child_filter_cannot_signal_the_launcher_or_change_groups() {
        let prepared = calls(None, false, false).unwrap();
        std::thread::spawn(move || {
            assert!(prepared.install());
            // SAFETY: signal zero sends nothing. The group call uses
            // the unchanged ID and the filter must refuse it regardless.
            unsafe {
                for result in [
                    libc::syscall(libc::SYS_tgkill, libc::getpid(), libc::gettid(), 0),
                    libc::syscall(libc::SYS_setgid, libc::getgid()),
                    libc::syscall(libc::SYS_clone3, std::ptr::null::<libc::clone_args>(), 0),
                ] {
                    assert_eq!(result, -1);
                }
            }
            assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
        })
        .join()
        .unwrap();
    }
}
