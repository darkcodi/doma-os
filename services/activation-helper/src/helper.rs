//! `os.doma.Activation1` on the system bus.
//!
//! Every request is hostile until checked. The caller has to be the owner of this computer or root. It hands over open
//! files, and names what this helper has worked out itself. It never names a path, a command or a package.
//!
//! **Preparing runs nothing of the new system.** Nix builds it in its sandbox, and this program only reads what came
//! out. The first program of the new system runs in [`Interface::switch`], after the owner's click.

use crate::change::{Changer, Outcome, When};
use crate::error::{Error, Kind, Result};
use crate::flake::{Apps, Flake, Machine, Passwords};
use crate::names::Offers;
use crate::nix::{Nix, Progress};
use crate::places::Places;
use crate::program::Job;
use crate::programs::Programs;
use crate::{files, generations, machine};
use doma_bus::types;
use futures_util::StreamExt;
use jiff::Timestamp;
use rustix::fd::AsFd;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsString;
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::{Mutex, watch};
use zbus::message::Header;
use zbus::object_server::SignalEmitter;

/// How often progress is told, at most.
const TELL_EVERY: Duration = Duration::from_millis(250);

/// The ID that [`Interface::prepare`] gives to a system. The caller can know it beforehand, to recognize the signals.
pub fn prepared_id(snapshot: &str, machine: &Machine) -> Result<String> {
    prepared_id_with(snapshot, machine, None)
}

/// The same for [`Interface::prepare_with_passwords`]. Other passwords lead to another system, so they have a part of
/// their own. Without any, the ID is that of [`prepared_id`].
pub fn prepared_id_with(
    snapshot: &str,
    machine: &Machine,
    passwords: Option<&Passwords>,
) -> Result<String> {
    let snapshot = snapshot.strip_prefix("sha256-").unwrap_or(snapshot);
    let mut parts = vec![snapshot.to_owned(), files::sha256(&machine.to_json()?)];
    parts.extend(hash_of(passwords)?);
    let short: Vec<&str> = parts
        .iter()
        .map(|part| part.get(..16).unwrap_or(part))
        .collect();
    Ok(short.join("-"))
}

/// The same source can be built with different compiler options. Never
/// satisfy a server installation with a previous ordinary Folder build.
pub fn folder_id(id: &str) -> String {
    format!("{id}-server")
}

fn hash_of(passwords: Option<&Passwords>) -> Result<Option<String>> {
    let some = passwords.filter(|passwords| !passwords.is_empty());
    some.map(|passwords| Ok(files::sha256(&passwords.to_json()?)))
        .transpose()
}

/// What the helper remembers about a system it has worked out: `prepared/<id>.json`. Beside it is `prepared/<id>`, a
/// link that keeps Nix from clearing the system away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Record {
    snapshot: String,
    /// The hash of the hardware settings with the computer's name.
    machine: String,
    /// The hash of the encrypted passwords, if there are any.
    #[serde(default)]
    passwords: Option<String>,
    system: PathBuf,
    made: Timestamp,
}

/// What the helper is doing right now.
#[derive(Debug, Default, Clone, Copy)]
struct Work {
    requests: usize,
    preparing: usize,
    /// Those that change this computer or get ready for it. They don't get on while it sleeps.
    changing: usize,
    clearing: bool,
}

/// The part without D-Bus.
pub struct Helper {
    places: Places,
    nix: Nix,
    /// `/etc/doma/system.json`, which says who owns this computer.
    owner: PathBuf,
    work: watch::Sender<Work>,
    /// One turn for each system that is being prepared, so that asking twice doesn't work twice.
    turns: Mutex<HashMap<String, Weak<Mutex<()>>>>,
    /// Only one change is worked out at a time, because each takes a lot of memory.
    evaluating: Mutex<()>,
    /// For names that nothing else has.
    next: AtomicU64,
}

/// Counts a request for as long as it is there.
struct Counted<'a> {
    work: &'a watch::Sender<Work>,
    preparing: bool,
    changing: bool,
}

impl Counted<'_> {
    /// From here on, clearing away waits for this request. Only for callers who may ask: anyone else could keep the
    /// space from ever being freed.
    fn prepares(&mut self) {
        self.changes();
        self.preparing = true;
        self.work.send_modify(|work| work.preparing += 1);
    }

    /// From here on, the computer stays awake for this request, see [`Helper::stay_awake`]. Only for callers who may ask, too.
    fn changes(&mut self) {
        self.changing = true;
        self.work.send_modify(|work| work.changing += 1);
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.work.send_modify(|work| {
            work.requests -= 1;
            work.preparing -= usize::from(self.preparing);
            work.changing -= usize::from(self.changing);
        });
    }
}

