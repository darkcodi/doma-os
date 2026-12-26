//! The clean root of this boot and the previous ones.
//!
//! Every boot renames the root before it to `old-roots/<time>` and starts with an empty one. Two things about a root
//! have to be known later and aren't in its files: which folders were only mounted there, so that their hidden
//! originals don't show up under **Cleared away**, and when it was really replaced.

use crate::disk::{self, Mounts};
use crate::error::{Error, Result, Say};
use crate::job::Steps;
use crate::list::topmost;
use crate::path::{HomePath, Rel};
use jiff::Timestamp;
use rustix::fd::OwnedFd;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

/// Where the helper's own things are on a root. Only root can enter it, so half-finished copies are made here too.
const OWN: &str = "doma-folder-helper";
const MARKER: &str = "root.json";
const LEDGER: &str = "old-roots.json";

/// Asks for the time. Tests have their own.
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
    /// Since the computer started, sleep included. Right even when the clock is wrong.
    fn uptime(&self) -> Duration;
    /// A different text for every boot.
    fn boot(&self) -> String;
}

/// The computer's clock.
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Timestamp {
        Timestamp::now()
    }
    fn uptime(&self) -> Duration {
        let time = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
        Duration::new(time.tv_sec.max(0) as u64, time.tv_nsec.max(0) as u32)
    }
    fn boot(&self) -> String {
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .map(|id| id.trim().to_string())
            .unwrap_or_default()
    }
}

/// `var/lib/doma-folder-helper/root.json`, on the root it is about. It moves along when the root is replaced.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Marker {
    pub version: u32,
    /// Tells roots apart, whatever they are called.
    pub id: String,
    /// The boot that used it.
    pub boot: String,
    /// By user: folders that were mounted there or came from the root before. Their files are somewhere else now.
    pub kept: BTreeMap<String, Vec<String>>,
    /// Users for whom the boot had brought over everything it could. What isn't there after that was deleted by its
    /// owner, except for what is in `missing`.
    pub ready: Vec<String>,
    /// By user: included files and folders that hadn't arrived, or not completely. An older root has the rest.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub missing: BTreeMap<String, Vec<String>>,
}

impl Marker {
    /// Reads the marker of a root. `None` for a root that no helper has worked on.
    pub fn read(root: &OwnedFd) -> Result<Option<Marker>> {
        let path = format!("var/lib/{OWN}/{MARKER}");
        let text = disk::read_whole(root, &path, 16 << 20)
            .or_say(|| "What a previous root had mounted can't be read".into())?;
        Ok(text.and_then(|text| match serde_json::from_slice(&text) {
            Ok(marker) => Some(marker),
            Err(e) => {
                tracing::error!("{path} on a previous root is damaged: {e}");
                None
            }
        }))
    }

    pub fn write(&self, root: &OwnedFd, steps: &dyn Steps) -> Result<()> {
        let say = || "What is mounted can't be noted".to_string();
        let text =
            serde_json::to_vec(self).map_err(|e| Error::failed(format!("{}: {e}.", say())))?;
        let own = own_folder(root).or_say(say)?;
        disk::write_whole(&own, MARKER, &text, steps).or_say(say)
    }

    /// The marker of the root in use. Makes one if this is a new root.
    pub fn of_this_boot(root: &OwnedFd, clock: &dyn Clock, steps: &dyn Steps) -> Result<Marker> {
        if let Some(marker) = Marker::read(root)? {
            return Ok(marker);
        }
        let marker = Marker {
            version: 1,
            id: disk::fresh_id().or_say(|| "No random number can be read".into())?,
            boot: clock.boot(),
            ..Marker::default()
        };
        marker.write(root, steps)?;
        Ok(marker)
    }

    /// Notes that files of this user at `path` are somewhere else. Returns whether that is news.
    pub fn add(&mut self, user: &str, path: &HomePath) -> bool {
        let kept = self.kept.entry(user.to_string()).or_default();
        let text = path.to_string();
        let new = !kept.contains(&text);
        if new {
            kept.push(text);
        }
        new
    }

    pub fn remove(&mut self, user: &str, path: &HomePath) {
        if let Some(kept) = self.kept.get_mut(user) {
            let text = path.to_string();
            kept.retain(|k| *k != text);
        }
    }

