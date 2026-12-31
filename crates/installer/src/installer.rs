//! The seven steps of docs/INSTALLER.md, and what has to be true before each of them.

use crate::danger::{self, Consent};
use crate::desktop::{self, Newer, Offer, Person, Prepared, Which};
use crate::disks::{self, Disk};
use crate::download;
use crate::drive;
use crate::error::{Error, Kind, Result, at};
use crate::extra::{self, Part};
use crate::folder::{Folder, copy_all, give_to};
use crate::hardware::{self, Computer};
use crate::home::{Home, root_file};
use crate::identity;
use crate::job::{Job, Report};
use crate::keys::{self, KeysThere};
use crate::places::Places;
use crate::plan::{Ids, Plan};
use crate::programs::Call;
use crate::secret::Secret;
use crate::system::{self, Supply};
use crate::try_apps;
use doma_history::{Pushed, Repository};
use doma_profile::Profile;
use doma_secrets::{RecoveryKey, Secrets};
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The steps, numbered as in docs/INSTALLER.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Step {
    Hardware = 1,
    Verify,
    Plan,
    Confirm,
    /// The first one that writes to a disk of this computer.
    Partition,
    SetUp,
    Install,
}

/// Which desktop goes onto the computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Desktop {
    /// The one on the drive.
    Drive,
    Repository {
        address: String,
        version: String,
    },
}

/// What to verify in step 2. It depends on the computer, because each has apps of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub desktop: Desktop,
    pub which: Which,
    /// The keyboard layouts, as a profile writes them, if the owner has chosen others than the desktop has.
    pub keyboard: Option<String>,
    /// The time zone the owner chose or confirmed, including UTC.
    pub time_zone: String,
}

/// The drive that the installer was started from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    pub offer: Offer,
    /// Bytes that have to be downloaded. 0 on an offline drive.
    pub missing: u64,
}

/// A version in the owner's repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub id: String,
    pub message: String,
    pub computer: String,
    /// In the form of RFC 3339.
    pub time: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub full_name: String,
    pub login: String,
    pub password: Secret,
}

/// Everything that the owner has decided, to be confirmed in step 4.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub wanted: Wanted,
    /// The login name and the full name count only if the profile has none.
    pub account: Account,
    /// The plan as it was shown.
    pub plan: Plan,
    /// Encrypts the disk. `None` for a plan without encryption.
    pub passphrase: Option<Secret>,
    pub recovery_key: Option<Secret>,
    /// Push the installation to the owner's repository, which then knows the hardware and the key of this computer. Only
    /// for [`Desktop::Repository`].
    pub push: bool,
    /// The 24 words, if the entries of Doma Keys should come along. [`Installer::keys`] has shown them before.
    pub keys: Option<Secret>,
}

/// An order that the owner has confirmed, for one installation. Only [`Installer::confirm`] makes one.
#[derive(Debug)]
pub struct Confirmed {
    order: Order,
    consent: Consent,
}

/// How it ended.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Installed {
    /// The passwords and encrypted files stay locked until the owner types in the recovery key.
    pub locked: bool,
    /// Files that weren't copied, because another one has the same name.
    pub skipped: Vec<String>,
    /// Other things that the owner should know. Doma works all the same.
    pub notes: Vec<String>,
}

/// Room for a small desktop from a repository.
const LEAST_FOR_NETWORK: u64 = 8_000_000_000;

/// One installation, from the first check to the restart.
///
/// Every method may take long and may be called from any thread. [`Installer::install`] is the only one that writes to a
/// disk of this computer, and it needs a [`Confirmed`], which exists only once steps 1 to 4 are done.
#[derive(Debug)]
pub struct Installer {
    places: Places,
    state: Mutex<State>,
    /// Steps that use the installer's own folder take turns.
    working: Mutex<()>,
}

#[derive(Debug, Default)]
struct State {
    /// The set of Doma Keys in the repository. Nothing in it can be read without the words.
    sealed: Option<doma_vault::Files>,
    computer: Option<Computer>,
    /// All files on the drive are what they should be.
    drive_is_fine: bool,
    verified: Option<Verified>,
    ids: Option<Ids>,
    /// Where an installation is, or how far the last one came.
    at: Option<Step>,
    /// Strangers can read the repository, so nothing gets pushed there.
    open_to_strangers: bool,
}