impl Helper {
    /// Makes the helper's folder ready, and clears away what an earlier run left half done.
    pub fn new(places: Places, nix: Nix, owner: PathBuf) -> Result<Helper> {
        use std::os::unix::fs::DirBuilderExt;
        let mut folder = std::fs::DirBuilder::new();
        folder.recursive(true).mode(0o700);
        let working = places.state.join("work");
        remove_folder(&working)?;
        for place in [&places.state, &working, &places.state.join("prepared")] {
            folder
                .create(place)
                .map_err(|error| Error::io(place, error))?;
        }
        Ok(Helper {
            places,
            nix,
            owner,
            work: watch::Sender::default(),
            turns: Mutex::default(),
            evaluating: Mutex::default(),
            next: AtomicU64::new(1),
        })
    }

    fn count(&self) -> Counted<'_> {
        self.work.send_modify(|work| work.requests += 1);
        Counted {
            work: &self.work,
            preparing: false,
            changing: false,
        }
    }

    /// Keeps the computer from falling asleep by itself in the middle of a change, which would break off a download. Whoever closes the
    /// lid or chooses **Sleep** still gets it: that is what logind takes `idle` for, and the session goes by it. Never ends.
    pub async fn stay_awake(&self, bus: &zbus::Connection) {
        let mut work = self.work.subscribe();
        while work.wait_for(|work| work.changing > 0).await.is_ok() {
            // It counts for as long as this is open.
            let held = hold_awake(bus).await;
            if let Err(error) = &held {
                tracing::warn!("The computer may fall asleep before this is done: {error}");
            }
            let _ = work.wait_for(|work| work.changing == 0).await;
        }
    }

    /// Returns once nobody has asked for anything for this long.
    pub async fn idle(&self, long: Duration) {
        let mut work = self.work.subscribe();
        let resting = |work: &Work| work.requests == 0 && !work.clearing;
        loop {
            if work.wait_for(resting).await.is_err() {
                return;
            }
            tokio::select! {
                () = tokio::time::sleep(long) => return,
                _ = work.changed() => {}
            }
        }
    }

    /// Whether a program needs a click before it becomes root, as the system says.
    fn asks_for_root(&self) -> bool {
        #[derive(Deserialize)]
        #[serde(rename_all = "kebab-case")]
        struct System {
            #[serde(default)]
            asks_for_root: bool,
        }
        let system = machine::text(&self.owner);
        let system = system.and_then(|text| serde_json::from_str::<System>(&text).ok());
        system.is_some_and(|system| system.asks_for_root)
    }

    /// Whether this user may ask for anything. It keeps out everyone else, such as a service that was broken into. The owner's programs
    /// still need the owner for a switch, see [`Interface::agrees`].
    fn check(&self, user: Option<u32>) -> Result<()> {
        #[derive(Deserialize)]
        struct System {
            uid: u32,
        }
        let owner = || -> Option<u32> {
            let system: System = serde_json::from_str(&machine::text(&self.owner)?).ok()?;
            Some(system.uid)
        };
        match user {
            Some(0) => Ok(()),
            Some(user) if owner() == Some(user) => Ok(()),
            _ => Err(Error::denied(
                "Only the owner of this computer can change its system.",
            )),
        }
    }

    /// Works out which system a snapshot, the hardware settings and the encrypted passwords lead to, makes it ready, and
    /// says what switching to it would mean.
    pub async fn prepare(
        &self,
        snapshot: OwnedFd,
        hardware: OwnedFd,
        passwords: Option<OwnedFd>,
        exchange: Option<OwnedFd>,
        begin: impl FnOnce(&str),
        mut tell: impl FnMut(Progress),
    ) -> Result<types::Prepared> {
        let (snapshot, claimed, machine, passwords) = apart(move || {
            let hardware = files::read_settings(hardware.as_fd(), "The hardware settings")?;
            let machine = Machine::from_json(&hardware)?;
            let read = |file: OwnedFd| {
                Passwords::from_json(&files::read_settings(file.as_fd(), "The stored passwords")?)
            };
            let passwords = passwords.map(read).transpose()?;
            let claimed = files::claimed_id(snapshot.as_fd())?;
            Ok((snapshot, claimed, machine, passwords))
        })
        .await?;
        let id = prepared_id_with(&claimed, &machine, passwords.as_ref())?;
        let turn = self.turn(&id).await;
        let _turn = turn.lock().await;
        let machine_hash = files::sha256(&machine.to_json()?);
        let passwords_hash = hash_of(passwords.as_ref())?;
        let matches = |record: &Record| {
            record.snapshot == claimed
                && record.machine == machine_hash
                && record.passwords == passwords_hash
                && record.system.exists()
        };
        // Activate and History ask again without a server connection. Reuse the
        // guarded result under its own ID, before looking at the running system.
        // A server request can never use an ordinary build in the other direction.
        let server_id = folder_id(&id);
        let server = self.record(&server_id).filter(matches).filter(|record| {
            let doma = record.system.join("doma");
            doma.join("apps").exists() && doma.join(crate::folder::PROGRAM_DIR).is_dir()
        });
        let (id, known) = if exchange.is_some() || server.is_some() {
            (server_id, server)
        } else {
            let ordinary = self.record(&id).filter(matches);
            (id, ordinary)
        };
        begin(&id);
        let system = match known {
            Some(record) => record.system,
            None => {
                let input = Input {
                    snapshot,
                    claimed: claimed.clone(),
                    machine,
                    passwords,
                };
                self.make(&id, input, exchange, &mut tell).await?
            }
        };
        self.remember(
            &id,
            &Record {
                snapshot: claimed.clone(),
                machine: machine_hash,
                passwords: passwords_hash,
                system: system.clone(),
                made: Timestamp::now(),
            },
        )?;

        // Always asked again. The computer may have moved on since a system was made.
        let reasons = machine::compare(&self.places, &system)?;
        let restarts = match reasons.is_empty() {
            true => machine::restarts(&self.places, &system).await,
            false => Some(Vec::new()),
        };
        Ok(types::Prepared {
            id,
            snapshot: claimed,
            system: system.display().to_string(),
            // If NixOS can't tell what a switch would do, a restart is the way that always works.
            needs_restart: !reasons.is_empty() || restarts.is_none(),
            restarts: restarts.unwrap_or_default(),
            reasons: machine::names(&reasons),
        })
    }

    async fn make(
        &self,
        id: &str,
        input: Input,
        exchange: Option<OwnedFd>,
        tell: &mut impl FnMut(Progress),
    ) -> Result<PathBuf> {
        let look = |text: &str| Progress {
            text: text.to_owned(),
            percent: None,
            downloaded: 0,
            download_size: None,
            retried: false,
        };
        tell(look("Working out what changes"));
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let claimed = input.claimed.clone();
        let folder = self
            .places
            .state
            .join("work")
            .join(format!("{id}-{number}"));
        // Copying goes on to its end even if nobody waits for it any more. So it has a share in the folder: whoever is
        // done last clears it away, and nothing is written there afterwards.
        let folder = Arc::new(WorkFolder(folder));
        let work = Share(Some(Arc::clone(&folder)));
        let server = exchange.is_some();
        let places = self.places.clone();
        let (flake, programs, cargo) =
            apart(move || take_over(&input, &folder.0, server, &places)).await?;
        if cargo {
            if server {
                tell(look("Getting Doma from the build server"));
            }
            crate::folder::stage(flake.folder(), exchange).await?;
        }
        let plan = {
            let _only = self.evaluating.lock().await;
            if cargo {
                self.nix.evaluate_with_apps(&flake).await?
            } else {
                self.nix.evaluate(&flake).await?
            }
        };
        let link = self.places.state.join("prepared").join(id);
        let system = if cargo {
            let cache = flake.folder().with_file_name("programs");
            self.nix.build_folder(&plan, &cache, &link, tell).await?
        } else {
            drop(work);
            self.nix
                .build_with(&plan, programs.as_ref(), Some(&link), tell)
                .await?
        };

        // Whatever the store has under this name is what Nix worked out. But only a system that says where it comes
        // from can be in History later.
        let whole = system.join("bin/switch-to-configuration").exists();
        if !whole || generations::snapshot_of(&system) != Some(claimed) {
            let _ = std::fs::remove_file(&link);
            return Err(Error::build(
                "This Doma build makes systems that don't say which version they come from, so Doma can't switch to \
                 one. The running system is unchanged.",
            ));
        }
        Ok(system)
    }

    async fn turn(&self, id: &str) -> Arc<Mutex<()>> {
        // Both names can be consulted by one request, including while tidying.
        let id = id.strip_suffix("-server").unwrap_or(id);
        let mut turns = self.turns.lock().await;
        turns.retain(|_, turn| turn.strong_count() > 0);
        if let Some(turn) = turns.get(id).and_then(Weak::upgrade) {
            return turn;
        }
        let turn = Arc::new(Mutex::new(()));
        turns.insert(id.to_owned(), Arc::downgrade(&turn));
        turn
    }

    fn record(&self, id: &str) -> Option<Record> {
        let text = machine::text(
            &self
                .places
                .state
                .join("prepared")
                .join(format!("{id}.json")),
        )?;
        let record: Record = serde_json::from_str(&text).ok()?;
        self.places.in_store(&record.system).ok()?;
        Some(record)
    }

    fn remember(&self, id: &str, record: &Record) -> Result<()> {
        let place = self
            .places
            .state
            .join("prepared")
            .join(format!("{id}.json"));
        crate::change::write_whole(&place, record)
    }

    /// Switches to a system that [`Helper::prepare`] has worked out.
    pub async fn switch(&self, prepared: &str, when: &str) -> Result<()> {
        let when = When::parse(when)?;
        // The ID is part of a path, so only its exact form gets that far.
        let hex = |part: &str| {
            part.len() == 16 && part.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        };
        let id = prepared.strip_suffix("-server").unwrap_or(prepared);
        let known = id.split('-').all(hex) && matches!(id.len(), 33 | 50);
        let record = known.then(|| self.record(prepared)).flatten();
        let record = record
            .filter(|record| record.system.exists())
            .ok_or_else(|| {
                Error::not_found(
                    "This version isn't ready to be activated. It has to be built first.",
                )
            })?;
        self.change(vec![
            "switch".into(),
            when.name().into(),
            "--system".into(),
            record.system.into(),
        ])
        .await?;
        Ok(())
    }

    /// Goes to a version that is still on the disk.
    pub async fn go_to(&self, generation: u64, when: &str) -> Result<()> {
        let when = When::parse(when)?;
        generations::find(&self.places, generation)?;
        self.change(vec![
            "switch".into(),
            when.name().into(),
            "--generation".into(),
            generation.to_string().into(),
        ])
        .await?;
        Ok(())
    }

    /// Switches to the system of a version that is still on the disk, as [`Helper::switch`] does with one that was prepared. Only the
    /// number comes from the caller, and whoever carries it out looks for the system once more.
    pub async fn switch_again(&self, generation: u64, when: &str) -> Result<()> {
        let when = When::parse(when)?;
        let system = generations::find(&self.places, generation)?.system;
        // The same that a new one has to say.
        if generations::snapshot_of(&system).is_none() {
            return Err(Error::refused(
                "This version doesn't say what it was made from, so Doma can't switch to it again.",
            ));
        }
        self.change(vec![
            "switch".into(),
            when.name().into(),
            "--system-of".into(),
            generation.to_string().into(),
        ])
        .await?;
        Ok(())
    }

    /// Notes what versions are called in History.
    pub async fn name_versions(&self, names: Vec<(u64, String)>) -> Result<()> {
        let places = self.places.clone();
        // A change can hold the lock for minutes.
        apart(move || Changer::new(&places).say_names(&names)).await
    }

    /// Notes which commits the menu before the start can offer.
    pub async fn offer_versions(
        &self,
        here: u32,
        versions: Vec<(u32, i64, String, String)>,
    ) -> Result<()> {
        let places = self.places.clone();
        apart(move || {
            let offers = Offers::new(&places, here, versions);
            Changer::new(&places).offer(&offers)
        })
        .await
    }

    /// Removes versions that were replaced more than this many days ago, and returns how many.
    pub async fn tidy(self: &Arc<Self>, days: u32) -> Result<u32> {
        let arguments = vec!["tidy".into(), "--days".into(), days.to_string().into()];
        let Outcome::Removed(systems) = self.change(arguments).await? else {
            return Err(Error::failed("Tidying ended with something else."));
        };
        let forgotten = self.forget(days, &systems).await;
        if !systems.is_empty() || forgotten {
            self.work.send_modify(|work| work.clearing = true);
            tokio::spawn(Arc::clone(self).clear_away());
        }
        Ok(u32::try_from(systems.len()).unwrap_or(u32::MAX))
    }

    /// Lets go of prepared systems that are old or belonged to a removed version.
    async fn forget(&self, days: u32, removed: &[PathBuf]) -> bool {
        let folder = self.places.state.join("prepared");
        let now = Timestamp::now().as_second();
        let mut any = false;
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(|name| name.strip_suffix(".json")) else {
                continue;
            };
            let old = self.record(id).is_none_or(|record| {
                let age = now.saturating_sub(record.made.as_second());
                age >= i64::from(days) * 24 * 60 * 60 || removed.contains(&record.system)
            });
            // One that someone is waiting for stays.
            if old && self.turn(id).await.try_lock().is_ok() {
                let _ = std::fs::remove_file(folder.join(id));
                let _ = std::fs::remove_file(entry.path());
                any = true;
            }
        }
        any
    }

    /// Frees the space, and gives way whenever a change is being prepared: Nix could otherwise clear away what was just
    /// worked out and isn't built yet.
    async fn clear_away(self: Arc<Self>) {
        let mut work = self.work.subscribe();
        loop {
            if work.wait_for(|work| work.preparing == 0).await.is_err() {
                break;
            }
            let done = tokio::select! {
                done = self.nix.clear_away() => done,
                _ = work.wait_for(|work| work.preparing > 0) => continue,
            };
            if let Err(error) = done {
                tracing::warn!("{error}");
            }
            break;
        }
        self.work.send_modify(|work| work.clearing = false);
    }

    /// Lets a program of its own do the change, see [`crate::change`].
    async fn change(&self, arguments: Vec<OsString>) -> Result<Outcome> {
        let number = self.next.fetch_add(1, Ordering::Relaxed);
        let name = format!("outcome-{}-{number}.json", std::process::id());
        let outcome = self.places.state.join(name);
        let run = async |arguments: Vec<OsString>| -> Result<()> {
            let program = std::env::current_exe().map_err(|error| {
                Error::failed(format!("Doma can't find its own program: {error}"))
            })?;
            let mut all = self.places.arguments();
            all.extend(arguments);
            all.extend(["--outcome".into(), outcome.clone().into()]);
            let path = std::env::var_os("PATH").map(|path| ("PATH".to_owned(), path));
            let job = Job {
                what: "switch",
                program,
                arguments: all,
                environment: path.into_iter().collect(),
                // Someone is waiting for this one.
                limits: Vec::new(),
            };
            job.run_detached(&self.places).await.map(drop)
        };
        run(arguments).await?;
        let answer = machine::text(&outcome).and_then(|text| serde_json::from_str(&text).ok());
        let _ = std::fs::remove_file(&outcome);
        match answer {
            Some(Outcome::Failed { kind, text }) => Err(Error { kind, text }),
            Some(done) => Ok(done),
            None => {
                run(vec!["recover".into()]).await?;
                let _ = std::fs::remove_file(&outcome);
                Err(Error::failed(
                    "The change was interrupted. Doma went back to the version before.",
                ))
            }
        }
    }
}

