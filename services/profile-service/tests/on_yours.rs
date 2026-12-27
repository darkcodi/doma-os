//! "Run it on yours": somebody's profile on another Doma build. What Nix builds has to be the build that was chosen, and
//! never the one that the author's lock file names (docs/SECURITY.md, rule 6).

#[path = "../../../crates/snapshot/tests/common/mod.rs"]
mod place;

use doma_activation_helper::flake::{Apps, Flake};
use doma_bus::types::Opened;
use doma_profile::{Profile, Setup};
use doma_profile_service::others::{Here, Quiet, open::Opener, save_as, use_here};
use doma_profile_service::places::Places;
use doma_snapshot::{Build, Computer, Options, Snapshot, Source, resolve_with};
use place::{Place, Server, commit};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The release that the owner's own profile is made with.
const RELEASED: &str = "1111111111111111111111111111111111111111";
/// A commit of the author's. GitHub hands it out under the address of the original as well.
const THEIRS: &str = "2222222222222222222222222222222222222222";

fn node(original: Value, commit: &str) -> Value {
    let mut locked = original.clone();
    let more = json!({"rev": commit, "narHash": format!("sha256-{}=", &commit.repeat(2)[..43]), "lastModified": 1});
    let locked_fields = locked.as_object_mut().unwrap();
    locked_fields.remove("ref");
    locked_fields.extend(more.as_object().unwrap().clone());
    json!({"locked": locked, "original": original})
}

fn official(version: &str) -> Value {
    json!({"type": "github", "owner": "darkcodi", "repo": "doma-os", "ref": version})
}

fn packages(commit: &str) -> Value {
    let place =
        json!({"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-26.11"});
    node(place, commit)
}

/// The lock file of a profile that is made with this build.
fn lock(build: Value, commit: &str) -> String {
    let mut doma = node(build, commit);
    doma["inputs"] = json!({"nixpkgs": "nixpkgs"});
    let nodes =
        json!({"root": {"inputs": {"doma": "doma"}}, "doma": doma, "nixpkgs": packages(commit)});
    json!({"version": 7, "root": "root", "nodes": nodes}).to_string()
}

struct Me {
    place: Place,
    places: Places,
    server: Server,
    setup: Setup,
    profile: Profile,
    /// What was opened, so that folders of builds stay known.
    opener: Opener,
}

impl Me {
    fn new() -> Me {
        let place = Place::new();
        let home = place.path("home/amber");
        let places = Places {
            profile: home.join(".config/doma"),
            state: home.join(".local/state/doma"),
            system: place.path("system"),
            about: place.path("system.json"),
            greeter: place.path("greeter"),
            programs: place.path("build/bin"),
            apps: place.path("apps"),
            profiles: place.path("profiles"),
            firmware: place.path("efivars"),
            home,
        };
        let own = "home/amber/.config/doma";
        let text = "schema = 1\nname = \"Mine\"\nbuild = \"1.0\"\n";
        place.write(&format!("{own}/doma.toml"), text);
        place.write(
            &format!("{own}/flake.lock"),
            lock(official("1.0"), RELEASED),
        );
        let profile = Profile::load(&places.profile, None).unwrap();
        Me {
            server: Server::with_repositories(Some(place.path("repositories"))),
            setup: profile.setup(None).unwrap(),
            opener: Opener::default(),
            profile,
            places,
            place,
        }
    }

