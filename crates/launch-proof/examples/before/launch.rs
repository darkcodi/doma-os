//! The trusted, single-threaded part of the experiment. No branch below
//! starts an executable before the group and the execution policy exist.

use super::service;
use doma_launch_proof::{GROUPS, Identity, RECORDS, protected};
use doma_limits::Call::{Any, With};
use doma_permissions::App;
use landlock::{
    ABI, Access, AccessFs, CompatLevel, Compatible, PathBeneath, Ruleset, RulesetAttr,
    RulesetCreated, RulesetCreatedAttr, Scope,
};
use sha2::{Digest, Sha256};
use std::{
    ffi::CString,
    fs::{self, File},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
            net::UnixDatagram,
        },
    },
    path::{Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub struct Group {
    folder: PathBuf,
    registration: PathBuf,
    pub identity: Identity,
}

impl Group {
    fn create(slot: usize, app: &App, owner: u32) -> Result<Self> {
        for path in [GROUPS, RECORDS] {
            let dir = Path::new(path);
            protected(dir.parent().unwrap())?;
            match fs::create_dir(dir) {
                Ok(()) if path == RECORDS => {
                    fs::set_permissions(dir, fs::Permissions::from_mode(0o755))?
                }
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
            protected(dir)?;
        }
        if rustix::fs::statfs(GROUPS)?.f_type != 0x63677270 {
            return Err("cgroup v2 is required".into());
        }
        let name = format!("{}-{slot}", std::process::id());
        let folder = Path::new(GROUPS).join(&name);
        let registration = Path::new(RECORDS).join(&name);
        fs::create_dir(&folder)?;
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&registration)
            .inspect_err(|_| {
                let _ = fs::remove_dir(&folder);
            })?;
        let id = protected(&folder)?.ino();
        let group = Group {
            folder,
            registration,
            identity: Identity {
                app: app.app.clone(),
                group: id,
            },
        };
        write!(file, "{id} {owner} {}", app.app)?;
        file.set_permissions(fs::Permissions::from_mode(0o644))?;
        Ok(group)
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // Only the newly created, non-delegated group of this one run.
        let _ = fs::write(self.folder.join("cgroup.kill"), "1");
        let _ = fs::remove_file(&self.registration);
        let _ = fs::remove_dir(&self.folder);
    }
}

pub struct Run {
    pub group: Group,
    pub pid: i32,
    pub exit: OwnedFd,
    pub socket: UnixDatagram,
}

pub struct Setup {
    pub uid: u32,
    pub gid: u32,
    pub probe: PathBuf,
    pub helper: PathBuf,
    pub denied: PathBuf,
}

/// Root supplies the catalog, including the expected digest. Hash and
/// execute the same descriptor. No lookup in PATH or user desktop files.
fn image(path: &Path, sha256: &str) -> Result<File> {
    let info = protected(path)?;
    if !info.is_file() || info.mode() & 0o111 == 0 || info.mode() & 0o6000 != 0 {
        return Err("not a regular executable".into());
    }
    let mut file = File::open(path)?;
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
    if bytes.iter().map(|b| format!("{b:02x}")).collect::<String>() != sha256 {
        return Err("wrong package".into());
    }
    Ok(file)
}

fn limits(setup: &Setup, path: &Path, app: &App, image: &File) -> Result<RulesetCreated> {
    if !service::tool(app, "before") || service::tool(app, "firefox") {
        return Err("Other programs did not allow the proof tool alone".into());
    }
    let read = AccessFs::ReadFile;
    let run = read | AccessFs::Execute;
    let mut rules = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI::V6))?
        .scope(Scope::from_all(ABI::V6))?
        .create()?
        .add_rule(PathBeneath::new(image, run))?
        .add_rule(PathBeneath::new(File::open(&setup.probe)?, read))?
        .add_rule(PathBeneath::new(File::open(&setup.helper)?, run))?;
    // Doma links against the Nix store. No read access to user data, /proc,
    // devices, service state or cgroup controls is needed for this proof.
    rules = rules.add_rule(PathBeneath::new(
        File::open("/nix/store")?,
        read | AccessFs::ReadDir,
    ))?;
    for image in [path, &setup.helper] {
        if let Some(loader) = doma_limits::loader(image)? {
            let loader = loader.canonicalize()?;
            protected(&loader)?;
            rules = rules.add_rule(PathBeneath::new(File::open(loader)?, run))?;
        }
    }
    Ok(rules)
}

fn confine(rules: RulesetCreated) -> Result<()> {
    rules.restrict_self()?;
    // Start with the Doma reader allowlist. No ptrace, process_vm_*,
    // pidfd_getfd, network, sendmsg, io_uring, setsid, metadata changes,
    // cgroup migration or new namespaces. Landlock checks open and exec.
    let mut calls = [
        libc::SYS_openat,
        libc::SYS_newfstatat,
        libc::SYS_fstat,
        libc::SYS_pread64,
        libc::SYS_close_range,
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
        libc::SYS_execveat,
        libc::SYS_execve,
        libc::SYS_prctl,
        libc::SYS_getcwd,
        libc::SYS_getdents64,
        libc::SYS_uname,
        libc::SYS_poll,
    ]
    .map(Any)
    .to_vec();
    #[cfg(target_arch = "x86_64")]
    calls.push(Any(libc::SYS_arch_prctl));
    calls.push(With(libc::SYS_clone, 0, libc::SIGCHLD as u32));
    calls.push(With(libc::SYS_prlimit64, 0, 0));
    doma_limits::only(&calls)?;
    Ok(())
}