/// What a system is worked out from.
struct Input {
    /// Still in the caller's hands.
    snapshot: OwnedFd,
    /// The ID that the snapshot says it has.
    claimed: String,
    machine: Machine,
    passwords: Option<Passwords>,
}

/// Copies the snapshot out of the caller's hands and writes the flake for it. Every byte is checked against the ID on
/// the way, so it doesn't matter what the caller does to the folder meanwhile. Beside the flake is where finished programs
/// for it may be.
fn take_over(
    input: &Input,
    work: &Path,
    server: bool,
    places: &Places,
) -> Result<(Flake, Option<Programs>, bool)> {
    let claimed = input.claimed.as_str();
    let incoming = work.join("incoming");
    let snapshots = work.join("snapshots");
    for place in [work, &incoming, &snapshots] {
        std::fs::create_dir(place).map_err(|error| Error::io(place, error))?;
    }
    // Copying starts from a folder that has the snapshot under its ID. This one has the caller's open folder there,
    // whatever its path may lead to by now.
    let open = format!("/proc/self/fd/{}", input.snapshot.as_raw_fd());
    let link = incoming.join(claimed);
    std::os::unix::fs::symlink(open, &link).map_err(|error| Error::io(&link, error))?;
    let limits = doma_snapshot::Limits::default();
    let copy = doma_snapshot::Snapshot::copy(claimed, &incoming, &snapshots, &limits)
        .map_err(|error| Error::refused(error.to_string()))?;
    let passwords = input.passwords.as_ref();
    for network in &copy.setup.wifi {
        let missing = network
            .password
            .as_ref()
            .filter(|name| !passwords.is_some_and(|passwords| passwords.has(name)));
        if let Some(name) = missing {
            // The system does without the network then. That is better than no system at all.
            tracing::warn!(
                "The password {name:?} for the Wi-Fi network {:?} didn't come along, so this version won't know the \
                 network.",
                network.name
            );
        }
    }
    let is_folder = copy
        .manifest()
        .map_err(|error| Error::refused(error.to_string()))?
        .build
        == doma_snapshot::Build::Folder;
    let marker = copy
        .folder
        .join(doma_snapshot::DOMA_SOURCE)
        .join("nix/archives/artifacts.nix");
    let cargo = is_folder
        && marker
            .try_exists()
            .map_err(|error| Error::io(&marker, error))?;
    if server {
        if !is_folder
            || !copy.setup.build_server.as_ref().is_some_and(|server| {
                server.enabled && server.mode != doma_profile::BuildMode::Normal
            })
        {
            return Err(Error::refused(
                "This profile hasn't selected a build server for a Doma folder.",
            ));
        }
        if !cargo {
            return Err(Error::refused(
                "This Doma folder doesn't support Cargo updates with Build server.",
            ));
        }
    }
    let flake = Flake::write_with(
        &copy.folder,
        Some(&input.machine),
        passwords,
        // Keep the initial app set with this system, as for an installation.
        // The profile service must never have to run an ordinary build for it.
        if cargo { Apps::Inside } else { Apps::Apart },
        &work.join("flake"),
    )?;
    if cargo {
        crate::folder::installed(
            places,
            flake.folder(),
            &input.machine.hardware.platform,
            server,
        )?;
        files::write_new(&flake.folder().join(crate::flake::SERVER), b"")?;
    }
    Ok((flake, Programs::of(&copy.folder), cargo))
}

