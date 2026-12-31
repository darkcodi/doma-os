//! The promises of docs/DESIGN.md, "Doma Update": it checks for security fixes, tests new versions of what is installed, and
//! all computers get them together, because an update is one change to the profile.
//!
//! The world outside is recorded: two versions of `nixos-26.11` from December 2026, and what people wrote about the
//! changes between them.

#![cfg(feature = "updates")]

use doma_activation_helper::flake::Machine;
use doma_activation_helper::nix::Nix;
use doma_activation_helper::places::{Places as NixPlaces, Units};
use doma_bus::types::Update;
use doma_profile::{Change, Hardware, Profile};
use doma_updates::catalog::make::{Listings, Maker, Package, read_packages};
use doma_updates::catalog::{Catalog, FILE};
use doma_updates::updates::trial::{Bench, link, link_to_apps, note, try_out};
use doma_updates::updates::world::{Commit, Entry, Latest, Pinned, Release};
use doma_updates::updates::{
    Error, Found, Inside, Internet, Lock, Now, Places, Quiet, Watch, World, builds_at, is_due,
    is_for, is_released, lock_for, look, prepare, settle,
};
use jiff::Timestamp;
use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const OLD: &str = "d33083e70a19ddc785e800fe616d5458c4651efb";
const NEW: &str = "a70507a5bf7d2cf17e49402ec3da4471a4d2867d";
const OLD_TIME: i64 = 1_797_400_000;
const NEW_TIME: i64 = 1_797_992_934;
const HASH: &str = "sha256-87L3IbZXHiTMm++tTFFuX8MmiGxnsxYRj16TOZ4z6iw=";
const DOMA_1_0: &str = "1010101010101010101010101010101010101010";
const DOMA_1_0_1: &str = "1111111111111111111111111111111111111111";
const FORK: &str = "2222222222222222222222222222222222222222";
/// Where the tags are that GitHub makes for the finished programs (`nix/programs.sh`).
const PROGRAMS: &str = "5555555555555555555555555555555555555555";

fn list(old: bool) -> Vec<Package> {
    let list = match old {
        true => &include_bytes!("data/packages-old.json")[..],
        false => &include_bytes!("data/packages-new.json")[..],
    };
    let mut packages = Vec::new();
    read_packages(list, &mut |package| packages.push(package)).unwrap();
    packages
}

fn catalog(old: bool, revision: &str, time: i64) -> Vec<u8> {
    let mut maker = Maker::new(Listings::new()).unwrap();
    list(old).into_iter().for_each(|package| maker.add(package));
    maker.finish(revision, time).unwrap().file
}

fn nixpkgs(revision: &str, time: i64) -> Value {
    json!({"lastModified": time, "narHash": HASH, "owner": "NixOS", "repo": "nixpkgs", "rev": revision, "type": "github"})
}

/// The lock file in the source of a Doma build.
fn own_lock(revision: &str, time: i64) -> Vec<u8> {
    let lock = json!({
        "nodes": {
            "disko": {
                "inputs": {"nixpkgs": ["nixpkgs"]},
                "locked": {"lastModified": 1, "narHash": HASH, "owner": "nix-community", "repo": "disko", "rev": "3".repeat(40), "type": "github"},
                "original": {"owner": "nix-community", "repo": "disko", "type": "github"},
            },
            "nixpkgs": {
                "locked": nixpkgs(revision, time),
                "original": {"owner": "NixOS", "ref": "nixos-26.11", "repo": "nixpkgs", "type": "github"},
            },
            "root": {"inputs": {"disko": "disko", "nixpkgs": "nixpkgs"}},
        },
        "root": "root", "version": 7,
    });
    lock.to_string().into_bytes()
}

fn doma(revision: &str, branch: Option<&str>, owner: &str) -> (Value, Value) {
    let mut original = json!({"owner": owner, "repo": "doma-os", "type": "github"});
    if let Some(branch) = branch {
        original["ref"] = json!(branch);
    }
    let locked = json!({"lastModified": 2, "narHash": HASH, "owner": owner, "repo": "doma-os", "rev": revision, "type": "github"});
    (original, locked)
}

/// The lock file of a profile that uses Doma 1.0 with the older package set.
fn lock() -> Vec<u8> {
    let (original, locked) = doma(DOMA_1_0, Some("1.0"), "darkcodi");
    let lock = Lock::of_build(&own_lock(OLD, OLD_TIME), original, locked).unwrap();
    lock.to_bytes()
}

fn entry(name: &str, title: &str) -> Entry {
    Entry {
        name: name.into(),
        title: title.into(),
        time: Some("2026-12-26T10:09:49Z".into()),
    }
}

struct Recorded {
    folder: tempfile::TempDir,
    newest: String,
    time: i64,
    branches: Vec<(String, String)>,
    commits: Vec<Entry>,
    /// What the newer Doma says about its finished programs.
    programs: Option<Value>,
    archives: Option<Value>,
    /// The page of its release.
    page: Option<&'static str>,
    /// These questions get no answer.
    silent: Vec<&'static str>,
    asked: Mutex<Vec<String>>,
}

impl Recorded {
    fn new() -> Recorded {
        Recorded {
            folder: tempfile::tempdir().unwrap(),
            newest: NEW.into(),
            time: NEW_TIME,
            branches: vec![
                ("HEAD".into(), DOMA_1_0.into()),
                ("refs/heads/main".into(), DOMA_1_0.into()),
                ("refs/tags/programs-main".into(), PROGRAMS.into()),
                ("refs/tags/programs-releases".into(), PROGRAMS.into()),
                ("refs/tags/programs".into(), PROGRAMS.into()),
                ("refs/tags/programs-2".into(), PROGRAMS.into()),
                ("refs/tags/v1.0".into(), DOMA_1_0.into()),
            ],
            commits: Vec::new(),
            programs: None,
            archives: None,
            page: None,
            silent: Vec::new(),
            asked: Mutex::default(),
        }
    }

    /// With a newer release, whose tag is signed.
    fn with_release() -> Recorded {
        let mut world = Recorded::new();
        for (name, commit) in [
            ("refs/tags/v1.0.1", "9".repeat(40)),
            ("refs/tags/v1.0.1^{}", DOMA_1_0_1.into()),
            ("refs/tags/nightly", "8".repeat(40)),
            ("refs/tags/v0.9", "7".repeat(40)),
        ] {
            world.branches.push((name.into(), commit));
        }
        world
    }

    fn ask(&self, what: &'static str, more: &str) -> Result<(), Error> {
        self.asked.lock().unwrap().push(format!("{what} {more}"));
        match self.silent.contains(&what) {
            true => Err(Error::Offline(format!("{what} doesn't answer."))),
            false => Ok(()),
        }
    }

    fn times(&self, what: &str) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|asked| asked.starts_with(what)).count()
    }
}

impl World for Recorded {
    fn newest(&self, channel: &str) -> Result<Release, Error> {
        self.ask("newest", channel)?;
        Ok(Release {
            revision: self.newest.clone(),
            place: "new".into(),
        })
    }

    fn earlier(&self, _: &str, revision: &str) -> Result<Option<Release>, Error> {
        self.ask("earlier", revision)?;
        Ok((revision == OLD).then(|| Release {
            revision: OLD.into(),
            place: "old".into(),
        }))
    }

    fn packages(
        &self,
        release: &Release,
        take: &mut dyn FnMut(Package),
        _: &dyn Watch,
    ) -> Result<(), Error> {
        self.ask("packages", &release.place)?;
        list(release.place == "old").into_iter().for_each(take);
        Ok(())
    }

    fn commits(&self, from: Option<&str>, to: &str, _: &dyn Watch) -> Result<Vec<Commit>, Error> {
        self.ask("commits", &format!("{from:?} {to}"))?;
        let newest = Commit {
            id: to.into(),
            time: self.time,
            is_merge: true,
            message: "Merge staging-next into release-26.11".into(),
        };
        let messages = include_str!("data/messages.txt").split("\n----\n");
        let commits = messages.map(|message| Commit {
            message: message.into(),
            ..Commit::default()
        });
        Ok(match from {
            None => vec![newest],
            // It is one of those before that.
            Some(_) if self.time < OLD_TIME => Vec::new(),
            Some(_) => commits.chain([newest]).collect(),
        })
    }

    fn file(
        &self,
        url: &str,
        commit: &str,
        path: &str,
        _: &dyn Watch,
    ) -> Result<Option<Vec<u8>>, Error> {
        self.ask("file", &format!("{url} {commit} {path}"))?;
        Ok(match path {
            "flake.lock" => Some(own_lock(OLD, OLD_TIME)),
            "docs/releases/v1.0.1.md" => self.page.map(|page| page.as_bytes().to_vec()),
            "nix/programs.json" => self.programs.as_ref().map(|it| it.to_string().into_bytes()),
            "nix/archives.json" => {
                if self.silent.contains(&"archives") {
                    return Err(Error::Offline("The connection was lost.".into()));
                }
                self.archives.as_ref().map(|it| it.to_string().into_bytes())
            }
            _ => None,
        })
    }

    fn branches(&self, url: &str, _: &dyn Watch) -> Result<Vec<(String, String)>, Error> {
        self.ask("branches", url)?;
        Ok(self.branches.clone())
    }

    fn latest(&self, url: &str, of: Latest) -> Result<Vec<Entry>, Error> {
        self.ask("latest", &format!("{url} {of:?}"))?;
        Ok(match of {
            Latest::Commits(_) => self.commits.clone(),
            Latest::Tags => vec![
                entry("programs-main", "Finished programs of the main branch"),
                entry("v1.0.1", "Doma 1.0.1"),
            ],
        })
    }

    fn pin(
        &self,
        original: &Value,
        _: Option<&Release>,
        revision: &str,
        _: &dyn Watch,
    ) -> Result<Pinned, Error> {
        self.ask("pin", revision)?;
        let folder = self.folder.path().join(revision);
        fs::create_dir_all(&folder).unwrap();
        if original["type"] == "tarball" {
            let url = "https://releases.nixos.org/nixos/26.11/nixos-26.11.3468.a70507a5bf7d/nixexprs.tar.xz";
            let locked = json!({"lastModified": 315_532_800, "narHash": HASH, "type": "tarball", "url": url});
            return Ok(Pinned { locked, folder });
        }
        if original["repo"] == "nixpkgs" {
            return Ok(Pinned {
                locked: nixpkgs(revision, self.time),
                folder,
            });
        }
        fs::write(folder.join("flake.lock"), own_lock(OLD, OLD_TIME)).unwrap();
        let (_, locked) = doma(revision, None, original["owner"].as_str().unwrap());
        Ok(Pinned { locked, folder })
    }
}

/// An owner with two computers, some apps and a running system.
struct Owner {
    folder: tempfile::TempDir,
    apps: Vec<String>,
    /// Those of this computer.
    here: Vec<String>,
    running: Inside,
}

impl Owner {
    fn new() -> Owner {
        let owner = Owner {
            folder: tempfile::tempdir().unwrap(),
            apps: [
                "blender",
                "firefox",
                "neovim",
                "google-chrome",
                "signal-desktop",
            ]
            .map(String::from)
            .into(),
            here: ["blender", "firefox", "neovim"].map(String::from).into(),
            running: Inside::of([
                "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fl6-linux-6.18.68",
                "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fl6-mesa-26.3.2",
                "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fl6-openssl-3.5.9",
                "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fl6-wpa_supplicant-2.12",
                "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fl6-grub2-2.14",
                "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fl6-zlib-1.3.1",
            ]),
        };
        let shipped = owner.places().shipped;
        fs::create_dir_all(&shipped).unwrap();
        fs::write(shipped.join(FILE), catalog(true, OLD, OLD_TIME)).unwrap();
        fs::create_dir_all(owner.profile()).unwrap();
        fs::write(owner.profile().join("doma.toml"), TOML).unwrap();
        fs::write(owner.profile().join("flake.lock"), lock()).unwrap();
        owner
    }