    /// Whether everything of an included file or folder had arrived on this root. Then no older root matters for it.
    pub fn has_all(&self, user: &str, path: &HomePath) -> bool {
        let missing = self.missing.get(user).into_iter().flatten();
        self.ready.iter().any(|u| u == user)
            && !missing
                .filter_map(|m| HomePath::parse(m).ok())
                .any(|m| m.covers(path) || path.covers(&m))
    }

    /// Folders below this one whose files are somewhere else now, as paths below it.
    pub fn kept_below(&self, user: &str, path: &HomePath) -> Vec<Rel> {
        let paths = self.kept.get(user).into_iter().flatten();
        paths
            .filter_map(|p| HomePath::parse(p).ok())
            .filter_map(|p| Some(path.below(&p)?.as_bytes().to_vec()))
            .collect()
    }

    /// What was kept for this user, without folders inside others.
    pub fn kept(&self, user: &str) -> Vec<HomePath> {
        let paths = self.kept.get(user).into_iter().flatten();
        topmost(
            &paths
                .filter_map(|p| HomePath::parse(p).ok())
                .collect::<Vec<_>>(),
        )
    }
}

/// The helper's own folder on a root. For half-finished copies that have to be on the same file system as a home.
pub fn own_folder(root: &OwnedFd) -> rustix::io::Result<OwnedFd> {
    let var = disk::own_folder(root, "var", 0o755)?;
    let lib = disk::own_folder(&var, "lib", 0o755)?;
    disk::own_folder(&lib, OWN, 0o700)
}

/// What the helper remembers about one previous root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Entry {
    /// A higher number for every root that was replaced later. The clock can't say that, because it can be set back.
    #[serde(default)]
    order: u64,
    /// When a boot replaced it.
    replaced: Timestamp,
    /// The boot that replaced it, while that one is still going on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    boot: Option<String>,
    /// The clock was behind when this was noted, so the time is too early by nobody knows how much.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    doubtful: bool,
    /// For a time that is still to come by today's clock: since when that is so. The days count from here meanwhile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<Timestamp>,
}

/// `/persistent/doma/old-roots.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Ledger {
    version: u32,
    #[serde(default)]
    roots: BTreeMap<String, Entry>,
    /// The boot in which this was written, and when that began by the clock of that moment.
    #[serde(default)]
    boot: String,
    #[serde(default)]
    booted: Option<Timestamp>,
    /// The latest time that the clock has shown, to the hour. A clock that shows an earlier one is behind.
    #[serde(default)]
    latest: Option<Timestamp>,
}

const HOUR: Duration = Duration::from_secs(60 * 60);

/// The name of a root is a little earlier than the start of the kernel's clock would suggest. That is no error.
const TOLERANCE: Duration = Duration::from_secs(600);

/// How long after the other one this time is. Nothing if it isn't after it.
fn after(time: Timestamp, other: Timestamp) -> Duration {
    Duration::try_from(time.duration_since(other)).unwrap_or_default()
}

/// One previous root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldRoot {
    /// The name of its folder.
    pub name: String,
    /// When the boot happened that replaced it. The days count from here.
    pub replaced: Timestamp,
    age: Duration,
}

impl OldRoot {
    /// Whether it has stayed for this many days.
    pub fn is_due(&self, days: u32) -> bool {
        self.age >= days_long(days)
    }

    /// When it goes for good.
    pub fn until(&self, days: u32) -> Timestamp {
        self.replaced
            .checked_add(days_long(days))
            .unwrap_or(Timestamp::MAX)
    }
}

fn days_long(days: u32) -> Duration {
    Duration::from_secs(u64::from(days) * 24 * 60 * 60)
}

