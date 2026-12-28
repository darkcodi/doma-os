//! Changes the system, in a program of its own.
//!
//! A switch restarts services, and one of them can be the helper itself. So the helper starts itself again in a unit
//! of its own, `doma-activation-helper switch …`, and that program does the whole step: it notes where the computer
//! was, switches, and goes back if anything fails. It finishes even when the helper that asked for it is gone.
//!
//! Only one such program works at a time. The others wait at the lock.
//!
//! What must hold (docs/ARCHITECTURE.md, "When something fails"): afterwards the computer runs either the new version
//! or the one from before, and the answer says which.

use crate::error::{Error, Kind, Result};
use crate::generations::{self, Generation};
use crate::journal::Journal;
use crate::machine;
use crate::names::{Names, Offers};
use crate::places::Places;
use jiff::Timestamp;
use rustix::fs::FlockOperation;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// When a version takes over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum When {
    Now,
    NextBoot,
}

impl When {
    /// As on the bus.
    pub fn parse(text: &str) -> Result<When> {
        match text {
            "now" => Ok(When::Now),
            "next-boot" => Ok(When::NextBoot),
            _ => Err(Error::refused(format!(
                "A version can start \"now\" or at the \"next-boot\", but not {text:?}."
            ))),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            When::Now => "now",
            When::NextBoot => "next-boot",
        }
    }

    /// The word that NixOS's program for switching knows. Both also write the boot menu.
    fn action(self) -> &'static str {
        match self {
            When::Now => "switch",
            When::NextBoot => "boot",
        }
    }
}

/// What to switch to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A system in the store that the helper worked out itself. Becomes a new generation.
    System(PathBuf),
    /// One that is there already.
    Generation(u64),
    /// The system of one that is there already. Becomes a new generation as well.
    SystemOf(u64),
}

/// How the change ended, for the helper. It is left in a file, because the helper may have been replaced meanwhile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// Switched. The number of the generation.
    Switched(u64),
    /// Removed these systems.
    Removed(Vec<PathBuf>),
    Failed {
        kind: Kind,
        text: String,
    },
}

/// Where the computer was before the change. On the disk while a change is under way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Before {
    /// Which start of the computer this was, as the kernel names it.
    boot: String,
    /// The generation that started by default.
    default: Option<u64>,
    /// The system that was running.
    running: Option<PathBuf>,
    /// The newest generation there was. Any newer one belongs to the change.
    newest: u64,
    /// The running system was touched, and not just what starts next time.
    live: bool,
}

/// Carries out changes. There is no D-Bus here and no waiting for several things at once.
pub struct Changer<'a> {
    places: &'a Places,
}