    fn places(&self) -> Places {
        let at = |name: &str| self.folder.path().join(name);
        Places {
            state: at("state"),
            cache: at("cache"),
            shipped: at("share"),
        }
    }

    fn profile(&self) -> PathBuf {
        self.folder.path().join("profile")
    }

    fn lock(&self) -> Option<Vec<u8>> {
        fs::read(self.profile().join("flake.lock")).ok()
    }

    fn look(&self, world: &Recorded) -> Result<Found, Error> {
        self.look_as("1.0", world, &Quiet)
    }

    fn look_as(&self, build: &str, world: &Recorded, watch: &dyn Watch) -> Result<Found, Error> {
        self.asking(build, |now| {
            let at = "2026-12-24T12:30:00Z".parse().unwrap();
            look(now, at, &self.places(), world, watch)
        })
    }

    fn asking<T>(&self, build: &str, ask: impl FnOnce(&Now) -> T) -> T {
        let lock = self.lock();
        ask(&Now {
            build,
            lock: lock.as_deref(),
            apps: &self.apps,
            here: &self.here,
            running: &self.running,
        })
    }

    /// The same, and downloads what was found, because the owner wants it.
    fn get(&self, world: &Recorded) -> Result<Found, Error> {
        self.get_as("1.0", world)
    }

    fn get_as(&self, build: &str, world: &Recorded) -> Result<Found, Error> {
        let mut found = self.look_as(build, world, &Quiet)?;
        self.asking(build, |now| {
            prepare(now, &mut found, &self.places(), world, &Quiet)
        })?;
        Ok(found)
    }
}

const TOML: &str = r#"# My own profile
schema = 1
name = "Animation studio"
build = "1.0" # the release

[software]
apps = [
  "firefox",
  "neovim",
]
"#;

fn names(list: &[Update]) -> Vec<&str> {
    list.iter().map(|update| update.name.as_str()).collect()
}

fn one<'a>(list: &'a [Update], name: &str) -> &'a Update {
    list.iter()
        .find(|update| update.name == name)
        .unwrap_or_else(|| panic!("{name} in {:?}", names(list)))
}

#[test]
fn new_versions_of_what_is_installed_with_security_fixes_first() {
    let owner = Owner::new();
    let world = Recorded::with_release();
    let rough = owner.look(&world).unwrap().list;
    // The versions themselves wait for a click, and so do all lists.
    assert_eq!(world.times("pin") + world.times("packages"), 0);
    let found = owner.get(&world).unwrap();
    let list = &found.list;
    // What people wrote says the same as what is there. A part that nobody names shows with the list.
    assert_eq!(&rough, list);
    assert_eq!(
        names(list),
        [
            "neovim",
            "google-chrome",
            "wpa_supplicant",
            "grub2",
            "doma",
            "firefox",
            "signal-desktop",
            "linux",
            "mesa"
        ]
    );
    assert_eq!(list.iter().filter(|update| update.security).count(), 4);
    let firefox = one(list, "firefox");
    assert_eq!(
        (
            firefox.title.as_str(),
            firefox.from.as_str(),
            firefox.to.as_str()
        ),
        ("Firefox", "162.0.1", "162.0.2")
    );
    let chrome = one(list, "google-chrome");
    assert_eq!(
        chrome.text.as_deref(),
        Some("Closes 16 known security holes.")
    );
    // Repaired without a new number.
    let neovim = one(list, "neovim");
    assert_eq!(neovim.from, neovim.to);
    assert_eq!(
        neovim.text.as_deref(),
        Some("Closes a known security hole.")
    );
    // Parts of the system have names for people.
    assert_eq!(one(list, "linux").title, "Kernel");
    assert_eq!(
        (
            one(list, "linux").from.as_str(),
            one(list, "linux").to.as_str()
        ),
        ("6.18.68", "6.18.70")
    );
    assert_eq!(one(list, "mesa").title, "Graphics");
    assert_eq!(
        (
            one(list, "doma").from.as_str(),
            one(list, "doma").to.as_str()
        ),
        ("1.0", "1.0.1")
    );
    // Nothing about what isn't here (docker, pretix), or stays the same (blender, openssl).
    assert!(list.iter().all(|update| !update.tested));
}

#[test]
fn looking_changes_nothing_in_the_profile() {
    let owner = Owner::new();
    let world = Recorded::with_release();
    owner.look(&world).unwrap();
    assert_eq!(owner.lock().unwrap(), lock());
    assert_eq!(
        fs::read_to_string(owner.profile().join("doma.toml")).unwrap(),
        TOML
    );
    assert_eq!(fs::read_dir(owner.profile()).unwrap().count(), 2);
    // Nobody outside hears what is installed.
    let asked = world.asked.lock().unwrap().join("\n");
    assert!(
        owner.apps.iter().all(|app| !asked.contains(app.as_str())),
        "{asked}"
    );
}

#[test]
fn what_was_tried_out_is_not_tried_out_again() {
    let owner = Owner::new();
    let world = Recorded::new();
    let mut found = owner.get(&world).unwrap();
    assert!(found.needs_test());
    found.passed("sha256-1");
    found.save(&owner.places()).unwrap();
    // Nix has cleared it away, so nobody knows whether it still works.
    assert!(owner.look(&world).unwrap().needs_test());

    let system = link(&owner.places().state);
    fs::create_dir_all(system.parent().unwrap()).unwrap();
    fs::write(&system, "").unwrap();
    found.save(&owner.places()).unwrap();
    let again = owner.look(&world).unwrap();
    assert!(!again.needs_test());
    assert!(again.proposal("1.0", owner.lock().as_deref()).is_ok());
    assert_eq!(again.list, found.list);
    // What was downloaded isn't downloaded again either.
    let before = world.times("pin");
    owner.get(&world).unwrap();
    assert_eq!(world.times("pin"), before);

    // What didn't work can work by now.
    found.failed("Blender couldn't be built.");
    found.save(&owner.places()).unwrap();
    let again = owner.look(&world).unwrap();
    assert!(again.needs_test() && again.trouble().is_none());
}

#[test]
fn only_what_has_passed_its_test_is_taken() {
    let owner = Owner::new();
    let mut found = owner.look(&Recorded::new()).unwrap();
    let lock = owner.lock();
    let propose = |found: &Found| found.proposal("1.0", lock.as_deref());
    assert!(propose(&found).is_err(), "nothing was downloaded yet");
    found = owner.get(&Recorded::new()).unwrap();
    assert!(found.needs_test());
    let error = propose(&found).unwrap_err().to_string();
    assert!(error.contains("haven't been tested"), "{error}");

    found.failed("Blender couldn't be built.");
    assert!(found.needs_test(), "the owner can try again");
    let error = propose(&found).unwrap_err().to_string();
    assert_eq!(
        error,
        "The new versions don't work together yet. Blender couldn't be built."
    );
    let shown = found.shown("1.0", lock.as_deref());
    assert_eq!(shown.trouble.as_deref(), Some("Blender couldn't be built."));

    found.passed("sha256-1");
    assert!(!found.needs_test());
    let shown = found.shown("1.0", lock.as_deref());
    assert_eq!(shown.checked.as_deref(), Some("2026-12-24T12:30:00Z"));
    assert_eq!(shown.trouble, None);
    for update in &shown.list {
        let elsewhere = ["google-chrome", "signal-desktop"].contains(&update.name.as_str());
        assert_eq!(
            (update.tested, update.elsewhere),
            (!elsewhere, elsewhere),
            "{}",
            update.name
        );
    }
    assert!(propose(&found).is_ok());
}

/// The owner may be on the internet through a phone (docs/DECISIONS.md).
#[test]
fn a_check_asks_only_for_what_it_does_not_know() {
    let owner = Owner::new();
    let mut world = Recorded::new();
    owner.look(&world).unwrap();
    assert_eq!(world.times("commits Some"), 1);
    owner.look(&world).unwrap();
    assert_eq!(world.times("commits"), 2, "it was read already");
    // The next version comes after the one that is known, so only what is between them is read.
    let next = "4".repeat(40);
    world.newest.clone_from(&next);
    world.time += 1;
    owner.look(&world).unwrap();
    let asked = world.asked.lock().unwrap().join("\n");
    assert!(
        asked.contains(&format!("commits Some({NEW:?}) {next}")),
        "{asked}"
    );
    assert_eq!(world.times("pin") + world.times("packages"), 0);
}

#[test]
fn versions_that_lie_far_apart_are_one_line() {
    let owner = Owner::new();
    let old = OLD_TIME - 60 * 24 * 60 * 60;
    let (original, locked) = doma(DOMA_1_0, Some("1.0"), "darkcodi");
    let lock = Lock::of_build(&own_lock(OLD, old), original, locked).unwrap();
    fs::write(owner.profile().join("flake.lock"), lock.to_bytes()).unwrap();
    let world = Recorded::new();
    let found = owner.look(&world).unwrap();
    assert_eq!(names(&found.list), ["nixpkgs"]);
    let all = &found.list[0];
    assert_eq!(
        (all.title.as_str(), all.from.as_str(), all.to.as_str()),
        ("Apps and the system", "17 October", "23 December")
    );
    let asked = world.asked.lock().unwrap().join("\n");
    assert!(!asked.contains("commits Some"), "{asked}");
    // Whoever wants them gets to know which ones they are.
    let found = owner.get(&Recorded::new()).unwrap();
    assert!(names(&found.list).starts_with(&["neovim", "google-chrome"]));
}

#[test]
fn the_size_of_the_download_is_said_before() {
    let owner = Owner::new();
    let there = owner.folder.path().join("there");
    fs::write(&there, "").unwrap();
    let listed = |size: Value| {
        let platform = format!("{}-linux", std::env::consts::ARCH);
        json!({platform: {
            "/nix/store/1-explorer": {"narHash": HASH, "narSize": 9, "fileSize": 100_000_000},
            "/nix/store/2-settings": {"narHash": HASH, "narSize": 9, "fileSize": size},
            there.to_str().unwrap(): {"narHash": HASH, "narSize": 9, "fileSize": 7_000_000},
        }})
    };
    let mut world = Recorded::with_release();
    let shown = |world: &Recorded| {
        let found = owner.look(world).unwrap();
        found.shown("1.0", owner.lock().as_deref())
    };
    // Only Doma is newer.
    world.newest = OLD.into();
    world.programs = Some(listed(json!(30_000_000)));
    let updates = shown(&world);
    assert_eq!(updates.download, Some(130_000_000));
    assert_eq!(one(&updates.list, "doma").download, Some(130_000_000));
    // Nobody knows how much the new apps are.
    world.newest = NEW.into();
    let updates = shown(&world);
    assert_eq!(updates.download, None);
    assert_eq!(one(&updates.list, "doma").download, Some(130_000_000));
    // Nobody guesses.
    for unknown in [Some(listed(Value::Null)), Some(json!({})), None] {
        world.programs = unknown;
        assert_eq!(one(&shown(&world).list, "doma").download, None);
    }
}