/// Does something with files beside everything else, so that no other request waits for the disk.
async fn apart<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| {
        Err(Error::failed(
            "Something in Doma's activation helper broke.",
        ))
    })
}

/// A folder that goes away with everything in it.
struct WorkFolder(PathBuf);

impl Drop for WorkFolder {
    fn drop(&mut self) {
        if let Err(error) = remove_folder(&self.0) {
            tracing::warn!("{error}");
        }
    }
}

/// Lets go of a folder beside everything else. Removing thousands of files takes a moment, and no other request should
/// have to wait for that.
struct Share(Option<Arc<WorkFolder>>);

impl Drop for Share {
    fn drop(&mut self) {
        let folder = self.0.take();
        // If the helper is about to end, no other thread starts any more. Then it goes away right here.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn_blocking(move || drop(folder));
        }
    }
}

/// Snapshots are folders that can't be written to, which has to change before they can go.
fn remove_folder(folder: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fn open_up(folder: &Path) -> std::io::Result<()> {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                open_up(&entry.path())?;
            }
        }
        Ok(())
    }
    if !folder.exists() {
        return Ok(());
    }
    open_up(folder)
        .and_then(|()| std::fs::remove_dir_all(folder))
        .map_err(|error| Error::io(folder, error))
}

async fn hold_awake(bus: &zbus::Connection) -> zbus::Result<zbus::OwnedFd> {
    let answer = bus
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &("idle", "Doma", "The system is being changed.", "block"),
        )
        .await?;
    answer.body().deserialize()
}

