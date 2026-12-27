//! `doma profile`, `include` and `exclude` on the files alone, as in CI, and through a service on a bus.

mod common;

use common::{Bus, Computer, STUDIO, examples};
use serde_json::json;
use std::fs;

#[test]
fn one_added_app_is_one_added_line() {
    let computer = Computer::with_profile();
    let done = computer
        .doma(&["profile", "add", "software.apps", "blender", "--json"])
        .ok();
    assert_eq!(
        done.json(),
        json!({"changed": true, "activation": "rebuild", "files": ["doma.toml"]})
    );
    let expected = STUDIO.replace(
        "  \"firefox\",  # the web\n",
        "  \"firefox\",  # the web\n  \"blender\",\n",
    );
    assert_eq!(computer.profile(), expected);
    // Once more is nothing, and that's fine.
    let again = computer
        .doma(&["profile", "add", "software.apps", "blender", "--json"])
        .ok();
    assert_eq!(again.json()["changed"], false);
    computer
        .doma(&["profile", "remove", "software.apps", "blender"])
        .ok();
    assert_eq!(computer.profile(), STUDIO);
}

#[test]
fn values_need_no_toml() {
    let computer = Computer::with_profile();
    computer.write("home/.config/doma/assets/harbor.jpg", "a picture");
    let get = |key: &str| computer.doma(&["profile", "get", key]).ok().out;
    computer
        .shell("doma profile set appearance.wallpaper '{ file = \"assets/harbor.jpg\", fit = \"fill\" }'")
        .ok();
    for (key, value) in [
        ("appearance.wallpaper.fit", "center"),
        ("services.printing", "true"),
        ("system.time-zone", "Europe/Berlin"),
        ("night-light.from", "21:00"),
    ] {
        computer.doma(&["profile", "set", key, value]).ok();
        assert_eq!(get(key), format!("{value}\n"), "{key}");
    }
    computer
        .doma(&["profile", "unset", "services.printing"])
        .ok();
    assert_eq!(get("services.printing"), "false\n");
    computer
        .shell("doma profile add shortcut super+b --open firefox")
        .ok();
    let shortcut = computer
        .doma(&["profile", "get", "shortcut.Super+B", "--json"])
        .ok();
    assert_eq!(
        shortcut.json(),
        json!({"keys": "Super+B", "open": "firefox"})
    );
    computer
        .doma(&["profile", "remove", "shortcut", "Super+B"])
        .ok();
    computer
        .doma(&["profile", "add", "network.open-ports", "8080"])
        .ok();
    assert_eq!(get("network.open-ports"), "8080\n");
    computer
        .doma(&["profile", "remove", "network.open-ports", "8080"])
        .ok();
    computer
        .doma(&["profile", "add", "startup", "--run", "sync notes"])
        .ok();
    let startup = computer.doma(&["profile", "get", "startup", "--json"]).ok();
    assert_eq!(startup.json(), json!([{"run": "sync notes"}]));
}

