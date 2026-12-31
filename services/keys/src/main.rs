//! `doma-keys-service`: started by systemd when somebody connects to one of its sockets, as a system user of its own.

use doma_keys::door::Peer;
use doma_keys::{AddOn, Asker};
use doma_keys_service::guard::Asks;
use doma_keys_service::service::{Service, Setup, Times};
use doma_keys_service::shelf::{self, Shelf};
use doma_keys_service::{apps, door_of_owner, firefox, gate, lock, one_password, ssh};
use std::error::Error;
use std::os::unix::net::UnixListener;
use std::process::ExitCode;
use tokio::signal::unix::{SignalKind, signal};

/// The system user of the part that talks to GitHub.
const GITHUB_USER: &str = "doma-keys-github";

fn main() -> ExitCode {
    // Before anything else opens a file.
    let kept = shelf::from_systemd();
    doma_log::start("info");
    // No debugger and no core dump, or the keys would be in there.
    let _ = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable);
    match run(kept) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// The number of an account, from the file that everybody can read.
fn user(name: &str) -> Option<u32> {
    let accounts = std::fs::read_to_string("/etc/passwd").ok()?;
    accounts.lines().find_map(|line| {
        let mut parts = line.split(':');
        (parts.next()? == name).then(|| parts.nth(1)?.parse().ok())?
    })
}

fn setup() -> Result<Setup, Box<dyn Error>> {
    let variable = |name: &str| std::env::var(name).map_err(|_| format!("{name} is missing."));
    let owner = variable("DOMA_OWNER")?;
    let owner_id = user(&owner).ok_or_else(|| format!("There is no account \"{owner}\"."))?;
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname")?;
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    // `nix/modules/firefox.nix` knows it.
    let add_on = variable("DOMA_KEYS_ADD_ON").unwrap_or_default();
    let mark = add_on.strip_prefix("loads ").unwrap_or_default();
    Ok(Setup {
        owner,
        owner_id,
        computer: name.trim().into(),
        boot: boot.trim().into(),
        folder: variable("STATE_DIRECTORY")?.into(),
        closes_with_screen: variable("DOMA_KEYS_STAY_OPEN").is_err(),
        add_on: match &*add_on {
            "there" => AddOn::There,
            "off" => AddOn::Off,
            _ if !mark.is_empty() => AddOn::NotYet,
            _ => AddOn::Unknown,
        },
        add_on_mark: mark.into(),
        times: Times::default(),
    })
}

fn run(kept: Vec<(String, std::os::fd::OwnedFd)>) -> Result<(), Box<dyn Error>> {
    // This thread does all the waiting. The others only use it.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (sockets, kept): (Vec<_>, Vec<_>) = kept
        .into_iter()
        .partition(|(name, _)| name.starts_with("socket-"));
    let shelf = Shelf::of_systemd();
    let guard = Asks::new(runtime.handle().clone());
    let (service, buses) = Service::new(setup()?, guard, shelf.clone(), kept)?;

    let (failed, mut fails) = tokio::sync::mpsc::unbounded_channel();
    // Each front end is a thread. If one of them ends, all of it starts again, and systemd holds the key meanwhile.
    let start = |name: &'static str, serve: Box<dyn FnOnce() -> std::io::Result<()> + Send>| {
        let failed = failed.clone();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let done = serve();
                let _ = failed.send(format!("Nobody answers at \"{name}\" any more: {done:?}"));
            })
    };
    let github = user(GITHUB_USER);
    for (name, file) in sockets {
        let listener = UnixListener::from(file);
        let service = service.clone();
        match name.as_str() {
            "socket-sign-in" => start("sign-in", Box::new(move || gate::serve(listener, service)))?,
            "socket-owner" => start("owner", Box::new(move || door_of_owner(listener, service)))?,
            "socket-ssh" => start("ssh", Box::new(move || ssh::serve(listener, service)))?,
            "socket-firefox" => start(
                "firefox",
                Box::new(move || firefox::serve(listener, service)),
            )?,
            // It asks for the `gh` that it brings along, and may nothing for itself.
            "socket-github" => start(
                "github",
                Box::new(move || {
                    let is_it = move |peer: &Peer| {
                        let is_it = github.is_some_and(|github| peer.user() == github);
                        let nobody = doma_guard::Who::default();
                        is_it.then(|| Asker::of(nobody, Some(peer.process())).for_github())
                    };
                    doma_keys::door::serve(listener, service, is_it)
                }),
            )?,
            _ => {
                tracing::warn!("Nobody knows the socket \"{name}\".");
                continue;
            }
        };
    }
    // The files for Git, see `nix/modules/doma-keys-ssh.nix`. Without them, nothing but signing is missing.
    let for_git = service.clone();
    std::thread::Builder::new()
        .name("signing".into())
        .spawn(move || ssh::settings(for_git, std::path::Path::new(ssh::FOR_GIT)))?;
    // Nor one of these: whatever is wrong with it, every entry is still here.
    if let Some(folder) = doma_keys::door::folder() {
        let place = folder.join(doma_keys::one_password::SOCKET);
        let service = service.clone();
        std::thread::Builder::new()
            .name("1password".into())
            .spawn(move || one_password::serve(&service, &place))?;
    }
    let for_apps = service.clone();
    // Not one of those that end the service: without it, everything but the passwords of apps works.
    std::thread::Builder::new()
        .name("apps".into())
        .spawn(move || match apps::serve(for_apps) {
            Ok(()) => {}
            Err(e) => tracing::error!("Apps get no passwords any more: {e}"),
        })?;

    let done = runtime.block_on(async {
        let mut end = signal(SignalKind::terminate())?;
        tokio::spawn(lock::watch_permissions(service.clone()));
        tokio::spawn(lock::watch_sessions(service.clone(), buses));
        let logind = async {
            let bus = zbus::Connection::system().await?;
            lock::watch_logind(service.clone(), bus).await
        };
        shelf.is_ready();
        let done = tokio::select! {
            _ = end.recv() => Ok(()),
            Some(why) = fails.recv() => Err(why.into()),
            done = logind => Err(format!("Nobody says any more when the screen is locked: {done:?}").into()),
        };
        service.ends();
        done
    });
    // The other threads can still be in the middle of something, and they end with the process. Taking the runtime apart under them would be
    // a crash.
    std::mem::forget(runtime);
    done
}