#[test]
fn a_patch_counts_only_changed_archives_at_the_chosen_commit() {
    let owner = Owner::new();
    let mut world = Recorded::with_release();
    world.newest = OLD.into();
    let platform = format!("{}-linux", std::env::consts::ARCH);
    let base = owner.folder.path().join("base");
    world.programs = Some(json!({&platform: {base.to_str().unwrap(): {
        "narHash": HASH, "narSize": 90_000_000, "fileSize": 30_000_000
    }}}));
    let entry = |name: &str, hash: &str, size: u64| {
        json!({
            "bucket": "programs-2", "archive": format!("{name}-{hash}.tar.zst"), "sha256": hash,
            "fileSize": size, "binarySha256": "a".repeat(64), "unpackedSize": 82_366_240,
        })
    };
    let mut archives = json!({
        "format": 1, "version": "1.0.1", "system": platform, "base": DOMA_1_0, "baseNarHash": HASH,
        "programs": {
            "doma-calculator": entry("doma-calculator", &"b".repeat(64), 19_889_337),
            "doma-mail": entry("doma-mail", &"c".repeat(64), 26_000_000),
        }
    });
    world.archives = Some(archives.clone());
    let shown = |world: &Recorded| {
        let found = owner.look(world).unwrap();
        found.shown("1.0", owner.lock().as_deref()).download
    };
    assert_eq!(shown(&world), Some(75_889_337));
    assert!(world.asked.lock().unwrap().contains(&format!(
        "file https://github.com/darkcodi/doma-os {DOMA_1_0_1} nix/archives.json"
    )));
    assert_eq!(world.times("pin"), 0);
    // A previous patch already supplied Mail. Only Calculator changed.
    archives["version"] = json!("1.0.0");
    archives["programs"]["doma-calculator"] = entry("doma-calculator", &"d".repeat(64), 19_000_000);
    fs::write(
        owner.places().shipped.join("archives.json"),
        archives.to_string(),
    )
    .unwrap();
    fs::write(&base, "").unwrap();
    assert_eq!(shown(&world), Some(19_889_337));

    let mut found = owner.get(&world).unwrap();
    found.passed("sha256-1");
    let proposal = found.proposal("1.0", owner.lock().as_deref()).unwrap();
    proposal.write(&owner.profile(), &[]).unwrap();
    assert_eq!(
        Profile::load(&owner.profile(), None)
            .unwrap()
            .setup(None)
            .unwrap()
            .build,
        "1.0.1"
    );
    assert_eq!(
        Lock::parse(&owner.lock().unwrap())
            .unwrap()
            .build()
            .unwrap()
            .revision(),
        Some(DOMA_1_0_1)
    );
}