#[derive(Debug, Clone)]
struct Verified {
    wanted: Wanted,
    supply: Supply,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Installer {
    /// Makes the installer's own folder, which only root can look into. Touches nothing else.
    pub fn new(places: Places) -> Result<Installer> {
        std::fs::create_dir_all(&places.work).map_err(at(&places.work))?;
        std::fs::set_permissions(&places.work, std::fs::Permissions::from_mode(0o700))
            .map_err(at(&places.work))?;
        Ok(Installer {
            places,
            state: Mutex::default(),
            working: Mutex::default(),
        })
    }

    /// The step that comes next, or the one that an installation is in.
    pub fn step(&self) -> Step {
        let state = lock(&self.state);
        match &*state {
            State { at: Some(step), .. } => *step,
            State { computer: None, .. } => Step::Hardware,
            State { verified: None, .. } => Step::Verify,
            State { ids: None, .. } => Step::Plan,
            _ => Step::Confirm,
        }
    }

    // Step 1

    /// Checks whether Doma works on this computer.
    pub fn check_hardware(&self, job: &Job) -> Result<Computer> {
        let computer = hardware::check(&self.places, &disks::list(&self.places)?, job)?;
        lock(&self.state).computer = Some(computer.clone());
        Ok(computer)
    }

    // What there is to install

    /// Reads what is on the drive, without checking all of it.
    pub fn read_drive(&self, job: &Job) -> Result<Drive> {
        let _turn = lock(&self.working);
        let manifest = drive::Manifest::read(&self.places)?;
        let folder = self.drive_desktop(job)?;
        Ok(Drive {
            offer: desktop::offer(&folder, false)?,
            missing: manifest.missing_bytes(),
        })
    }

    /// The profile on the drive.
    fn drive_desktop(&self, job: &Job) -> Result<PathBuf> {
        let folder = self.places.work.join("shared");
        if !folder.exists() {
            job.say("Reading the drive");
            let new = self.places.work.join("shared.new");
            for part in [Part::Setup, Part::Everything] {
                let _ = std::fs::remove_dir_all(&new);
                extra::unpack_shared(&drive::bundle(&self.places), part, &new, job)?;
                // The wallpaper can be one of the files for the home folder.
                if Profile::load(&new, None).is_ok() {
                    break;
                }
            }
            std::fs::rename(&new, &folder).map_err(at(&folder))?;
        }
        Ok(folder)
    }

    /// The public half of the key for the Git host, made on first use.
    pub fn git_key(&self, job: &Job) -> Result<String> {
        let _turn = lock(&self.working);
        let path = self.places.work.join(desktop::GIT_KEY);
        if !path.exists() {
            let model = lock(&self.state)
                .computer
                .as_ref()
                .map(|computer| computer.model.clone());
            let model = model.unwrap_or_default().to_lowercase();
            let name: Vec<&str> = model
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| !w.is_empty())
                .collect();
            identity::make_key(
                &self.places,
                &path,
                &format!("doma@{}", name.join("-")),
                job,
            )?;
        }
        let public = path.with_extension("pub");
        Ok(std::fs::read_to_string(&public)
            .map_err(at(&public))?
            .trim()
            .to_owned())
    }

    fn repository_folder(&self) -> PathBuf {
        self.places.work.join("repository")
    }

    /// The versions in the owner's repository, the newest first.
    pub fn versions(&self, address: &str, job: &Job) -> Result<Vec<Version>> {
        self.versions_with(address, None, job)
    }

    /// The same with the 24 words, if the owner has them at hand. The key that follows from them may open the repository although the Git
    /// host doesn't know this computer. If it doesn't, the key of this computer is tried.
    pub fn versions_with(
        &self,
        address: &str,
        words: Option<&Secret>,
        job: &Job,
    ) -> Result<Vec<Version>> {
        let _turn = lock(&self.working);
        let words = words.map(|words| RecoveryKey::parse(words.expose()));
        let words = words.transpose()?;
        job.check()?;
        let address = address.trim();
        job.say("Reading your repository");
        let folder = self.repository_folder();
        if folder.exists() {
            // It may be another one than the last time.
            std::fs::remove_dir_all(&folder).map_err(at(&folder))?;
        }
        {
            let mut state = lock(&self.state);
            (state.verified, state.sealed) = (None, None);
        }
        let join = |options| {
            let repository = Repository::join(&folder, address, options, &job.git)?;
            let sealed = keys::get(&repository, address, job);
            Ok::<_, doma_history::Error>((repository, sealed))
        };
        let own = || join(desktop::options(&self.places, None, "Doma"));
        let joined = match &words {
            Some(words) => match keys::with_paper(&self.places, words, join)? {
                Err(error) if keys::is_about_the_key(&error) => {
                    let _ = std::fs::remove_dir_all(&folder);
                    own()
                }
                joined => joined,
            },
            None => own(),
        };
        let (repository, sealed) = joined?;
        lock(&self.state).sealed = sealed;
        std::fs::write(self.places.work.join("address"), address).map_err(at(&folder))?;
        lock(&self.state).open_to_strangers = repository.is_open_to_strangers(address);
        let versions = repository.versions(500)?.into_iter();
        Ok(versions
            .map(|v| Version {
                id: v.id,
                message: v.message,
                computer: v.computer,
                time: v.time,
            })
            .collect())
    }