impl<'a> Changer<'a> {
    pub fn new(places: &'a Places) -> Changer<'a> {
        Changer { places }
    }

    /// Switches, or leaves everything as it was.
    pub fn switch(&self, target: &Target, when: When) -> Result<Outcome> {
        let _lock = self.lock()?;
        self.finish_interrupted();

        let system = match target {
            Target::System(system) => self.places.in_store(system)?,
            Target::Generation(number) | Target::SystemOf(number) => {
                generations::find(self.places, *number)?.system
            }
        };
        let program = switcher(&system);
        if !program.exists() {
            return Err(Error::refused(format!(
                "{} isn't a system.",
                system.display()
            )));
        }
        // Asked again here, because the computer may have moved on since the system was prepared.
        if when == When::Now {
            let reasons = machine::compare(self.places, &system)?;
            if !reasons.is_empty() {
                return Err(Error::refused(machine::refusal(&reasons)));
            }
        }

        let all = generations::all(self.places)?;
        let mut journal = self.look(&all);
        let ran = generations::running(self.places, &all, &self.places.running);
        let before = Before {
            boot: this_boot(),
            default: generations::default(self.places),
            running: machine::resolved(&self.places.running),
            newest: all.last().map_or(0, |newest| newest.number),
            live: when == When::Now,
        };
        let broken_before = match when {
            When::Now => self.broken_units(),
            When::NextBoot => BTreeSet::new(),
        };
        self.write_note(&before)?;
        let mut activated = false;
        let chosen = self.choose(target, &system, &all, &journal);
        let done = chosen.and_then(|number| {
            activated = true;
            let ended = self.activate(&system, when.action())?;
            ended.judge(&broken_before)?;
            Ok(number)
        });
        match done {
            Ok(number) => {
                self.remove_note();
                if number > before.newest {
                    let noted = generations::all(self.places).and_then(|all| {
                        journal.made(&all, number, ran);
                        journal.write(self.places)
                    });
                    // The switch has worked. Without the note, the numbers in the list have to do.
                    if let Err(error) = noted {
                        tracing::warn!("{error}");
                    }
                }
                Ok(Outcome::Switched(number))
            }
            Err(why) => {
                tracing::error!("{why}");
                let back = self.go_back(&before, activated);
                self.remove_note();
                Err(Error::failed(match back {
                    Ok(()) => format!("{why} Doma went back to the version before."),
                    Err(error) => format!(
                        "{why} Going back to the version before didn't work either: {error} Restart the computer to \
                         get there."
                    ),
                }))
            }
        }
    }

    /// Notes what runs, before anything changes.
    fn look(&self, all: &[Generation]) -> Journal {
        let mut journal = Journal::read(self.places);
        journal.look(self.places, all, Timestamp::now(), &this_boot());
        if let Err(error) = journal.write(self.places) {
            tracing::warn!("{error}");
        }
        journal
    }

    /// The same if this is the first request since the computer was started. Has to come before the commits for the menu are
    /// replaced: what somebody has chosen there is a number from that list.
    fn look_at_the_start(&self) -> Result<()> {
        if !Journal::read(self.places).is_of(&this_boot()) {
            self.look(&generations::all(self.places)?);
        }
        Ok(())
    }

    /// Makes this the version that starts by default, and returns its number.
    ///
    /// A version that didn't start has used up its tries, and the boot menu goes on skipping its entry however often it
    /// is chosen. Only a new number gets a new entry with new tries, so such a version is made again.
    fn choose(
        &self,
        target: &Target,
        system: &Path,
        all: &[Generation],
        journal: &Journal,
    ) -> Result<u64> {
        let fine = |one: &&Generation| one.system == system && !journal.was_passed_over(one.number);
        let newest = all.last();
        let known = match target {
            // Nix doesn't make two versions in a row of the same system either.
            Target::System(_) | Target::SystemOf(_) => newest.filter(fine),
            Target::Generation(number) => all
                .iter()
                .find(|one| one.number == *number)
                .filter(fine)
                .or_else(|| all.iter().rev().find(fine)),
        };
        if let Some(known) = known {
            self.start_by_default(known.number)?;
            return Ok(known.number);
        }
        let running = machine::resolved(&self.places.running);
        let other = all
            .iter()
            .filter(|one| one.system != system)
            .max_by_key(|one| Some(&one.system) == running.as_ref());
        let mut between = None;
        if let (Some(newest), Some(other)) = (newest, other)
            && newest.system == system
        {
            // Nix would only take the newest one again. With another system in between, it makes a new one.
            self.set(&other.system)?;
            between = generations::default(self.places).filter(|&number| number > newest.number);
        }
        self.set(system)?;
        if let Some(between) = between {
            self.remove(&[between])?;
        }
        generations::default(self.places)
            .ok_or_else(|| Error::failed("The new version isn't in the list of versions."))
    }

    /// Puts everything back to where it was. If nothing was `activated` yet, only the list of versions has changed.
    fn go_back(&self, before: &Before, activated: bool) -> Result<()> {
        let mut problems = Vec::new();
        let mut note = |result: Result<()>| {
            if let Err(error) = result {
                tracing::error!("Going back: {error}");
                problems.push(error.text);
            }
        };
        if let Some(number) = before.default {
            if generations::default(self.places) != Some(number) {
                note(self.start_by_default(number));
            }
            // A generation that only this change has made would show up in the boot menu.
            if let Ok(all) = generations::all(self.places) {
                let new: Vec<u64> = all
                    .iter()
                    .map(|generation| generation.number)
                    .filter(|&new| new > before.newest)
                    .collect();
                if !new.is_empty() {
                    note(self.remove(&new));
                }
            }
        }
        let done = |problems: Vec<String>| match problems.is_empty() {
            true => Ok(()),
            false => Err(Error::failed(problems.join(" "))),
        };
        if !activated {
            return done(problems);
        }
        let default = before
            .default
            .and_then(|number| generations::find(self.places, number).ok())
            .map(|generation| generation.system);
        match (&before.running, &default) {
            // Usually both are the same system, and one step does it.
            (Some(running), Some(default)) if before.live && running == default => {
                note(self.restore(running, "switch"));
            }
            (running, default) => {
                if let (true, Some(running)) = (before.live, running) {
                    note(self.restore(running, "test"));
                }
                if let Some(default) = default {
                    note(self.restore(default, "boot"));
                }
            }
        }
        done(problems)
    }

    /// Going back counts as done if NixOS got to its end. Services that don't start were most likely the trouble
    /// already, and there is nowhere else to go.
    fn restore(&self, system: &Path, action: &str) -> Result<()> {
        let ended = self.activate(&self.places.in_store(system)?, action)?;
        match ended.code {
            Some(0) => Ok(()),
            Some(SOME_UNITS_FAILED) => {
                tracing::warn!("After going back: {}", ended.said.join("\n"));
                Ok(())
            }
            _ => match ended.trouble(&BTreeSet::new()) {
                Some(why) => Err(Error::failed(why)),
                None => Ok(()),
            },
        }
    }

    /// The entries of systemd-boot say something else than the builder of NixOS has written (`nix/boot-menu/install.sh`), and
    /// the builder of a Doma from before 0.2.3 would take all of them for unknown ones, and write them anew. So the running
    /// system takes that back. Without it, the switch works as well, but no version has proved itself any more.
    fn before_switch(&self) {
        let program = self.places.running.join("doma/before-switch");
        if !program.exists() {
            return;
        }
        match Command::new(&program).output() {
            Ok(done) if done.status.success() && done.stderr.is_empty() => {}
            Ok(done) => {
                let said = String::from_utf8_lossy(&done.stderr);
                tracing::warn!("Before the switch: {}, {}", done.status, said.trim());
            }
            Err(error) => tracing::warn!("Before the switch: {error}"),
        }
    }

    /// Runs NixOS's own program for switching, the one of the system in question.
    fn activate(&self, system: &Path, action: &str) -> Result<Ended> {
        // That also writes the menu before the start, which takes the versions from this list. Without it, they have numbers.
        if let Err(error) = self.name(&[]) {
            tracing::warn!("The list of versions for the menu: {error}");
        }
        self.before_switch();
        let program = switcher(system);
        tracing::info!("{} {action}", program.display());
        self.run(Command::new(&program).arg(action))
    }

    /// Removes versions that have been replaced for more than this many days.
    ///
    /// The boot menu goes on naming them until it is written again, and whoever picks one finds its files gone. So a
    /// note stays until that has worked, with the systems whose files still have to be there. The next time finishes it,
    /// and only then are they reported as removed.
    pub fn tidy(&self, days: u32) -> Result<Outcome> {
        let _lock = self.lock()?;
        self.finish_interrupted();
        let all = generations::all(self.places)?;
        let journal = self.look(&all);
        let old = generations::too_old(self.places, &all, &journal, days, Timestamp::now());

        let place = self.places.state.join("not-in-boot-menu.json");
        let left: Option<Vec<PathBuf>> =
            machine::text(&place).map(|text| serde_json::from_str(&text).unwrap_or_default());
        if old.is_empty() && left.is_none() {
            return Ok(Outcome::Removed(Vec::new()));
        }
        let (removed, stay): (Vec<Generation>, Vec<Generation>) =
            all.into_iter().partition(|one| old.contains(&one.number));
        let mut gone = left.unwrap_or_default();
        // Something went wrong before these were removed, or they have been built again.
        gone.retain(|system| !stay.iter().any(|one| one.system == *system));
        gone.extend(removed.into_iter().map(|one| one.system));
        write_whole(&place, &gone)?;
        if !old.is_empty() {
            self.remove(&old)?;
        }

        let default = generations::default(self.places)
            .ok_or_else(|| Error::failed("It isn't known which version starts by default."))?;
        let default = generations::find(self.places, default)?;
        let ended = self.activate(&default.system, When::NextBoot.action())?;
        if let Some(why) = ended.trouble(&BTreeSet::new()) {
            return Err(Error::failed(format!(
                "The boot menu couldn't be written, so it still offers versions that were removed: {why} Doma tries \
                 again the next time it removes old versions."
            )));
        }
        std::fs::remove_file(&place).map_err(|error| Error::io(&place, error))?;
        Ok(Outcome::Removed(gone))
    }

    /// Notes what versions are called, and writes the list for the menu before the start. Only with the lock.
    fn name(&self, names: &[(u64, String)]) -> Result<()> {
        let all = generations::all(self.places)?;
        let mut known = Names::read(self.places);
        known.say(&all, names);
        known.write(self.places, &all)
    }

    /// The same for the helper. The menu gets the list from there (`nix/modules/boot-menu.nix`).
    pub fn say_names(&self, names: &[(u64, String)]) -> Result<()> {
        let _lock = self.lock()?;
        self.look_at_the_start()?;
        self.name(names)
    }

    /// Replaces the list of commits that the menu before the start offers.
    pub fn offer(&self, offers: &Offers) -> Result<()> {
        let _lock = self.lock()?;
        self.look_at_the_start()?;
        offers.write(self.places)?;
        self.name(&[])
    }

    /// Finishes what a program that was killed has left half done. Once, and then the way is free again.
    fn finish_interrupted(&self) {
        let place = self.note();
        let Some(text) = machine::text(&place) else {
            return;
        };
        match serde_json::from_str::<Before>(&text) {
            // The computer has been started since, so it runs one version and not a mix of two. Whichever that is, the
            // owner has been using it, and must not be taken somewhere else now.
            Ok(before) if before.boot != this_boot() => {
                tracing::warn!("A change was interrupted before the last start.");
            }
            Ok(before) => {
                tracing::warn!("A change was interrupted. Going back to the version before.");
                if let Err(error) = self.go_back(&before, true) {
                    tracing::error!("Going back after an interrupted change: {error}");
                }
            }
            Err(error) => tracing::error!("{}: {error}", place.display()),
        }
        self.remove_note();
    }

    /// For the helper, when a program for changes ended without an answer.
    pub fn recover(&self) -> Result<()> {
        let _lock = self.lock()?;
        self.finish_interrupted();
        Ok(())
    }

    fn set(&self, system: &Path) -> Result<()> {
        self.profile(&["--set".as_ref(), system.as_os_str()])
    }

    fn start_by_default(&self, number: u64) -> Result<()> {
        self.profile(&["--switch-generation".as_ref(), number.to_string().as_ref()])
    }

    fn remove(&self, numbers: &[u64]) -> Result<()> {
        let numbers: Vec<String> = numbers.iter().map(u64::to_string).collect();
        let mut arguments: Vec<&std::ffi::OsStr> = vec!["--delete-generations".as_ref()];
        arguments.extend(numbers.iter().map(std::ffi::OsStr::new));
        self.profile(&arguments)
    }

    /// Changes the list of generations with the program that Nix has for it, which also locks the list.
    fn profile(&self, arguments: &[&std::ffi::OsStr]) -> Result<()> {
        let mut command = Command::new(self.places.nix.join("nix-env"));
        command
            .arg("--profile")
            .arg(self.places.profile())
            .args(arguments)
            .env("NIX_REMOTE", "daemon");
        let ended = self.run(&mut command)?;
        match ended.code {
            Some(0) => Ok(()),
            _ => Err(Error::failed(format!(
                "The list of versions couldn't be changed: {}",
                ended.last_line()
            ))),
        }
    }

    /// Units that don't work right now, so that a switch isn't blamed for them. System units by their name, and those
    /// of a user with the user ID in front.
    fn broken_units(&self) -> BTreeSet<String> {
        let mut broken = self.broken(&[], "");
        let users = std::fs::read_dir(&self.places.users)
            .into_iter()
            .flatten()
            .flatten();
        for user in users {
            let name = user.file_name();
            let Some(user) = name.to_str().and_then(|name| name.parse::<u32>().ok()) else {
                continue;
            };
            let machine = format!("--machine={user}@.host");
            broken.extend(self.broken(&["--user", &machine], USER));
        }
        broken
    }

    fn broken(&self, whose: &[&str], mark: &str) -> BTreeSet<String> {
        let mut command = Command::new(self.places.systemd.join("systemctl"));
        // A unit that waits to be started again has failed, too.
        command.args(whose).args([
            "list-units",
            "--state=failed,auto-restart",
            "--plain",
            "--no-legend",
            "--no-pager",
            "--full",
        ]);
        command
            .env_clear()
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        match command.output() {
            Ok(output) => String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| line.split_whitespace().next())
                .map(|unit| format!("{mark}{unit}"))
                .collect(),
            Err(error) => {
                tracing::warn!("systemctl: {error}");
                BTreeSet::new()
            }
        }
    }