#[test]
fn an_unreadable_patch_does_not_advertise_the_base_size_as_the_total() {
    let owner = Owner::new();
    let mut world = Recorded::with_release();
    world.newest = OLD.into();
    let platform = format!("{}-linux", std::env::consts::ARCH);
    world.programs = Some(json!({&platform: {"/nix/store/missing": {"fileSize": 20}}}));
    let size = |world: &Recorded| {
        let found = owner.look(world).unwrap();
        found.shown("1.0", owner.lock().as_deref()).download
    };
    assert_eq!(size(&world), Some(20), "a source without archives");
    world.silent.push("archives");
    assert_eq!(size(&world), None);
    world.silent.clear();
    for bad in [
        Value::Null,
        json!({}),
        json!({"format": 1, "system": platform, "version": "1.0.1",
        "programs": {"doma-calculator": {"fileSize": u64::MAX}}}),
    ] {
        world.archives = Some(bad);
        assert_eq!(size(&world), None);
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(dead_code)]
#[path = "../../../services/build-server/src/folder/recipe.rs"]
mod recipe;

#[cfg(target_arch = "x86_64")]
mod cargo_downloads {
    use super::*;

    fn archive(name: &str, number: usize, bytes: u64) -> Value {
        let sha = format!("{number:064x}");
        json!({
            "bucket": "programs-12", "archive": format!("{name}-{sha}.tar.zst"), "sha256": sha,
            "fileSize": bytes, "binarySha256": "a".repeat(64), "unpackedSize": 82_366_240,
        })
    }

    fn manifest() -> Value {
        let mut pin = json!({
            "format": 2, "version": "1.0.1", "system": "x86_64-linux", "source": FORK,
            "programs": {"doma-boot-menu.efi": archive("doma-boot-menu.efi", 0, 250_000)}
        });
        for (i, &name) in recipe::PROGRAMS.iter().enumerate() {
            pin["programs"][name] = archive(name, i + 1, 10_000_000);
        }
        pin
    }

    #[test]
    fn the_complete_list_at_the_tag_needs_no_base_and_reuses_unchanged_programs() {
        let owner = Owner::new();
        let mut world = Recorded::with_release();
        world.newest = OLD.into();
        let mut pin = manifest();
        world.archives = Some(pin.clone());
        let shown = |world: &Recorded| {
            owner
                .look(world)
                .unwrap()
                .shown("1.0", owner.lock().as_deref())
        };
        assert_eq!(
            shown(&world).download,
            Some(recipe::PROGRAMS.len() as u64 * 10_000_000 + 250_000)
        );
        assert!(world.asked.lock().unwrap().contains(&format!(
            "file https://github.com/darkcodi/doma-os {DOMA_1_0_1} nix/archives.json"
        )));
        assert_eq!(world.times("pin"), 0);

        // An old list left in the tree contributes nothing. This computer can
        // skip releases, including one which added and one which retired an app.
        world.programs = Some(json!({"x86_64-linux": {"/missing": {"fileSize": 100}}}));
        let shipped = owner.places().shipped.join("archives.json");
        pin["version"] = json!("0.9.1");
        pin["programs"]["doma-updates"] = archive("doma-updates", 900, 1);
        pin["programs"]["doma-retired"] = archive("doma-retired", 901, 2);
        pin["programs"].as_object_mut().unwrap().remove("doma-mail");
        fs::write(&shipped, pin.to_string()).unwrap();
        assert_eq!(shown(&world).download, Some(20_000_000));
        assert!(
            !world
                .asked
                .lock()
                .unwrap()
                .iter()
                .any(|path| path.ends_with("nix/programs.json"))
        );

        fs::write(&shipped, manifest().to_string()).unwrap();
        let none = shown(&world);
        assert_eq!((none.download, none.at_least), (None, None));
        let mut found = owner.get(&world).unwrap();
        found.passed("sha256-1");
        let update = found.proposal("1.0", owner.lock().as_deref()).unwrap();
        assert_eq!(
            Lock::parse(&update.lock)
                .unwrap()
                .build()
                .unwrap()
                .revision(),
            Some(DOMA_1_0_1)
        );
    }

    #[test]
    fn an_incomplete_or_mismatched_list_never_claims_a_total() {
        let owner = Owner::new();
        let mut world = Recorded::with_release();
        world.newest = OLD.into();
        world.programs = Some(json!({"x86_64-linux": {"/missing": {"fileSize": 100}}}));
        for (field, wrong) in [
            ("/source", json!("main")),
            ("/system", json!("aarch64-linux")),
            ("/version", json!("1.0.0")),
            ("/programs/doma/bucket", json!("programs-1")),
            ("/programs/doma/fileSize", json!(u64::MAX)),
            ("/programs/doma/sha256", json!("abc")),
            (
                "/programs",
                json!({"doma-mail": archive("doma-mail", 9, 20)}),
            ),
        ] {
            let mut pin = manifest();
            *pin.pointer_mut(field).unwrap() = wrong;
            world.archives = Some(pin);
            let shown = owner
                .look(&world)
                .unwrap()
                .shown("1.0", owner.lock().as_deref());
            assert_eq!(one(&shown.list, "doma").download, None, "{field}");
        }
        // A newer version can have more programs, whatever they are called. But each of them is a file beside the others.
        let mut size = |name: &str| {
            let mut pin = manifest();
            pin["programs"][name] = archive(name, 1000, 7);
            world.archives = Some(pin);
            let found = owner.look(&world).unwrap();
            found.shown("1.0", owner.lock().as_deref()).download
        };
        let all = recipe::PROGRAMS.len() as u64 * 10_000_000 + 250_000;
        for name in ["doma-next", "npm-credential-doma", "libdoma_next.so"] {
            assert_eq!(size(name), Some(all + 7), "{name}");
        }
        for name in [
            "",
            ".",
            "..",
            ".doma",
            "-doma",
            "../doma",
            "doma/next",
            "/doma",
            "doma next",
            "doma\n",
            "doma\0",
            "Doma",
            "d\u{f6}ma",
        ] {
            assert_eq!(size(name), None, "{name:?}");
        }
    }
}

#[test]
fn the_last_official_cache_release_needs_no_archive_lookup() {
    let owner = Owner::new();
    let mut world = Recorded::new();
    world.newest = OLD.into();
    world
        .branches
        .retain(|(name, _)| !name.starts_with("refs/tags/v"));
    world
        .branches
        .push(("refs/tags/v0.2.6".into(), FORK.into()));
    world.silent.push("archives");
    let platform = format!("{}-linux", std::env::consts::ARCH);
    world.programs = Some(json!({platform: {"/missing": {"fileSize": 45}}}));
    let found = owner.look_as("0.2.5", &world, &Quiet).unwrap();
    assert_eq!(
        found.shown("0.2.5", owner.lock().as_deref()).download,
        Some(45)
    );
    assert!(
        !world
            .asked
            .lock()
            .unwrap()
            .iter()
            .any(|path| path.ends_with("nix/archives.json"))
    );
}

#[test]
fn what_is_here_already_is_not_counted_again() {
    let owner = Owner::new();
    let (first, second) = (owner.folder.path().join("1"), owner.folder.path().join("2"));
    let platform = format!("{}-linux", std::env::consts::ARCH);
    let mut world = Recorded::with_release();
    world.programs = Some(json!({platform: {
        first.to_str().unwrap(): {"fileSize": 30_000_000},
        second.to_str().unwrap(): {"fileSize": 100_000_000},
    }}));
    world.newest = OLD.into();
    let shown = |found: &Found| found.shown("1.0", owner.lock().as_deref());
    let found = owner.look(&world).unwrap();
    assert_eq!(
        (shown(&found).download, shown(&found).kept),
        (Some(130_000_000), None)
    );
    // A download that was stopped has brought one of them.
    fs::write(&first, "").unwrap();
    let after = shown(&found);
    assert_eq!(
        (after.download, after.kept),
        (Some(100_000_000), Some(30_000_000))
    );
    assert_eq!(one(&after.list, "doma").download, Some(100_000_000));
    // Together with other apps, it is only known that it is more than this: the programs, the source and nixpkgs.
    world.newest = NEW.into();
    let after = shown(&owner.look(&world).unwrap());
    assert_eq!((after.download, after.at_least), (None, Some(168_000_000)));
    fs::write(&second, "").unwrap();
    let after = shown(&owner.get(&world).unwrap());
    assert_eq!(
        (after.download, after.at_least),
        (None, None),
        "all of that is here"
    );
}

#[test]
fn a_new_kernel_is_said_to_need_a_restart() {
    let owner = Owner::new();
    let mut world = Recorded::with_release();
    let restart = |world: &Recorded| {
        let found = owner.look(world).unwrap();
        found.shown("1.0", owner.lock().as_deref()).restart
    };
    assert_eq!(
        restart(&world).as_deref(),
        Some("It needs a restart, because the kernel is new.")
    );
    // Only Doma is newer. It may need one, and nobody can tell.
    world.newest = OLD.into();
    assert_eq!(restart(&world), None);
}

#[test]
fn the_page_of_a_release_says_what_is_new() {
    let owner = Owner::new();
    let mut world = Recorded::with_release();
    world.newest = OLD.into();
    let news = |world: &Recorded| {
        let found = owner.look(world).unwrap();
        found.shown("1.0", owner.lock().as_deref()).news.unwrap()
    };
    let nothing = news(&world);
    assert_eq!(
        (nothing.version.as_deref(), nothing.lines.len()),
        (Some("1.0.1"), 0)
    );
    world.page =
        Some("Hello.\n\n## In short\n\n- Bigger icons.\n- Two screens.\n\n## What's new\n");
    let said = news(&world);
    assert_eq!(said.lines, ["Bigger icons.", "Two screens."]);
    assert_eq!(said.more, Some(0));
    let page = "https://github.com/darkcodi/doma-os/releases/tag/v1.0.1";
    assert_eq!(said.page.as_deref(), Some(page));
    assert!(world.asked.lock().unwrap().join("\n").contains(&format!(
        "file https://github.com/darkcodi/doma-os {DOMA_1_0_1} docs/releases/v1.0.1.md"
    )));

    // Once it is the present one, it can still be read.
    let mut found = owner.get(&world).unwrap();
    found.passed("sha256-1");
    let proposal = found.proposal("1.0", owner.lock().as_deref()).unwrap();
    proposal.write(&owner.profile(), &[]).unwrap();
    found.save(&owner.places()).unwrap();
    let shown = found.shown("1.0.1", owner.lock().as_deref());
    assert_eq!((shown.list.len(), shown.news.as_ref()), (0, Some(&said)));
    let again = owner.look_as("1.0.1", &world, &Quiet).unwrap();
    assert!(!again.is_offer());
    let shown = again.shown("1.0.1", owner.lock().as_deref());
    assert_eq!(shown.news, Some(said));
}

#[test]
fn nobody_hears_of_the_same_thing_twice() {
    let owner = Owner::new();
    let mut world = Recorded::new();
    world.newest = OLD.into();
    let nothing = owner.look(&world).unwrap();
    assert!(!nothing.is_worth_telling(None));
    world.newest = NEW.into();
    let fixes = owner.look(&world).unwrap();
    assert!(fixes.is_worth_telling(None) && fixes.is_worth_telling(Some(&nothing)));
    let later = owner.look(&world).unwrap();
    assert!(!later.is_worth_telling(Some(&fixes)), "it is the same");
    let release = owner.look(&Recorded::with_release()).unwrap();
    assert!(release.is_worth_telling(Some(&later)), "another Doma");
}

#[test]
fn taking_an_update_is_an_ordinary_change() {
    let owner = Owner::new();
    let mut found = owner.get(&Recorded::with_release()).unwrap();
    found.passed("sha256-1");
    found.save(&owner.places()).unwrap();
    // The service can have been restarted in the meantime.
    let found = Found::load(&owner.places()).unwrap();

    let before = owner.lock().unwrap();
    let proposal = found.proposal("1.0", Some(&before)).unwrap();
    assert!(
        matches!(&proposal.build, Some(Change::Set { key, value, .. }) if key == "build" && value == "1.0.1")
    );
    assert_eq!(
        proposal.write(&owner.profile(), &[]).unwrap(),
        ["flake.lock", "doma.toml"]
    );
    // One word of the text, and the comment stays.
    let toml = fs::read_to_string(owner.profile().join("doma.toml")).unwrap();
    assert_eq!(toml, TOML.replace("\"1.0\"", "\"1.0.1\""));
    assert!(Profile::load(&owner.profile(), None).is_ok());
    let place = owner.profile().join("flake.lock");
    assert_eq!(
        fs::metadata(&place).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(
        fs::read_dir(owner.profile()).unwrap().count(),
        2,
        "nothing left over"
    );

    let after = owner.lock().unwrap();
    let new = Lock::parse(&after).unwrap();
    assert_eq!(new.packages().unwrap().revision(), Some(NEW));
    let build = new.build().unwrap();
    assert_eq!(
        (build.revision(), &build.original["ref"]),
        (Some(DOMA_1_0_1), &json!("1.0.1"))
    );
    // Now there is nothing left to do, and nothing to take twice.
    let shown = found.shown("1.0.1", Some(&after));
    assert!(shown.list.is_empty() && shown.checked.is_some());
    assert!(found.proposal("1.0.1", Some(&after)).is_err());
}

#[test]
fn an_update_of_packages_alone_is_two_lines() {
    let owner = Owner::new();
    let mut found = owner.get(&Recorded::new()).unwrap();
    found.passed("sha256-1");
    let before = owner.lock().unwrap();
    let proposal = found.proposal("1.0", Some(&before)).unwrap();
    assert_eq!(proposal.build, None);
    let lines = |text: &[u8]| -> Vec<String> {
        String::from_utf8_lossy(text)
            .lines()
            .map(String::from)
            .collect()
    };
    let (before, after) = (lines(&before), lines(&proposal.lock));
    assert_eq!(before.len(), after.len());
    assert_eq!(
        before.iter().zip(&after).filter(|(a, b)| a != b).count(),
        2,
        "the commit and its time"
    );
}

#[test]
fn what_was_found_says_nothing_about_another_profile() {
    let owner = Owner::new();
    let mut found = owner.get(&Recorded::new()).unwrap();
    found.passed("sha256-1");
    // Get changes has brought other versions in the meantime.
    let (original, locked) = doma(FORK, Some("1.0"), "darkcodi");
    let other = Lock::of_build(&own_lock(OLD, OLD_TIME), original, locked)
        .unwrap()
        .to_bytes();
    assert!(matches!(
        found.proposal("1.0", Some(&other)),
        Err(Error::Changed)
    ));
    assert!(matches!(found.proposal("1.0", None), Err(Error::Changed)));
    assert!(matches!(
        found.proposal("1.1", owner.lock().as_deref()),
        Err(Error::Changed)
    ));
    let shown = found.shown("1.0", Some(&other));
    assert_eq!((shown.checked, shown.list.len()), (None, 0));
}

#[test]
fn nothing_new_is_an_answer() {
    let owner = Owner::new();
    let mut world = Recorded::new();
    world.newest = OLD.into();
    let found = owner.look(&world).unwrap();
    assert!(found.list.is_empty() && !found.needs_test());
    let shown = found.shown("1.0", owner.lock().as_deref());
    assert!(shown.checked.is_some());
    assert_eq!(
        world.times("pin") + world.times("packages") + world.times("commits"),
        0
    );
    let error = found.proposal("1.0", owner.lock().as_deref()).unwrap_err();
    assert_eq!(error.to_string(), "Everything is up to date.");
}

#[test]
fn nobody_gets_older_versions_as_an_update() {
    let owner = Owner::new();
    let mut world = Recorded::new();
    world.newest = "4".repeat(40);
    world.time = OLD_TIME - 1;
    assert!(owner.look(&world).unwrap().list.is_empty());
    // A new Doma keeps the newer packages of its predecessor's owner, too: the channel is asked for both.
    let mut world = Recorded::with_release();
    world.newest = OLD.into();
    let found = owner.look(&world).unwrap();
    assert_eq!(names(&found.list), ["doma"]);
    // Somebody wants it, and it turns out to be older after all.
    let mut world = Recorded::new();
    world.newest = "4".repeat(40);
    world.time = OLD_TIME;
    world.silent = vec!["commits"];
    let error = owner.get(&world).unwrap_err().to_string();
    assert_eq!(error, "Everything is up to date.");
}

#[test]
fn an_archive_of_the_channel_is_newer_whenever_it_is_another_one() {
    let archive = |name: &str| {
        // Nix gives all of them the same time.
        json!({"lastModified": 315_532_800, "narHash": HASH, "type": "tarball",
            "url": format!("https://releases.nixos.org/nixos/26.11/{name}/nixexprs.tar.xz")})
    };
    let mut own: Value = serde_json::from_slice(&own_lock(OLD, OLD_TIME)).unwrap();
    own["nodes"]["nixpkgs"] = json!({
        "locked": archive("nixos-26.11.2936.d33083e70a19"),
        "original": {"type": "tarball", "url": "https://channels.nixos.org/nixos-26.11/nixexprs.tar.xz"},
    });
    let (original, locked) = doma(DOMA_1_0, Some("1.0"), "darkcodi");
    let lock = Lock::of_build(own.to_string().as_bytes(), original, locked).unwrap();
    let owner = Owner::new();
    fs::write(owner.profile().join("flake.lock"), lock.to_bytes()).unwrap();
    let world = Recorded::new();
    let found = owner.look(&world).unwrap();
    assert_eq!(names(&found.list), ["nixpkgs"]);
    let found = owner.get(&world).unwrap();
    assert_eq!(one(&found.list, "firefox").to, "162.0.2");
    assert!(
        one(&found.list, "neovim").security,
        "the messages were found, too"
    );
    let mut world = Recorded::new();
    world.newest = OLD.into();
    assert!(owner.look(&world).unwrap().list.is_empty());
}

#[test]
fn without_a_network_the_last_answer_stays() {
    let owner = Owner::new();
    owner.look(&Recorded::new()).unwrap();
    let before = Found::load(&owner.places()).unwrap();
    let mut world = Recorded::new();
    world.silent = vec!["newest", "branches"];
    assert!(matches!(owner.look(&world), Err(Error::Offline(_))));
    assert_eq!(Found::load(&owner.places()).unwrap(), before);
    fs::write(owner.places().state.join("updates.json"), "{").unwrap();
    assert_eq!(Found::load(&owner.places()), None);
}

#[test]
fn fixes_arrive_although_part_of_the_world_is_silent() {
    let owner = Owner::new();
    let mut world = Recorded::with_release();
    // Doma's own repository, and the messages.
    world.silent = vec!["branches", "commits"];
    let found = owner.look(&world).unwrap();
    assert_eq!(names(&found.list), ["nixpkgs"], "nobody knows what it is");
    let found = owner.get(&world).unwrap();
    assert_eq!(
        names(&found.list),
        [
            "firefox",
            "google-chrome",
            "signal-desktop",
            "linux",
            "mesa"
        ]
    );
    assert!(found.needs_test());
}

#[test]
fn the_earlier_versions_are_known_or_seen() {
    // The build is newer than the profile's lock, so nothing here knows the versions before.
    let owner = Owner::new();
    let shipped = owner.places().shipped.join(FILE);
    let other = catalog(false, &"5".repeat(40), NEW_TIME);
    fs::write(&shipped, &other).unwrap();
    let world = Recorded::new();
    // The running system says what it has. Nobody downloads a second list for that. The next version can be there already.
    let owner = Owner {
        running: Inside::of([
            "mesa-26.3.2",
            "mesa-26.3.2-drivers",
            "mesa-26.3.3-drivers",
            // Nobody wrote about it: it is the same one, by another name.
            "openssl-3.5.9-1",
        ]),
        ..owner
    };
    let found = owner.look(&world).unwrap();
    let mesa = one(&found.list, "mesa");
    assert_eq!((&*mesa.from, &*mesa.to), ("26.3.2", "26.3.3"));
    let rough = found.list;
    let found = owner.get(&world).unwrap();
    assert_eq!(found.list, rough);
    assert!(!names(&found.list).contains(&"openssl"));
    assert_eq!((world.times("earlier"), world.times("packages")), (0, 1));
}

#[test]
fn lists_are_read_once_and_become_the_catalog() {
    let owner = Owner::new();
    let world = Recorded::new();
    let mut found = owner.get(&world).unwrap();
    owner.get(&world).unwrap();
    assert_eq!(world.times("packages"), 1);
    let newest = || Catalog::newest(&owner.places().shipped, &owner.places().cache).unwrap();
    assert_eq!(
        newest().revision(),
        OLD,
        "Software shows what the owner has"
    );

    found.passed("sha256-1");
    let proposal = found.proposal("1.0", owner.lock().as_deref()).unwrap();
    proposal.write(&owner.profile(), &[]).unwrap();
    settle(&proposal.lock, &owner.places()).unwrap();
    assert_eq!(newest().revision(), NEW);
    assert_eq!(newest().title("kdePackages.kate"), "Kate");
    assert_eq!(fs::read_dir(owner.places().cache).unwrap().count(), 1);
    settle(&proposal.lock, &owner.places()).unwrap();
    assert_eq!(newest().revision(), NEW);
}

#[test]
fn a_fork_moves_with_its_branch() {
    let owner = Owner::new();
    let (original, locked) = doma(DOMA_1_0, Some("next"), "ada");
    let lock = Lock::of_build(&own_lock(OLD, OLD_TIME), original.clone(), locked).unwrap();
    fs::write(owner.profile().join("flake.lock"), lock.to_bytes()).unwrap();
    let mut world = Recorded::with_release();
    world.newest = OLD.into();
    world.branches.push(("refs/heads/next".into(), FORK.into()));
    for build in [
        "github:ada/doma-os/next",
        "https://github.com/ada/doma-os#next",
    ] {
        let mut found = owner.get_as(build, &world).unwrap();
        let update = one(&found.list, "doma");
        assert_eq!(
            (update.from.as_str(), update.to.as_str()),
            ("1010101", "2222222")
        );
        found.passed("sha256-1");
        let proposal = found.proposal(build, owner.lock().as_deref()).unwrap();
        assert_eq!(proposal.build, None, "the address stays");
        let new = Lock::parse(&proposal.lock).unwrap().build().unwrap();
        assert_eq!((new.revision(), &new.original), (Some(FORK), &original));
    }
    // Its host may tell what is new.
    let text = |world: &Recorded| {
        let build = "https://github.com/ada/doma-os#next";
        let found = owner.look_as(build, world, &Quiet).unwrap();
        one(&found.list, "doma").text.clone()
    };
    assert_eq!(text(&world), None);
    let later = entry(&"6".repeat(40), "Added in this moment");
    let newest = entry(FORK, "Refuse import cycles");
    let between = entry(&"5".repeat(40), "Bigger icons");
    world.commits = vec![later, newest, between.clone(), between];
    assert_eq!(
        text(&world).as_deref(),
        Some("“Refuse import cycles” and more."),
        "too long ago to be listed"
    );
    world.commits.push(entry(DOMA_1_0, "Doma 1.0"));
    assert_eq!(
        text(&world).as_deref(),
        Some("“Refuse import cycles” and 2 more.")
    );
    let news = |world: &Recorded| {
        let build = "https://github.com/ada/doma-os#next";
        let found = owner.look_as(build, world, &Quiet).unwrap();
        found.shown(build, owner.lock().as_deref()).news.unwrap()
    };
    let some = news(&world);
    assert_eq!(
        some.lines,
        ["Refuse import cycles", "Bigger icons", "Bigger icons"]
    );
    assert_eq!((some.version, some.more), (None, Some(0)));
    let page = format!("https://github.com/ada/doma-os/compare/{DOMA_1_0}...{FORK}");
    assert_eq!(some.page, Some(page));
    let last = world.commits.pop().unwrap();
    world
        .commits
        .extend(vec![entry(&"4".repeat(40), "One more"); 14]);
    world.commits.push(last);
    let many = news(&world);
    assert_eq!((many.lines.len(), many.more), (5, Some(12)));
    let said = "“Refuse import cycles” and 16 more.";
    assert_eq!(
        text(&world).as_deref(),
        Some(said),
        "as an earlier Doma says it"
    );
    let asked = world.asked.lock().unwrap().join("\n");
    assert!(
        asked.contains("latest https://github.com/ada/doma-os Commits(\"next\")"),
        "{asked}"
    );
    world.silent = vec!["latest"];
    assert_eq!(text(&world), None, "it is offered all the same");
    // A commit is one commit.
    let found = owner
        .look_as(&format!("github:ada/doma-os/{DOMA_1_0}"), &world, &Quiet)
        .unwrap();
    assert!(found.list.is_empty());
    let error = owner.look_as("my own", &world, &Quiet);
    assert!(error.is_ok(), "the packages can still be looked after");
}

#[test]
fn a_release_of_a_fork_is_followed_by_its_next_release() {
    let owner = Owner::new();
    let (original, locked) = doma(DOMA_1_0, Some("v1.0"), "ada");
    let lock = Lock::of_build(&own_lock(OLD, OLD_TIME), original, locked).unwrap();
    fs::write(owner.profile().join("flake.lock"), lock.to_bytes()).unwrap();
    let build = "https://github.com/ada/doma-os#v1.0";
    let toml = TOML.replace("\"1.0\"", &format!("{build:?}"));
    fs::write(owner.profile().join("doma.toml"), &toml).unwrap();
    let mut world = Recorded::with_release();
    world.newest = OLD.into();
    // Whoever has a finished version doesn't get one for testers.
    let testers = ("refs/tags/v2.0-rc1".into(), "6".repeat(40));
    world.branches.push(testers);

    let mut found = owner.get_as(build, &world).unwrap();
    let update = one(&found.list, "doma");
    assert_eq!((update.from.as_str(), update.to.as_str()), ("1.0", "1.0.1"));
    found.passed("sha256-1");
    let proposal = found.proposal(build, owner.lock().as_deref()).unwrap();
    proposal.write(&owner.profile(), &[]).unwrap();
    let written = fs::read_to_string(owner.profile().join("doma.toml")).unwrap();
    assert_eq!(written, toml.replace("#v1.0", "#v1.0.1"));
    let new = Lock::parse(&proposal.lock).unwrap().build().unwrap();
    assert_eq!(new.revision(), Some(DOMA_1_0_1));
    assert_eq!(new.original, doma("", Some("v1.0.1"), "ada").0);
    let next = "https://github.com/ada/doma-os#v1.0.1";
    let found = owner.look_as(next, &world, &Quiet).unwrap();
    assert!(found.list.is_empty());
}

/// Its branches move like those of a fork, and are no more official than they are.
#[test]
fn only_a_release_of_the_official_repository_is_official() {
    let owner = Owner::new();
    let (original, locked) = doma(DOMA_1_0, Some("main"), "darkcodi");
    let lock = Lock::of_build(&own_lock(OLD, OLD_TIME), original, locked).unwrap();
    fs::write(owner.profile().join("flake.lock"), lock.to_bytes()).unwrap();
    let mut world = Recorded::with_release();
    world.newest = OLD.into();
    world.branches[1].1 = FORK.into();
    let branch = "https://github.com/darkcodi/doma-os#main";
    let mut found = owner.get_as(branch, &world).unwrap();
    assert_eq!(one(&found.list, "doma").to, "2222222");
    found.passed("sha256-1");
    let proposal = found.proposal(branch, owner.lock().as_deref()).unwrap();
    assert_eq!(proposal.build, None);
    for build in [
        branch,
        "https://github.com/darkcodi/doma-os#v1.0",
        "https://github.com/darkcodi/doma-os",
    ] {
        assert!(!is_released(build, &lock.to_bytes(), &world, &Quiet).unwrap());
    }
}

#[test]
fn a_repository_says_what_there_is_to_choose() {
    let mut world = Recorded::with_release();
    for (name, commit) in [
        ("refs/heads/next", FORK),
        ("refs/heads/big-icons", FORK),
        // Names that hide something, or stand for something else in a profile.
        ("refs/heads/ma\u{200b}in", FORK),
        ("refs/heads/--upload-pack=x", FORK),
        ("refs/heads/2.0", FORK),
        (&format!("refs/heads/{FORK}"), DOMA_1_0),
        ("refs/tags/v1.1-rc1", FORK),
        ("refs/tags/v1.0.0", DOMA_1_0),
    ] {
        world.branches.push((name.into(), commit.into()));
    }
    world.commits = vec![entry(FORK, "Refuse import cycles"), entry("no commit", "")];
    let ask = |repository: &str, branch: &str| builds_at(repository, branch, &world, &Quiet);
    let names = |list: &[doma_bus::types::BuildAt]| {
        let names = list.iter().map(|one| one.build.clone());
        names.collect::<Vec<_>>()
    };

    let own = ask("", "").unwrap();
    assert_eq!(own.repository, "https://github.com/darkcodi/doma-os");
    assert_eq!(names(&own.releases), ["1.1-rc1", "1.0.1", "1.0.0", "0.9"]);
    let release = &own.releases[1];
    assert_eq!(release.commit, DOMA_1_0_1, "the one behind the signed tag");
    assert_eq!(release.time.as_deref(), Some("2026-12-26T10:09:49Z"));
    assert_eq!(own.releases[2].time, None);
    assert_eq!(own.branches, ["main", "big-icons", "next"]);
    let commit = format!("https://github.com/darkcodi/doma-os#{FORK}");
    assert_eq!(names(&own.commits), [commit]);
    assert_eq!(own.commits[0].title, "Refuse import cycles");

    let fork = ask("ada/doma", "next").unwrap();
    assert_eq!(fork.repository, "https://github.com/ada/doma");
    assert_eq!(fork.releases[1].build, "https://github.com/ada/doma#v1.0.1");
    assert_eq!(fork.releases[1].title, "1.0.1");
    let asked = world.asked.lock().unwrap().join("\n");
    assert!(asked.contains("https://github.com/ada/doma Commits(\"next\")"));

    assert!(matches!(ask("ada/doma", "gone"), Err(Error::Missing(_))));
    for odd in ["doma", "file:///etc", "http://example.org/doma", "../doma"] {
        assert!(matches!(ask(odd, ""), Err(Error::Refused(_))), "{odd}");
    }
    // The choice doesn't wait for a host that shows nothing, but there has to be a repository.
    world.silent = vec!["latest"];
    let quiet = builds_at("", "", &world, &Quiet).unwrap();
    assert_eq!((quiet.releases.len(), quiet.commits.len()), (4, 0));
    world.branches.clear();
    let empty = builds_at("ada/doma", "", &world, &Quiet).unwrap_err();
    assert!(
        empty
            .to_string()
            .starts_with("There is no Doma at ada/doma")
    );
    world.silent = vec!["branches"];
    let silent = builds_at("ada/doma", "", &world, &Quiet);
    assert!(matches!(silent, Err(Error::Offline(_))));
}

#[test]
fn finished_programs_are_no_version_although_they_are_newer() {
    let mut world = Recorded::new();
    world.newest = OLD.into();
    assert!(Owner::new().look(&world).unwrap().list.is_empty());
    let there = builds_at("", "", &world, &Quiet).unwrap();
    assert_eq!(there.releases.len(), 1);
    assert_eq!(there.releases[0].build, "1.0");
    assert_eq!(there.branches, ["main"]);
    for name in [
        "programs-main",
        "programs-releases",
        "programs",
        "programs-2",
    ] {
        let branch = builds_at("", name, &world, &Quiet);
        assert!(matches!(branch, Err(Error::Missing(_))), "{name}");
        assert!(!is_released(name, &lock(), &world, &Quiet).unwrap());
    }
    // A repository can have them before its first release.
    world.branches.retain(|(name, _)| name != "refs/tags/v1.0");
    let there = builds_at("", "", &world, &Quiet).unwrap();
    assert!(there.releases.is_empty());
}

#[test]
fn a_profile_without_a_lock_file_uses_what_its_doma_was_made_with() {
    let owner = Owner::new();
    fs::remove_file(owner.profile().join("flake.lock")).unwrap();
    let mut found = owner.get(&Recorded::new()).unwrap();
    assert!(names(&found.list).contains(&"firefox"));
    found.passed("sha256-1");
    assert!(found.proposal("1.0", None).is_ok());

    fs::write(owner.profile().join("flake.lock"), "<<<<<<< ours").unwrap();
    let error = owner.look(&Recorded::new()).unwrap_err().to_string();
    assert!(
        error.contains("flake.lock of your profile can't be read"),
        "{error}"
    );
}

#[test]
fn a_look_can_be_stopped() {
    /// Has enough after so many questions.
    struct After(Mutex<usize>);
    impl Watch for After {
        fn say(&self, _: &str, _: Option<u8>) {}
        fn is_cancelled(&self) -> bool {
            let mut left = self.0.lock().unwrap();
            *left = left.saturating_sub(1);
            *left == 0
        }
    }
    let owner = Owner::new();
    for steps in 1..4 {
        let watch = After(Mutex::new(steps));
        let stopped = owner.look_as("1.0", &Recorded::with_release(), &watch);
        assert!(matches!(stopped, Err(Error::Cancelled)), "{steps}");
        assert_eq!(Found::load(&owner.places()), None);
    }
}

#[test]
fn once_a_day_is_enough() {
    let at = |text: &str| text.parse::<Timestamp>().unwrap();
    assert!(is_due(None, at("2026-12-24T12:30:00Z")));
    let owner = Owner::new();
    let found = owner.look(&Recorded::new()).unwrap();
    assert!(!is_due(Some(&found), at("2026-12-24T18:00:00Z")));
    assert!(is_due(Some(&found), at("2026-12-25T09:00:00Z")));
    assert!(
        is_due(Some(&found), at("2020-01-01T00:00:00Z")),
        "a clock that was wrong"
    );
}

#[test]
fn a_release_holds_nothing_from_a_stranger() {
    let world = Recorded::new();
    let ask = |lock: &[u8]| is_released("1.0", lock, &world, &Quiet).unwrap();
    // A lock file whose input `node` is pinned to something else, as GitHub would serve it from a fork.
    let with = |node: &str, revision: &str| {
        let mut lock: Value = serde_json::from_slice(&lock()).unwrap();
        lock["nodes"][node]["locked"]["rev"] = json!(revision);
        lock["nodes"][node]["locked"]["narHash"] = json!(HASH.replace('8', "9"));
        lock
    };
    let bytes = |lock: &Value| lock.to_string().into_bytes();
    assert!(ask(&lock()));
    assert_eq!(world.times("earlier"), 0, "it is all from the release");
    assert!(
        ask(&bytes(&with("nixpkgs", OLD))),
        "NixOS has published this one"
    );
    for (node, revision) in [("doma", FORK), ("disko", FORK), ("nixpkgs", FORK)] {
        assert!(!ask(&bytes(&with(node, revision))), "{node}");
    }
    // The same commit in somebody else's repository, and another part of the same files.
    let mut elsewhere = with("nixpkgs", OLD);
    elsewhere["nodes"]["nixpkgs"]["locked"]["owner"] = json!("mallory");
    assert!(!ask(&bytes(&elsewhere)));
    let mut inside: Value = serde_json::from_slice(&lock()).unwrap();
    inside["nodes"]["doma"]["locked"]["dir"] = json!("tests/other");
    assert!(!ask(&bytes(&inside)));
    // One more input than the release has.
    let mut more: Value = serde_json::from_slice(&lock()).unwrap();
    more["nodes"]["extra"] = more["nodes"]["disko"].clone();
    more["nodes"]["doma"]["inputs"]["extra"] = json!("extra");
    assert!(!ask(&bytes(&more)));
    // A release that was never made, a fork that says what it is, and no way to ask.
    assert!(is_released("7.0", &lock(), &world, &Quiet).is_err());
    let fork = "github:mallory/doma-os/main";
    assert!(!is_released(fork, &lock(), &world, &Quiet).unwrap());
    let mut silent = Recorded::new();
    silent.silent = vec!["branches"];
    let answer = is_released("1.0", &lock(), &silent, &Quiet);
    assert!(matches!(answer, Err(Error::Offline(_))));
}

// Trying the new versions out, with a stand-in for Nix.

/// A Nix that writes down what it is asked, and a store with a finished system in it.
struct Workshop {
    owner: Owner,
    nix: Nix,
    machine: Machine,
    running: PathBuf,
}

const SYSTEM: &str = "2zwi6bgrgmvrb4z318v1xwxyv4rm8fl6-nixos-system-desktop";
const SET: &str = "5zwi6bgrgmvrb4z318v1xwxyv4rm8fl6-doma-apps";

fn script(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Workshop {
    /// `firefox` and `nvim` are what the new and the running programs do.
    fn new(new: [&str; 2], old: [&str; 2]) -> Workshop {
        let owner = Owner::new();
        let at = |name: &str| owner.folder.path().join(name);
        let (store, running) = (at("store"), at("running"));
        for (system, programs) in [(store.join(SYSTEM), new), (running.clone(), old)] {
            script(&system.join("sw/bin/firefox"), programs[0]);
            script(&system.join("sw/bin/nvim"), programs[1]);
        }
        // Only the test with a real service manager has one.
        let (systemd, units) = match std::env::var_os("DOMA_TEST_SYSTEMD") {
            Some(systemd) => (systemd.into(), Units::User),
            None => (at("bin"), Units::None),
        };
        let store_text = store.display();
        script(
            &at("bin/nix"),
            &format!(
                r#"echo "$@" >> '{log}'
[ -e '{broken}' ] && {{ echo "error: Package blender doesn't build" >&2; exit 1; }}
case "$1" in
  eval)
    set=null; [ ! -e '{store_text}/{SET}' ] || set='"{store_text}/{SET}.drv"'
    echo "{{\"plan\":\"{store_text}/{SYSTEM}.drv\",\"listed\":$(cat '{listed}' 2>/dev/null || echo null),\"set\":$set}}" ;;
  build)
    case "$*" in *--dry-run*) ;; *{SET}.drv^out) echo '[{{"outputs":{{"out":"{store_text}/{SET}"}}}}]'; exit ;; esac
    case "$*" in *--dry-run*) [ ! -e '{missing}' ] || cat '{missing}' >&2 ;; esac
    echo '[{{"outputs":{{"out":"{store_text}/{SYSTEM}"}}}}]' ;;
  path-info) case "$*" in
    *--json*) cat '{known}' ;;
    *) echo '{store_text}/3zwi6bgrgmvrb4z318v1xwxyv4rm8fl6-firefox-162.0.2' ;;
  esac ;;
  config) echo https://cache.nixos.org/ ;;
  store) ;;
  *) exit 9 ;;
