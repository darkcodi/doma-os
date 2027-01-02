//! Root accepts a login only from the original signed-in session manager.
//! Neither the owner's account nor any process number travels in a request.
use super::{Live, SessionDisplay};
use anyhow::{Context, Result, bail, ensure};
use doma_launch_proof::registered_peer;
use doma_who::{Chain, Reader, other_end};
use rustix::net::{
    SocketType,
    sockopt::{socket_peercred, socket_type},
};
use std::{
    fs,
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
        ensure!(rustix::process::geteuid().is_root() && self.account == Account::installed()?);
        verify(self.manager.as_fd(), &self.account)
    }

    /// Cover every wait, including the first-start question. Recheck even
    /// when the answer and loss of the manager arrive together.
    pub async fn during<T>(&self, work: impl Future<Output = Result<T>>) -> Result<T> {
        self.verify()?;
        let result = while_alive(self.manager.as_fd(), work).await?;
        self.verify()?;
        Ok(result)
    }

    /// Call before changing networks. The broker retains the original
    /// pidfd so it can watch the login while the owner is answering.
    pub(crate) async fn prepare(&self) -> Result<(u32, u32, PathBuf, SessionDisplay)> {
        let Account { uid, gid, home } = &self.account;
        let display = self
            .during(Live::session_display(self.manager.try_clone()?, *uid))
            .await?;
        Ok((*uid, *gid, home.clone(), display))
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