    /// What the words show of the entries of Doma Keys in the repository that [`Installer::versions_with`] has read. `None` if there are none.
    pub fn keys(&self, words: &Secret, _job: &Job) -> Result<Option<KeysThere>> {
        let sealed = lock(&self.state).sealed.clone();
        sealed.map(|files| keys::look(&files, words)).transpose()
    }

    /// What one version of the repository offers. [`Installer::versions`] has to come first.
    pub fn read_version(&self, address: &str, version: &str, job: &Job) -> Result<Offer> {
        let _turn = lock(&self.working);
        self.go_to(address, version, job)?;
        let folder = self.repository_folder();
        if folder.join("doma.toml").symlink_metadata().is_ok() {
            desktop::offer(&folder, true)
        } else {
            desktop::independent(&folder, &self.drive_desktop(job)?)
        }
    }

    /// Puts the repository at this version. The computer then has no newer ones yet, and **Get changes** finds them.
    fn go_to(&self, address: &str, version: &str, job: &Job) -> Result<()> {
        let known = std::fs::read_to_string(self.places.work.join("address")).unwrap_or_default();
        if known != address.trim() || !self.repository_folder().is_dir() {
            return Err(Error::refused(
                "Doma hasn't read this repository yet.",
                "Connect to it first.",
            ));
        }
        if !(7..=64).contains(&version.len()) || !version.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::refused(
                format!("There is no version {}.", version.escape_debug()),
                "",
            ));
        }
        Call::new("git")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-C",
            ])
            .arg(self.repository_folder())
            .args(["reset", "--hard", "--quiet", "--end-of-options", version])
            .run(&self.places, job, "read this version")?;
        Ok(())
    }

    /// The profile to install, and whether it is from the owner's own repository.
    fn base(&self, desktop: &Desktop, job: &Job) -> Result<(PathBuf, bool)> {
        match desktop {
            Desktop::Drive => Ok((self.drive_desktop(job)?, false)),
            Desktop::Repository { address, version } => {
                self.go_to(address, version, job)?;
                Ok((self.repository_folder(), true))
            }
        }
    }

    fn setup_for(&self, wanted: &Wanted, job: &Job) -> Result<(PathBuf, bool)> {
        let (root, own) = self.base(&wanted.desktop, job)?;
        if !own || root.join("doma.toml").symlink_metadata().is_ok() {
            return Ok((root, own));
        }
        let folder = doma_profile::host_folder(&root, wanted.which.name())?;
        match &wanted.which {
            Which::Known { .. } => {
                doma_profile::installation(&folder)?;
                Ok((folder, true))
            }
            Which::New { .. } => {
                if folder.symlink_metadata().is_ok() {
                    return Err(Error::refused(
                        "That computer name is taken.",
                        "Choose another name.",
                    ));
                }
                Ok((self.drive_desktop(job)?, false))
            }
        }
    }

    fn newer_doma(
        &self,
        (base, own): (&Path, bool),
        which: &Which,
        job: &Job,
    ) -> Result<Option<Newer>> {
        match own {
            true => desktop::newer_doma(base, which.name(), || self.drive_desktop(job)),
            false => Ok(None),
        }
    }

    // Step 2

    /// Checks everything that is on the drive, and downloads what is missing to its free space. Goes on where it was stopped
    /// the last time. Then builds the system for this computer once as a trial: if something is missing, it is noticed now,
    /// while the disk still has everything that was on it.
    pub fn verify(&self, wanted: &Wanted, job: &Job) -> Result<()> {
        let _turn = lock(&self.working);
        // Stopped while it waited: what a newer check has found stays.
        job.check()?;
        lock(&self.state).verified = None;
        let places = &self.places;
        let manifest = drive::Manifest::read(places)?;
        if manifest.platform != format!("{}-linux", std::env::consts::ARCH) {
            return Err(Error::refused(
                format!("This drive is for computers with {}.", manifest.platform),
                "Make an image for this computer.",
            ));
        }
        if !lock(&self.state).drive_is_fine {
            manifest.verify(places, job)?;
            lock(&self.state).drive_is_fine = true;
        }
        let supply = self.supply(&wanted.desktop, &manifest, job)?;
        let (base, own) = self.setup_for(wanted, job)?;
        let mut hardware = self.computer(job)?.hardware;
        hardware.disks = vec![a_disk(places)?];
        let which = &wanted.which;
        let push_to = self.push_to(wanted);
        let newer = self.newer_doma((&base, own), which, job)?;
        let base = (&*base, own, newer.as_ref());
        let trial = desktop::prepare(places, base, wanted, None, &hardware, push_to, job)?;
        let passwords = trial_passwords(places, &trial, which)?;
        let (snapshot, machine) = (&trial.snapshot, &trial.machine);
        let passwords = passwords.as_deref();
        let system = system::build(places, snapshot, machine, passwords, &supply, job)?;
        // Nobody has to do without an installation because of this.
        if let Supply::Downloaded(room) = &supply
            && let Err(error) = try_apps::show(places, room, &system, job)
        {
            if error.is_cancelled() {
                return Err(error);
            }
            eprintln!("The live desktop doesn't have the downloaded apps: {error}");
        }
        lock(&self.state).verified = Some(Verified {
            wanted: wanted.clone(),
            supply,
        });
        Ok(())
    }

    fn computer(&self, job: &Job) -> Result<Computer> {
        let known = lock(&self.state).computer.clone();
        known.map_or_else(|| self.check_hardware(job), Ok)
    }

    fn supply(&self, desktop: &Desktop, manifest: &drive::Manifest, job: &Job) -> Result<Supply> {
        let places = &self.places;
        // The system is put together from its parts, and both are there at the end.
        let system = manifest.system_bytes / 10 * 11;
        match desktop {
            Desktop::Drive if manifest.missing.is_empty() => Ok(Supply::Drive),
            Desktop::Drive => {
                let needed = manifest.missing_bytes().saturating_add(system);
                let room = danger::make_room(places, needed, job)?;
                let cache = room.join("cache");
                download::fetch(&manifest.caches, &manifest.missing, &cache, job)?;
                crate::cache::complete(places, &cache, job)?;
                Ok(Supply::Downloaded(room))
            }
            // What the drive's own desktop misses isn't needed for this one. Nobody knows how large it is before Nix has
            // looked at it, and the one on the drive is the best guess.
            Desktop::Repository { .. } => {
                let needed = LEAST_FOR_NETWORK.max(system);
                match danger::make_room(places, needed, job) {
                    Ok(room) => Ok(Supply::Network(Some(room))),
                    // Then it has to fit into memory.
                    Err(error)
                        if !error.is_cancelled() && hardware::free_memory(places) > needed =>
                    {
                        Ok(Supply::Network(None))
                    }
                    Err(error) => Err(error),
                }
            }
        }
    }

    /// Whether this recovery key opens the secrets. Changes nothing.
    pub fn try_recovery_key(&self, wanted: &Wanted, key: &Secret, job: &Job) -> Result<()> {
        let _turn = lock(&self.working);
        let key = RecoveryKey::parse(key.expose())?;
        let (base, _) = self.setup_for(wanted, job)?;
        // On a copy, with a computer key that is thrown away.
        let trial = self.places.work.join("trial");
        let _ = std::fs::remove_dir_all(&trial);
        let repository = trial.join("profile");
        let secrets = base.join("secrets");
        std::fs::create_dir_all(&repository).map_err(at(&repository))?;
        if secrets.is_dir() {
            copy_all(&secrets, &repository.join("secrets"), |_| !job.is_stopped())?;
        }
        let tried = Secrets::open(&repository, &trial.join("key"))
            .and_then(|mut s| s.recover(wanted.which.name(), &key));
        std::fs::remove_dir_all(&trial).map_err(at(&trial))?;
        tried?;
        Ok(())
    }

    // Step 3

    pub fn disks(&self, _job: &Job) -> Result<Vec<Disk>> {
        disks::list(&self.places)
    }

    /// Works out what the disk will look like. Writes nothing.
    pub fn plan(&self, disk: &Disk, encrypted: bool, _job: &Job) -> Result<Plan> {
        let disk = disks::again(&self.places, &disk.identity)?;
        let system = drive::Manifest::read(&self.places)?.system_bytes;
        let files = extra::shared_bytes(&drive::bundle(&self.places))?;
        let ids = Ids::draw()?;
        let plan = Plan::new(&disk, encrypted, system.saturating_add(files), ids.clone())?;
        lock(&self.state).ids = Some(ids);
        Ok(plan)
    }

    // Step 4

    /// The owner has answered **Erase and install**. Call this from nowhere else.
    ///
    /// Refuses if one of the steps before it isn't done, or was done for something else than this order.
    pub fn confirm(&self, order: Order) -> Result<Confirmed> {
        let state = lock(&self.state);
        let missing = |what: &str| {
            Err(Error::refused(
                format!("{what} No disk has been changed."),
                "Go back to that step.",
            ))
        };
        match &state.computer {
            None => return missing("The hardware hasn't been checked yet."),
            Some(computer) if computer.obstacle().is_some() => {
                return missing("Something about this computer has to change first.");
            }
            _ => {}
        }
        if state
            .verified
            .as_ref()
            .is_none_or(|verified| verified.wanted != order.wanted)
        {
            return missing("This desktop hasn't been verified yet.");
        }
        if order.plan.encrypted
            != order
                .passphrase
                .as_ref()
                .is_some_and(|passphrase| !passphrase.is_empty())
        {
            return missing("The passphrase and the plan for the disk don't belong together.");
        }
        if order.account.password.is_empty() {
            return missing("The account has no password.");
        }
        for words in order.recovery_key.iter().chain(&order.keys) {
            RecoveryKey::parse(words.expose())?;
        }
        let consent = Consent::to_install(&order.plan.disk);
        Ok(Confirmed { order, consent })
    }

    // Steps 5 to 7

    /// Installs what was confirmed. The disk changes when the job says [`Report::DiskChanged`], and not before.
    ///
    /// If this fails or is stopped, the disk is let go, and everything can be tried again.
    pub fn install(&self, confirmed: Confirmed, job: &Job) -> Result<Installed> {
        let _turn = lock(&self.working);
        let result = self.install_all(&confirmed, job);
        // The key is on the new disk now, or it was for nothing.
        let _ = std::fs::remove_dir_all(self.new_state());
        if result.is_err() {
            danger::let_go(&self.places, &confirmed.order.plan);
            lock(&self.state).at = None;
        }
        result
    }

    fn arrive(&self, step: Step, job: &Job) {
        lock(&self.state).at = Some(step);
        job.report(Report::Step(step));
    }

    fn install_all(&self, confirmed: &Confirmed, job: &Job) -> Result<Installed> {
        let (order, places) = (&confirmed.order, &self.places);
        let plan = &order.plan;
        let supply = lock(&self.state)
            .verified
            .clone()
            .filter(|verified| verified.wanted == order.wanted);
        let supply = supply
            .ok_or_else(|| {
                Error::refused(
                    "This desktop hasn't been verified yet.",
                    "Go back to that step.",
                )
            })?
            .supply;

        // Still before step 5: whatever can go wrong without the disk goes wrong now.
        self.arrive(Step::Confirm, job);
        let (base, own) = self.setup_for(&order.wanted, job)?;
        let person = Person {
            login: order.account.login.clone(),
            full_name: order.account.full_name.clone(),
        };
        let mut hardware = self.computer(job)?.hardware;
        hardware.disks = vec![plan.hardware()];
        let push_to = self.push_to(&order.wanted);
        let person = Some(&person);
        let newer = self.newer_doma((&base, own), &order.wanted.which, job)?;
        let prepared = desktop::prepare(
            places,
            (&base, own, newer.as_ref()),
            &order.wanted,
            person,
            &hardware,
            push_to,
            job,
        )?;
        let mut installed = Installed::default();
        installed.notes.extend(newer.map(|newer| {
            format!(
                "Your setup was made with Doma {}, which can't be downloaded any more. It has Doma {} now.",
                newer.before, newer.build
            )
        }));
        let secrets = self.open_secrets(order, &prepared, own, &mut installed)?;
        let system = system::build(
            places,
            &prepared.snapshot,
            &prepared.machine,
            secrets.as_deref(),
            &supply,
            job,
        )?;

        let keys = match &order.keys {
            Some(words) => {
                let sealed = lock(&self.state).sealed.clone();
                let sealed = sealed.ok_or_else(keys::not_there)?;
                let (computer, password) = (order.wanted.which.name(), &order.account.password);
                Some(keys::pack(places, &sealed, computer, words, password)?)
            }
            None => None,
        };

        self.arrive(Step::Partition, job);
        danger::partition(
            places,
            &confirmed.consent,
            plan,
            order.passphrase.as_ref(),
            job,
        )?;

        self.arrive(Step::SetUp, job);
        let mut home = Home::new(places, &prepared.login, &prepared.snapshot.setup)?;
        self.set_up(order, &prepared, &home, job)?;
        if let Some(keys) = keys {
            keys::leave(places, &keys)?;
            installed.notes.push(keys::NOTE.into());
        }

        self.arrive(Step::Install, job);
        system::install(places, &system, &supply, job)?;
        self.bring_files(order, &prepared, own, &mut home, &mut installed, job)?;
        home.finish(places, &prepared.login, &prepared.snapshot.setup)?;
        installed.skipped = std::mem::take(&mut home.skipped);
        job.check()?;

        // The repository hears of this only when it is as good as done. An attempt that fails throws its key away.
        self.push(order, &home, &mut installed, job);
        let job = &job.to_the_end();
        give_to(home.kept(), places.owner)?;
        drop(home);
        job.say("Finishing");
        danger::fresh_root(places, plan, job, |root| {
            let top = root.parent().unwrap_or(root);
            Home::fill_root(places, top, root, &prepared.login)
        })?;
        Ok(installed)
    }

    /// Makes the key of this computer, and lets it in with the recovery key, in place of the computer before it. Still in
    /// memory, so that a wrong recovery key is noticed while the disk is whole.
    ///
    /// Returns the folder with the passwords that the system opens when it starts, such as those for Wi-Fi. They stay
    /// encrypted.
    fn open_secrets(
        &self,
        order: &Order,
        prepared: &Prepared,
        own: bool,
        installed: &mut Installed,
    ) -> Result<Option<PathBuf>> {
        let state = self.new_state();
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir(&state).map_err(at(&state))?;
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700))
            .map_err(at(&state))?;
        let mut secrets = Secrets::open(&prepared.folder, &state.join("key"))?;
        if !own || !prepared.folder.join("secrets/keys.toml").is_file() {
            return Ok(None);
        }
        let computer = order.wanted.which.name();
        match &order.recovery_key {
            Some(key) => {
                secrets.recover(computer, &RecoveryKey::parse(key.expose())?)?;
            }
            // Doma works without them, and the key opens them later, too.
            None => installed.locked = true,
        }
        let folder = self.places.work.join("passwords");
        let _ = std::fs::remove_dir_all(&folder);
        let key = Path::new("/persistent/home").join(&prepared.login);
        secrets.for_agenix(&folder, &key.join(extra::STATE).join("key"))?;
        Ok(Some(folder))
    }

    /// What Doma knows about the new computer, until there is a disk for it.
    fn new_state(&self) -> PathBuf {
        self.places.work.join("state")
    }

    /// Step 6: the account and new keys.
    fn set_up(&self, order: &Order, prepared: &Prepared, home: &Home, job: &Job) -> Result<()> {
        let places = &self.places;
        job.say("Making the account and new keys");
        identity::write_password(places, &prepared.login, &order.account.password)?;
        let computer = order.wanted.which.name();
        identity::write_machine(places)?;

        let state = home.kept().join(extra::STATE);
        copy_all(&self.new_state(), &state, |_| true)?;
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700))
            .map_err(at(&state))?;
        let mut local = format!("computer = \"{computer}\"\n");
        if doma_profile::host_of(&prepared.folder).is_some() {
            let id = doma_profile::installation(&prepared.folder)?;
            local.push_str(&format!("installation = \"{id}\"\n"));
        }
        root_file(&state.join("local.toml"), local.as_bytes(), 0o644)
    }

    /// Puts the whole profile onto the new disk, with the hardware settings of this computer. If it was in a repository, it
    /// still is.
    fn bring_profile(
        &self,
        order: &Order,
        prepared: &Prepared,
        home: &Home,
        installed: &mut Installed,
        job: &Job,
    ) -> Result<()> {
        let (places, profile) = (&self.places, home.profile());
        if let Desktop::Repository { .. } = &order.wanted.desktop {
            copy_all(&self.repository_folder(), &profile, |_| !job.is_stopped())?;
        }
        let profile = if let Some((_, name)) = doma_profile::host_of(&prepared.folder) {
            let host = Folder::own(&profile)?
                .below(&Path::new("hosts").join(name), 0o755)?
                .ok_or_else(|| Error::other("The computer folder isn't available."))?;
            host.path().to_owned()
        } else {
            profile
        };
        let fresh = doma_profile::host_of(&prepared.folder).is_some()
            && matches!(&order.wanted.which, Which::New { .. });
        if fresh {
            job.say("Copying your files");
            extra::unpack_shared(&drive::bundle(places), Part::Everything, &profile, job)?;
        }
        // Before anything in it changes.
        let before = if fresh {
            Ok(None)
        } else {
            desktop::uncommitted(places, &profile)
        };
        desktop::lay_over(&prepared.folder, &profile)?;
        if let Err(error) = before.and_then(|before| self.commit(order, prepared, home, before)) {
            // It is all there, only not committed. Your changes offers that.
            installed.notes.push(error.message);
        }
        Ok(())
    }

    /// Where the new computer pushes to, unless the profile names a repository. Never where strangers can read, such as the public
    /// one that version 0.2 had: from now on, the profile has everything in it.
    fn push_to<'a>(&self, wanted: &'a Wanted) -> Option<&'a str> {
        match &wanted.desktop {
            Desktop::Repository { address, .. } if !lock(&self.state).open_to_strangers => {
                Some(address.trim())
            }
            _ => None,
        }
    }

    /// The profile on the new disk, as this computer sees it.
    fn repository(&self, order: &Order, author: &str, home: &Home) -> Result<Repository> {
        let options = desktop::options(&self.places, Some(order.wanted.which.name()), author);
        Ok(Repository::open(
            &self.installed_profile(home, order)?,
            options,
        )?)
    }

    fn installed_profile(&self, home: &Home, order: &Order) -> Result<PathBuf> {
        let root = home.profile();
        if root.join("doma.toml").is_file() {
            return Ok(root);
        }
        Ok(doma_profile::host_folder(&root, order.wanted.which.name())?)
    }

    /// Makes a version of what the installation has changed, and of nothing else. `before` is what the owner hadn't committed
    /// on the old computer.
    fn commit(
        &self,
        order: &Order,
        prepared: &Prepared,
        home: &Home,
        before: Option<BTreeSet<String>>,
    ) -> Result<()> {
        let computer = order.wanted.which.name();
        let account = prepared.snapshot.setup.account.as_ref();
        let author = account
            .and_then(|account| account.full_name.as_deref())
            .unwrap_or("Doma");
        let repository = self.repository(order, author, home)?;
        let (message, changes) = match before {
            None if matches!(order.wanted.desktop, Desktop::Repository { .. }) => {
                (format!("Add {computer}"), Vec::new())
            }
            None => ("Install Doma".to_owned(), Vec::new()),
            Some(before) => {
                let now = repository.uncommitted()?.into_iter();
                let new: Vec<String> = now
                    .map(|change| change.id)
                    .filter(|id| !before.contains(id))
                    .collect();
                if new.is_empty() {
                    return Ok(());
                }
                let message = match order.wanted.which {
                    Which::New { .. } => format!("Add {computer}"),
                    Which::Known { .. } => format!("Install Doma on {computer} again"),
                };
                (message, new)
            }
        };
        repository.commit(&message, &changes)?;
        Ok(())
    }

    /// Puts the installation into the repository. This computer works without that, so nothing that happens here stops the installation.
    fn push(&self, order: &Order, home: &Home, installed: &mut Installed, job: &Job) {
        if !order.push || !matches!(order.wanted.desktop, Desktop::Repository { .. }) {
            return;
        }
        let Some(address) = self.push_to(&order.wanted) else {
            let note = "Anybody can read your repository, so Doma pushed nothing there. Enter the address of a private one in \
                        Control Panel, under Git.";
            installed.notes.push(note.into());
            return;
        };
        job.say("Putting this computer into your repository");
        let pushed = self
            .repository(order, "Doma", home)
            .and_then(|repository| Ok(repository.push(address, &job.git)?));
        installed.notes.extend(match pushed {
            Ok(Pushed::Done { .. }) => None,
            Ok(Pushed::NeedsChanges) => Some(
                "Your repository has newer versions. Get the changes after the restart, then push."
                    .into(),
            ),
            Err(error) if error.is_cancelled() => Some(
                "This installation isn't in your repository yet. Push after the restart.".into(),
            ),
            Err(error) => Some(error.message),
        });
    }

    /// The end of step 7: the profile with its files, and the key for the Git host.
    fn bring_files(
        &self,
        order: &Order,
        prepared: &Prepared,
        own: bool,
        home: &mut Home,
        installed: &mut Installed,
        job: &Job,
    ) -> Result<()> {
        let places = &self.places;
        self.bring_profile(order, prepared, home, installed, job)?;
        job.check()?;
        let setup = &prepared.snapshot.setup;
        let profile = self.installed_profile(home, order)?;
        home.take_included(&profile, order.wanted.which.name(), setup)?;
        if own && order.recovery_key.is_some() {
            let secrets = Secrets::open(&profile, &home.kept().join(extra::STATE).join("key"))?;
            home.take_secrets(&secrets)?;
        }

        // The key that the Git host knows by now.
        if matches!(order.wanted.desktop, Desktop::Repository { .. }) {
            let ssh = home.kept().join(".ssh");
            if std::fs::symlink_metadata(&ssh).is_err() {
                std::fs::create_dir(&ssh).map_err(at(&ssh))?;
                std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o700))
                    .map_err(at(&ssh))?;
            }
            for (from, to, mode) in [
                (desktop::GIT_KEY, "doma_ed25519", 0o600),
                ("git-key.pub", "doma_ed25519.pub", 0o644),
                (desktop::KNOWN_HOSTS, "known_hosts", 0o600),
            ] {
                let from = places.work.join(from);
                let real = std::fs::symlink_metadata(&ssh).is_ok_and(|about| about.is_dir());
                if let Ok(content) = std::fs::read(&from)
                    && real
                    && std::fs::symlink_metadata(ssh.join(to)).is_err()
                {
                    root_file(&ssh.join(to), &content, mode)?;
                }
            }
        }
        Ok(())
    }

    /// Restarts the computer.
    pub fn restart(&self, job: &Job) -> Result<()> {
        Call::new("systemctl")
            .arg("reboot")
            .run(&self.places, job, "restart the computer")?;
        Ok(())
    }
}