esac"#,
                log = at("asked").display(),
                broken = at("broken").display(),
                listed = at("listed").display(),
                known = at("known").display(),
                missing = at("missing").display(),
            ),
        );
        let nix = Nix::new(NixPlaces {
            store,
            nix: at("bin"),
            systemd,
            units,
            ..NixPlaces::default()
        });
        let machine = Machine {
            computer: "desktop".into(),
            hardware: Hardware {
                platform: "x86_64-linux".into(),
                ..Hardware::default()
            },
        };
        Workshop {
            nix,
            machine,
            running,
            owner,
        }
    }

    /// The new system and the running one leave these programs to a set of apps.
    fn with_sets(new: &[(&str, &str)], old: &[(&str, &str)]) -> Workshop {
        let workshop = Workshop::new(["exit 0"; 2], ["exit 0"; 2]);
        let at = |name: &str| workshop.owner.folder.path().join(name);
        for system in [at("store").join(SYSTEM), workshop.running.clone()] {
            fs::remove_dir_all(system.join("sw/bin")).unwrap();
        }
        for (set, programs) in [(at("store").join(SET), new), (at("apps"), old)] {
            fs::create_dir_all(set.join("bin")).unwrap();
            for (name, does) in programs {
                script(&set.join("bin").join(name), does);
            }
        }
        workshop
    }

    fn try_out(&self) -> (Found, Result<doma_updates::updates::trial::Tried, Error>) {
        self.try_with(false, &Quiet)
    }

    fn try_with(
        &self,
        compile: bool,
        watch: &dyn Watch,
    ) -> (Found, Result<doma_updates::updates::trial::Tried, Error>) {
        let mut found = self.owner.get(&Recorded::new()).unwrap();
        let (profile, state) = (self.owner.profile(), self.owner.places().state);
        let shipped = self.owner.places().shipped;
        let apps = self.owner.folder.path().join("apps");
        let catalog = Catalog::newest(&shipped, &self.owner.places().cache).unwrap();
        let bench = Bench {
            nix: &self.nix,
            profile: &profile,
            machine: &self.machine,
            state: &state,
            ssh_key: None,
            running: &self.running,
            apps: Some(&*apps).filter(|apps| apps.exists()),
            catalog: Some(&catalog),
        };
        // The service follows it as a job, on any of its threads.
        fn travels(_: &impl Send) {}
        let trying = try_out(&bench, &found, compile, watch);
        travels(&trying);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let tried = runtime.block_on(trying);
        note(&mut found, &tried);
        (found, tried)
    }

    fn asked(&self) -> String {
        fs::read_to_string(self.owner.folder.path().join("asked")).unwrap_or_default()
    }

    fn left_over(&self) -> Vec<String> {
        let state = fs::read_dir(self.owner.places().state).unwrap();
        let names = state.map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names.filter(|name| name.starts_with(".update-")).collect()
    }
}

