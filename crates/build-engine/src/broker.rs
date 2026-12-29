//! The private cache daemon starts only when a cacheable compilation actually
//! asks for it. Cargo, build scripts and test programs can never write the cache
//! or its control directory directly. The supervisor accepts no commands or paths.

use anyhow::{Result, ensure};
use landlock::{
    ABI, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetCreatedAttr,
    RulesetStatus, path_beneath_rules,
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::net::sockopt::socket_peercred;
use rustix::process::{
    Pid, PidfdFlags, WaitId, WaitIdOptions, pidfd_open, set_child_subreaper, waitid,
};
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{self, Command, ExitStatus, Stdio};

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
        // One daemon for this job. Even when a long test follows the last
        // compile, the supervisor still needs its statistics and exit status.
        .env("SCCACHE_IDLE_TIMEOUT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Bubblewrap's outer launcher may finish without waiting for processes in
/// its PID namespace. Keep the wall clock and exit status at the server, and
/// record CPU and maximum RSS at the point that actually reaps Cargo.
pub(crate) fn supervise(args: &[OsString], phase: &str) -> Result<()> {
    let usage = fs::File::create_new(format!("/measure/{phase}"))?;
    let (status, complete) = if let Some(cache) = env::var_os("DOMA_SCCACHE") {
        with_cache(args, &cache)?
    } else {
        (Command::new(&args[0]).args(&args[1..]).status()?, true)
    };
    if let Ok((cpu, peak)) = crate::process::children() {
        let _ = serde_json::to_writer(usage, &(cpu, peak, complete));
    }
    process::exit(
        status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(0)),
    )
}

/// The server started by sccache detaches from its parent. As the nearest
/// subreaper we can wait on that exact daemon, including the compilers it
/// launched. Never wait on arbitrary children left behind by a build script.
fn cache_pidfd() -> Option<OwnedFd> {
    let server = UnixStream::connect(env::var_os("SCCACHE_SERVER_UDS")?).ok()?;
    pidfd_open(socket_peercred(&server).ok()?.pid, PidfdFlags::empty()).ok()
}

fn reap_cache(pidfd: OwnedFd) -> bool {
    let timeout = Timespec {
        tv_sec: 2,
        tv_nsec: 0,
    };
    let mut fds = [PollFd::new(&pidfd, PollFlags::IN)];
    matches!(poll(&mut fds, Some(&timeout)), Ok(1))
        && matches!(
            waitid(WaitId::PidFd(pidfd.as_fd()), WaitIdOptions::EXITED),
            Ok(Some(_))
        )
}

fn with_cache(args: &[OsString], cache: &OsStr) -> Result<(ExitStatus, bool)> {
    let can_reap = set_child_subreaper(Some(Pid::INIT)).is_ok();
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
            let serving = *enabled.get_or_insert_with(|| can_reap && start(cache));
            let _ = reply.write_all(&[u8::from(serving)]);
        }
    }
    let status = child.wait()?;
    if enabled == Some(true) {
        let daemon = cache_pidfd();
        if let Ok(data) = Command::new(cache)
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
        let _ = Command::new(cache)
            .arg("--stop-server")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        return Ok((status, daemon.is_some_and(reap_cache)));
    }
    Ok((status, true))
}