    /// Runs a program to its end. What it says goes to the log and is kept.
    fn run(&self, command: &mut Command) -> Result<Ended> {
        let program = PathBuf::from(command.get_program());
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        let mut child = command
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| Error::io(&program, error))?;
        let mut said = Vec::new();
        if let Some(stderr) = child.stderr.take() {
            // A line that isn't text ends the reading, and then the pipe is closed. So lines are read as bytes.
            for line in BufReader::new(stderr).split(b'\n') {
                let line = line.map_err(|error| Error::io(&program, error))?;
                let line = String::from_utf8_lossy(&line).into_owned();
                eprintln!("{line}");
                if said.len() < 10_000 {
                    said.push(line);
                }
            }
        }
        let status = child.wait().map_err(|error| Error::io(&program, error))?;
        Ok(Ended {
            code: status.code(),
            said,
        })
    }

    fn lock(&self) -> Result<File> {
        let place = self.places.state.join("lock");
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&place)
            .map_err(|error| Error::io(&place, error))?;
        loop {
            match rustix::fs::flock(&file, FlockOperation::LockExclusive) {
                Ok(()) => return Ok(file),
                Err(rustix::io::Errno::INTR) => continue,
                Err(error) => return Err(Error::io(&place, error)),
            }
        }
    }

    fn note(&self) -> PathBuf {
        self.places.state.join("under-way.json")
    }

    fn write_note(&self, before: &Before) -> Result<()> {
        write_whole(&self.note(), before)
    }

    fn remove_note(&self) {
        let place = self.note();
        if let Err(error) = std::fs::remove_file(&place) {
            tracing::warn!("{}: {error}", place.display());
        }
    }
}

