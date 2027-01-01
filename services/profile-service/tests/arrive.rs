//! The start of the computer, before anybody can sign in: `doma-profile-service arrive`, with made-up folders for everything that
//! it looks at.

use doma_history::{Options, Repository};
use doma_profile_service::builds::Running;
use doma_profile_service::places::Places;
use doma_profile_service::sets::{self, Set};
use doma_profile_service::start::arrive;
use doma_profile_service::visits::Origin;
use serde_json::{Map, Value, json};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Nothing here takes this long, also not while others keep the disk busy.
const PATIENCE: Duration = Duration::from_secs(300);

/// A computer that is off. It has two systems, `old` and `new`, with a maker each, and three versions of the profile: `first`,
/// `krita` and `blender`, each with one app more. Numbers 1 and 2 are the first two and have the old system, number 3 has the
/// new one. That one starts by default.
struct Off {
    folder: tempfile::TempDir,
    places: Places,
}

const APPS: [(&str, &[&str]); 3] = [
    ("first", &["firefox"]),
    ("krita", &["firefox", "krita"]),
    ("blender", &["blender", "firefox", "krita"]),
];

fn profile(apps: &[&str]) -> String {
    let apps: Vec<String> = apps.iter().map(|app| format!("  \"{app}\",\n")).collect();
    let apps = apps.concat();
    format!("schema = 1\nname = \"Studio\"\nbuild = \"1.0\"\n\n[software]\napps = [\n{apps}]\n")
}

fn relink(to: &Path, link: &Path) {
    let _ = fs::remove_file(link);
    symlink(to, link).unwrap();
}

fn owned(apps: &[&str]) -> Vec<String> {
    apps.iter().map(|app| (*app).to_owned()).collect()
}

impl Off {
    fn new() -> Off {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let at = |name: &str| root.join(name);
        for place in [
            "home/.config/doma",
            "run",
            "profiles",
            "efivars",
            "store",
            "apps/amber/doma",
        ] {
            fs::create_dir_all(at(place)).unwrap();
        }
        let places = Places {
            home: at("home"),
            profile: at("home/.config/doma"),
            state: at("home/.local/state/doma"),
            system: at("run/current-system"),
            about: at("system.json"),
            greeter: at("greeter"),
            firefox: None,
            programs: at("bin"),
            apps: at("apps/amber"),
            profiles: at("profiles"),
            firmware: at("efivars"),
        };
        let off = Off { folder, places };
        off.write(&off.places.local(), "computer = \"desktop\"\n");
        for (number, name) in [(1, "old"), (2, "new")] {
            let doma = off.system(name).join("doma");
            fs::create_dir_all(&doma).unwrap();
            let maker = off.store(&format!("{name}-make-apps.nix"));
            fs::write(&maker, name).unwrap();
            symlink(maker, doma.join("make-apps.nix")).unwrap();
            fs::write(doma.join("needs-system.txt"), "steam\n").unwrap();
            let setup = json!({"schema": 1, "name": "Studio", "build": "1.0", "software": {"apps": ["steam"]}});
            fs::write(doma.join("setup.json"), setup.to_string()).unwrap();
            let link = off.places.profiles.join(format!("system-{number}-link"));
            symlink(off.system(name), link).unwrap();
            for (_, apps) in APPS {
                off.keep(name, apps);
            }
        }
        off.git(&["init", "--quiet", "--initial-branch", "main"]);
        let mut notes = Vec::new();
        for (number, (name, apps)) in (1..).zip(APPS) {
            off.edit(apps);
            off.git(&["add", "--all"]);
            off.git(&["commit", "--quiet", "--message", name]);
            let system = if number == 3 { "new" } else { "old" };
            notes.push(json!({
                "number": number, "commit": off.git(&["rev-parse", "HEAD"]), "system": off.system(system),
                "set": off.set(system, apps), "name": name, "made": "2026-12-27T09:30:00+01:00",
            }));
        }
        off.state("versions.json", &json!({"next": 4, "notes": notes}));
        off.starts("new", "new");
        off.apps_are("new", APPS[2].1);
        off
    }

    fn store(&self, name: &str) -> PathBuf {
        let store = self.places.home.with_file_name("store");
        store.join(format!("{}-{name}", "1".repeat(32)))
    }

    fn system(&self, name: &str) -> PathBuf {
        self.store(&format!("nixos-system-{name}"))
    }

    fn maker(&self, system: &str) -> PathBuf {
        sets::maker(&self.system(system)).unwrap()
    }

    fn set(&self, system: &str, apps: &[&str]) -> PathBuf {
        self.store(&format!("{}-of-{system}", apps.join("-")))
    }