#[test]
fn the_whole_system_is_built_and_started_before_anything_is_offered() {
    let workshop = Workshop::new(
        ["exit 0", "echo 'no such option' >&2; exit 1"],
        ["exit 0"; 2],
    );
    // What belongs to the home folder has no place in a system.
    let profile = workshop.owner.profile();
    fs::create_dir_all(profile.join("home")).unwrap();
    fs::write(profile.join("home/diary.txt"), "Dear diary").unwrap();
    let (found, tried) = workshop.try_out();
    let tried = tried.unwrap();
    assert_eq!(tried.apps, ["firefox", "neovim"]);
    assert!(tried.system.ends_with(SYSTEM));
    assert_eq!(tried.inside.version("firefox"), Some("162.0.2"));
    assert!(one(&found.list, "firefox").tested);
    assert!(
        !one(&found.list, "signal-desktop").tested,
        "it is on the other computer"
    );
    let asked = workshop.asked();
    assert!(
        asked.contains("eval --json") && asked.contains("build --json"),
        "{asked}"
    );
    // Kept, so that the owner doesn't wait for it again.
    assert!(asked.contains(&format!(
        "--out-link {}",
        link(&workshop.owner.places().state).display()
    )));
    assert_eq!(workshop.left_over(), Vec::<String>::new());
    // The profile is as before, and the snapshot is the one it will have.
    assert_eq!(workshop.owner.lock().unwrap(), lock());
    let proposal = found
        .proposal("1.0", workshop.owner.lock().as_deref())
        .unwrap();
    proposal.write(&profile, &[]).unwrap();
    let source = doma_snapshot::Source::Folder {
        path: profile,
        entry: None,
    };
    let store = workshop.owner.places().state.join("snapshots");
    let snapshot = doma_snapshot::resolve(&source, Some("desktop"), None, &store).unwrap();
    assert_eq!(snapshot.id, tried.snapshot);
    let all = walkdir_text(&store);
    assert!(all.contains("Animation studio") && !all.contains("Dear diary"));
}