/// In front of the units of a user.
const USER: &str = "user:";
/// What NixOS's program ends with when it got to its end, but some units didn't start.
const SOME_UNITS_FAILED: i32 = 4;

/// How a program ended, with everything it said.
struct Ended {
    code: Option<i32>,
    said: Vec<String>,
}

impl Ended {
    /// Decides whether a switch has worked.
    fn judge(&self, broken_before: &BTreeSet<String>) -> Result<()> {
        match self.trouble(broken_before) {
            None => Ok(()),
            Some(why) => Err(Error::failed(format!(
                "The new version couldn't be activated: {why}"
            ))),
        }
    }

    /// What went wrong, as a sentence.
    ///
    /// NixOS also reports a failure when a unit has been broken for weeks and has nothing to do with the change. If
    /// that counted, one broken printer service would keep the owner from ever activating anything again. So only
    /// units count that worked before.
    fn trouble(&self, broken_before: &BTreeSet<String>) -> Option<String> {
        match self.code {
            Some(0) => None,
            Some(SOME_UNITS_FAILED) => {
                let failed = self.failed_units();
                let new: Vec<&str> = failed
                    .iter()
                    .filter(|unit| !broken_before.contains(*unit))
                    .map(|unit| unit.trim_start_matches(USER))
                    .collect();
                if !failed.is_empty() && new.is_empty() {
                    tracing::warn!("Broken before and still broken: {failed:?}");
                    return None;
                }
                Some(match &new[..] {
                    [] => self.last_line(),
                    [one] => format!("{one} didn't start."),
                    more => format!("{} didn't start.", more.join(", ")),
                })
            }
            _ => Some(self.last_line()),
        }
    }