#[test]
fn a_picture_from_elsewhere_comes_into_the_profile() {
    let computer = Computer::with_profile();
    computer.write("home/Pictures/harbor.jpg", "a picture");
    let set =
        "doma profile set appearance.wallpaper \"{ file = \\\"$HOME/Pictures/harbor.jpg\\\" }\"";
    computer.shell(set).ok();
    let copy = "home/.config/doma/assets/harbor.jpg";
    assert_eq!(computer.read(copy), "a picture");
    assert!(computer.profile().contains("file = \"assets/harbor.jpg\""));
    // The same one again needs no second copy. Another one gets a name of its own, and takes the place of the first, whose copy
    // no setting names any more.
    computer.shell(set).ok();
    computer.write("home/Pictures/harbor.jpg", "another picture");
    computer.shell(set).ok();
    assert_eq!(
        computer.read("home/.config/doma/assets/harbor-2.jpg"),
        "another picture"
    );
    assert_eq!(
        fs::read_dir(computer.path("home/.config/doma/assets"))
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn folders_are_named_as_the_shell_gives_them() {
    let computer = Computer::with_profile();
    fs::create_dir_all(computer.path("home/Sample/Projects")).unwrap();
    let state = |line: &str| computer.shell(line).ok().out;
    assert_eq!(state("doma profile folder ~/Sample"), "temporary\n");
    computer
        .shell("doma profile add keep.folders ~/Sample")
        .ok();
    assert!(computer.profile().contains("\n  \"~/Sample\",\n"));
    assert_eq!(state("doma profile folder ~/Sample"), "persistent\n");
    assert_eq!(
        state("doma profile folder '~/Sample/Projects'"),
        "inherited from ~/Sample\n"
    );
    assert_eq!(
        state("cd Sample && doma profile folder Projects/../Projects/"),
        "inherited from ~/Sample\n"
    );
    let json = computer
        .shell("doma profile folder ~/Sample/Projects --json")
        .ok()
        .json();
    assert_eq!(
        json,
        json!({"path": "~/Sample/Projects", "state": "inherited", "from": "~/Sample",
               "included": false, "encrypted": false, "until-reboot": false})
    );
    let inherited = computer.shell("doma profile stop-keeping ~/Sample/Projects --json");
    assert_eq!((inherited.exit, inherited.error().as_str()), (3, "refused"));
    computer.shell("doma profile stop-keeping ~/Sample").ok();
    assert_eq!(computer.profile(), STUDIO);
    let outside = computer.shell("doma profile folder /etc --json");
    assert_eq!((outside.exit, outside.error().as_str()), (7, "bad-folder"));
    // Without the helper that moves files, the rule is all there is to it, and nobody should believe more.
    let keep = computer.shell("doma profile keep ~/Sample --json").ok();
    assert_eq!(keep.json()["state"], "done");
    assert!(keep.err.contains("No files were moved"), "{}", keep.err);
    assert_eq!(state("doma profile folder ~/Sample"), "persistent\n");
    let missing = computer.shell("doma profile keep ~/Nowhere --json");
    assert_eq!((missing.exit, missing.error().as_str()), (4, "not-found"));
}

#[test]
fn several_computers() {
    let computer = Computer::with_profile();
    computer.write(
        "home/.config/doma/hosts/desktop/doma.toml",
        "[system]\ntime-zone = \"Europe/Berlin\"\n",
    );
    computer.write(
        "home/.config/doma/hosts/thinkpad/doma.toml",
        "[software]\napps = [\n  \"mpv\",\n]\n",
    );
    let get = |arguments: &[&str]| {
        computer
            .doma(&[&["profile", "get"], arguments].concat())
            .ok()
            .out
    };
    assert_eq!(get(&["system.time-zone"]), "Europe/Berlin\n");
    assert_eq!(
        get(&["system.time-zone", "--computer", "thinkpad"]),
        "Europe/Lisbon\n"
    );
    // A value of its own stays its own.
    computer
        .doma(&["profile", "set", "system.time-zone", "Europe/Paris"])
        .ok();
    assert_eq!(
        get(&["system.time-zone", "--computer", "thinkpad"]),
        "Europe/Lisbon\n"
    );
    assert_eq!(computer.profile(), STUDIO);
    computer
        .doma(&["profile", "add", "software.apps", "blender", "--here"])
        .ok();
    let own = computer.read("home/.config/doma/hosts/desktop/doma.toml");
    assert!(own.contains("\"blender\""), "{own}");
    computer
        .doma(&[
            "profile",
            "add",
            "software.apps",
            "krita",
            "--only",
            "desktop,thinkpad",
        ])
        .ok();
    assert!(computer.profile().contains("\"krita\""));
    let unknown = computer.doma(&[
        "profile",
        "add",
        "software.apps",
        "gimp",
        "--only",
        "thinkpat",
        "--json",
    ]);
    assert_eq!(
        (unknown.exit, unknown.error().as_str()),
        (7, "unknown-computer")
    );
    assert!(unknown.out.contains("Did you mean"), "{}", unknown.out);
}

#[test]
fn changes_come_together_or_not_at_all() {
    let computer = Computer::with_profile();
    let changes = json!([
        {"do": "add-app", "app": "blender"},
        {"do": "set", "key": "system.kernel", "value": "newest"},
    ]);
    let bad = computer.doma_reading(&changes.to_string(), &["profile", "apply", "-", "--json"]);
    assert_eq!(bad.exit, 7, "{}", bad.out);
    assert_eq!(computer.profile(), STUDIO);
    let good = changes.to_string().replace("newest", "latest");
    computer
        .doma_reading(&good, &["profile", "apply", "-"])
        .ok();
    assert!(computer.profile().contains("kernel = \"latest\""));
    let nonsense = computer.doma_reading("{", &["profile", "apply", "-", "--json"]);
    assert_eq!((nonsense.exit, nonsense.error().as_str()), (3, "refused"));
}

#[test]
fn check_finds_every_mistake_and_needs_no_bus() {
    let computer = Computer::with_profile();
    computer.doma(&["profile", "check"]).ok();
    computer.write(
        "home/other/doma.toml",
        "schema = 1\nname = \"Other\"\nbuild = \"1.0\"\n\n[appearance]\n# A typo in the next line.\nwallpapper = \"x\"\n\n[system]\nkernel = 3\n",
    );
    let bad = computer.doma(&["profile", "check", "other", "--json"]);
    assert_eq!(bad.exit, 7);
    let problems = &bad.json()["problems"];
    assert_eq!(
        (bad.json()["ok"].clone(), problems.as_array().unwrap().len()),
        (json!(false), 2)
    );
    assert_eq!(problems[0]["code"], "unknown-key");
    let said = computer.doma(&["profile", "check", "other/doma.toml"]).err;
    assert!(
        said.starts_with(
            "doma.toml:7: unknown key \"wallpapper\" in [appearance]. Did you mean \"wallpaper\"?\n"
        ),
        "{said}"
    );
    // Something else to begin with, and a notice that stops nobody.
    computer.write("home/other/fine.toml", "schema = 1\nname = \"Fine\"\nbuild = \"1.0\"\n\n[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"\n");
    let fine = computer
        .doma(&[
            "profile",
            "check",
            "other",
            "--entry",
            "fine.toml",
            "--json",
        ])
        .ok();
    assert!(
        fine.json()["notices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["code"] == "app-not-here")
    );
    let missing = computer.doma(&["profile", "check", "nowhere", "--json"]);
    assert_eq!((missing.exit, missing.error().as_str()), (4, "not-found"));
}

#[test]
fn mistakes_have_exit_codes() {
    let computer = Computer::with_profile();
    for (line, exit, code) in [
        ("profile get system.kernl", 4, "not-found"),
        ("profile get shortcut.Super+B", 4, "not-found"),
        ("profile set system.kernl latest", 7, "unknown-key"),
        ("profile set services.printing maybe", 7, ""),
        ("profile add system.kernel latest", 3, "unsupported"),
        ("profile visit 0123456789", 4, "not-found"),
        ("profile end-visit", 3, "refused"),
        ("profile push", 4, "no-repository"),
        ("profile activate 12", 4, "not-found"),
        ("profile activate", 4, "not-found"),
        ("profile build", 9, "unavailable"),
        ("profile open .", 7, "invalid-profile"),
        ("include nowhere.txt", 4, "not-found"),
    ] {
        let answer = computer.shell(&format!("doma {line} --json"));
        assert_eq!(answer.exit, exit, "{line}: {}", answer.out);
        if !code.is_empty() {
            assert_eq!(answer.error(), code, "{line}");
        }
        // Without JSON, a sentence goes where people look and programs don't.
        let said = computer.shell(&format!("doma {line}"));
        assert_eq!((said.exit, said.out.as_str()), (exit, ""), "{line}");
        assert!(said.err.trim_end().contains(' '), "{line}: {}", said.err);
    }
    assert_eq!(computer.shell("doma profile sett x y").exit, 2);
    let nothing = Computer::empty();
    let answer = nothing.doma(&["profile", "show", "--json"]);
    assert_eq!((answer.exit, answer.error().as_str()), (4, "not-found"));
}

#[test]
fn include_and_exclude_as_in_the_docs() {
    let computer = Computer::with_profile();
    computer.write("home/test.txt", "Hello\n");
    computer.write("home/.aws/credentials", "aws_secret_access_key = x\n");
    computer.write("home/Projects/film/contract.pdf", "%PDF");
    computer.write("home/Projects/film/.env", "PASSWORD=hunter2\n");
    let lines = examples("PROFILES.md");
    let [test, credentials, contract] = lines.as_slice() else {
        panic!("{lines:?}")
    };
    let plain = computer.shell(&format!("{test} --json")).ok().json();
    assert_eq!(plain["warnings"], json!([]));
    computer.shell(credentials).ok();
    let film = computer
        .shell("doma include ~/Projects/film --json")
        .ok()
        .json();
    assert_eq!(film["warnings"][0]["kind"], "looks-secret");
    assert_eq!(film["warnings"][0]["path"], "~/Projects/film/.env");
    computer.shell(contract).ok();
    let files = computer.profile();
    let files = files.split_once("[files]\n").unwrap().1;
    for line in [
        "\"~/test.txt\" = { include = true }\n",
        "\"~/.aws/credentials\" = { include = true, encrypted = true }\n",
        "\"~/Projects/film\" = { include = true }\n",
        "\"~/Projects/film/contract.pdf\" = { include = false }\n",
    ] {
        assert!(files.contains(line), "{files}");
    }
    // Including it again leaves it encrypted. Only one switch opens it up.
    computer.shell("doma include ~/.aws/credentials").ok();
    let state = || {
        computer
            .shell("doma profile folder ~/.aws/credentials --json")
            .ok()
            .json()
    };
    assert_eq!(state()["encrypted"], true);
    computer
        .shell("doma include --no-encrypted ~/.aws/credentials")
        .ok();
    assert_eq!(state()["encrypted"], false);
}

#[test]
fn a_large_file_gets_a_warning_and_no_refusal() {
    let computer = Computer::with_profile();
    let film = fs::File::create(computer.path("home/film.mp4")).unwrap();
    film.set_len(11_000_000).unwrap();
    let done = computer.shell("doma include ~/film.mp4 --json").ok().json();
    assert_eq!(done["warnings"][0]["kind"], "large");
    assert!(
        done["warnings"][0]["text"]
            .as_str()
            .unwrap()
            .contains("11 MB")
    );
    assert!(computer.profile().contains("~/film.mp4"));
}

#[test]
fn versions_and_back() {
    let computer = Computer::with_profile();
    computer
        .doma(&["profile", "add", "software.apps", "blender"])
        .ok();
    computer
        .doma(&["profile", "set", "night-light.warmth", "3000"])
        .ok();
    let status = computer.doma(&["profile", "status", "--json"]).ok().json();
    let changes = status["uncommitted"].as_array().unwrap();
    assert_eq!(changes.len(), 2, "{status}");
    let blender = changes
        .iter()
        .find(|c| c["difference"]["key"] == "software.apps.blender")
        .unwrap();
    let id = blender["id"].as_str().unwrap();
    let diff = computer.doma(&["profile", "diff", id]).ok().out;
    assert!(
        diff.contains("+  \"blender\",") && !diff.contains("warmth"),
        "{diff}"
    );
    let version = computer
        .doma(&["profile", "commit", "-m", "Blender", id, "--json"])
        .ok()
        .json();
    let version = version["version"].as_str().unwrap().to_owned();
    // The other change is still there, and another commit takes it.
    assert!(
        computer
            .git(&["show", "HEAD:doma.toml"])
            .contains("blender")
    );
    assert!(!computer.git(&["show", "HEAD:doma.toml"]).contains("warmth"));
    computer.doma(&["profile", "commit"]).ok();
    let versions = computer
        .doma(&["profile", "versions", "--json"])
        .ok()
        .json();
    let messages: Vec<_> = versions
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["message"].clone())
        .collect();
    assert_eq!(
        (messages.len(), &messages[1..]),
        (3, &[json!("Blender"), json!("Start")][..])
    );

    let visit = computer
        .doma(&["profile", "compare", &version[..10], "--json"])
        .ok()
        .json();
    assert_eq!(visit["differences"].as_array().unwrap().len(), 1, "{visit}");
    computer.doma(&["profile", "visit", &version[..10]]).ok();
    assert!(!computer.profile().contains("warmth"));
    let refused = computer.doma(&["profile", "set", "night-light.warmth", "3000", "--json"]);
    assert_eq!((refused.exit, refused.error().as_str()), (6, "on-a-visit"));
    let commit = computer.doma(&["profile", "commit", "--json"]);
    assert_eq!((commit.exit, commit.error().as_str()), (6, "on-a-visit"));
    computer.doma(&["profile", "end-visit"]).ok();
    assert!(computer.profile().contains("warmth = 3000"));
    let clean = computer.doma(&["profile", "diff"]).ok();
    assert_eq!(clean.out, "");
}

#[test]
fn included_files_are_committed_as_they_are_in_the_home_folder() {
    let computer = Computer::with_profile();
    computer.write("home/Projects/film/notes.txt", "Rain\n");
    computer.write("home/Projects/film/.git/config", "[core]\n");
    computer.shell("doma include ~/Projects/film").ok();
    computer.doma(&["profile", "commit", "-m", "Notes"]).ok();
    let files = computer.git(&["ls-files"]);
    assert!(files.contains("home/Projects/film/notes.txt"), "{files}");
    assert!(!files.contains("config"), "{files}");
    // An edit with any program is a change like any other.
    computer.write("home/Projects/film/notes.txt", "Rain and wind\n");
    let diff = computer.doma(&["profile", "diff"]).ok().out;
    assert!(diff.contains("+Rain and wind"), "{diff}");
}

#[test]
fn a_push_reaches_the_repository() {
    let computer = Computer::with_profile();
    let bare = computer.path("remote.git");
    let bare = bare.to_str().unwrap();
    computer.git(&["init", "--quiet", "--bare", "--initial-branch=main", bare]);
    computer.doma(&["profile", "set", "git.private", bare]).ok();
    computer
        .doma(&["profile", "commit", "-m", "A repository"])
        .ok();
    let job = computer.doma(&["profile", "push", "--json"]).ok().json();
    assert_eq!(
        (&job["kind"], &job["state"], &job["result"]),
        (&json!("push"), &json!("done"), &json!({"versions": 2}))
    );
    let head = computer.git(&["rev-parse", "HEAD"]);
    assert_eq!(
        computer.git(&["--git-dir", bare, "rev-parse", "main"]),
        head
    );
    // Another computer was faster.
    let other = computer.path("other");
    computer.git(&["clone", "--quiet", bare, other.to_str().unwrap()]);
    fs::write(other.join("note.txt"), "x").unwrap();
    let there = other.to_str().unwrap();
    computer.git(&["-C", there, "add", "--all"]);
    computer.git(&[
        "-C",
        there,
        "commit",
        "--quiet",
        "--message",
        "From the thinkpad",
    ]);
    computer.git(&["-C", there, "push", "--quiet"]);
    computer
        .doma(&["profile", "set", "services.printing", "true"])
        .ok();
    computer.doma(&["profile", "commit"]).ok();
    let late = computer.doma(&["profile", "push", "--json"]);
    assert_eq!((late.exit, late.error().as_str()), (6, "needs-changes"));
    computer.doma(&["profile", "look"]).ok();
    let incoming = computer
        .doma(&["profile", "incoming", "--json"])
        .ok()
        .json();
    assert_eq!(incoming["versions"].as_array().unwrap().len(), 1);
    computer.doma(&["profile", "get-changes"]).ok();
    assert_eq!(computer.read("home/.config/doma/note.txt"), "x");
    computer.doma(&["profile", "push"]).ok();
}

#[test]
fn another_profile_is_only_read_and_never_becomes_a_repository() {
    let computer = Computer::with_profile();
    computer.write("home/example/doma.toml", STUDIO);
    let example = |arguments: &[&str]| {
        computer.doma(&[&["profile", "--profile", "example"], arguments].concat())
    };
    example(&["show"]).ok();
    assert!(
        example(&["status"])
            .ok()
            .out
            .contains("isn't a repository of its own")
    );
    assert_eq!(example(&["versions", "--json"]).error(), "no-repository");
    example(&["set", "services.printing", "true"]).ok();
    assert_eq!(
        example(&["commit", "-m", "x", "--json"]).error(),
        "no-repository"
    );
    assert!(!computer.path("home/example/.git").exists());
    assert!(
        computer
            .read("home/example/doma.toml")
            .contains("printing = true")
    );
    assert_eq!(computer.profile(), STUDIO);
}

#[test]
fn a_new_profile() {
    let computer = Computer::empty();
    fs::remove_file(computer.path("home/.local/state/doma/local.toml")).unwrap();
    computer
        .doma(&["profile", "create", "My desktop", "--computer", "thinkpad"])
        .ok();
    assert_eq!(
        computer.doma(&["profile", "get", "name"]).ok().out,
        "My desktop\n"
    );
    assert_eq!(
        computer.read("home/.local/state/doma/local.toml"),
        "computer = \"thinkpad\"\n"
    );
    let versions = computer
        .doma(&["profile", "versions", "--json"])
        .ok()
        .json();
    assert_eq!(versions.as_array().unwrap().len(), 1);
    let twice = computer.doma(&["profile", "create", "Another", "--computer", "thinkpad"]);
    assert_eq!(twice.exit, 3, "{}", twice.err);
}

#[test]
fn short_words_for_a_look() {
    let computer = Computer::with_profile();
    computer
        .doma(&["profile", "add", "software.apps", "blender"])
        .ok();
    let short = computer.doma(&["status"]).ok().out;
    assert!(short.contains("Blender"), "{short}");
    assert_eq!(short, computer.doma(&["profile", "status"]).ok().out);
    let versions = |word: &str| computer.doma(&["profile", word]).ok().out;
    assert_eq!(versions("history"), versions("versions"));
    // Whoever writes a script finds the codes where the commands are.
    let help = computer.doma(&["--help"]).ok().out;
    assert!(help.contains("Exit codes:"), "{help}");
}

#[test]
fn a_bus_without_doma_changes_nothing() {
    let mut computer = Computer::with_profile();
    computer.bus = Some(Bus::started(computer.dir.path()));
    computer
        .doma(&["profile", "add", "software.apps", "blender"])
        .ok();
    assert!(computer.profile().contains("blender"));
}
