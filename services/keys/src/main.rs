//! `doma-keys-service`: started by systemd when somebody connects to one of its sockets, as a system user of its own.

use doma_keys_service::apps::Apps;
use doma_keys_service::gate::{self, Word};
use doma_keys_service::old;
use doma_keys_service::slots::Key;
use doma_keys_service::vault::{State, Vault};
use rustix::fs::{MemfdFlags, SealFlags};
use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketAddrUnix};
use std::error::Error;
use std::io::{IoSlice, Read, Seek, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{UnixListener, UnixStream};
use tokio::signal::unix::{SignalKind, signal};
use zeroize::Zeroizing;

/// How long the password of a sign-in stays, for what is in oo7's files. The session is there long before.
const FOR_THE_OLD: Duration = Duration::from_secs(120);

fn main() -> ExitCode {
    doma_log::start("info");
    // No debugger, no core, also none of root's without a look at it first.
    let _ = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable);
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

struct Here {
    owner: String,
    owner_id: u32,
    vault: Vault,
    apps: Arc<Apps>,
    /// The password of the last sign-in.
    password: Mutex<Option<Zeroizing<Vec<u8>>>>,
    /// One try at a time, and each wrong one makes the next one wait.
    tries: tokio::sync::Mutex<u32>,
}

fn run() -> Result<(), Box<dyn Error>> {
    let folder = std::env::var("STATE_DIRECTORY")?;
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let vault = Vault::at(folder, boot.trim())?;
    let answer = std::env::var("DOMA_KEYS_ANSWER").unwrap_or_default();
    let ask = Box::new(move |who: &str, saved: &doma_keys_service::vault::Saved| {
        let of = saved.by.as_deref().unwrap_or("nobody knows whom");
        tracing::info!("Asked: may {who} have {:?} of {of}? {answer}", saved.label);
        answer == "yes"
    });
    let here = Arc::new(Here {
        owner: std::env::var("DOMA_OWNER")?,
        owner_id: std::env::var("DOMA_OWNER_ID")?.parse()?,
        apps: Apps::new(vault.clone(), ask),
        vault,
        password: Mutex::default(),
        tries: tokio::sync::Mutex::default(),
    });
    let (mut sign_in, mut owner) = (None, None);
    for (name, file) in from_systemd()? {
        match name.as_str() {
            "sign-in" => sign_in = Some(std::os::unix::net::UnixListener::from(file)),
            "owner" => owner = Some(std::os::unix::net::UnixListener::from(file)),
            "key" => tracing::info!(
                "The key was on the shelf: {}",
                here.vault.opened_with(from_shelf(file)?)
            ),
            _ => {}
        }
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let listen = |socket: Option<std::os::unix::net::UnixListener>| {
            let socket = socket.ok_or("systemd has to start this, with both sockets.")?;
            socket.set_nonblocking(true)?;
            Ok::<_, Box<dyn Error>>(UnixListener::from_std(socket)?)
        };
        let (sign_in, owner) = (listen(sign_in)?, listen(owner)?);
        let mut end = signal(SignalKind::terminate())?;
        loop {
            tokio::select! {
                Ok((stream, _)) = sign_in.accept() => {
                    tokio::spawn(answer_to(here.clone(), stream, true));
                }
                Ok((stream, _)) = owner.accept() => {
                    tokio::spawn(answer_to(here.clone(), stream, false));
                }
                _ = end.recv() => return Ok(()),
            }
        }
    })
}