impl Setup {
    pub fn start(&self, slot: usize, app: &App, path: &Path, sha256: &str) -> Result<Run> {
        if self.uid == 0 || self.gid == 0 || !doma_permissions::is_app(&app.app) {
            return Err("invalid proof user or app".into());
        }
        for file in [&self.probe, &self.helper, &self.denied] {
            if !protected(file)?.is_file() {
                return Err("expected an installed file".into());
            }
        }
        if protected(&self.denied)?.mode() & 0o111 == 0 {
            return Err("the negative witness must be executable".into());
        }
        let image = image(path, sha256)?;
        let rules = limits(self, path, app, &image)?;
        let group = Group::create(slot, app, self.uid)?;
        let folder = File::open(&group.folder)?;
        let null = File::options().read(true).write(true).open("/dev/null")?;
        let (socket, client) = service::channel()?;
        let environment = [
            CString::new(format!("LD_PRELOAD={}", self.probe.display()))?,
            CString::new(format!("DOMA_PROOF_TOOL={}", self.helper.display()))?,
            CString::new(format!("DOMA_PROOF_DENIED={}", self.denied.display()))?,
            CString::new(format!(
                "DOMA_PROOF_RECORD={}",
                group.registration.display()
            ))?,
        ];
        let mut env: Vec<_> = environment.iter().map(|s| s.as_ptr()).collect();
        env.push(std::ptr::null());
        let program = CString::new(path.as_os_str().as_encoded_bytes())?;
        let argv = [program.as_ptr(), c"--version".as_ptr(), std::ptr::null()];
        let mut exit = -1i32;
        // SAFETY: no other threads. A fork-like clone3 with separate memory
        // and descriptor table. The child only returns through exec or _exit.
        unsafe {
            let mut args: libc::clone_args = std::mem::zeroed();
            args.flags = libc::CLONE_INTO_CGROUP | libc::CLONE_PIDFD as u64;
            args.cgroup = folder.as_raw_fd() as u64;
            args.exit_signal = libc::SIGCHLD as u64;
            args.pidfd = (&raw mut exit) as u64;
            let pid = libc::syscall(libc::SYS_clone3, &args, size_of_val(&args));
            if pid < 0 {
                return Err(io::Error::last_os_error().into());
            }
            if pid == 0 {
                let service = super::probe::SERVICE;
                if image.as_raw_fd() == service
                    || null.as_raw_fd() == service
                    || null.as_raw_fd() < 3
                    || client.as_raw_fd() == service
                    || libc::setsid() < 0
                    || libc::chdir(c"/".as_ptr()) < 0
                    || libc::setgroups(0, std::ptr::null()) < 0
                    || libc::setresgid(self.gid, self.gid, self.gid) < 0
                    || libc::setresuid(self.uid, self.uid, self.uid) < 0
                    || libc::syscall(
                        libc::SYS_close_range,
                        0u32,
                        u32::MAX,
                        libc::CLOSE_RANGE_CLOEXEC,
                    ) < 0
                    || (0..=2).any(|fd| libc::dup2(null.as_raw_fd(), fd) != fd)
                    || libc::dup2(client.as_raw_fd(), service) != service
                    || confine(rules).is_err()
                {
                    libc::_exit(120);
                }
                libc::execveat(
                    image.as_raw_fd(),
                    c"".as_ptr(),
                    argv.as_ptr().cast(),
                    env.as_ptr().cast(),
                    libc::AT_EMPTY_PATH,
                );
                libc::_exit(121);
            }
            Ok(Run {
                group,
                pid: pid as i32,
                exit: OwnedFd::from_raw_fd(exit),
                socket,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_refuses_unlisted_exec_and_interference() {
        // Locks only this disposable thread down. An unexpected exec of
        // "false" would also fail this test process, never run an app.
        let denied = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|p| p.join("false"))
            .find(|p| p.is_file())
            .unwrap();
        let path = CString::new(denied.as_os_str().as_encoded_bytes()).unwrap();
        std::thread::spawn(move || {
            let rules = Ruleset::default()
                .set_compatibility(CompatLevel::HardRequirement)
                .handle_access(AccessFs::from_all(ABI::V6))
                .unwrap()
                .scope(Scope::from_all(ABI::V6))
                .unwrap()
                .create()
                .unwrap();
            confine(rules).unwrap();
            // SAFETY: signal zero has no effect, and both argument vectors
            // are terminated. No actual write to a control file is attempted.
            unsafe {
                assert_eq!(libc::kill(libc::getpid(), 0), -1);
                assert_eq!(*libc::__errno_location(), libc::EPERM);
                let end = std::ptr::null();
                assert_eq!(
                    libc::execve(path.as_ptr(), [path.as_ptr(), end].as_ptr(), [end].as_ptr()),
                    -1
                );
                assert_eq!(*libc::__errno_location(), libc::EACCES);
            }
            assert_eq!(
                File::open("/proc/self/cgroup").unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
        })
        .join()
        .unwrap();
    }
}