/// What is served on the bus.
pub struct Interface {
    pub helper: Arc<Helper>,
}

impl From<Error> for doma_bus::Error {
    fn from(error: Error) -> doma_bus::Error {
        let text = error.text;
        match error.kind {
            Kind::Denied => doma_bus::Error::Denied(text),
            Kind::Refused => doma_bus::Error::Refused(text),
            Kind::NotFound => doma_bus::Error::NotFound(text),
            Kind::BuildFailed => doma_bus::Error::BuildFailed(text),
            Kind::Failed => doma_bus::Error::Failed(text),
        }
    }
}

impl Interface {
    async fn check(
        &self,
        header: &Header<'_>,
        connection: &zbus::Connection,
    ) -> std::result::Result<(), doma_bus::Error> {
        let user = match header.sender() {
            Some(sender) => zbus::fdo::DBusProxy::new(connection)
                .await?
                .get_connection_credentials(sender.to_owned().into())
                .await
                .ok()
                .and_then(|credentials| credentials.unix_user_id()),
            None => None,
        };
        Ok(self.helper.check(user)?)
    }

    /// Whether Doma's profile service asks. It has asked the owner, if a program from outside wanted this. Any other program of the
    /// owner could go past that question here.
    async fn speaks_for_the_owner(
        &self,
        header: &Header<'_>,
        connection: &zbus::Connection,
    ) -> std::result::Result<(), doma_bus::Error> {
        let Some(sender) = header.sender() else {
            return Err(Error::denied("The caller has no name.").into());
        };
        let known = zbus::fdo::DBusProxy::new(connection)
            .await?
            .get_connection_credentials(sender.to_owned().into())
            .await
            .ok();
        let user = known.as_ref().and_then(|known| known.unix_user_id());
        let process = known.as_ref().and_then(|known| known.process_id());
        Ok(crate::services::may_ask(
            &self.helper.places,
            user,
            process,
        )?)
    }

