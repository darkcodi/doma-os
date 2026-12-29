//! The private cache daemon starts only when a cacheable compilation actually
//! asks for it. Cargo, build scripts and test programs can never write the cache
//! or its control directory directly. The supervisor accepts no commands or paths.

use anyhow::{Result, ensure};
use landlock::{
    ABI, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetCreatedAttr,
    RulesetStatus, path_beneath_rules,
};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{self, Command, Stdio};

const BEGIN: &str = "/cache-control/begin";

/// Older kernels still support builds and Cargo's own incremental cache.
pub(crate) fn available() -> bool {
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_write(ABI::V3))
        .and_then(|set| set.create())
        .is_ok()
}

pub(crate) fn private_cargo(args: &[OsString]) -> Result<()> {
    let rights = AccessFs::from_write(ABI::V3);
    let allowed = [
        "/cargo",
        "/workspace",
        "/target",
        "/dev",
        "/proc",
        "/home",
        "/tmp",
        "/runtime",
        "/measure",
    ];
    let status = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(rights)?
        .create()?
        .add_rules(path_beneath_rules(allowed, rights))?
        .restrict_self()?;
    ensure!(
        status.ruleset == RulesetStatus::FullyEnforced,
        "Could not protect the compiler cache."
    );
    Err(Command::new(&args[0]).args(&args[1..]).exec().into())
}

pub(crate) fn ready() -> bool {
    let Ok(mut stream) = UnixStream::connect(BEGIN) else {
        return false;
    };
    let mut enabled = [0];
    stream.read_exact(&mut enabled).is_ok() && enabled[0] == 1
}

fn start(cache: &OsStr) -> bool {
    Command::new(cache)
        .arg("--start-server")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub(crate) fn supervise(args: &[OsString]) -> Result<()> {
    let Some(cache) = env::var_os("DOMA_SCCACHE") else {
        return Err(Command::new(&args[0]).args(&args[1..]).exec().into());
    };
    let requests = UnixListener::bind(BEGIN)?;
    let mut child = Command::new("/tools/worker")
        .arg0("private-cargo")
        .args(args)
        .spawn()?;
    let done = pidfd_open(Pid::from_child(&child), PidfdFlags::empty())?;
    let mut enabled = None;
    loop {
        let mut fds = [
            PollFd::new(&done, PollFlags::IN),
            PollFd::new(&requests, PollFlags::IN),
        ];
        match poll(&mut fds, None) {
            Err(Errno::INTR) => continue,
            result => result?,
        };
        if !fds[0].revents().is_empty() {
            break;
        }
        if !fds[1].revents().is_empty() {
            let (mut reply, _) = requests.accept()?;
            let serving = *enabled.get_or_insert_with(|| start(&cache));
            let _ = reply.write_all(&[u8::from(serving)]);
        }
    }
    let status = child.wait()?;
    if enabled == Some(true) {
        if let Ok(data) = Command::new(&cache)
            .args(["--show-stats", "--stats-format=json"])
            .stdin(Stdio::null())
            .output()
            && data.status.success()
        {
            // A build can write diagnostics here. Never follow a link it left behind.
            if let Ok(mut file) = fs::File::create_new("/measure/cache") {
                let _ = file.write_all(&data.stdout);
            }
        }
        let _ = Command::new(&cache)
            .arg("--stop-server")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    process::exit(
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
    )
}