    fn here(&self) -> Here<'_> {
        Here {
            places: &self.places,
            setup: &self.setup,
            computer: "desktop",
            computers: &[],
            ssh_key: None,
            profile: Some(&self.profile),
        }
    }

    /// Somebody's profile, made with a build of theirs.
    fn theirs(&self, name: &str, build: &str, lock: &str) -> PathBuf {
        let text = format!("schema = 1\nname = \"Theirs\"\nbuild = \"{build}\"\n");
        self.place.write(&format!("{name}/doma.toml"), text);
        self.place.write(&format!("{name}/flake.lock"), lock);
        self.place.path(name)
    }

    /// The source of a Doma build, which says of itself what it is.
    fn build(&self, name: &str, says: &str) -> PathBuf {
        self.place.write(&format!("{name}/flake.nix"), "{ }");
        self.place.write(&format!("{name}/says"), says);
        let nodes =
            json!({"root": {"inputs": {"nixpkgs": "nixpkgs"}}, "nixpkgs": packages(RELEASED)});
        let own = json!({"version": 7, "root": "root", "nodes": nodes});
        self.place
            .write(&format!("{name}/flake.lock"), own.to_string());
        self.place.path(name)
    }

    /// The commit of a build that this computer has seen. Then nobody has to be asked for it again, and it can have the
    /// address of a host that doesn't exist.
    fn seen(&self, name: &str) -> String {
        let commit = place::git(&self.place.path(name), &["rev-parse", "HEAD"]);
        let any = self.theirs("any", "1.0", &lock(official("1.0"), RELEASED));
        self.open(&any, Some(&self.server.url("/git/doma/.git")));
        commit
    }

    fn open(&self, source: &Path, build: Option<&str>) -> Opened {
        let source = source.to_str().unwrap();
        let opened = self.opener.open(self.here(), source, None, build);
        opened.unwrap_or_else(|error| panic!("{source} on {build:?}: {error:?}"))
    }

    fn snapshot(&self, opened: &Opened) -> Snapshot {
        Snapshot::open(&self.places.snapshots(), &opened.snapshot).unwrap()
    }

    /// Which Doma build Nix gets to see for a snapshot: a commit, or what the source says of itself.
    fn runs(&self, snapshot: &Snapshot) -> String {
        let work = tempfile::tempdir().unwrap();
        let into = work.path().join("flake");
        let flake = Flake::write(&snapshot.folder, None, Apps::Inside, &into).unwrap();
        let lock = std::fs::read(flake.folder().join("flake.lock")).unwrap();
        let lock: Value = serde_json::from_slice(&lock).unwrap();
        let root = lock["root"].as_str().unwrap();
        let build = lock["nodes"][root]["inputs"]["doma"].as_str().unwrap();
        let locked = &lock["nodes"][build]["locked"];
        match flake.source() {
            Some(source) => {
                assert_eq!(locked["type"], "path");
                assert!(locked["narHash"].is_string());
                std::fs::read_to_string(source.join("says")).unwrap()
            }
            None => locked["rev"].as_str().unwrap().to_owned(),
        }
    }

    /// The owner's profile as it is on the disk now, as **Use on This Machine** builds it.
    fn present(&self, folder: Option<&str>) -> Snapshot {
        let source = Source::Folder {
            path: self.places.profile.clone(),
            entry: None,
        };
        let options = Options {
            computer: Computer::Common,
            build: folder,
            ..Options::default()
        };
        resolve_with(&source, &self.places.snapshots(), &options).unwrap()
    }

    /// Try, Save Profile As and Use on This Machine, one after the other, of what was opened with a chosen build.
    fn all_run(&mut self, opened: &Opened, expected: &str) {
        let snapshot = self.snapshot(opened);
        assert_eq!(self.runs(&snapshot), expected, "Try");

        // The name of the build in a folder isn't in a copy, because nobody else has that folder.
        let is_folder = snapshot.manifest().unwrap().build == Build::Folder;
        let folder = self.opener.build_folder(&opened.snapshot);
        let copy = save_as::save_as(self.here(), &snapshot, folder.as_deref(), "~/copy").unwrap();
        let again = self.open(&copy, folder.as_deref());
        let again = self.snapshot(&again);
        assert_eq!(self.runs(&again), expected, "Save Profile As");

        let mut profile = self.profile.clone();
        use_here::use_here(self.here(), &mut profile, &snapshot, &[], &Quiet).unwrap();
        let now = self.present(folder.as_deref().filter(|_| is_folder));
        assert_eq!(self.runs(&now), expected, "Use on This Machine");
        use_here::same_desktop(&snapshot, &now).unwrap();
    }
}

fn mira() -> Value {
    json!({"type": "git", "url": "https://example.org/mira/doma"})
}

#[test]
fn a_release_replaces_a_fork_that_is_called_like_it() {
    let mut me = Me::new();
    let theirs = me.theirs("theirs", "1.0", &lock(official("1.0"), THEIRS));
    let opened = me.open(&theirs, Some("1.0"));
    me.all_run(&opened, RELEASED);
}