/// The previous roots, the newest first. Notes when each one was replaced.
///
/// The folder's name has the time, but the clock can be wrong at that point: a computer with an empty battery starts
/// somewhere in the past until it finds the network. Taken at its word, the newest root would be years old and erased
/// at once, or an older one would be taken for the newest. Three things are certain, though: which roots are new since
/// the last look, how long the computer has been running, and that the time never goes back. So every root gets a
/// number, the time of the root that this boot replaced is corrected as long as the boot goes on, and a time that was
/// noted by a wrong clock is noted anew once the clock is right. That is a little too long at worst.
pub fn list(old_roots: &OwnedFd, doma: &OwnedFd, clock: &dyn Clock) -> Result<Vec<OldRoot>> {
    let say = || "The previous roots can't be listed".to_string();
    let mut names = Vec::new();
    for name in disk::names(old_roots).or_say(say)? {
        let is_folder = disk::look(old_roots, &name)
            .or_say(say)?
            .is_some_and(|s| s.is_folder());
        if let (true, Ok(name)) = (is_folder, name.into_string()) {
            names.push(name);
        }
    }
    let text = disk::read_whole(doma, LEDGER, 1 << 20).or_say(say)?;
    let before: Ledger = text
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default();
    let mut ledger = before.clone();
    ledger.version = 1;
    ledger.roots.retain(|name, _| names.contains(name));

    let (now, boot, uptime) = (clock.now(), clock.boot(), clock.uptime());
    let booted = now.checked_sub(uptime).unwrap_or(Timestamp::MIN);
    // When this boot began by what the clock said at the last look. If that has changed, somebody has set the clock,
    // which is nearly always the network, so it is right now.
    let began = before.booted.filter(|_| before.boot == boot);
    let was_set =
        began.is_some_and(|began| booted.duration_since(began).unsigned_abs() > TOLERANCE);
    let latest = before.latest.filter(|_| !was_set);
    let is_behind = latest.is_some_and(|latest| after(latest, now) > TOLERANCE);
    // A clock that was wrong by hours makes a day of difference at most. One that was wrong by years erases everything.
    let wrong_until = began.filter(|began| after(booted, *began) > 24 * HOUR);
    ledger.boot = boot.clone();
    ledger.booted = Some(began.filter(|_| !was_set).unwrap_or(booted));
    ledger.latest = Some(latest.filter(|l| after(now, *l) < HOUR).unwrap_or(now));

    add_new(&mut ledger, &names, booted, &boot);
    let mut roots = Vec::new();
    for (name, entry) in &mut ledger.roots {
        let age = if entry.boot.as_ref() == Some(&boot) {
            let off = entry.replaced.duration_since(booted).unsigned_abs();
            if off > TOLERANCE {
                entry.replaced = booted;
            }
            entry.doubtful = is_behind;
            uptime
        } else {
            entry.boot = None;
            if (entry.doubtful && !is_behind) || wrong_until.is_some_and(|w| entry.replaced <= w) {
                entry.replaced = booted;
                entry.doubtful = false;
            }
            entry.since = match entry.replaced > now {
                true => Some(entry.since.filter(|s| *s <= now).unwrap_or(booted)),
                false => None,
            };
            after(now, entry.since.unwrap_or(entry.replaced))
        };
        let root = OldRoot {
            name: name.clone(),
            replaced: entry.since.unwrap_or(entry.replaced),
            age,
        };
        roots.push((entry.order, root));
    }
    if ledger != before {
        let text =
            serde_json::to_vec(&ledger).map_err(|e| Error::failed(format!("{}: {e}.", say())))?;
        // With a full disk it can't be written. The next look comes to the same result, and whoever wants to make room by
        // erasing something needs this list.
        if let Err(e) = disk::write_whole(doma, LEDGER, &text, &crate::job::NoSteps)
            .or_say(|| "The times of the previous roots can't be noted".into())
        {
            tracing::warn!("{e}");
        }
    }
    roots.sort_by_key(|(order, _)| std::cmp::Reverse(*order));
    Ok(roots.into_iter().map(|(_, root)| root).collect())
}

/// Numbers the roots that weren't there at the last look.
///
/// One boot replaces one root. If several are new, the helper wasn't there for the others, because the power went out
/// too early. Nobody knows whether the clock was right by then, and at its word, a root that was in use a minute ago
/// could be years old. So all of them count from this boot, which is a little too long at worst.
fn add_new(ledger: &mut Ledger, names: &[String], booted: Timestamp, boot: &str) {
    if ledger.roots.values().any(|entry| entry.order == 0) {
        // From before there were numbers.
        let mut known: Vec<_> = ledger.roots.iter_mut().collect();
        known.sort_by(|a, b| (a.1.replaced, a.0).cmp(&(b.1.replaced, b.0)));
        for (order, (_, entry)) in (1..).zip(known) {
            entry.order = order;
        }
    }
    let highest = ledger.roots.values().map(|entry| entry.order).max();
    let mut new: Vec<_> = names
        .iter()
        .filter(|name| !ledger.roots.contains_key(*name))
        .map(|name| (time_in(name), name.clone()))
        .collect();
    new.sort();
    for (order, (time, name)) in (highest.unwrap_or(0) + 1..).zip(new) {
        ledger.roots.insert(
            name,
            Entry {
                order,
                replaced: time.unwrap_or(booted),
                boot: Some(boot.to_string()),
                doubtful: false,
                since: None,
            },
        );
    }
}