    /// Every unit that NixOS names as failed. If it reports a failure without a unit, that is in the set as a line of
    /// its own, which no unit from before can excuse.
    fn failed_units(&self) -> BTreeSet<String> {
        let mut failed = BTreeSet::new();
        let mut users_failed = false;
        let mut user_units = false;
        for line in &self.said {
            let line = line.trim_end();
            if let Some(units) = line.strip_prefix("warning: the following units failed: ") {
                failed.extend(units.split(", ").map(str::to_owned));
            } else if let Some(units) =
                line.strip_prefix("warning: the following user units failed: ")
            {
                failed.extend(units.split(", ").map(|unit| format!("{USER}{unit}")));
                user_units = true;
            } else if line.starts_with("warning: user activation for ") {
                users_failed = true;
            } else if let Some(rest) = line.strip_prefix("Failed to ") {
                // `Failed to restart a.service: why`, `Failed to start user unit b.service`
                let rest = rest.split_once(' ').map_or("", |(_verb, rest)| rest);
                let (mark, unit) = match rest.strip_prefix("user unit ") {
                    Some(unit) => (USER, unit),
                    None => ("", rest),
                };
                let unit = unit.split([' ', ':']).next().unwrap_or_default();
                if is_unit(unit) {
                    user_units |= mark == USER;
                    failed.insert(format!("{mark}{unit}"));
                } else {
                    failed.insert(line.to_owned());
                }
            } else if line.starts_with("Unable to list users")
                || line.starts_with("warning: failed to stat ")
            {
                failed.insert(line.to_owned());
            }
        }
        if users_failed && !user_units {
            failed.insert("a service of a signed-in user".to_owned());
        }
        failed
    }

