//! The trusted launcher installs one output chain before admitting any app.
//! Its lifetime is independent of the queue and of individual launches.
use anyhow::{Result, ensure};
use doma_launch_proof::{GROUPS, launch::image, protected};
use doma_permissions::Pattern;
use doma_room_net::shared::{Queue, Routes};
use std::{
    fs::{self, File},
    io,
    net::IpAddr,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::Path,
    process::{Command, Stdio},
};

pub const QUEUE: u16 = 1043;
const NET: &str = "/proc/thread-self/ns/net";

/// Only a successful boot installation can start the shared broker.
pub struct Installed {
    namespace: u64,
    ancestor: u64,
}

/// Only the queue inside Installed::during can admit installed apps.
#[derive(Clone, Copy)]
pub struct SessionRoutes<'a>(pub(super) &'a Routes);

/// Run once as root, before any launcher can create a group. Failure stops
/// startup. Never replace a live ancestor, append rules or flush other tables.
pub fn install() -> Result<Installed> {
    ensure!(rustix::process::geteuid().is_root());
    protected(Path::new("/run"))?;
    let system = Path::new("/run/current-system").canonicalize()?;
    ensure!(system.starts_with("/nix/store"));
    protected(&system.join("doma"))?;
    let nft = system.join("doma/managed-nft/bin/nft").canonicalize()?;
    ensure!(nft.starts_with("/nix/store") && nft.ends_with("bin/nft"));
    setup(image(&nft)?)
}

/// The disposable guest has already unshared its network. Its PID 1
/// installed the helper before starting the check. Keep its resolver offline.
pub fn install_guest() -> Result<()> {
    ensure!(rustix::process::geteuid().is_root());
    ensure!(fs::metadata(NET)?.ino() != fs::metadata("/proc/1/ns/net")?.ino());
    setup(image(Path::new("/opt/proof/nft"))?)?;
    Ok(())
}

fn setup(nft: File) -> Result<Installed> {
    let namespace = fs::metadata(NET)?.ino();
    let groups = Path::new(GROUPS);
    let parent = groups.parent().unwrap();
    ensure!(
        protected(parent)?.is_dir()
            && rustix::fs::statfs(parent)?.f_type as u64 == libc::CGROUP2_SUPER_MAGIC as u64,
        "The launcher needs a protected cgroup v2 hierarchy."
    );
    let ancestor = create(groups)?;
    // nft resolves the ancestor's ID now. Keep it until shutdown even if
    // the helper dies after submitting the transaction but before replying.
    let status = command(&nft).status()?;
    ensure!(
        status.success(),
        "The managed output rules failed: {status}"
    );
    Ok(Installed {
        namespace,
        ancestor,
    })
}

fn create(groups: &Path) -> Result<u64> {
    fs::create_dir(groups)?;
    let info = protected(groups)?;
    ensure!(info.is_dir());
    for control in ["cgroup.procs", "cgroup.threads"] {
        protected(&groups.join(control))?;
    }
    Ok(info.ino())
}

fn command(nft: &File) -> Command {
    // One complete batch, including an exclusive table creation. No input
    // stream can be cut short between the two rules. Without a queue listener
    // the kernel drops TCP and UDP. Other protocols in this group always drop.
    let name = GROUPS.strip_prefix("/sys/fs/cgroup/").unwrap();
    let rules = format!(
        "create table inet managed\n\
         create chain inet managed check {{ type filter hook output priority filter; policy accept; }}\n\
         add rule inet managed check socket cgroupv2 level 1 \"{name}\" meta l4proto {{ tcp, udp }} queue num {QUEUE}\n\
         add rule inet managed check socket cgroupv2 level 1 \"{name}\" drop\n"
    );
    let mut command = Command::new(format!("/proc/self/fd/{}", nft.as_raw_fd()));
    command
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::null())
        .arg(rules);
    command
}

impl Installed {
    /// On the launcher's LocalSet, run supervised launches with one queue.
    /// Bind failures, including a busy local DNS port, prevent all launches.
    pub async fn during<T>(
        &self,
        work: impl AsyncFnOnce(SessionRoutes<'_>) -> Result<T>,
    ) -> Result<T> {
        ensure!(fs::metadata(NET)?.ino() == self.namespace);
        ensure!(protected(Path::new(GROUPS))?.ino() == self.ancestor);
        Queue::bind(QUEUE)
            .await?
            .during(lookup, async |routes| work(SessionRoutes(routes)).await)
            .await
    }
}

// Network::resolve has checked this normalized name with the launch's gate.
// Make it absolute so the resolver cannot append an unchecked search suffix.
fn absolute(mut name: String) -> io::Result<String> {
    if !matches!(Pattern::read(&name), Ok(Pattern::Name(exact)) if exact == name) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    name.push('.');
    Ok(name)
}

async fn lookup(name: String) -> io::Result<Vec<IpAddr>> {
    Ok(tokio::net::lookup_host((absolute(name)?, 0))
        .await?
        .map(|address| address.ip())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_exclusive_batch_queues_only_the_protected_group() -> Result<()> {
        let file = tempfile::tempfile()?;
        let command = command(&file);
        let program = format!("/proc/self/fd/{}", file.as_raw_fd());
        assert_eq!(command.get_program(), Path::new(&program));
        assert_eq!(command.get_current_dir(), Some(Path::new("/")));
        assert!(command.get_envs().next().is_none());
        assert!(command.get_args().eq([concat!(
            "create table inet managed\n",
            "create chain inet managed check { type filter hook output priority filter; policy accept; }\n",
            "add rule inet managed check socket cgroupv2 level 1 \"doma-managed\" meta l4proto { tcp, udp } queue num 1043\n",
            "add rule inet managed check socket cgroupv2 level 1 \"doma-managed\" drop\n",
        )]));
        Ok(())
    }

    #[test]
    fn never_adopt_a_previous_ancestor_or_an_untrusted_helper() -> Result<()> {
        let existing = tempfile::tempdir()?;
        let file = existing.path().join("nft");
        fs::write(&file, b"untrusted")?;
        let error = create(existing.path()).unwrap_err();
        assert_eq!(
            error.downcast::<io::Error>()?.kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(image(&file).is_err());
        assert_eq!(fs::read(&file)?, b"untrusted");
        Ok(())
    }

    #[test]
    fn system_lookup_can_only_ask_for_the_exact_approved_name() -> Result<()> {
        for name in ["printer", "www.example", "xn--bcher-kva.example"] {
            assert_eq!(absolute(name.into())?, format!("{name}."));
        }
        for name in ["", "*", "*.example", "127.0.0.1", "a.", "a..b", "A.B", " a"] {
            assert!(absolute(name.into()).is_err(), "{name}");
        }
        Ok(())
    }
}
