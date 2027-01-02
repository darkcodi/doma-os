//! The trusted, single-threaded part of the experiment. No branch below
//! starts an executable before the group and the execution policy exist.

use super::service;
use doma_launch_proof::{group::Group, protected};
use doma_limits::Call::{Any, With};
use doma_permissions::{App, Level};
use landlock::{
    ABI, Access, AccessFs, CompatLevel, Compatible, PathBeneath, Ruleset, RulesetAttr,
    RulesetCreated, RulesetCreatedAttr, Scope,
};
use sha2::{Digest, Sha256};
use std::{
    ffi::CString,
    fs::File,
    io::{self, Read},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{fs::MetadataExt, net::UnixDatagram},
    },
    path::{Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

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
    pub electron: Electron,
}

pub struct Electron {
    path: PathBuf,
    file: File,
}

pub struct Package {
    path: PathBuf,
    file: File,
    pub policy: App,
}

fn verify(mut file: impl Read, sha256: &str) -> Result<()> {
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
    Ok(())
}

impl Electron {
    pub fn open(path: &Path, sha256: &str) -> Result<Self> {
        let info = protected(path)?;
        if !info.is_file() || info.mode() & 0o111 == 0 || info.mode() & 0o6000 != 0 {
            return Err("not a regular executable".into());
        }
        let file = File::open(path)?;
        verify(&file, sha256)?;
        Ok(Self {
            path: path.into(),
            file,
        })
    }
}

impl Package {
    pub fn open(path: &Path, sha256: &str, microphone: Level) -> Result<Self> {
        if !protected(path)?.is_file() || path.extension().is_none_or(|ext| ext != "asar") {
            return Err("expected an installed Electron package".into());
        }
        let file = File::open(path)?;
        verify(&file, sha256)?;
        // The trusted fixture assigns answers to package contents. The
        // shared runtime, command line and process name identify neither app.
        Ok(Self {
            path: path.into(),
            file,
            policy: service::policy(&format!("electron.{sha256}"), microphone),
        })
    }
}

fn limits(setup: &Setup, package: &Package) -> Result<RulesetCreated> {
    let app = &package.policy;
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
        .add_rule(PathBeneath::new(&setup.electron.file, run))?
        .add_rule(PathBeneath::new(&package.file, read))?
        .add_rule(PathBeneath::new(File::open(&setup.probe)?, read))?
        .add_rule(PathBeneath::new(File::open(&setup.helper)?, run))?;
    // Doma links against the Nix store. No read access to user data, /proc,
    // devices, service state or cgroup controls is needed for this proof.
    rules = rules.add_rule(PathBeneath::new(
        File::open("/nix/store")?,
        read | AccessFs::ReadDir,
    ))?;
    for image in [&setup.electron.path, &setup.helper] {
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
    pub fn start(&self, slot: usize, package: &Package) -> Result<Run> {
        let app = &package.policy;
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
        let image = &self.electron.file;
        let rules = limits(self, package)?;
        let group = Group::create(slot, app, self.uid)?;
        let folder = File::open(group.folder())?;
        let null = File::options().read(true).write(true).open("/dev/null")?;
        let (socket, client) = service::channel()?;
        let environment = [
            CString::new(format!("LD_PRELOAD={}", self.probe.display()))?,
            CString::new(format!("DOMA_PROOF_TOOL={}", self.helper.display()))?,
            CString::new(format!("DOMA_PROOF_DENIED={}", self.denied.display()))?,
            CString::new(format!(
                "DOMA_PROOF_RECORD={}",
                group.registration().display()
            ))?,
        ];
        let mut env: Vec<_> = environment.iter().map(|s| s.as_ptr()).collect();
        env.push(std::ptr::null());
        let program = CString::new(self.electron.path.as_os_str().as_encoded_bytes())?;
        let archive = CString::new(package.path.as_os_str().as_encoded_bytes())?;
        let argv = [program.as_ptr(), archive.as_ptr(), std::ptr::null()];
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
                use super::probe::{PACKAGE, SERVICE};
                if [image, &null, &package.file]
                    .iter()
                    .any(|file| matches!(file.as_raw_fd(), 0..=2 | SERVICE | PACKAGE))
                    || matches!(client.as_raw_fd(), 0..=2 | SERVICE | PACKAGE)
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
                    || libc::dup2(client.as_raw_fd(), SERVICE) != SERVICE
                    || libc::dup2(package.file.as_raw_fd(), PACKAGE) != PACKAGE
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
    fn a_package_cannot_take_the_other_packages_answer() {
        let first = b"first archive";
        let second = b"second archive";
        let first_digest = "3d191299420f1e0a81f3fcf887c431c4a0149faf240f1481262a8aaff34e0f40";
        let second_digest = "cb7469f44122ba751d137a8fef6a36b8e56c6b524a35d7abfa7677955a252a4d";
        verify(&first[..], first_digest).unwrap();
        verify(&second[..], second_digest).unwrap();
        assert!(verify(&second[..], first_digest).is_err());
        assert!(verify(&first[..], second_digest).is_err());
    }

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