    fn last_line(&self) -> String {
        let last = self.said.iter().rev().map(|line| line.trim());
        match (last.clone().find(|line| !line.is_empty()), self.code) {
            (Some(line), _) => {
                let end = if line.ends_with(['.', '!', '?']) {
                    ""
                } else {
                    "."
                };
                format!("{line}{end}")
            }
            (None, Some(code)) => format!("NixOS gave up with code {code}."),
            (None, None) => "NixOS's program was stopped.".to_owned(),
        }
    }
}

fn this_boot() -> String {
    machine::text(Path::new("/proc/sys/kernel/random/boot_id")).unwrap_or_default()
}

fn is_unit(text: &str) -> bool {
    text.rsplit_once('.').is_some_and(|(name, kind)| {
        !name.is_empty()
            && matches!(
                kind,
                "service"
                    | "socket"
                    | "target"
                    | "mount"
                    | "automount"
                    | "swap"
                    | "timer"
                    | "path"
                    | "slice"
                    | "device"
                    | "scope"
            )
    })
}

fn switcher(system: &Path) -> PathBuf {
    system.join("bin/switch-to-configuration")
}

/// Replaces a file in one step, so that it is never there by half.
pub fn write_whole(place: &Path, contents: &impl Serialize) -> Result<()> {
    let text = serde_json::to_string(contents).map_err(|error| Error::failed(error.to_string()))?;
    write_text(place, &text)
}