#[test]
fn a_release_replaces_another_release() {
    let mut me = Me::new();
    let theirs = me.theirs("theirs", "0.9", &lock(official("0.9"), THEIRS));
    let first = me.open(&theirs, None);
    assert_eq!(me.runs(&me.snapshot(&first)), THEIRS);
    // As the review in System Properties does it, which knows only the snapshot.
    let opened = me.open(Path::new(&first.snapshot), Some("1.0"));
    assert_eq!(opened.build, "1.0");
    me.all_run(&opened, RELEASED);
}

#[test]
fn a_release_replaces_a_fork_with_an_address() {
    let mut me = Me::new();
    let theirs = me.theirs(
        "theirs",
        "https://example.org/mira/doma",
        &lock(mira(), THEIRS),
    );
    let opened = me.open(&theirs, Some("1.0"));
    me.all_run(&opened, RELEASED);
}

#[test]
fn a_folder_replaces_a_fork() {
    for (build, address) in [
        ("1.0", official("1.0")),
        ("https://example.org/mira/doma", mira()),
    ] {
        let mut me = Me::new();
        let mine = me.build("src/doma", "my folder");
        let theirs = me.theirs("theirs", build, &lock(address, THEIRS));
        let opened = me.open(&theirs, mine.to_str());
        me.all_run(&opened, "my folder");
    }
}

#[test]
fn a_repository_replaces_a_fork() {
    for (build, address) in [
        ("1.0", official("1.0")),
        ("https://example.org/mira/doma", mira()),
    ] {
        let mut me = Me::new();
        me.build("repositories/doma", "my repository");
        me.place.repository("repositories/doma");
        let theirs = me.theirs("theirs", build, &lock(address, THEIRS));
        let commit = me.seen("repositories/doma");
        let address = format!("https://example.org/ada/doma#{commit}");
        let opened = me.open(&theirs, Some(&address));
        assert_eq!(opened.build, address);
        me.all_run(&opened, "my repository");
    }
}

/// The author's profile names the same repository, and its lock file an older commit.
#[test]
fn a_commit_replaces_another_one_of_the_same_repository() {
    let mut me = Me::new();
    let build = me.build("repositories/doma", "older");
    me.place.repository("repositories/doma");
    let older = me.seen("repositories/doma");
    me.build("repositories/doma", "newer");
    commit(&build, "Newer");
    let newer = me.seen("repositories/doma");
    let url = "https://example.org/ada/doma";
    let address = json!({"type": "git", "url": url});
    let theirs = me.theirs("theirs", url, &lock(address, &older));
    let first = me.open(&theirs, None);
    assert_eq!(me.runs(&me.snapshot(&first)), "older");
    let opened = me.open(&theirs, Some(&format!("{url}#{newer}")));
    me.all_run(&opened, "newer");
}

/// GitHub hands out the commits of a fork of nixpkgs under the address of the original, too. A build of the owner's still
/// uses the versions that the author wrote down.
#[test]
fn the_review_says_that_nobody_checked_the_authors_versions() {
    let me = Me::new();
    let mine = me.build("src/doma", "my folder");
    let versions = |opened: &Opened| {
        let found = opened.differences.iter().find(|said| said.key == "lock");
        found.map(|said| (said.text.clone(), said.sensitive))
    };
    let theirs = me.theirs("theirs", "1.0", &lock(official("1.0"), THEIRS));

    let opened = me.open(&theirs, mine.to_str());
    let text = "Other versions of your apps. Doma couldn't check whether they come from NixOS";
    assert_eq!(versions(&opened), Some((text.into(), true)));
    let place = |key: &str| opened.differences.iter().position(|said| said.key == key);
    assert_eq!((place("build"), place("lock")), (Some(0), Some(1)));

    // The check of a release asks about them as well, and it has only just begun.
    let (text, sensitive) = versions(&me.open(&theirs, None)).unwrap();
    assert!(text.ends_with("hasn't checked yet whether they come from NixOS"));
    assert!(sensitive);

    // The owner's own release comes with the owner's own versions.
    assert_eq!(versions(&me.open(&theirs, Some("1.0"))), None);

    // Another build, with the versions that this computer has already.
    let mut same: Value = serde_json::from_str(&lock(official("1.0"), THEIRS)).unwrap();
    same["nodes"]["nixpkgs"] = packages(RELEASED);
    let same = me.theirs("same", "1.0", &same.to_string());
    let text = "Other versions of your apps";
    assert_eq!(
        versions(&me.open(&same, mine.to_str())),
        Some((text.into(), false))
    );
}