    /// Whoever can switch to a system of their choice is root. So the owner has to be behind it: in Doma, in a command of Doma that they
    /// have typed, or with a click in a window that this opens.
    async fn agrees(
        &self,
        header: &Header<'_>,
        connection: &zbus::Connection,
        what: &str,
    ) -> std::result::Result<(), doma_bus::Error> {
        if !self.helper.asks_for_root() {
            return Ok(());
        }
        let user = match header.sender() {
            Some(sender) => {
                let known = zbus::fdo::DBusProxy::new(connection).await?;
                known
                    .get_connection_unix_user(sender.to_owned().into())
                    .await
                    .ok()
            }
            None => None,
        };
        if user == Some(0) {
            return Ok(());
        }
        let Some(sender) = header.sender() else {
            return Err(Error::denied("The caller has no name.").into());
        };
        let question = doma_guard::Question {
            kind: doma_guard::Kind::Root,
            title: "Root".into(),
            icon: "terminal".into(),
            wants: "change the system of this computer".into(),
            facts: vec![("What".into(), what.into())],
            program: "doma-activation-helper".into(),
            what: what.into(),
            ..doma_guard::Question::default()
        };
        doma_guard::agrees(
            connection,
            sender,
            &[crate::services::ASKS_FIRST],
            &question,
        )
        .await
    }