/// The same for a text.
pub fn write_text(place: &Path, text: &str) -> Result<()> {
    let beside = place.with_extension("new");
    let write = || {
        let mut file = File::create(&beside)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&beside, place)
    };
    write().map_err(|error| Error::io(place, error))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ended(code: i32, said: &str) -> Ended {
        Ended {
            code: Some(code),
            said: said.lines().map(str::to_owned).collect(),
        }
    }

    fn broken(units: &[&str]) -> BTreeSet<String> {
        units.iter().map(|unit| (*unit).to_owned()).collect()
    }

    #[test]
    fn a_unit_that_worked_before_makes_the_switch_fail() {
        let ended = ended(
            4,
            "activating the configuration...\n\
             Failed to start cups.service\n\
             warning: the following units failed: cups.service, flaky.service",
        );
        let error = ended.judge(&broken(&["flaky.service"])).unwrap_err();
        assert_eq!(
            error.text,
            "The new version couldn't be activated: cups.service didn't start."
        );
    }

    #[test]
    fn what_was_broken_before_doesnt_count() {
        let ended = ended(
            4,
            "warning: the following user units failed: old.service\n\
             warning: user activation for anna failed\n\
             warning: the following units failed: flaky.service",
        );
        assert!(
            ended
                .judge(&broken(&["flaky.service", "user:old.service"]))
                .is_ok()
        );
        // A system unit of the same name is another unit.
        assert!(
            ended
                .judge(&broken(&["flaky.service", "old.service"]))
                .is_err()
        );
    }

    #[test]
    fn a_failure_that_names_no_unit_always_counts() {
        let all = broken(&["flaky.service"]);
        for said in [
            "",
            "Unable to list users with logind: timeout",
            "warning: user activation for anna failed",
            "Failed to run activate script",
        ] {
            assert!(ended(4, said).judge(&all).is_err(), "{said:?}");
        }
    }

    #[test]
    fn other_codes_always_count() {
        let said = "warning: the following units failed: flaky.service";
        for code in [1, 2, 100, 101] {
            assert!(
                ended(code, said)
                    .judge(&broken(&["flaky.service"]))
                    .is_err()
            );
        }
        assert!(ended(0, said).judge(&BTreeSet::new()).is_ok());
        let killed = Ended {
            code: None,
            said: vec![],
        };
        assert_eq!(
            killed.judge(&BTreeSet::new()).unwrap_err().text,
            "The new version couldn't be activated: NixOS's program was stopped."
        );
    }

    #[test]
    fn units_in_every_form_nixos_writes() {
        let ended = ended(
            4,
            "Failed to restart a.service: Unit a.service is masked.\n\
             Failed to reload user unit b.socket: no\n\
             Failed to start c@1.service\n\
             Failed to restart nixos-activation.service: gone",
        );
        assert_eq!(
            ended.failed_units(),
            broken(&[
                "a.service",
                "user:b.socket",
                "c@1.service",
                "nixos-activation.service"
            ])
        );
    }

    #[test]
    fn only_two_moments_exist() {
        assert_eq!(When::parse("now").unwrap(), When::Now);
        assert_eq!(When::parse("next-boot").unwrap(), When::NextBoot);
        for text in ["", "Now", "switch", "now --help"] {
            assert_eq!(When::parse(text).unwrap_err().kind, Kind::Refused);
        }
    }
}