/// Reads the time in the name of a previous root. Takes seconds since 1970 and every way to write a date that puts year,
/// month, day, hour, minute and second in this order, in UTC.
fn time_in(name: &str) -> Option<Timestamp> {
    if let Ok(time) = name.parse::<Timestamp>() {
        return Some(time);
    }
    let numbers: Vec<&str> = name
        .split(|c: char| !c.is_ascii_digit())
        .filter(|n| !n.is_empty())
        .collect();
    let number = |i: usize| numbers.get(i)?.parse::<i64>().ok();
    if numbers.len() == 1 && numbers[0].len() != 14 {
        return Timestamp::from_second(number(0)?).ok();
    }
    let small = |i| i8::try_from(number(i)?).ok();
    let date =
        jiff::civil::Date::new(i16::try_from(number(0)?).ok()?, small(1)?, small(2)?).ok()?;
    let time = jiff::civil::Time::new(small(3)?, small(4)?, small(5)?, 0).ok()?;
    jiff::tz::TimeZone::UTC
        .to_timestamp(date.to_datetime(time))
        .ok()
}

/// Opens one previous root.
pub fn open(old_roots: &OwnedFd, name: &str) -> rustix::io::Result<OwnedFd> {
    if !crate::path::is_plain(name.as_bytes()) || name.contains('/') {
        return Err(rustix::io::Errno::INVAL);
    }
    // Each one is a subvolume of its own, but no mount.
    disk::open_folder(old_roots, name.as_bytes(), Mounts::Refuse)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::NoSteps;
    use std::fs;

    struct TestClock {
        now: Timestamp,
        uptime: Duration,
        boot: &'static str,
    }

    impl Clock for TestClock {
        fn now(&self) -> Timestamp {
            self.now
        }
        fn uptime(&self) -> Duration {
            self.uptime
        }
        fn boot(&self) -> String {
            self.boot.into()
        }
    }

    fn at(now: &str, boot: &'static str, uptime_hours: u64) -> TestClock {
        TestClock {
            now: now.parse().unwrap(),
            uptime: Duration::from_secs(uptime_hours * 3600),
            boot,
        }
    }

    struct Fixture {
        dir: tempfile::TempDir,
        roots: OwnedFd,
        doma: OwnedFd,
    }

    fn fixture(names: &[&str]) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        for name in ["roots", "doma"] {
            fs::create_dir(dir.path().join(name)).unwrap();
        }
        let f = Fixture {
            roots: disk::open_own(&dir.path().join("roots")).unwrap(),
            doma: disk::open_own(&dir.path().join("doma")).unwrap(),
            dir,
        };
        for name in names {
            f.replace(name);
        }
        f
    }

    impl Fixture {
        fn replace(&self, name: &str) {
            fs::create_dir(self.dir.path().join("roots").join(name)).unwrap();
        }
        fn list(&self, clock: &TestClock) -> Vec<OldRoot> {
            list(&self.roots, &self.doma, clock).unwrap()
        }
    }

    #[test]
    fn names_can_be_written_in_several_ways() {
        let expected: Timestamp = "2026-12-24T20:47:09Z".parse().unwrap();
        for name in [
            "2026-12-24T20:47:09Z",
            "2026-12-24T20-47-09Z",
            "2026-12-24T20-47-09Z-2",
            "2026-12-24_20:47:09",
            "2026-12-24 20.47.09",
            "20261224T204709Z",
            &expected.as_second().to_string(),
        ] {
            assert_eq!(time_in(name), Some(expected), "{name}");
        }
        for name in ["before", "2026-13-45_99:99:99", "", "2026-12-24"] {
            assert_eq!(time_in(name), None, "{name}");
        }
    }

    #[test]
    fn days_count_from_the_boot_that_replaced_a_root() {
        // The mistake to avoid: this root was in use for a month, and was replaced an hour ago.
        let f = fixture(&["2026-12-24T12:00:00Z"]);
        let roots = f.list(&at("2026-12-24T13:00:00Z", "b", 1));
        assert!(!roots[0].is_due(1));
        assert_eq!(roots[0].until(7).to_string(), "2026-12-31T12:00:00Z");
        assert!(roots[0].is_due(0));

        // A week later, without a restart in between and after one.
        assert!(!f.list(&at("2026-12-31T11:59:00Z", "b", 167))[0].is_due(7));
        assert!(f.list(&at("2026-12-31T12:00:00Z", "b", 168))[0].is_due(7));
        assert!(!f.list(&at("2026-12-31T11:59:00Z", "c", 0))[0].is_due(7));
        assert!(f.list(&at("2026-12-31T12:00:00Z", "c", 0))[0].is_due(7));
    }

    #[test]
    fn a_wrong_clock_at_boot_erases_nothing() {
        // The computer starts in 2015 and finds the right time a minute later.
        let f = fixture(&["2015-01-01T00:00:10Z"]);
        assert!(!f.list(&at("2015-01-01T00:01:00Z", "b", 0))[0].is_due(1));
        let root = &f.list(&at("2026-12-24T14:00:00Z", "b", 2))[0];
        assert!(!root.is_due(1));
        assert_eq!(root.replaced.to_string(), "2026-12-24T12:00:00Z");
        // The next boot remembers.
        f.replace("2026-12-25T12:00:00Z");
        let roots = f.list(&at("2026-12-25T12:01:00Z", "c", 0));
        assert_eq!(roots[1].name, "2015-01-01T00:00:10Z");
        assert!(roots[1].is_due(1) && !roots[1].is_due(2));
        // A clock in the future erases nothing that this boot has replaced.
        assert!(!f.list(&at("2099-01-01T00:00:00Z", "c", 3))[0].is_due(1));
    }

    #[test]
    fn roots_that_nobody_has_seen_going_count_from_now() {
        // The battery of the clock is empty. The first start replaces the root that was in use for a month and loses
        // power before the helper runs, and the second one replaces an empty root.
        let f = fixture(&["2020-01-01T00-00-09Z", "2020-01-01T00-00-09Z-2"]);
        for root in f.list(&at("2020-01-01T00:01:00Z", "c", 0)) {
            assert!(!root.is_due(1), "{}", root.name);
        }
        // Now the network has set the clock.
        for root in f.list(&at("2026-12-24T14:00:00Z", "c", 2)) {
            assert!(!root.is_due(1), "{}", root.name);
            assert_eq!(root.replaced.to_string(), "2026-12-24T12:00:00Z");
        }
        assert!(f.list(&at("2026-12-25T12:00:00Z", "d", 0))[0].is_due(1));
    }

    #[test]
    fn a_clock_that_is_behind_doesnt_change_the_order() {
        let f = fixture(&["2026-12-24T12-00-00Z"]);
        f.list(&at("2026-12-24T12:00:00Z", "b", 0));
        // The next start is an hour behind, so its root has the earlier name.
        f.replace("2026-12-24T11-00-00Z");
        for clock in [
            at("2026-12-24T11:00:00Z", "c", 0),
            at("2026-12-24T13:00:00Z", "c", 1),
            at("2026-12-25T13:00:00Z", "d", 0),
        ] {
            let names: Vec<_> = f.list(&clock).into_iter().map(|r| r.name).collect();
            assert_eq!(names, ["2026-12-24T11-00-00Z", "2026-12-24T12-00-00Z"]);
        }
        // A list from before there were numbers.
        let ledger = r#"{"version":1,"roots":{"2026-12-24T11-00-00Z":{"replaced":"2026-12-24T12:30:00Z"},"2026-12-24T12-00-00Z":{"replaced":"2026-12-24T12:00:00Z"}}}"#;
        fs::write(f.dir.path().join("doma/old-roots.json"), ledger).unwrap();
        let roots = f.list(&at("2026-12-25T13:00:00Z", "d", 0));
        assert_eq!(roots[0].name, "2026-12-24T11-00-00Z");
    }

    #[test]
    fn a_whole_session_with_a_wrong_clock_erases_nothing() {
        let f = fixture(&["2026-12-24T12-00-00Z"]);
        f.list(&at("2026-12-24T14:00:00Z", "a", 2));
        // An empty battery and no network, twice.
        f.replace("2020-01-01T00-00-00Z");
        f.list(&at("2020-01-01T01:00:00Z", "b", 1));
        f.replace("2020-01-01T03-00-00Z");
        for root in f.list(&at("2020-01-01T04:00:00Z", "c", 1)) {
            assert!(!root.is_due(1), "{}", root.name);
        }
        // Then the time is right from the beginning.
        f.replace("2026-12-24T20-00-00Z");
        let roots = f.list(&at("2026-12-24T20:00:00Z", "d", 0));
        assert_eq!(roots.len(), 4);
        for root in &roots {
            assert!(!root.is_due(1), "{}", root.name);
        }
        let roots = f.list(&at("2026-12-25T20:00:00Z", "e", 0));
        assert!(roots.iter().all(|r| r.is_due(1)), "{roots:?}");

        // The same if nobody has seen the right time before, and the network brings it in the middle of a session.
        let f = fixture(&["2020-01-01T00-00-00Z"]);
        f.list(&at("2020-01-01T01:00:00Z", "b", 1));
        f.replace("2020-01-01T01-00-00Z");
        f.list(&at("2020-01-01T01:00:00Z", "c", 0));
        for root in f.list(&at("2026-12-24T14:00:00Z", "c", 1)) {
            assert!(!root.is_due(1), "{}", root.name);
        }
    }

    #[test]
    fn a_session_in_the_future_keeps_nothing_for_ever() {
        let f = fixture(&["2099-01-01T00-00-00Z"]);
        f.list(&at("2099-01-01T01:00:00Z", "b", 1));
        for (now, boot, due) in [
            ("2026-12-24T12:00:00Z", "c", false),
            ("2026-12-25T11:00:00Z", "d", false),
            ("2026-12-25T12:00:00Z", "e", true),
        ] {
            let root = &f.list(&at(now, boot, 0))[0];
            assert_eq!(root.is_due(1), due, "{now}");
            assert_eq!(root.until(1).to_string(), "2026-12-25T12:00:00Z");
        }
    }

    #[test]
    fn what_hasnt_arrived_is_remembered() {
        let path = |p| HomePath::parse(p).unwrap();
        let mut marker = Marker::default();
        assert!(!marker.has_all("amber", &path("~/a")));
        marker.ready.push("amber".into());
        assert!(marker.has_all("amber", &path("~/a")) && !marker.has_all("noor", &path("~/a")));
        marker.missing.insert("amber".into(), vec!["~/a/b".into()]);
        for (p, all) in [("~/a", false), ("~/a/b/c", false), ("~/a/c", true)] {
            assert_eq!(marker.has_all("amber", &path(p)), all, "{p}");
        }
    }

    #[test]
    fn a_name_without_a_time_counts_from_when_it_was_seen() {
        let f = fixture(&["before-the-update"]);
        let root = &f.list(&at("2026-12-24T14:00:00Z", "b", 2))[0];
        assert_eq!(root.replaced.to_string(), "2026-12-24T12:00:00Z");
        assert!(!f.list(&at("2026-12-25T00:00:00Z", "c", 0))[0].is_due(1));
    }

    #[test]
    fn the_newest_comes_first_and_gone_ones_are_forgotten() {
        let f = fixture(&["2026-12-20T00:00:00Z", "2026-12-22T00:00:00Z"]);
        fs::write(f.dir.path().join("roots/a file"), "").unwrap();
        let clock = at("2026-12-22T01:00:00Z", "b", 1);
        let names: Vec<_> = f.list(&clock).into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["2026-12-22T00:00:00Z", "2026-12-20T00:00:00Z"]);
        fs::remove_dir(f.dir.path().join("roots/2026-12-20T00:00:00Z")).unwrap();
        assert_eq!(f.list(&clock).len(), 1);
        let ledger = fs::read_to_string(f.dir.path().join("doma/old-roots.json")).unwrap();
        assert!(!ledger.contains("12-20"), "{ledger}");
    }

    #[test]
    fn a_root_remembers_what_was_mounted() {
        let dir = tempfile::tempdir().unwrap();
        let root = disk::open_own(dir.path()).unwrap();
        let clock = at("2026-12-24T14:00:00Z", "b", 2);
        assert!(Marker::read(&root).unwrap().is_none());
        let mut marker = Marker::of_this_boot(&root, &clock, &NoSteps).unwrap();
        let path = |p| HomePath::parse(p).unwrap();
        assert!(marker.add("amber", &path("~/Sample/Projects")));
        assert!(marker.add("amber", &path("~/Sample")));
        assert!(!marker.add("amber", &path("~/Sample")));
        marker.write(&root, &NoSteps).unwrap();
        let again = Marker::of_this_boot(&root, &clock, &NoSteps).unwrap();
        assert_eq!(again, marker);
        assert_eq!(again.kept("amber"), [path("~/Sample")]);
        assert!(again.kept("noor").is_empty());
        for bad in ["..", "a/b", "", "."] {
            assert!(open(&root, bad).is_err());
        }
    }
}
