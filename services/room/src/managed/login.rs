//! Root accepts a login only from the original signed-in session manager.
//! Neither the owner's account nor any process number travels in a request.
use super::{Launcher, Live, Outcome, SessionDisplay, XdgProfile, network::SessionRoutes};
use anyhow::{Context, Result, bail, ensure};
use doma_launch_proof::registered_peer;
use doma_who::{Chain, Reader, other_end};
use rustix::net::{
    SocketType,
    sockopt::{socket_peercred, socket_type},
};
use std::{
    fs::{self, File},
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::PathBuf,
};
use tokio::io::unix::AsyncFd;

mod account;
use account::Account;

pub struct Login {
    manager: OwnedFd,
    account: Account,
}

pub(super) struct Session {
    pub owner: u32,
    pub slot: usize,
    pub home: PathBuf,
    pub gid: u32,
    pub display: SessionDisplay,
}

impl Login {
    /// A pidfd held independently by the trusted launcher, never received
    /// as a descriptor or a process number in an app's request.
    pub fn from_session(manager: OwnedFd) -> Result<Self> {
        ensure!(rustix::process::geteuid().is_root());
        let account = Account::installed()?;
        verify(manager.as_fd(), &account)?;
        Ok(Self { manager, account })
    }

    /// Use the launcher's dedicated Unix connection to the session manager.
    /// No part of a message on this connection establishes who sent it.
    pub fn from_control(socket: BorrowedFd<'_>) -> Result<Self> {
        ensure!(matches!(
            socket_type(socket)?,
            SocketType::STREAM | SocketType::SEQPACKET
        ));
        let manager = other_end(socket)?;
        let login = Self::from_session(manager)?;
        let peer = socket_peercred(socket)?;
        ensure!(peer.uid.as_raw() == login.account.uid && peer.gid.as_raw() == login.account.gid);
        ensure!(
            registered_peer(
                login.manager.as_fd(),
                peer.pid.as_raw_nonzero().get().try_into()?
            )?
            .is_none()
        );
        Ok(login)
    }

    fn verify(&self) -> Result<()> {
        ensure!(rustix::process::geteuid().is_root());
        verify(self.manager.as_fd(), &self.account)?;
        ensure!(self.account == Account::installed()?);
        Ok(())
    }

    /// Call inside network::Installed::during on the session's network.
    /// Only the desktop ID comes from the request. The trusted launcher
    /// assigns the slot and checks XDG support against the pinned image.
    pub async fn run_installed(
        &self,
        app: &str,
        slot: usize,
        routes: SessionRoutes<'_>,
        eligible: impl FnOnce(&File) -> Result<XdgProfile>,
    ) -> Result<Outcome> {
        self.during(async {
            let session = self.prepare(slot).await?;
            Launcher::run_installed(app, session, routes, eligible).await
        })
        .await
    }

    /// Cover every wait, including the first-start question. Recheck even
    /// when the answer and loss of the manager arrive together.
    async fn during<T>(&self, work: impl Future<Output = Result<T>>) -> Result<T> {
        self.verify()?;
        let result = while_alive(self.manager.as_fd(), work).await?;
        self.verify()?;
        Ok(result)
    }

    async fn prepare(&self, slot: usize) -> Result<Session> {
        let Account { uid, gid, home } = &self.account;
        let display = Live::session_display(self.manager.try_clone()?, *uid).await?;
        Ok(Session {
            owner: *uid,
            gid: *gid,
            home: home.clone(),
            display,
            slot,
        })
    }
}

async fn while_alive<T>(
    manager: BorrowedFd<'_>,
    work: impl Future<Output = Result<T>>,
) -> Result<T> {
    // SAFETY: this registration alone owns the duplicate. A readable
    // pidfd indicates exit, including before the process has been reaped.
    let exit = unsafe { AsyncFd::register(manager.try_clone_to_owned()?)? };
    tokio::select! {
        biased;
        _ = exit.readable() => bail!("The signed-in session ended."),
        result = work => result,
    }
}

fn session(chain: &Chain, uid: u32) -> Result<u32> {
    ensure!(
        chain.is_the_session()
            && chain.part_of_doma() == Some("doma-session-manager")
            && chain.first().user == uid,
        "The signed-in session manager is required."
    );
    Ok(chain.first().pid.try_into()?)
}

fn verify(manager: BorrowedFd<'_>, account: &Account) -> Result<()> {
    let chain = Reader::default()
        .of_pidfd(manager)
        .context("The session ended.")?;
    let pid = session(&chain, account.uid)?;
    let status = fs::read_to_string(format!("/proc/{pid}/status"))?;
    for (key, id) in [("Uid:", account.uid), ("Gid:", account.gid)] {
        let ids = status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .context("Missing session credentials")?;
        ensure!(
            ids.split_whitespace()
                .map(|v| v.parse::<u32>().ok())
                .eq([Some(id); 4])
        );
    }
    // Check the original pidfd again after reading /proc, including exit,
    // number reuse and membership of the managed subtree.
    ensure!(registered_peer(manager, pid)?.is_none());
    Ok(())
}

#[cfg(test)]
mod tests;