    async fn prepare_from(
        &self,
        header: &Header<'_>,
        connection: &zbus::Connection,
        emitter: SignalEmitter<'_>,
        (snapshot, hardware, passwords): (OwnedFd, OwnedFd, Option<OwnedFd>),
        exchange: Option<OwnedFd>,
    ) -> std::result::Result<String, doma_bus::Error> {
        let mut counted = self.helper.count();
        self.check(header, connection).await?;
        if exchange.is_some() {
            self.speaks_for_the_owner(header, connection).await?;
        }
        counted.prepares();
        let Some(caller) = header.sender().map(|sender| sender.to_owned()) else {
            return Err(Error::denied("The caller has no name.").into());
        };
        let bus = zbus::fdo::DBusProxy::new(connection).await?;
        let mut gone = bus
            .receive_name_owner_changed_with_args(&[(0, caller.as_str())])
            .await?;
        // Only the caller hears about it. What someone installs is nobody else's business.
        let emitter = emitter.set_destination(caller.to_owned().into());

        let (id, known_id) = watch::channel(String::new());
        let (now, mut changed) = watch::channel(None::<Progress>);
        let work = self.helper.prepare(
            snapshot,
            hardware,
            passwords,
            exchange,
            |prepared| {
                id.send_replace(prepared.to_owned());
            },
            |progress| {
                let total = progress.download_size;
                now.send_replace(Some(progress.for_update(0, total)));
            },
        );
        let tell = async {
            while changed.changed().await.is_ok() {
                let progress = changed.borrow_and_update().clone();
                if let Some(Progress { text, percent, .. }) = progress {
                    let percent = percent.map_or(-1, i32::from);
                    let id = known_id.borrow().clone();
                    if let Err(error) = emitter.preparing(id, text, percent).await {
                        tracing::warn!("Telling how far it is: {error}");
                    }
                }
                tokio::time::sleep(TELL_EVERY).await;
            }
            std::future::pending::<()>().await
        };
        let prepared = tokio::select! {
            prepared = work => prepared?,
            () = tell => unreachable!("it never ends by itself"),
            // Nobody waits for the answer any more. Dropping the work stops it.
            _ = gone.next() => return Err(Error::failed("The caller has gone away.").into()),
        };
        Ok(to_text(&prepared)?)
    }
}

// Written out, because zbus recognizes a method that can fail by the name of its result.
#[zbus::interface(name = "os.doma.Activation1")]
impl Interface {
    async fn prepare(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        snapshot: zbus::OwnedFd,
        hardware: zbus::OwnedFd,
    ) -> std::result::Result<String, doma_bus::Error> {
        let files = (snapshot.into(), hardware.into(), None);
        self.prepare_from(&header, connection, emitter, files, None)
            .await
    }