async fn answer_to(here: Arc<Here>, stream: UnixStream, root: bool) {
    let done = async {
        let (user, process) = gate::from(&stream)?;
        // systemd has made the sockets so that nobody else gets here. This is for the day when somebody changes that.
        if user != 0 && (root || user != here.owner_id) {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        let word = gate::hear(&stream).await?;
        tracing::info!("User {user}, process {process}: {}", word.what);
        match root {
            true => from_root(&here, &stream, word).await,
            false => from_owner(&here, &stream, word).await,
        }
    };
    if let Err(e) = done.await {
        tracing::warn!("Somebody at a socket: {e}");
    }
}

async fn from_root(here: &Arc<Here>, stream: &UnixStream, word: Word) -> std::io::Result<()> {
    let known = match word.what.split_once(' ') {
        Some((what @ ("signed-in" | "changed"), user)) if user == here.owner => what.to_owned(),
        // The greeter's own account, or `passwd` for root.
        _ => return gate::say(stream, "not mine").await,
    };
    if known == "signed-in" {
        here.vault.begins();
    }
    // PAM waits for this word and for nothing after it, so the half second for Argon2 is nobody's half second.
    gate::say(stream, "taken").await?;
    let (vault, password) = (here.vault.clone(), word.password);
    *here.password.lock().unwrap() = (known == "signed-in").then(|| password.clone());
    let begun = std::time::Instant::now();
    let what = known.clone();
    let done = tokio::task::spawn_blocking(move || match what.as_str() {
        "signed-in" => vault.signed_in(&password).map(|state| format!("{state:?}")),
        _ => vault
            .changed(&password)
            .map(|done| format!("changed: {done}")),
    });
    let done = done.await??;
    tracing::info!("{known}: {done}, after {} ms", begun.elapsed().as_millis());
    keep_on_shelf(&here.vault);
    // Until the owner has typed the old one: then this one opens it, too.
    if here.vault.state() == State::OtherPassword {
        return Ok(());
    }
    let here = here.clone();
    tokio::spawn(async move {
        tokio::time::sleep(FOR_THE_OLD).await;
        *here.password.lock().unwrap() = None;
    });
    Ok(())
}

async fn from_owner(here: &Arc<Here>, stream: &UnixStream, mut word: Word) -> std::io::Result<()> {
    match word.what.as_str() {
        "state" => gate::say(stream, &format!("{:?}", here.vault.settled().await)).await,
        "unlock" => {
            let mut wrong = here.tries.lock().await;
            tokio::time::sleep(
                Duration::from_millis(250 << (*wrong).min(7)) * u32::from(*wrong > 2),
            )
            .await;
            let vault = here.vault.clone();
            // It was changed while this was closed. What signs in now opens it from here on, too.
            let new = match vault.state() {
                State::OtherPassword => here.password.lock().unwrap().clone(),
                _ => None,
            };
            let state = tokio::task::spawn_blocking(move || {
                let state = vault.unlock(&word.password, false)?;
                if let (State::Open, Some(new)) = (state, new) {
                    vault.changed(&new)?;
                }
                Ok::<_, std::io::Error>(state)
            });
            let state = state.await??;
            *wrong = if state == State::Open { 0 } else { *wrong + 1 };
            keep_on_shelf(&here.vault);
            gate::say(stream, &format!("{state:?}")).await
        }
        "bus" if !word.files.is_empty() => {
            let bus = word.files.remove(0);
            let password = here.password.lock().unwrap().clone();
            here.vault.settled().await;
            // What isn't taken over now is there at the next sign-in.
            for file in word.files {
                let mut bytes = Vec::new();
                std::fs::File::from(file)
                    .take(old::MOST)
                    .read_to_end(&mut bytes)?;
                match &password {
                    Some(password) => {
                        let taken = old::take(&here.vault, &bytes, password).await;
                        tracing::info!("From oo7: {taken:?}");
                    }
                    None => tracing::info!("oo7 has files, and nobody has typed a password."),
                }
            }
            let broken = |e: zbus::Error| std::io::Error::other(e.to_string());
            let bus = std::os::unix::net::UnixStream::from(bus);
            let bus = zbus::connection::Builder::unix_stream(bus).user_id(here.owner_id);
            let bus = bus.build().await.map_err(broken)?;
            here.apps.serve(&bus).await.map_err(broken)?;
            tracing::info!("Answers apps, as {:?}", bus.unique_name());
            gate::say(stream, "taken").await?;
            // Until the session ends.
            tokio::select! {
                () = gate::gone(stream) => {}
                () = bus.closed() => {}
            }
            tracing::info!("The session has ended.");
            Ok(())
        }
        _ => gate::say(stream, "what?").await,
    }
}

fn from_systemd() -> Result<Vec<(String, OwnedFd)>, Box<dyn Error>> {
    let count: i32 = std::env::var("LISTEN_FDS")?.parse()?;
    let names = std::env::var("LISTEN_FDNAMES")?;
    // SAFETY: systemd hands over these numbers, and nothing else in this program has touched them yet.
    let files = (3..3 + count).map(|number| unsafe { OwnedFd::from_raw_fd(number) });
    let files: Vec<_> = names.split(':').map(String::from).zip(files).collect();
    for (_, file) in &files {
        rustix::io::fcntl_setfd(file, rustix::io::FdFlags::CLOEXEC)?;
    }
    Ok(files)
}

/// systemd holds it as long as the unit is there. It is in memory only, and root is the only one who gets at it.
fn keep_on_shelf(vault: &Vault) {
    let (Some(key), Some(socket)) = (vault.key(), std::env::var_os("NOTIFY_SOCKET")) else {
        return;
    };
    let kept = || -> std::io::Result<()> {
        let shelf =
            rustix::fs::memfd_create("key", MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING)?;
        let mut file = std::fs::File::from(shelf);
        file.write_all(key.as_slice())?;
        rustix::fs::fcntl_add_seals(
            &file,
            SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL,
        )?;
        let to = std::os::unix::net::UnixDatagram::unbound()?;
        let send = |line: &str, files: &[std::os::fd::BorrowedFd<'_>]| {
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
            let mut control = SendAncillaryBuffer::new(&mut space);
            if !files.is_empty() {
                control.push(SendAncillaryMessage::ScmRights(files));
            }
            let address = SocketAddrUnix::new(std::path::Path::new(&socket))?;
            let line = [IoSlice::new(line.as_bytes())];
            rustix::net::sendmsg_addr(&to, &address, &line, &mut control, SendFlags::empty())
                .map(drop)
        };
        send("FDSTOREREMOVE=1\nFDNAME=key", &[])?;
        send("FDSTORE=1\nFDNAME=key", &[file.as_fd()])?;
        Ok(())
    };
    if let Err(e) = kept() {
        tracing::warn!("A restart of this service will ask for the password: {e}");
    }
}

fn from_shelf(file: OwnedFd) -> std::io::Result<Key> {
    let mut file = std::fs::File::from(file);
    let mut key = Key::default();
    file.rewind()?;
    file.read_exact(&mut *key)?;
    Ok(key)
}