const PROGRAM: &str = "4zwi6bgrgmvrb4z318v1xwxyv4rm8fl6-doma-1.1";

impl Workshop {
    /// The source of the new Doma names its program, and this is what the store has.
    fn with_finished_programs(hash: &str) -> Workshop {
        let workshop = Workshop::new(["exit 0"; 2], ["exit 0"; 2]);
        let at = |name: &str| workshop.owner.folder.path().join(name);
        let path = at("store").join(PROGRAM);
        let listed = json!({
            "needs": [{"plan": format!("{}.drv", path.display()), "path": path}],
            "programs": {path.to_str().unwrap(): {"narHash": "sha256-right", "narSize": 1}},
        });
        fs::write(at("listed"), listed.to_string()).unwrap();
        let known = json!({path.to_str().unwrap(): {"narHash": hash, "ultimate": false}});
        fs::write(at("known"), known.to_string()).unwrap();
        workshop
    }
}

#[test]
fn doma_is_never_compiled_only_to_try_it_out() {
    let workshop = Workshop::with_finished_programs("sha256-right");
    // As Nix 2.36 says it.
    let missing = workshop.owner.folder.path().join("missing");
    let line = |text: &str| {
        format!(
            "@nix {}\n",
            json!({"action": "msg", "level": 0, "msg": text})
        )
    };
    let text =
        line("this derivation will be built:") + &line(&format!("  /nix/store/{PROGRAM}.drv"));
    fs::write(&missing, text).unwrap();
    let (mut found, tried) = workshop.try_out();
    assert!(matches!(tried, Err(Error::Unfinished)), "{tried:?}");
    let asked = workshop.asked();
    let builds: Vec<&str> = asked.lines().filter(|l| l.starts_with("build")).collect();
    assert!(
        !builds.is_empty() && builds.iter().all(|build| build.contains("--dry-run")),
        "{builds:?}"
    );
    // The windows say it, and the owner can still want it.
    let lock = workshop.owner.lock();
    assert!(found.shown("1.0", lock.as_deref()).compiles && found.may_compile());
    assert_eq!(found.trouble(), None);
    assert!(found.proposal("1.0", lock.as_deref()).is_err());
    let (compiled, tried) = workshop.try_with(true, &Quiet);
    assert!(tried.is_ok(), "{tried:?}");
    assert!(compiled.proposal("1.0", lock.as_deref()).is_ok());

    // They are there now.
    fs::remove_file(missing).unwrap();
    let tried;
    (found, tried) = workshop.try_out();
    assert!(tried.is_ok(), "{tried:?}");
    assert!(!found.shown("1.0", lock.as_deref()).compiles);
    let asked = workshop.asked();
    let programs = asked
        .lines()
        .rfind(|l| l.ends_with(&format!("{PROGRAM}.drv^out")));
    // The build after it finds them in the store.
    assert!(
        programs.is_some() && asked.contains("--max-jobs 0"),
        "{asked}"
    );
}

#[test]
fn a_patch_with_no_finished_base_cannot_be_proposed_or_compiled() {
    let workshop = Workshop::with_finished_programs("sha256-right");
    let at = |name: &str| workshop.owner.folder.path().join(name);
    let mut listed: Value = serde_json::from_slice(&fs::read(at("listed")).unwrap()).unwrap();
    listed["archives"] = json!([{
        "path": at("store").join(format!("{PROGRAM}.tar.zst")),
        "program": at("store").join(format!("{PROGRAM}-calculator")),
        "fileSize": 19_889_337,
    }]);
    fs::write(at("listed"), listed.to_string()).unwrap();
    let plan = format!("  /nix/store/{PROGRAM}.drv");
    let msg = json!({"action":"msg", "level":0, "msg":plan});
    fs::write(at("missing"), format!("@nix {msg}\n")).unwrap();
    for compile in [false, true] {
        let (found, tried) = workshop.try_with(compile, &Quiet);
        assert!(matches!(tried, Err(Error::Refused(_))), "{tried:?}");
        assert!(!found.may_compile());
        assert!(
            found
                .proposal("1.0", workshop.owner.lock().as_deref())
                .is_err()
        );
        assert_eq!(workshop.owner.lock().unwrap(), lock());
    }
    let calls = workshop.asked();
    assert!(
        calls
            .lines()
            .filter(|l| l.starts_with("build"))
            .all(|l| l.contains("--dry-run")),
        "{calls}"
    );
}

#[test]
fn a_swapped_program_is_never_started() {
    let workshop = Workshop::with_finished_programs("sha256-swapped");
    let (found, tried) = workshop.try_out();
    assert!(matches!(tried, Err(Error::Refused(_))), "{tried:?}");
    let trouble = found.trouble().unwrap();
    assert!(trouble.contains("names: doma-1.1."), "{trouble}");
    assert!(
        !workshop.asked().contains("--out-link"),
        "no system was made with it"
    );
}

#[test]
fn a_doma_from_this_computer_is_tried_out_as_it_is() {
    let workshop = Workshop::new(["exit 0"; 2], ["exit 0"; 2]);
    let source = workshop.owner.folder.path().join("doma");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("flake.lock"), own_lock(OLD, OLD_TIME)).unwrap();
    fs::write(source.join("flake.nix"), "{ }").unwrap();
    let state = workshop.owner.places().state;
    fs::create_dir_all(&state).unwrap();
    let local = format!("computer = \"desktop\"\nbuild = \"{}\"\n", source.display());
    fs::write(state.join("local.toml"), local).unwrap();
    let (_, tried) = workshop.try_out();
    let snapshot = state.join("snapshots").join(tried.unwrap().snapshot);
    assert!(snapshot.join("doma-source/flake.nix").is_file());
}

#[test]
fn a_package_trial_on_a_cargo_folder_only_uses_the_guarded_system_and_apps() {
    let both = [("firefox", "exit 0"), ("nvim", "exit 0")];
    let workshop = Workshop::with_sets(&both, &both);
    let owner = &workshop.owner;
    let source = owner.folder.path().join("doma");
    fs::create_dir_all(source.join("nix/archives")).unwrap();
    fs::write(source.join("nix/archives/artifacts.nix"), "{ }").unwrap();
    fs::write(source.join("flake.lock"), own_lock(OLD, OLD_TIME)).unwrap();
    fs::write(source.join("flake.nix"), "{ }").unwrap();
    let found = owner
        .get_as(source.to_str().unwrap(), &Recorded::new())
        .unwrap();
    let state = owner.places().state;
    fs::write(state.join("local.toml"), format!("build = {source:?}\n")).unwrap();
    let bench = Bench {
        nix: &workshop.nix,
        profile: &owner.profile(),
        machine: &workshop.machine,
        state: &state,
        ssh_key: None,
        running: &workshop.running,
        apps: Some(&owner.folder.path().join("apps")),
        catalog: None,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    assert!(
        runtime
            .block_on(try_out(&bench, &found, true, &Quiet))
            .is_err()
    );
    assert!(workshop.asked().is_empty());
    let system = workshop.nix.places.store.join(SYSTEM);
    let set = workshop.nix.places.store.join(SET);
    let run = || {
        doma_updates::updates::trial::try_with_folder(
            &bench,
            &found,
            false,
            &Quiet,
            async |snapshot| {
                assert_eq!(snapshot.build_folder.as_deref(), source.to_str());
                assert_ne!(
                    fs::read(snapshot.folder.join("flake.lock")).unwrap(),
                    lock()
                );
                Ok((system.clone(), set.clone()))
            },
        )
    };
    let tried = runtime.block_on(run()).unwrap();
    assert_eq!(tried.system, system);
    assert_eq!(tried.set.as_ref(), Some(&set));
    assert!(
        workshop
            .asked()
            .lines()
            .all(|line| line.starts_with("path-info "))
    );
    // The private trial still starts the apps. A missing one keeps the old profile.
    fs::remove_file(set.join("bin/firefox")).unwrap();
    assert!(matches!(runtime.block_on(run()), Err(Error::Refused(_))));
    assert_eq!(owner.lock().unwrap(), lock());
    assert!(workshop.left_over().is_empty());
}

#[test]
fn a_computer_that_the_profile_does_not_know_yet() {
    let workshop = Workshop::new(["exit 0"; 2], ["exit 0"; 2]);
    let other = workshop.owner.profile().join("hosts/thinkpad");
    fs::create_dir_all(&other).unwrap();
    fs::write(
        other.join("doma.toml"),
        "[software]\napps = [\n  \"blender\",\n]\n",
    )
    .unwrap();
    let (_, tried) = workshop.try_out();
    assert_eq!(
        tried.unwrap().apps,
        ["firefox", "neovim"],
        "what all have in common"
    );
}

fn walkdir_text(folder: &Path) -> String {
    let mut text = String::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        match path.is_dir() {
            true => text += &walkdir_text(&path),
            false => text += &String::from_utf8_lossy(&fs::read(&path).unwrap()),
        }
    }
    text
}

#[test]
fn versions_that_do_not_work_are_not_offered() {
    let cannot_build = Workshop::new(["exit 0"; 2], ["exit 0"; 2]);
    fs::write(cannot_build.owner.folder.path().join("broken"), "").unwrap();
    let (found, tried) = cannot_build.try_out();
    assert!(matches!(tried, Err(Error::Refused(_))));
    assert!(
        found
            .trouble()
            .unwrap()
            .contains("Package blender doesn't build"),
        "{:?}",
        found.trouble()
    );
    assert!(
        found
            .proposal("1.0", cannot_build.owner.lock().as_deref())
            .is_err()
    );
    assert_eq!(cannot_build.left_over(), Vec::<String>::new());

    let crashes = Workshop::new(["kill -SEGV $$", "exit 0"], ["exit 0"; 2]);
    let (found, _) = crashes.try_out();
    assert_eq!(
        found.trouble(),
        Some("The new Firefox doesn't start: it crashes at once.")
    );

    let misses =
        "echo 'x: error while loading shared libraries: libx.so: cannot open' >&2; exit 127";
    let (found, _) = Workshop::new(["exit 0", misses], ["exit 0"; 2]).try_out();
    assert!(
        found
            .trouble()
            .unwrap()
            .starts_with("The new Neovim doesn't start: x: error")
    );
}

#[test]
fn an_app_that_never_started_does_not_hold_up_the_others() {
    let (found, tried) =
        Workshop::new(["kill -SEGV $$", "exit 0"], ["kill -SEGV $$", "exit 0"]).try_out();
    assert!(tried.is_ok());
    assert_eq!(found.trouble(), None);
}