    async fn prepare_with_passwords(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        snapshot: zbus::OwnedFd,
        hardware: zbus::OwnedFd,
        passwords: zbus::OwnedFd,
    ) -> std::result::Result<String, doma_bus::Error> {
        let files = (snapshot.into(), hardware.into(), Some(passwords.into()));
        self.prepare_from(&header, connection, emitter, files, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn prepare_folder(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        snapshot: zbus::OwnedFd,
        hardware: zbus::OwnedFd,
        passwords: zbus::OwnedFd,
        exchange: zbus::OwnedFd,
    ) -> std::result::Result<String, doma_bus::Error> {
        let files = (snapshot.into(), hardware.into(), Some(passwords.into()));
        self.prepare_from(&header, connection, emitter, files, Some(exchange.into()))
            .await
    }

    async fn switch(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        prepared: String,
        when: String,
    ) -> std::result::Result<(), doma_bus::Error> {
        let mut counted = self.helper.count();
        self.check(&header, connection).await?;
        self.agrees(&header, connection, "Switch to another version")
            .await?;
        counted.changes();
        Ok(self.helper.switch(&prepared, &when).await?)
    }

    async fn generations(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> std::result::Result<String, doma_bus::Error> {
        let _counted = self.helper.count();
        self.check(&header, connection).await?;
        Ok(to_text(&generations::list(&self.helper.places)?)?)
    }

    async fn go_to(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        generation: u64,
        when: String,
    ) -> std::result::Result<(), doma_bus::Error> {
        let mut counted = self.helper.count();
        self.check(&header, connection).await?;
        let what = format!("Switch to version {generation}");
        self.agrees(&header, connection, &what).await?;
        counted.changes();
        Ok(self.helper.go_to(generation, &when).await?)
    }

    async fn switch_again(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        generation: u64,
        when: String,
    ) -> std::result::Result<(), doma_bus::Error> {
        let _counted = self.helper.count();
        self.check(&header, connection).await?;
        let what = format!("Switch to version {generation}");
        self.agrees(&header, connection, &what).await?;
        Ok(self.helper.switch_again(generation, &when).await?)
    }

    async fn name_versions(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        names: Vec<(u64, String)>,
    ) -> std::result::Result<(), doma_bus::Error> {
        let _counted = self.helper.count();
        self.check(&header, connection).await?;
        Ok(self.helper.name_versions(names).await?)
    }

    async fn offer_versions(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        here: u32,
        versions: Vec<(u32, i64, String, String)>,
    ) -> std::result::Result<(), doma_bus::Error> {
        let _counted = self.helper.count();
        self.check(&header, connection).await?;
        Ok(self.helper.offer_versions(here, versions).await?)
    }

    async fn tidy(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        days: u32,
    ) -> std::result::Result<u32, doma_bus::Error> {
        let _counted = self.helper.count();
        self.check(&header, connection).await?;
        let what = format!("Remove versions that are older than {days} days");
        self.agrees(&header, connection, &what).await?;
        Ok(self.helper.tidy(days).await?)
    }

    async fn service(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        name: String,
        act: String,
    ) -> std::result::Result<(), doma_bus::Error> {
        let _counted = self.helper.count();
        self.check(&header, connection).await?;
        self.speaks_for_the_owner(&header, connection).await?;
        self.agrees(&header, connection, &format!("{act} the service {name}"))
            .await?;
        Ok(crate::services::act(connection, &name, &act).await?)
    }

    #[zbus(signal)]
    async fn preparing(
        emitter: &SignalEmitter<'_>,
        prepared: String,
        text: String,
        percent: i32,
    ) -> zbus::Result<()>;
}

fn to_text(value: &impl Serialize) -> Result<String> {
    serde_json::to_string(value).map_err(|error| Error::failed(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::places::tests::inside;

    fn helper(folder: &Path) -> Arc<Helper> {
        let places = inside(folder);
        let nix = Nix::new(places.clone());
        Arc::new(Helper::new(places, nix, folder.join("system.json")).unwrap())
    }

    #[tokio::test(start_paused = true)]
    async fn the_helper_rests_only_without_work() {
        let folder = tempfile::tempdir().unwrap();
        let helper = helper(folder.path());
        let long = Duration::from_secs(30);
        let begun = tokio::time::Instant::now();
        let other = Arc::clone(&helper);
        let request = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let mut counted = other.count();
            counted.prepares();
            tokio::time::sleep(Duration::from_secs(3600)).await;
        });
        helper.idle(long).await;
        assert!(request.is_finished());
        assert_eq!(begun.elapsed().as_secs(), 10 + 3600 + 30);
    }

    #[test]
    fn only_the_owner_and_root_may_ask() {
        let folder = tempfile::tempdir().unwrap();
        let helper = helper(folder.path());
        let owner = |text: &str| std::fs::write(folder.path().join("system.json"), text).unwrap();
        // Before anyone owns the computer, only root may.
        assert!(helper.check(Some(1000)).is_err());
        assert!(helper.check(Some(0)).is_ok());
        owner(r#"{"version":1,"owner":"anna","uid":1000,"computer":"desktop"}"#);
        assert!(helper.check(Some(1000)).is_ok());
        assert!(helper.check(Some(1001)).is_err());
        assert!(helper.check(None).is_err());
        owner("{");
        assert!(helper.check(Some(1000)).is_err());
    }

    #[test]
    fn what_an_earlier_run_left_goes_away() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let left = folder.path().join("state/work/x/snapshots/y");
        std::fs::create_dir_all(&left).unwrap();
        std::fs::write(left.join("setup.json"), "").unwrap();
        std::fs::set_permissions(&left, std::fs::Permissions::from_mode(0o555)).unwrap();
        helper(folder.path());
        assert!(!folder.path().join("state/work/x").exists());
        let state = std::fs::metadata(folder.path().join("state/work")).unwrap();
        assert_eq!(state.permissions().mode() & 0o777, 0o700);
    }
}