    /// Makes a set and keeps it.
    fn keep(&self, system: &str, apps: &[&str]) {
        let path = self.set(system, apps);
        fs::create_dir_all(path.join("doma")).unwrap();
        let named = json!({"apps": apps, "in-system": []});
        fs::write(path.join("doma/apps.json"), named.to_string()).unwrap();
        let maker = self.maker(system);
        let root = sets::root(&self.places, &sets::key(&maker, &owned(apps)));
        relink(&path, &root);
        let set = Set::at(&path).unwrap();
        sets::is_made(&self.places, &maker, &owned(apps), &set).unwrap();
    }

    /// Clears a set away. The link can still lead to it.
    fn lose(&self, system: &str, apps: &[&str]) {
        let key = sets::key(&self.maker(system), &owned(apps));
        fs::remove_file(sets::root(&self.places, &key)).unwrap();
    }

    fn write(&self, path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// The profile has these apps, and that isn't committed.
    fn edit(&self, apps: &[&str]) {
        self.write(&self.places.profile.join("doma.toml"), &profile(apps));
    }

    fn state(&self, name: &str, value: &Value) {
        self.write(&self.places.state.join(name), &value.to_string());
    }

    fn arrival(&self) -> Value {
        let text = fs::read(self.places.state.join("arrival.json")).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }

    fn git(&self, arguments: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(&self.places.profile)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args([
                "-c",
                "user.name=Amber",
                "-c",
                "user.email=amber@example.org",
            ])
            .args(arguments)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {arguments:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn commit(&self, name: &str) -> String {
        let back = APPS.iter().rev().position(|(known, _)| *known == name);
        self.git(&["rev-parse", &format!("main~{}", back.unwrap())])
    }

    fn repository(&self) -> Repository {
        let options = Options {
            computer: Some("desktop".into()),
            ..Options::default()
        };
        Repository::open(&self.places.profile, options).unwrap()
    }

    fn starts(&self, booted: &str, by_default: &str) {
        let place = self.places.system.with_file_name("booted-system");
        relink(&self.system(booted), &place);
        relink(&self.system(booted), &self.places.system);
        let number = if by_default == "old" { 1 } else { 2 };
        let link = format!("system-{number}-link");
        relink(Path::new(&link), &self.places.profiles.join("system"));
    }

    fn chooses(&self, number: Option<u32>) {
        let place = self
            .places
            .firmware
            .join("DomaVersion-6f0e5b1c-5a0d-4f6b-9d1e-3c2b7a8e4d10");
        let _ = fs::remove_file(&place);
        if let Some(number) = number {
            let text = number.to_string();
            fs::write(place, [&[6, 0, 0, 0], text.as_bytes()].concat()).unwrap();
        }
    }

    fn apps_are(&self, system: &str, apps: &[&str]) {
        relink(&self.set(system, apps), &sets::link(&self.places));
    }

    /// A visit from History, or from an earlier start. It began where `home` ran.
    fn visits(&self, name: &str, home: &str, to: &str) {
        let system = self.system(home);
        let origin = Origin {
            generation: Some(if home == "old" { 1 } else { 2 }),
            running: Running::of_system(&self.places, &system).unwrap(),
            system: Some(system),
            set: None,
            to: Some(self.system(to)),
            visited: Some(self.commit(name)),
            more: Map::new(),
        };
        origin.write(&self.places).unwrap();
        self.repository().visit(&self.commit(name)).unwrap();
    }

    /// What somebody finds who signs in: the version, whether that is a visit, whether something isn't committed, and the set.
    fn found(&self) -> (String, bool, bool, String) {
        let all = self.repository().overview().unwrap();
        let version = all.current().and_then(|id| all.find(id)).unwrap();
        let set = sets::link(&self.places).canonicalize().unwrap();
        let set = set.file_name().unwrap().to_str().unwrap()[33..].to_owned();
        let is_visit = all.visiting.is_some();
        // A visit always says where it leads and where it began.
        assert_eq!(is_visit, Origin::read(&self.places).is_some());
        (version.message.clone(), is_visit, !all.is_clean, set)
    }

    fn arrives(&self, boot: &str) {
        arrive(&self.places, boot, PATIENCE);
    }

    /// The real program.
    fn program(&self) -> Command {
        let mut program = Command::new(env!("CARGO_BIN_EXE_doma-profile-service"));
        program
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.places.home)
            .env("USER", "amber")
            .env("DOMA_SCREEN", "test")
            .env("DOMA_APPS", &self.places.apps)
            .env("DOMA_LOG", "off")
            .arg("--system")
            .arg(&self.places.system)
            .args(["arrive", "--patience"])
            .arg(PATIENCE.as_secs().to_string());
        program
    }

    /// The real program, killed after so many calls of Git. It ends by itself if it needs less.
    fn killed_after(&self, calls: u32) -> std::process::Output {
        let bin = self.folder.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let git = Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap();
        let git = String::from_utf8(git.stdout).unwrap();
        let (git, count) = (git.trim(), bin.join("count"));
        fs::write(&count, "0").unwrap();
        let count = count.display();
        let script = format!(
            "#!/bin/sh\nn=$(($(cat {count}) + 1))\necho $n > {count}\n\
             if [ $n = {calls} ]; then {git} \"$@\" >/dev/null 2>&1; kill -9 $PPID; exit 1; fi\nexec {git} \"$@\"\n"
        );
        fs::write(bin.join("git"), script).unwrap();
        fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o755)).unwrap();
        let mut path = bin.into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap());
        self.program().env("PATH", path).output().unwrap()
    }
}