#[test]
fn a_system_and_the_set_of_its_apps_are_tried_together() {
    let both = [("firefox", "exit 0"), ("nvim", "exit 0")];
    let workshop = Workshop::with_sets(&both, &both);
    let (_, tried) = workshop.try_out();
    let tried = tried.unwrap();
    let set = tried.set.unwrap();
    assert!(tried.system.ends_with(SYSTEM) && set.ends_with(SET));
    let asked = workshop.asked();
    let line = |part: &str| asked.lines().find(|line| line.contains(part)).unwrap();
    // One question about the size, and one about what is inside.
    let size = line("--dry-run");
    assert!(size.contains(SYSTEM) && size.contains(SET), "{size}");
    let inside = asked.lines().rfind(|line| line.starts_with("path-info"));
    assert!(
        inside
            .unwrap()
            .ends_with(&format!("{} {}", tried.system.display(), set.display()))
    );
    let state = workshop.owner.places().state;
    let keeps = format!("--out-link {}", link_to_apps(&state).display());
    assert!(line(&keeps).contains(SET));

    // It crashes in there.
    let crashes = [("firefox", "kill -SEGV $$"), ("nvim", "exit 0")];
    let (found, _) = Workshop::with_sets(&crashes, &both).try_out();
    let why = "The new Firefox doesn't start: it crashes at once.";
    assert_eq!(found.trouble(), Some(why));
}

#[test]
fn a_program_that_is_gone_is_no_success() {
    let both = [("firefox", "exit 0"), ("nvim", "exit 0")];
    let (found, tried) = Workshop::with_sets(&both[..1], &both).try_out();
    assert!(matches!(tried, Err(Error::Refused(_))), "{tried:?}");
    let why = "The new Neovim doesn't start: its program nvim isn't in it.";
    assert_eq!(found.trouble(), Some(why));
    // One that was never there, as with a font, or with a program that has another name.
    let (found, tried) = Workshop::with_sets(&both[..1], &both[..1]).try_out();
    assert!(tried.is_ok());
    assert_eq!(found.trouble(), None);
}

/// Needs a service manager of its own, so it runs in a container:
///
/// ```sh
/// DOMA_TEST_SYSTEMD=/usr/bin TMPDIR=/var/lib/doma-test updates-… --ignored
/// ```
///
/// `TMPDIR` is neither in `/tmp` nor in `/var/tmp`, because a unit doesn't see those.
#[test]
#[ignore = "needs a systemd that isn't the owner's"]
fn an_app_is_started_without_the_owners_files_session_and_network() {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    fs::write(home.join("diary"), "Dear diary").unwrap();
    // Whatever it can reach that it shouldn't makes it crash, and the text of the trouble names it.
    let nosy = format!(
        r#"leak() {{ echo "x: error while loading shared libraries: $1" >&2; exit 1; }}
[ "$1" = --version ] || leak 'no --version'
cat '{home}/diary' 2>/dev/null && leak 'files'
[ "$HOME" = /tmp ] && : >/tmp/own || leak 'no home of its own'
: 2>/dev/null >'{home}/new' && [ -e '{home}/new' ] && leak 'home can be written'
: 2>/dev/null >"${{0%/*}}/new" && leak 'the system can be written'
[ -z "$WAYLAND_DISPLAY$DISPLAY$DBUS_SESSION_BUS_ADDRESS$SSH_AUTH_SOCK" ] || leak 'the session'
[ -e "/run/user/$(id -u)/bus" ] && leak 'the bus'
[ "$(grep -c : /proc/net/dev)" = 1 ] || leak 'the network'
[ -e /dev/fuse ] && leak 'devices'
exit 0"#,
        home = home.display()
    );
    let (found, tried) = Workshop::new([&nosy, "exit 3"], ["exit 0"; 2]).try_out();
    assert_eq!(found.trouble(), None);
    assert!(tried.is_ok(), "{tried:?}");
    assert!(!home.join("new").exists());

    let (found, _) = Workshop::new(["kill -SEGV $$", "exit 0"], ["exit 0"; 2]).try_out();
    assert_eq!(
        found.trouble(),
        Some("The new Firefox doesn't start: it crashes at once.")
    );
    let misses =
        "echo 'x: error while loading shared libraries: libx.so: cannot open' >&2; exit 127";
    let (found, _) = Workshop::new(["exit 0", misses], ["exit 0"; 2]).try_out();
    let trouble = found.trouble().unwrap();
    assert!(
        trouble.starts_with("The new Neovim doesn't start: x: error"),
        "{trouble}"
    );
    // One that just runs is ended after its moment, with everything it has started.
    let runs = "sleep 4711 & exec sleep 4711";
    let (found, tried) = Workshop::new([runs, "exit 0"], ["exit 0"; 2]).try_out();
    assert!(tried.is_ok(), "{:?}", found.trouble());
    let left: Vec<PathBuf> = fs::read_dir("/proc")
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|process| {
            let line = fs::read(process.join("cmdline")).unwrap_or_default();
            line.starts_with(b"sleep\x004711")
        })
        .collect();
    assert_eq!(left, Vec::<PathBuf>::new());
}

#[test]
fn a_lock_file_is_for_one_build() {
    let of = |branch: Option<&str>, owner: &str| {
        let (original, locked) = doma(DOMA_1_0, branch, owner);
        let lock = Lock::of_build(&own_lock(OLD, OLD_TIME), original, locked);
        lock.unwrap().to_bytes()
    };
    let of_the_system = || {
        let mut lock: Value = serde_json::from_slice(&of(None, "darkcodi")).unwrap();
        lock["nodes"]["doma"]["original"] = json!({"type": "indirect", "id": "doma"});
        lock.to_string().into_bytes()
    };
    let main = "https://github.com/darkcodi/doma-os#main";
    let fork = "https://github.com/mira/doma-os";
    for (build, lock, fits) in [
        ("1.0", of_the_system(), true),
        (main, of_the_system(), false),
        ("1.0", of(Some("1.0"), "darkcodi"), true),
        ("1.0", of(Some("v1.0.0"), "darkcodi"), true),
        ("1.1", of(Some("1.0"), "darkcodi"), false),
        ("1.0", of(Some("main"), "darkcodi"), false),
        ("1.0", of(Some("1.0"), "mira"), false),
        (main, of(Some("main"), "darkcodi"), true),
        (main, of(Some("1.0"), "darkcodi"), false),
        (&format!("{fork}#v1.0"), of(Some("v1.0"), "Mira"), true),
        (&format!("{fork}#main"), of(Some("main"), "darkcodi"), false),
        (fork, of(None, "mira"), true),
        (&format!("{fork}#{FORK}"), of(None, "mira"), false),
        // Nobody can say anything about these.
        ("1.0", b"no lock file".to_vec(), true),
        ("somewhere", of(Some("1.0"), "darkcodi"), true),
    ] {
        assert_eq!(is_for(build, &lock), fits, "{build}");
    }
}

/// A snapshot takes the commit from the lock file, so that a rebuild doesn't bring what was added to a branch since.
#[test]
fn every_choice_in_about_doma_gets_a_commit() {
    let world = Recorded::with_release();
    let fork = "https://github.com/mira/doma-os";
    for (build, commit) in [
        ("https://github.com/darkcodi/doma-os#main", DOMA_1_0),
        (&format!("{fork}#v1.0.1"), DOMA_1_0_1),
        (&format!("{fork}#main"), DOMA_1_0),
        (&format!("{fork}#{FORK}"), FORK),
    ] {
        let made = lock_for(build, &lock(), &world, &Quiet).unwrap();
        assert!(is_for(build, &made), "{build}");
        let pinned = doma_snapshot::pinned_commit(build, Some(&made));
        assert_eq!(pinned.as_deref(), Some(commit), "{build}");
    }
    let made = lock_for("1.0.1", &lock(), &world, &Quiet).unwrap();
    assert!(is_released("1.0.1", &made, &world, &Quiet).unwrap());
}

/// Whoever goes from a fork to an official release leaves nothing of the fork behind, and keeps newer apps.
#[test]
fn another_build_comes_with_its_own_versions_unless_the_present_ones_are_newer() {
    let world = Recorded::with_release();
    let with = |revision: &str, time| {
        let (original, locked) = doma(FORK, Some("main"), "mira");
        let lock = Lock::of_build(&own_lock(revision, time), original, locked).unwrap();
        let lock = lock_for("1.0.1", &lock.to_bytes(), &world, &Quiet).unwrap();
        let lock = Lock::parse(&lock).unwrap();
        assert_eq!(lock.build().unwrap().revision(), Some(DOMA_1_0_1));
        lock.packages().unwrap()
    };
    assert_eq!(with(NEW, OLD_TIME - 1).revision(), Some(OLD));
    // NixOS doesn't list this one, whatever it says about its time.
    assert_eq!(with(&"6".repeat(40), NEW_TIME).revision(), Some(OLD));
    // It lists this one. The recorded release was made with it, only at another time.
    assert_eq!(with(OLD, NEW_TIME).time(), NEW_TIME);
}

/// What a check costs somebody who is on the internet through a phone. To count the bytes, give it a network of its own:
///
/// ```sh
/// pasta --config-net -- sh -c 'updates-… --ignored a_real_check --nocapture; cat /sys/class/net/*/statistics/rx_bytes'
/// ```
#[test]
#[ignore = "asks the real servers"]
fn a_real_check() {
    let owner = Owner::new();
    let build = "https://github.com/darkcodi/doma-os#main";
    let from = std::env::var("DOMA_TEST_FROM").unwrap_or(DOMA_1_0.into());
    let (_, locked) = doma(&from, None, "darkcodi");
    let original = json!({"owner": "darkcodi", "ref": "main", "repo": "doma-os", "type": "github"});
    let packages = std::env::var("DOMA_TEST_PACKAGES").unwrap_or(OLD.into());
    let lock = Lock::of_build(&own_lock(&packages, OLD_TIME), original, locked).unwrap();
    fs::write(owner.profile().join("flake.lock"), lock.to_bytes()).unwrap();
    let world = Internet::new("git".into(), "/nowhere/nix".into(), owner.places().state);
    for round in ["first", "again"] {
        let before = std::time::Instant::now();
        let found = owner.asking(build, |now| {
            look(now, Timestamp::now(), &owner.places(), &world, &Quiet)
        });
        let found = found.unwrap();
        println!("{round}: {:.1?}", before.elapsed());
        for update in found.shown(build, owner.lock().as_deref()).list {
            println!("  {update:?}");
        }
    }
}

#[test]
fn folder_updates_drop_a_reverted_edit_even_when_packages_are_offline() {
    let owner = Owner::new();
    let folder = "/home/owner/src/doma";
    let mut edit = Found::new(
        "2026-12-24T11:00:00Z".into(),
        folder,
        owner.lock().as_deref(),
    );
    edit.folder_snapshot = Some("sha256-local-edit".into());
    edit.list.push(Update {
        name: "doma".into(),
        ..Update::default()
    });
    edit.save(&owner.places()).unwrap();
    let mut world = Recorded::new();
    world.silent = vec!["newest"];
    assert!(matches!(
        owner.look_as(folder, &world, &Quiet),
        Err(Error::Offline(_))
    ));
    let found = Found::load(&owner.places()).unwrap();
    assert!(!found.is_offer() && found.list.is_empty());
    assert_eq!(world.times("branches"), 0);
}

#[test]
fn folder_updates_still_follow_packages_without_asking_for_releases() {
    let owner = Owner::new();
    let world = Recorded::with_release();
    let mut found = owner.get_as("/home/owner/src/doma", &world).unwrap();
    assert_eq!(world.times("branches"), 0);
    assert_eq!(world.times("newest"), 1);
    assert!(!found.list.is_empty() && !names(&found.list).contains(&"doma"));
    found.passed("sha256-1");
    assert!(
        found
            .proposal("/home/owner/src/doma", owner.lock().as_deref())
            .unwrap()
            .build
            .is_none()
    );
}
