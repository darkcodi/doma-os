//! The seven steps of docs/INSTALLER.md, and what has to be true before each of them.

use crate::danger::{self, Consent};
use crate::desktop::{self, Offer, Person, Prepared, Which};
use crate::disks::{self, Disk};
use crate::download;
use crate::drive;
use crate::error::{Error, Kind, Result, at};
use crate::extra::{self, Locked, Opened, Part};
use crate::folder::{copy_all, give_to};
use crate::hardware::{self, Computer};
use crate::home::{Home, root_file};
use crate::identity;
use crate::job::{Job, Report};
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
    /// The one on the drive. If the owner's repository was among the files that came along, that one.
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
}

/// The drive that the installer was started from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    pub offer: Offer,
    /// Bytes that have to be downloaded. 0 on an offline drive.
    pub missing: u64,
    /// Files that the owner added to the image.
    pub files: Option<Locked>,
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

/// What happens to the files that came along.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Files {
    /// They go into the new home folder. They have to be opened first.
    #[default]
    Take,
    /// They stay on the drive.
    LeaveOut,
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
    pub files: Files,
    pub recovery_key: Option<Secret>,
    /// Push the new computer to the owner's repository, so that another one can let it in. Only for
    /// [`Desktop::Repository`].
    pub push: bool,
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
    /// The code to compare when another computer lets this one read the secrets. `None` if they are open, or there are
    /// none.
    pub code: Option<String>,
    /// Files that are in no folder that is kept. The first start clears them away, and Explorer lists them under
    /// **Cleared away**.
    pub temporary: Vec<String>,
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
    computer: Option<Computer>,
    /// All files on the drive are what they should be.
    drive_is_fine: bool,
    verified: Option<Verified>,
    opened: Option<(Opened, Option<Secret>)>,
    ids: Option<Ids>,
    /// Where an installation is, or how far the last one came.
    at: Option<Step>,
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

    /// Reads what is on the drive, without checking all of it. After [`Installer::open_files`], this can be more than
    /// before: the owner's repository may have been among the files.
    pub fn read_drive(&self, job: &Job) -> Result<Drive> {
        let _turn = lock(&self.working);
        let manifest = drive::Manifest::read(&self.places)?;
        let (folder, own) = self.drive_desktop(job)?;
        Ok(Drive {
            offer: desktop::offer(&folder, own)?,
            missing: manifest.missing_bytes(),
            files: extra::look(&drive::bundle(&self.places))?,
        })
    }

    /// The profile on the drive, and whether it is the owner's own repository.
    fn drive_desktop(&self, job: &Job) -> Result<(PathBuf, bool)> {
        let opened = lock(&self.state)
            .opened
            .as_ref()
            .is_some_and(|(opened, _)| opened.has_profile);
        if opened {
            return Ok((self.own_profile(), true));
        }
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
        Ok((folder, false))
    }

    fn own_profile(&self) -> PathBuf {
        self.places.work.join("own")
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
        let _turn = lock(&self.working);
        job.check()?;
        let address = address.trim();
        job.say("Reading your repository");
        let folder = self.repository_folder();
        if folder.exists() {
            // It may be another one than the last time.
            std::fs::remove_dir_all(&folder).map_err(at(&folder))?;
        }
        lock(&self.state).verified = None;
        let options = desktop::options(&self.places, None, "Doma");
        let repository = Repository::join(&folder, address, options, &job.git)?;
        std::fs::write(self.places.work.join("address"), address).map_err(at(&folder))?;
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

    /// What one version of the repository offers. [`Installer::versions`] has to come first.
    pub fn read_version(&self, address: &str, version: &str, job: &Job) -> Result<Offer> {
        let _turn = lock(&self.working);
        self.go_to(address, version, job)?;
        desktop::offer(&self.repository_folder(), true)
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

    fn base(&self, desktop: &Desktop, job: &Job) -> Result<(PathBuf, bool)> {
        match desktop {
            Desktop::Drive => self.drive_desktop(job),
            Desktop::Repository { address, version } => {
                self.go_to(address, version, job)?;
                Ok((self.repository_folder(), true))
            }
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
        let (base, _) = self.base(&wanted.desktop, job)?;
        let mut hardware = self.computer(job)?.hardware;
        hardware.disks = vec![a_disk(places)?];
        let old = self.old_computer();
        let which = &wanted.which;
        let trial = desktop::prepare(places, &base, wanted, None, &hardware, old.as_deref(), job)?;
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

    /// The computer that the files come from, if they were opened.
    fn old_computer(&self) -> Option<String> {
        let state = lock(&self.state);
        state.opened.as_ref()?.0.computer.clone()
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

    /// Tries the passphrase of the files that came along, and reads all of them. If the owner's repository is among them,
    /// there is more to choose from: read the drive again, and verify again.
    pub fn open_files(&self, passphrase: Option<&Secret>, job: &Job) -> Result<Opened> {
        let _turn = lock(&self.working);
        let had_profile = lock(&self.state)
            .opened
            .take()
            .is_some_and(|(opened, _)| opened.has_profile);
        let (bundle, own) = (drive::bundle(&self.places), self.own_profile());
        let mut opened = extra::open(&bundle, passphrase, &own, Part::Setup, job)?;
        if opened.has_profile && Profile::load(&own, None).is_err() {
            // The wallpaper can be one of the files for the home folder.
            opened = extra::open(&bundle, passphrase, &own, Part::Everything, job)?;
        }
        let mut state = lock(&self.state);
        if (opened.has_profile || had_profile)
            && state
                .verified
                .as_ref()
                .is_some_and(|verified| verified.wanted.desktop == Desktop::Drive)
        {
            state.verified = None;
        }
        state.opened = Some((opened.clone(), passphrase.cloned()));
        Ok(opened)
    }

    /// Whether this recovery key opens the secrets. Changes nothing.
    pub fn try_recovery_key(&self, wanted: &Wanted, key: &Secret, job: &Job) -> Result<()> {
        let _turn = lock(&self.working);
        let key = RecoveryKey::parse(key.expose())?;
        let (base, _) = self.base(&wanted.desktop, job)?;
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
        // Other people's desktops have their files in the profile. The owner's own ones are among those that came along.
        let opened = lock(&self.state).opened.clone().map(|(opened, _)| opened);
        let files = opened.as_ref().map_or(0, |opened| opened.bytes);
        let shared = match opened.is_some_and(|opened| opened.has_profile) {
            true => 0,
            false => extra::shared_bytes(&drive::bundle(&self.places))?,
        };
        let files = files.saturating_add(shared);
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
        if state.opened.is_none()
            && order.files == Files::Take
            && extra::look(&drive::bundle(&self.places))?.is_some()
        {
            return missing("The files that came along haven't been opened yet.");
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
        if let Some(key) = &order.recovery_key {
            RecoveryKey::parse(key.expose())?;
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
        let (base, own) = self.base(&order.wanted.desktop, job)?;
        let person = Person {
            login: order.account.login.clone(),
            full_name: order.account.full_name.clone(),
        };
        let mut hardware = self.computer(job)?.hardware;
        hardware.disks = vec![plan.hardware()];
        let old = self.old_computer().filter(|_| order.files == Files::Take);
        let prepared = desktop::prepare(
            places,
            &base,
            &order.wanted,
            Some(&person),
            &hardware,
            old.as_deref(),
            job,
        )?;
        let mut installed = Installed::default();
        let secrets = self.open_secrets(order, &prepared, own, &mut installed)?;
        let system = system::build(
            places,
            &prepared.snapshot,
            &prepared.machine,
            secrets.as_deref(),
            &supply,
            job,
        )?;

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

        self.arrive(Step::Install, job);
        system::install(places, &system, &supply, job)?;
        self.bring_files(order, &prepared, own, &mut home, &mut installed, job)?;
        installed.temporary = home.finish(places, &prepared.login, &prepared.snapshot.setup)?;
        installed.skipped = std::mem::take(&mut home.skipped);
        job.check()?;

        // The other computers hear of this one only when it is as good as done. An attempt that fails throws its key away,
        // and nobody could tell which of the two in the repository to let in.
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

    /// Makes the key of this computer, and lets it in with the recovery key, or asks another computer to do that. Still
    /// in memory, so that a wrong recovery key is noticed while the disk is whole.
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
            // Doma works without them, and another computer can open them later.
            None => match secrets.ask(computer) {
                Ok(asking) => installed.code = Some(asking.code),
                Err(error) => installed.notes.push(error.to_string()),
            },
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
        identity::write_machine(places, computer, job)?;

        let state = home.kept().join(extra::STATE);
        copy_all(&self.new_state(), &state, |_| true)?;
        std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700))
            .map_err(at(&state))?;
        root_file(
            &state.join("local.toml"),
            format!("computer = \"{computer}\"\n").as_bytes(),
            0o644,
        )
    }

    /// Puts the whole profile onto the new disk, with the hardware settings of this computer. If it was in a repository, it
    /// still is.
    fn bring_profile(
        &self,
        order: &Order,
        prepared: &Prepared,
        own: bool,
        home: &Home,
        installed: &mut Installed,
        job: &Job,
    ) -> Result<()> {
        let (places, profile) = (&self.places, home.profile());
        if profile.exists() {
            // It was among the files.
        } else if let Desktop::Repository { .. } = &order.wanted.desktop {
            copy_all(&self.repository_folder(), &profile, |_| !job.is_stopped())?;
        } else if own {
            // It came along, and the other files stay on the drive.
            let passphrase = lock(&self.state)
                .opened
                .clone()
                .and_then(|(_, secret)| secret);
            let bundle = drive::bundle(places);
            extra::open(
                &bundle,
                passphrase.as_ref(),
                &profile,
                Part::Everything,
                job,
            )?;
        } else {
            job.say("Copying your files");
            extra::unpack_shared(&drive::bundle(places), Part::Everything, &profile, job)?;
        }
        // Before anything in it changes.
        let before = desktop::uncommitted(places, &profile);
        desktop::lay_over(&prepared.folder, &profile)?;
        if let Err(error) = before.and_then(|before| self.commit(order, prepared, home, before)) {
            // It is all there, only not committed. Your changes offers that.
            installed.notes.push(error.message);
        }
        Ok(())
    }

    /// The profile on the new disk, as this computer sees it.
    fn repository(&self, order: &Order, author: &str, home: &Home) -> Result<Repository> {
        let options = desktop::options(&self.places, Some(order.wanted.which.name()), author);
        Ok(Repository::open(&home.profile(), options)?)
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

    /// Tells the other computers. This one works without that, so nothing that happens here stops the installation.
    fn push(&self, order: &Order, home: &Home, installed: &mut Installed, job: &Job) {
        let Desktop::Repository { address, .. } = &order.wanted.desktop else {
            return;
        };
        if !order.push {
            return;
        }
        job.say("Telling your other computers");
        let pushed = self
            .repository(order, "Doma", home)
            .and_then(|repository| Ok(repository.push(address.trim(), &job.git)?));
        installed.notes.extend(match pushed {
            Ok(Pushed::Done { .. }) => None,
            Ok(Pushed::NeedsChanges) => Some(
                "Your repository has newer versions. Get the changes after the restart, then push."
                    .into(),
            ),
            Err(error) if error.is_cancelled() => {
                Some("Your other computers don't know this one yet. Push after the restart.".into())
            }
            Err(error) => Some(error.message),
        });
    }

    /// The end of step 7: files that came along, the profile with its files, and the key for the Git host.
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
        let opened = lock(&self.state)
            .opened
            .clone()
            .filter(|_| order.files == Files::Take);
        if let Some((opened, passphrase)) = opened {
            let staging = Home::staging(places);
            extra::unpack(
                &drive::bundle(places),
                passphrase.as_ref(),
                &staging,
                opened.bytes,
                job,
            )?;
            let is_used = opened.has_profile && order.wanted.desktop == Desktop::Drive;
            home.take_files(places, is_used)?;
        }
        self.bring_profile(order, prepared, own, home, installed, job)?;
        job.check()?;
        let setup = &prepared.snapshot.setup;
        home.take_included(&home.profile(), order.wanted.which.name(), setup)?;
        if own && order.recovery_key.is_some() {
            let secrets =
                Secrets::open(&home.profile(), &home.kept().join(extra::STATE).join("key"))?;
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