/// Where the profile is before the start.
#[derive(Clone, Copy)]
enum At {
    Home,
    /// With something that isn't committed.
    Edited,
    /// On a visit: the version, the system where it began, and the one that it leads to.
    Visit(&'static str, &'static str, &'static str),
    /// The same, and it began with something that wasn't committed.
    VisitEdited(&'static str, &'static str, &'static str),
}

/// One start: what is chosen, what starts, what starts by default, where the profile is, and whether the last arrival went there
/// and nobody has signed in since.
struct Case(
    &'static str,
    Option<u32>,
    &'static str,
    &'static str,
    At,
    bool,
);

/// What comes of it: the version, whether it is a visit, whether something isn't committed, the set, and `went-to` and `why`.
type Then = (
    &'static str,
    bool,
    bool,
    &'static str,
    Option<(&'static str, &'static str)>,
);

#[test]
fn every_start_leads_to_where_it_should() {
    use At::{Edited, Home, Visit, VisitEdited};
    const BLENDER: &str = "blender-firefox-krita-of-new";
    const BLENDER_OLD: &str = "blender-firefox-krita-of-old";
    const EDITED: &str = "firefox-gimp-of-new";
    const KRITA: &str = "firefox-krita-of-old";
    const FIRST: &str = "firefox-of-old";
    let chosen = |name| Some((name, "chosen"));
    let another = |name| Some((name, "another-system"));
    let cases: Vec<(Case, Then)> = vec![
        // Without a choice, everything is as it was left.
        (
            Case("plain", None, "new", "new", Home, false),
            ("blender", false, false, BLENDER, None),
        ),
        (
            Case("edited", None, "new", "new", Edited, false),
            ("blender", false, true, EDITED, None),
        ),
        (
            Case(
                "on a visit",
                None,
                "old",
                "old",
                Visit("krita", "new", "old"),
                false,
            ),
            ("krita", true, false, KRITA, None),
        ),
        // An update that didn't start: the profile stays the newer one, and the apps are those for the system that runs.
        (
            Case("didn't start", None, "old", "new", Home, false),
            ("blender", false, false, BLENDER_OLD, None),
        ),
        // The menu.
        (
            Case("earlier", Some(2), "old", "new", Home, false),
            ("krita", true, false, KRITA, chosen("krita")),
        ),
        (
            Case("earlier still", Some(1), "old", "new", Home, false),
            ("first", true, false, FIRST, chosen("first")),
        ),
        (
            Case("earlier, edited", Some(2), "old", "new", Edited, false),
            ("krita", true, false, KRITA, chosen("krita")),
        ),
        (
            Case("the present one", Some(3), "new", "new", Home, false),
            ("blender", false, false, BLENDER, chosen("blender")),
        ),
        (
            Case("without the edit", Some(3), "new", "new", Edited, false),
            ("blender", true, false, BLENDER, chosen("blender")),
        ),
        (
            Case("as it was left", Some(0), "new", "new", Edited, false),
            ("blender", false, true, EDITED, None),
        ),
        (
            Case(
                "on to another",
                Some(1),
                "old",
                "old",
                Visit("krita", "new", "old"),
                false,
            ),
            ("first", true, false, FIRST, chosen("first")),
        ),
        (
            Case(
                "where it is",
                Some(2),
                "old",
                "old",
                Visit("krita", "new", "old"),
                false,
            ),
            ("krita", true, false, KRITA, None),
        ),
        (
            Case(
                "where it is, once",
                Some(2),
                "old",
                "new",
                Visit("krita", "new", "old"),
                false,
            ),
            ("krita", true, false, KRITA, chosen("krita")),
        ),
        (
            Case(
                "back by name",
                Some(3),
                "new",
                "old",
                Visit("krita", "new", "old"),
                false,
            ),
            ("blender", false, false, BLENDER, chosen("blender")),
        ),
        (
            Case(
                "back",
                Some(0),
                "new",
                "old",
                VisitEdited("krita", "new", "old"),
                false,
            ),
            ("blender", false, true, EDITED, chosen("blender")),
        ),
        // Not what the number stands for, and a number of nobody.
        (
            Case("another system", Some(2), "new", "new", Home, false),
            ("blender", false, false, BLENDER, None),
        ),
        (
            Case("nobody's", Some(77), "old", "new", Home, false),
            ("blender", false, false, BLENDER_OLD, None),
        ),
        // The system of a visit didn't start.
        (
            Case(
                "home again",
                None,
                "new",
                "old",
                Visit("krita", "new", "old"),
                false,
            ),
            ("blender", false, false, BLENDER, another("blender")),
        ),
        (
            Case(
                "home, edited",
                None,
                "new",
                "old",
                VisitEdited("krita", "new", "old"),
                false,
            ),
            ("blender", false, true, EDITED, another("blender")),
        ),
        (
            Case(
                "back, but not there",
                Some(0),
                "old",
                "new",
                VisitEdited("blender", "new", "new"),
                false,
            ),
            ("krita", true, false, KRITA, another("krita")),
        ),
        (
            Case(
                "the newest with it",
                None,
                "old",
                "new",
                VisitEdited("blender", "new", "new"),
                false,
            ),
            ("krita", true, false, KRITA, another("krita")),
        ),
        // The way to a version with another system was interrupted before the profile had moved.
        (
            Case(
                "it never left",
                None,
                "old",
                "new",
                Visit("first", "new", "new"),
                false,
            ),
            ("first", true, false, FIRST, None),
        ),
        // Nobody has signed in since the last choice.
        (
            Case(
                "nobody came",
                None,
                "new",
                "new",
                Visit("krita", "new", "old"),
                true,
            ),
            ("blender", false, false, BLENDER, None),
        ),
        (
            Case(
                "nobody came, edited",
                None,
                "new",
                "new",
                VisitEdited("krita", "new", "old"),
                true,
            ),
            ("blender", false, true, EDITED, None),
        ),
        (
            Case(
                "nobody came, same system",
                None,
                "new",
                "new",
                Visit("krita", "new", "new"),
                true,
            ),
            ("blender", false, false, BLENDER, None),
        ),
        (
            Case(
                "chosen again",
                Some(2),
                "old",
                "new",
                Visit("krita", "new", "old"),
                true,
            ),
            ("krita", true, false, KRITA, chosen("krita")),
        ),
        (
            Case(
                "another one",
                Some(1),
                "old",
                "new",
                Visit("krita", "new", "old"),
                true,
            ),
            ("first", true, false, FIRST, chosen("first")),
        ),
    ];
    for (case, then) in cases {
        let Case(what, number, booted, by_default, at, nobody_came) = case;
        let off = Off::new();
        off.keep("new", &["firefox", "gimp"]);
        let edit = || {
            off.edit(&["firefox", "gimp"]);
            off.apps_are("new", &["firefox", "gimp"]);
        };
        let visit = |name: &str, home: &str, to: &str| {
            off.visits(name, home, to);
            if nobody_came {
                let last = json!({"boot": "last", "went-to": off.commit(name), "why": "chosen", "told": false});
                off.state("arrival.json", &last);
            }
        };
        match at {
            Home => {}
            Edited => edit(),
            Visit(name, home, to) => visit(name, home, to),
            VisitEdited(name, home, to) => {
                edit();
                visit(name, home, to);
            }
        }
        // A newer Doma writes something down as well.
        let mut last = off.arrival();
        last["later"] = 7.into();
        off.state("arrival.json", &last);
        let was_a_visit = matches!(at, Visit(..) | VisitEdited(..)) && !nobody_came;
        off.chooses(number);
        off.starts(booted, by_default);
        off.arrives("this");
        let (version, is_visit, is_edited, set) = off.found();
        let arrival = off.arrival();
        let went = arrival["went-to"].as_str().map(|id| {
            let name = APPS.iter().find(|(name, _)| off.commit(name) == id);
            (name.unwrap().0, arrival["why"].as_str().unwrap())
        });
        let found = (&*version, is_visit, is_edited, &*set, went);
        assert_eq!(found, then, "{what}: {arrival}");
        assert_eq!(
            (&arrival["boot"], &arrival["later"]),
            (&json!("this"), &json!(7))
        );
        assert_eq!(arrival["problem"], Value::Null, "{what}");
        assert_eq!(arrival["told"], went.is_none(), "{what}");
        if is_visit {
            let origin = Origin::read(&off.places).unwrap();
            assert_eq!(
                origin.to,
                Some(off.system(if what.starts_with("on to") {
                    "old"
                } else {
                    booted
                })),
                "{what}"
            );
            if !was_a_visit {
                // Return leads to what starts by default, wherever this start has led.
                let number = if by_default == "old" { 1 } else { 2 };
                assert_eq!(origin.generation, Some(number), "{what}");
                assert_eq!(origin.system, Some(off.system(by_default)), "{what}");
                assert_eq!(origin.running.setup.name, "Studio");
            }
        }
        // It is done, and doesn't do it again.
        let before = (
            off.found(),
            fs::read(off.places.state.join("arrival.json")).unwrap(),
        );
        off.chooses(Some(1));
        off.starts("old", "old");
        off.arrives("this");
        assert_eq!(
            (
                off.found(),
                fs::read(off.places.state.join("arrival.json")).unwrap()
            ),
            before,
            "{what}"
        );
        // Nothing of what the owner had is gone.
        off.git(&["fsck", "--strict"]);
        if is_visit {
            off.repository().end_visit().unwrap();
        }
        let text = fs::read_to_string(off.places.profile.join("doma.toml")).unwrap();
        let had_edit = matches!(at, Edited | VisitEdited(..));
        let wanted = if had_edit {
            profile(&["firefox", "gimp"])
        } else {
            profile(APPS[2].1)
        };
        assert_eq!(text, wanted, "{what}");
    }
}

#[test]
fn a_switch_is_no_start() {
    let off = Off::new();
    off.chooses(Some(2));
    off.starts("old", "new");
    // The new system brings this unit along for the first time.
    relink(&off.system("new"), &off.places.system);
    off.arrives("this");
    assert_eq!(off.arrival(), Value::Null);
    assert_eq!(off.found().0, "blender");
    fs::remove_file(off.places.system.with_file_name("booted-system")).unwrap();
    off.arrives("this");
    assert_eq!(off.arrival(), Value::Null);
}

/// Whatever is wrong with the profile: nothing is made, nothing is lost, and there are apps for the system that runs.
#[test]
fn whatever_the_profile_is_there_are_apps() {
    type Breaks = fn(&Off);
    let old = "blender-firefox-krita-of-old";
    // Its set, or else the one of the system that counted last.
    let last = "firefox-of-old";
    let why = "Doma couldn't go to \"first\", which was chosen before the start.";
    let cases: [(&str, Breaks, &str, Option<&str>); 8] = [
        (
            "gone",
            |off| fs::remove_dir_all(&off.places.profile).unwrap(),
            last,
            None,
        ),
        (
            "without versions",
            |off| fs::remove_dir_all(off.places.profile.join(".git")).unwrap(),
            old,
            None,
        ),
        (
            "not a repository any more",
            |off| {
                fs::remove_dir_all(off.places.profile.join(".git")).unwrap();
                fs::create_dir(off.places.profile.join(".git")).unwrap();
            },
            last,
            Some("Git can't find the versions of your profile any more."),
        ),
        (
            "in the middle of a merge",
            |off| {
                fs::write(
                    off.places.profile.join(".git/MERGE_HEAD"),
                    off.commit("first"),
                )
                .unwrap()
            },
            last,
            Some("merge"),
        ),
        (
            "the version is gone",
            |off| {
                let notes = off.places.state.join("versions.json");
                let text = fs::read_to_string(&notes).unwrap();
                fs::write(notes, text.replace(&off.commit("first"), &"a".repeat(40))).unwrap();
            },
            last,
            Some("aaaa"),
        ),
        (
            "the system by default says nothing",
            |off| fs::remove_file(off.system("new").join("doma/setup.json")).unwrap(),
            last,
            Some("doesn't say what is in it"),
        ),
        (
            "damaged notes",
            |off| off.write(&off.places.state.join("versions.json"), "{\"notes\": [{"),
            old,
            None,
        ),
        (
            "nothing can be written",
            |off| {
                off.state("arrival.json", &json!({"boot": "last"}));
                fs::set_permissions(&off.places.state, fs::Permissions::from_mode(0o500)).unwrap();
            },
            last,
            None,
        ),
    ];
    for (what, breaks, set, problem) in cases {
        let off = Off::new();
        // Of the old system, this set has counted last.
        let lines = off.places.state.join("app-sets.json");
        let mut known: Value = serde_json::from_slice(&fs::read(&lines).unwrap()).unwrap();
        for line in known.as_object_mut().unwrap().values_mut() {
            let is_it = line["set"] == json!(off.set("old", APPS[0].1));
            line["used"] = if is_it {
                "2026-12-26T00:00:00Z"
            } else {
                "2026-12-25T00:00:00Z"
            }
            .into();
        }
        fs::write(&lines, known.to_string()).unwrap();
        off.chooses(Some(1));
        off.starts("old", "new");
        breaks(&off);
        let had = off.places.profile.join(".git").exists();
        let before = fs::read(off.places.profile.join("doma.toml")).ok();
        off.arrives("this");
        assert_eq!(
            fs::read(off.places.profile.join("doma.toml")).ok(),
            before,
            "{what}"
        );
        let there = sets::link(&off.places).canonicalize().unwrap();
        assert_eq!(
            there.file_name().unwrap().to_str().unwrap()[33..],
            *set,
            "{what}"
        );
        assert!(Origin::read(&off.places).is_none(), "{what}");
        let arrival = off.arrival();
        match problem {
            None => assert_eq!(arrival["problem"], Value::Null, "{what}"),
            Some(problem) => {
                let said = arrival["problem"].as_str().unwrap();
                assert!(
                    said.starts_with(why) && said.contains(problem),
                    "{what}: {said}"
                );
                assert_eq!(
                    (&arrival["told"], &arrival["went-to"]),
                    (&json!(false), &Value::Null)
                );
            }
        }
        // No repository where there was none, and nothing in one that is broken.
        let git = off.places.profile.join(".git");
        assert_eq!(git.exists(), had, "{what}");
        if what == "not a repository any more" {
            let files = fs::read_dir(git)
                .unwrap()
                .map(|file| file.unwrap().file_name());
            assert_eq!(files.collect::<Vec<_>>(), ["doma.lock"], "{what}");
        }
        let _ = fs::set_permissions(&off.places.state, fs::Permissions::from_mode(0o700));
    }
}

#[test]
fn a_profile_that_cant_be_read_is_put_aside_like_every_edit() {
    let off = Off::new();
    let broken = format!("{}\n[softw", profile(&["gimp"]));
    off.write(&off.places.profile.join("doma.toml"), &broken);
    // Nobody says which apps are wanted, so it stays with those of its system.
    off.starts("new", "new");
    off.arrives("first");
    assert_eq!(
        off.found(),
        (
            "blender".into(),
            false,
            true,
            "blender-firefox-krita-of-new".into()
        )
    );
    off.chooses(Some(2));
    off.starts("old", "new");
    off.arrives("second");
    assert_eq!(
        off.found(),
        ("krita".into(), true, false, "firefox-krita-of-old".into())
    );
    off.repository().end_visit().unwrap();
    assert_eq!(
        fs::read_to_string(off.places.profile.join("doma.toml")).unwrap(),
        broken
    );
}

/// The set for the apps of the profile and the system that runs isn't on the disk.
#[test]
fn without_the_right_set_the_next_best_one_counts() {
    let wanted = APPS[2].1;
    let start = |how: &dyn Fn(&Off)| {
        let off = Off::new();
        off.lose("old", wanted);
        for (_, apps) in APPS {
            off.lose("new", apps);
        }
        how(&off);
        off.starts("old", "new");
        off.arrives("this");
        off.found().3
    };
    let inside = |off: &Off, apps: &[&str]| {
        off.keep("inside", apps);
        symlink(off.set("inside", apps), off.system("old").join("doma/apps")).unwrap();
    };
    // `inside` isn't a system. It only has a maker of its own, so nobody takes its sets for those of another one.
    let with_inside = |off: &Off, apps: &[&str]| {
        fs::create_dir_all(off.system("inside").join("doma")).unwrap();
        let maker = off.store("inside-make-apps.nix");
        fs::write(&maker, "").unwrap();
        symlink(maker, off.system("inside").join("doma/make-apps.nix")).unwrap();
        inside(off, apps);
    };
    // One of the same system stays, whatever is in it.
    assert_eq!(
        start(&|off| off.apps_are("old", APPS[0].1)),
        "firefox-of-old"
    );
    // So does one of another system with just the wanted apps.
    assert_eq!(
        start(&|off| off.apps_are("new", wanted)),
        "blender-firefox-krita-of-new"
    );
    let other = |off: &Off| off.apps_are("new", APPS[1].1);
    // The system has brought exactly those.
    let found = start(&|off| {
        other(off);
        with_inside(off, wanted);
    });
    assert_eq!(found, "blender-firefox-krita-of-inside");
    // The one that this system had last.
    let found = start(&|off| {
        other(off);
        with_inside(off, &["gimp"]);
        off.lose("old", APPS[0].1);
    });
    assert_eq!(found, "firefox-krita-of-old");
    // Nothing else is there.
    let found = start(&|off| {
        other(off);
        with_inside(off, &["gimp"]);
        off.lose("old", APPS[0].1);
        off.lose("old", APPS[1].1);
    });
    assert_eq!(found, "gimp-of-inside");
    let found = start(&|off| {
        other(off);
        off.lose("old", APPS[0].1);
        off.lose("old", APPS[1].1);
    });
    assert_eq!(found, "firefox-krita-of-new");
}

/// A set that came with the system gets a root before the link leads there. The next system doesn't have it.
#[test]
fn a_set_from_the_system_is_kept() {
    let off = Off::new();
    for (_, apps) in APPS {
        off.lose("old", apps);
    }
    off.apps_are("new", APPS[1].1);
    symlink(
        off.set("old", APPS[2].1),
        off.system("old").join("doma/apps"),
    )
    .unwrap();
    off.starts("old", "new");
    off.arrives("this");
    assert_eq!(off.found().3, "blender-firefox-krita-of-old");
    assert_eq!(
        sets::rooted(&off.places)
            .iter()
            .filter(|(_, set, _)| *set == off.set("old", APPS[2].1))
            .count(),
        1
    );
}

/// Somebody else holds the repository, and never lets go of it.
#[test]
fn it_never_waits_for_ever() {
    let off = Off::new();
    let krita = off.repository();
    drop(krita);
    let lock = fs::File::open(off.places.profile.join(".git/doma/lock")).unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive).unwrap();
    off.chooses(Some(2));
    off.starts("old", "new");
    arrive(&off.places, "this", Duration::from_millis(100));
    let arrival = off.arrival();
    let why = "Doma couldn't go to \"krita\", which was chosen before the start. It took too long.";
    assert_eq!(
        (&arrival["problem"], &arrival["told"]),
        (&json!(why), &json!(false))
    );
    // The apps of that version are there all the same.
    let set = sets::link(&off.places).canonicalize().unwrap();
    assert_eq!(set, off.set("old", APPS[1].1));
}

/// Kills the real program after its first call of Git, after the second, and so on. Whoever comes next finds one version and one
/// whole set, and a start without a choice leads back to where it was.
#[test]
fn a_kill_at_any_moment_leaves_one_version() {
    let mut kills = 0;
    let mut ended_there = 0;
    for stop in 1.. {
        let off = Off::new();
        off.keep("new", &["firefox", "gimp"]);
        off.edit(&["firefox", "gimp"]);
        off.apps_are("new", &["firefox", "gimp"]);
        off.chooses(Some(2));
        off.starts("old", "new");
        let ended = off.killed_after(stop);
        let is_there = off.repository().overview().unwrap();
        let is_there = is_there.visiting.as_ref() == Some(&off.commit("krita"));
        if ended.status.success() {
            assert_eq!(
                off.found(),
                ("krita".into(), true, false, "firefox-krita-of-old".into())
            );
            break;
        }
        assert_eq!(ended.status.signal(), Some(9), "{ended:?}");
        kills += 1;
        ended_there += usize::from(is_there);
        let set = sets::link(&off.places).canonicalize().unwrap();
        assert!(Set::at(&set).is_some(), "{stop}");
        // Whoever signs in now finds where the version is that they have chosen, or that it isn't there.
        let arrival = off.arrival();
        if is_there {
            assert_eq!(arrival["went-to"], json!(off.commit("krita")), "{stop}");
            assert_eq!(arrival["told"], false, "{stop}");
        }
        // Nobody signs in. The next start is the usual one.
        off.chooses(None);
        off.starts("new", "new");
        off.arrives("next");
        let home = ("blender".into(), false, true, "firefox-gimp-of-new".into());
        assert_eq!(off.found(), home, "{stop}: {arrival}");
        assert_eq!(
            fs::read_to_string(off.places.profile.join("doma.toml")).unwrap(),
            profile(&["firefox", "gimp"])
        );
        off.git(&["fsck", "--strict"]);
    }
    assert!(
        kills > 10 && ended_there > 0 && ended_there < kills,
        "{kills}, {ended_there}"
    );
}

/// The owner has signed in on a visit, and that is where the computer starts by default. Then something else is chosen in the menu,
/// and nobody signs in.
#[test]
fn without_a_sign_in_a_start_leads_back_to_the_visit() {
    for edited in [false, true] {
        for (number, booted) in [(0, "new"), (1, "old"), (3, "new")] {
            let off = Off::new();
            if edited {
                off.edit(&["firefox", "gimp"]);
            }
            off.visits("krita", "new", "old");
            off.apps_are("old", APPS[1].1);
            let last = json!({"boot": "last", "went-to": off.commit("krita"), "why": "chosen", "told": true});
            off.state("arrival.json", &last);
            let where_it_was = || (off.found(), Origin::read(&off.places));
            let before = where_it_was();
            // Twice, to see that the first start which leads back is no other place to go back to.
            for round in ["one", "two"] {
                off.chooses(Some(number));
                off.starts(booted, "old");
                off.arrives(&format!("chosen {round}"));
                assert_ne!(off.found(), before.0, "{number}");
                off.chooses(None);
                off.starts("old", "old");
                off.arrives(&format!("next {round}"));
                assert_eq!(where_it_was(), before, "{number}: {}", off.arrival());
                assert_eq!(off.arrival()["told"], true);
            }

            // Another choice instead of that start, and again nobody comes.
            off.chooses(Some(number));
            off.starts(booted, "old");
            off.arrives("chosen");
            off.chooses(Some(3));
            off.starts("new", "old");
            off.arrives("chosen again");
            assert_eq!(off.found().0, "blender");
            off.chooses(None);
            off.starts("old", "old");
            off.arrives("next");
            assert_eq!(where_it_was(), before, "{number}: {}", off.arrival());
            off.git(&["fsck", "--strict"]);
            // Return still leads to everything that was there.
            off.repository().end_visit().unwrap();
            let text = fs::read_to_string(off.places.profile.join("doma.toml")).unwrap();
            let home: &[&str] = if edited {
                &["firefox", "gimp"]
            } else {
                APPS[2].1
            };
            assert_eq!(text, profile(home));
        }
    }
}

/// The same with a kill after each call of Git, on the way there. Nobody ends up at a version that nobody has chosen.
#[test]
fn a_kill_on_the_way_from_a_visit_leads_back_to_it() {
    let mut kills = 0;
    for stop in 1.. {
        let off = Off::new();
        off.visits("first", "new", "old");
        off.apps_are("old", APPS[0].1);
        let before = (off.found(), Origin::read(&off.places));
        off.chooses(Some(3));
        off.starts("new", "old");
        if off.killed_after(stop).status.success() {
            assert_eq!(off.found().0, "blender");
            break;
        }
        kills += 1;
        off.chooses(None);
        off.starts("old", "old");
        off.arrives("next");
        let after = (off.found(), Origin::read(&off.places));
        assert_eq!(after, before, "{stop}: {}", off.arrival());
        off.git(&["fsck", "--strict"]);
    }
    assert!(kills > 10, "{kills}");
}

/// The number of versions doesn't matter, also if it has to look for the newest one with this system.
#[test]
fn a_long_history_takes_no_longer() {
    let to_the_first = |off: &Off| {
        off.edit(&["firefox"]);
        off.chooses(Some(1));
        off.starts("old", "new");
        let before = std::time::Instant::now();
        off.arrives("this");
        let took = before.elapsed();
        assert_eq!(off.found().0, "first");
        took
    };
    let short = to_the_first(&Off::new());
    let off = Off::new();
    let mut stream = String::from("reset refs/heads/main\n");
    let text = profile(APPS[2].1);
    for number in 0..1000 {
        let message = format!("Version {number}");
        let text = format!("{text}# {number}\n");
        stream += &format!(
            "commit refs/heads/main\ncommitter A <a@b> {} +0000\ndata {}\n{message}\n{}M 100644 inline doma.toml\ndata {}\n{text}\n",
            1_800_000_000 + number,
            message.len(),
            if number == 0 {
                format!("from {}\n", off.commit("blender"))
            } else {
                String::new()
            },
            text.len(),
        );
    }
    let mut import = Command::new("git")
        .current_dir(&off.places.profile)
        .args(["fast-import", "--quiet"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut import.stdin.take().unwrap(), stream.as_bytes()).unwrap();
    assert!(import.wait().unwrap().success());
    off.git(&["reset", "--quiet", "--hard"]);
    let took = to_the_first(&off);
    println!("There: {took:?}");
    // The system of the visit doesn't start: the newest version with another one has to be found.
    let mut origin = Origin::read(&off.places).unwrap();
    origin.to = Some(off.system("new"));
    origin.system = Some(off.system("new"));
    origin.write(&off.places).unwrap();
    let notes = off.places.state.join("versions.json");
    let mut noted: Value = serde_json::from_slice(&fs::read(&notes).unwrap()).unwrap();
    noted["notes"][0]["system"] = json!(off.system("new"));
    fs::write(notes, noted.to_string()).unwrap();
    off.state("arrival.json", &json!({"boot": "this", "told": true}));
    off.chooses(None);
    let before = std::time::Instant::now();
    off.arrives("next");
    println!("Another one: {:?}", before.elapsed());
    assert_eq!(off.found().0, "krita");
    // Somebody else may keep the computer busy, now or before.
    let short = short.max(to_the_first(&Off::new()));
    println!("With three versions: {short:?}");
    assert!(took < 5 * short + Duration::from_secs(5), "{took:?}");
}