/// The passwords for the trial in step 2, as the folder that [`Secrets::for_agenix`] writes: all that this computer will have
/// once it can read them. Nobody knows yet whether it will. A system that opens some needs more programs.
fn trial_passwords(places: &Places, trial: &Prepared, which: &Which) -> Result<Option<PathBuf>> {
    let folder = places.work.join("passwords");
    let _ = std::fs::remove_dir_all(&folder);
    let mut list = doma_secrets::ForAgenix {
        identity: "/persistent/trial".into(),
        secrets: Default::default(),
        locked: Vec::new(),
    };
    let own = Path::new("hosts").join(which.name()).join("secrets");
    for from in [Path::new("secrets"), &own] {
        let from = trial.folder.join(from);
        if !from.is_dir() {
            continue;
        }
        for entry in std::fs::read_dir(&from).map_err(at(&from))? {
            let entry = entry.map_err(at(&from))?;
            let file = entry.file_name().to_string_lossy().into_owned();
            let Some(name) = file.strip_suffix(".age") else {
                continue;
            };
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            std::fs::create_dir_all(&folder).map_err(at(&folder))?;
            std::fs::copy(entry.path(), folder.join(&file)).map_err(at(&folder))?;
            list.secrets.insert(name.to_owned(), file.clone());
        }
    }
    if list.secrets.is_empty() {
        return Ok(None);
    }
    let text = serde_json::to_vec(&list).map_err(|error| Error::other(error.to_string()))?;
    let place = folder.join(doma_secrets::AGENIX_LIST);
    std::fs::write(&place, text).map_err(at(&place))?;
    Ok(Some(folder))
}

/// A disk for the trial in step 2. Its size doesn't matter, and nobody writes to it: only its made-up IDs are used.
fn a_disk(places: &Places) -> Result<doma_profile::Disk> {
    let any = disks::list(places)?.into_iter().next();
    let any = any.ok_or_else(|| {
        Error::new(
            Kind::Gone,
            "This computer has no disk.",
            "Connect one, and check the hardware again.",
        )
    })?;
    let disk = Disk {
        bytes: u64::MAX,
        refused: None,
        ..any
    };
    Ok(Plan::new(&disk, true, 0, Ids::draw()?)?.hardware())
}
