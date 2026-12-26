//! `doma test` and `doma replay`, with a small folder that stands for Doma's source (docs/TESTING.md).

mod common;

use common::{Computer, examples, source};
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Stdio};

/// Keeps a folder on a screen. In this source, there is nothing else to test.
const KEEP: &str = r#"schema = 1
title = "A folder is kept"
fixture = "temporary-home"

[[step]]
do = "run"
command = ["explorer"]
wait-ready = true

[[step]]
do = "click"
target = { role = "folder", name = "Sample" }
button = "right"

[[step]]
do = "click"
target = { id = "explorer.keep-after-restart" }

[[expect]]
do = "wait"
target = { id = "explorer.persistence" }
until = { value = "persistent" }
timeout-ms = 10000

[[expect]]
do = "profile"
key = "keep.folders"
contains = "~/Sample"
"#;

/// Doma's source in the home folder, with everything `doma test` needs. "Compiling" it puts the stand-ins together.
fn with_source() -> Computer {
    let computer = Computer::with_screens();
    let doma = computer.path("home/doma");
    copy(&source().join("profiles"), &doma.join("profiles"));
    copy(
        &source().join("tests/fixtures"),
        &doma.join("tests/fixtures"),
    );
    computer.write("home/doma/tests/cases/explorer/keep.toml", KEEP);
    computer.write("home/doma/README.md", "# Doma\n");
    computer.write(
        "home/doma/crates/look/assets/look.toml",
        "accent = \"#ffcb00\"\n",
    );
    let build = computer.path("build");
    computer.write(
        "home/doma/tests/stage.sh",
        &format!(
            "set -e\nif [ -e broken ]; then echo 'error: nonsense' >&2; exit 1; fi\nrm -rf \"$2\"; mkdir -p \"$2\"; cp -a '{}'/. \"$2/bin\"\nmkdir -p \"$2/share/doma\"; cp -r crates/look/assets \"$2/share/doma/look\"; echo x >> ../compiled\necho \"$2 is done.\"\n",
            build.display()
        ),
    );
    computer
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            copy(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        fs::copy(from, to).unwrap();
    }
}

#[test]
fn a_case_with_the_profile_of_its_fixture() {
    let computer = with_source();
    let result = computer
        .shell("cd doma && doma test --source . --screen --case explorer.keep")
        .ok()
        .json();
    assert_eq!(
        (&result["passed"], &result["cases"][0]["case"]),
        (&json!(true), &json!("explorer.keep"))
    );
    assert!(result["run"].as_str().unwrap().starts_with("run-"));
    assert!(result["snapshot"].as_str().unwrap().starts_with("sha256-"));
    assert!(result["build"].is_string());
    // Nothing is open afterwards, and the result is still there.
    assert_eq!(computer.doma(&["screen", "list"]).ok().json(), json!([]));
    let run = computer
        .path("home/.local/state/doma/runs")
        .join(result["run"].as_str().unwrap());
    assert!(run.join("result.json").is_file());
}

#[test]
fn a_case_with_somebody_elses_profile() {
    let computer = with_source();
    // Amber's folders, and none of her computers. Then one of them.
    let test = |more: &str| {
        let line =
            format!("cd doma && doma test ./profiles/amber --case explorer --keep all {more}");
        computer.shell(&line).ok().json()
    };
    let common = test("");
    let thinkpad = test("--host thinkpad");
    assert_ne!(common["snapshot"], thinkpad["snapshot"]);
    let setup = |result: &Value| {
        let screen = result["screen"].as_str().unwrap();
        let list = computer.doma(&["screen", "list"]).ok().json();
        let info = list
            .as_array()
            .unwrap()
            .iter()
            .find(|info| info["name"] == screen)
            .unwrap()
            .clone();
        let profile = info["profile"].as_str().unwrap().to_owned();
        let shown = computer
            .doma(&["profile", "--profile", &profile, "show", "--json"])
            .ok()
            .json();
        (shown, info["computer"].clone())
    };
    let (shown, _) = setup(&common);
    assert_eq!(shown["name"], "Animation studio");
    assert!(
        shown["keep"]["folders"]
            .as_array()
            .unwrap()
            .contains(&json!("~/Sample"))
    );
    assert!(
        shown["keep"]["folders"]
            .as_array()
            .unwrap()
            .contains(&json!("~/Projects"))
    );
    let (own, computer_name) = setup(&thinkpad);
    assert_eq!(computer_name, "thinkpad");
    assert_ne!(
        own["appearance"]["wallpaper"],
        shown["appearance"]["wallpaper"]
    );
    let unknown =
        computer.shell("cd doma && doma test ./profiles/amber --host thinkpat --case explorer");
    assert_eq!(unknown.exit, 3);
    assert!(unknown.out.contains("thinkpad"), "{}", unknown.out);
}

#[test]
fn a_failure_can_be_replayed_somewhere_else() {
    let computer = with_source();
    let broken = KEEP.replace("contains = \"~/Sample\"", "contains = \"~/Other\"");
    computer.write("home/doma/tests/cases/explorer/keep.toml", &broken);
    let failed = computer.shell("cd doma && doma test --case explorer");
    assert_eq!(failed.exit, 1);
    let failed = failed.json();
    let failure = &failed["cases"][0]["failure"];
    assert_eq!(failure["do"], "profile");
    // There is a screen to look at, and only one, however often somebody tries.
    let again = computer
        .shell("cd doma && doma test --case explorer")
        .json();
    let open = computer.doma(&["screen", "list"]).ok().json();
    assert_eq!(open.as_array().unwrap().len(), 1);
    assert_eq!(open[0]["name"], again["screen"]);
    let failed = again;
    let failure = &failed["cases"][0]["failure"];
    let bundle = failed["bundle"].as_str().unwrap();
    assert_eq!(failure["replay"], format!("doma replay {bundle}"));
    // Everything it came from is gone.
    fs::rename(bundle, computer.path("home/amber-failure.doma")).unwrap();
    fs::remove_dir_all(computer.path("home/doma")).unwrap();
    fs::remove_dir_all(computer.path("home/.local/state/doma/runs")).unwrap();
    let line = examples("TESTING.md")
        .into_iter()
        .find(|line| line.starts_with("doma replay"))
        .unwrap();
    let again = computer.shell(&line);
    assert_eq!(again.exit, 1, "{}", again.err);
    let again = again.json();
    assert_eq!(
        (&again["same-failure"], &again["same-build"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(again["snapshot"], failed["snapshot"]);
    let nothing = computer.shell("doma replay ./nothing.doma");
    assert_eq!((nothing.exit, nothing.error().as_str()), (4, "not-found"));
}

#[test]
fn code_that_doesnt_compile_never_passes() {
    let computer = with_source();
    computer.write("home/doma/broken", "");
    let answer = computer.shell("cd doma && doma test --source . --case explorer");
    assert_eq!((answer.exit, answer.error().as_str()), (8, "build-failed"));
    assert!(answer.err.contains("error: nonsense"), "{}", answer.err);
    let nowhere = computer.shell("doma test --source . --tests doma --case explorer");
    assert_eq!((nowhere.exit, nowhere.error().as_str()), (4, "not-found"));
    let typo = computer.shell("cd doma && doma test --case explorr");
    assert_eq!((typo.exit, typo.error().as_str()), (4, "not-found"));
    assert!(typo.out.contains("Did you mean"), "{}", typo.out);
}

#[test]
fn two_runs_side_by_side() {
    let computer = with_source();
    let first = computer
        .shell("cd doma && doma test --case explorer")
        .ok()
        .json();
    let run = first["run"].as_str().unwrap();
    let same = computer
        .shell(&format!(
            "cd doma && doma test --case explorer --against {run}"
        ))
        .ok()
        .json();
    let difference = &same["against"]["cases"]["explorer.keep"];
    assert_eq!(
        (&difference["picture"], &difference["controls"]),
        (&Value::Null, &json!([]))
    );
    let without = KEEP
        .replace("button = \"right\"", "button = \"left\"")
        .replace(
            "[[step]]\ndo = \"click\"\ntarget = { id = \"explorer.keep-after-restart\" }\n",
            "",
        );
    let without = without.replace("\"persistent\"", "\"temporary\"");
    let without = &without[..without.rfind("[[expect]]").unwrap()];
    computer.write("home/doma/tests/cases/explorer/keep.toml", without);
    let other = computer
        .shell(&format!(
            "cd doma && doma test --case explorer --against {run}"
        ))
        .ok()
        .json();
    let difference = &other["against"]["cases"]["explorer.keep"];
    assert!(!difference["controls"].as_array().unwrap().is_empty());
    assert_eq!(
        difference["profile"]["differences"][0]["key"],
        "keep.folders"
    );
    assert_eq!(
        computer
            .shell("cd doma && doma test --case explorer --against run-x")
            .exit,
        4
    );
}

/// Ends with the test, whatever happens.
struct Watch(Child);

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn every_edit_is_tested_again() {
    let computer = with_source();
    let line = examples("TESTING.md")
        .into_iter()
        .find(|line| line.contains("--watch"))
        .unwrap();
    // The shell steps aside, so that Ctrl+C reaches the command.
    let line = format!("cd doma && exec {line}");
    let bin = Path::new(env!("CARGO_BIN_EXE_doma")).parent().unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    let child = computer
        .clean("sh")
        .env("PATH", format!("{}:{path}", bin.display()))
        .args(["-c", &line])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut watch = Watch(child);
    let mut lines = BufReader::new(watch.0.stdout.take().unwrap()).lines();
    let mut next = || -> Value {
        // It ends by itself if nothing comes: the test runner has a limit.
        serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap()
    };
    let first = next();
    assert_eq!(first["passed"], true, "{first}");
    // Words change nothing. The case does, and so does the profile.
    computer.write("home/doma/README.md", "# Doma OS\n");
    computer.write(
        "home/doma/tests/cases/explorer/keep.toml",
        &KEEP.replace("contains = \"~/Sample\"", "contains = \"~/Other\""),
    );
    let second = next();
    assert_eq!(second["passed"], false, "{second}");
    computer.write("home/doma/tests/cases/explorer/keep.toml", KEEP);
    assert_eq!(next()["passed"], true);
    let profile = computer.read("home/doma/profiles/amber/doma.toml");
    let profile = profile.replace("Animation studio", "Film studio");
    computer.write("home/doma/profiles/amber/doma.toml", &profile);
    let last = next();
    assert_eq!(last["passed"], true);
    assert_ne!(last["snapshot"], first["snapshot"]);
    // Only a color: it is on the same screen a moment later, and nobody has compiled anything.
    let compiled = computer.read("home/compiled");
    computer.write(
        "home/doma/crates/look/assets/look.toml",
        "accent = \"#ff0000\"\n",
    );
    let shown = next();
    assert_eq!(
        (&shown["reloaded"], &shown["screen"]),
        (&json!(true), &last["screen"]),
        "{shown}"
    );
    assert!(Path::new(shown["picture"].as_str().unwrap()).exists());
    assert_eq!(computer.read("home/compiled"), compiled);
    // It doesn't compile any more, so nothing passes.
    computer.write("home/doma/broken", "");
    assert_eq!(next()["error"]["code"], "build-failed");
    let pid = rustix::process::Pid::from_child(&watch.0);
    rustix::process::kill_process(pid, rustix::process::Signal::INT).unwrap();
    assert!(watch.0.wait().unwrap().success());
    assert_eq!(computer.doma(&["screen", "list"]).ok().json(), json!([]));
}

#[test]
fn a_vm_boots_what_was_frozen() {
    use std::os::unix::fs::PermissionsExt;
    let mut computer = with_source();
    computer.write("home/doma/nix/tests/reboot.nix", "{ vm, ... }: { }\n");
    computer.write("home/doma/nix/tests/desktop.nix", "{ vm, ... }: { }\n");
    computer.write("home/doma/nix/tests/broken.nix", "{ vm, ... }: { }\n");
    computer.write("home/doma/nix/tests/lib/default.nix", "{ }\n");
    // Stands for Nix: notes what it was asked for and looks at the source it got.
    computer.write(
        "nix",
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{0}/asked'\ncase \"$*\" in *desktop*) echo 'vm-test-run-doma-desktop> machine: the greeter never came' >&2; exit 1;; *broken*) echo 'error: undefined variable' >&2; exit 1;; esac\necho 'machine: started' >&2\n",
            computer.dir.path().display()
        ),
    );
    let nix = computer.path("nix");
    fs::set_permissions(&nix, fs::Permissions::from_mode(0o755)).unwrap();
    computer
        .more
        .push(("DOMA_NIX".into(), nix.to_str().unwrap().into()));

    let line = examples("TESTING.md")
        .into_iter()
        .find(|line| line.contains("--case reboot"))
        .unwrap();
    let result = computer.shell(&format!("cd doma && {line}")).ok().json();
    assert_eq!(
        (&result["passed"], &result["cases"][0]["case"]),
        (&json!(true), &json!("reboot"))
    );
    let snapshot = result["snapshot"].as_str().unwrap();
    let asked = computer.read("asked");
    // The profile of the caller, and the source as it was frozen with it.
    let frozen = computer
        .path("home/.local/state/doma/snapshots")
        .join(snapshot);
    assert!(
        asked.contains(&format!("folder = \"{}\"", frozen.display())),
        "{asked}"
    );
    assert!(
        asked.contains(&format!("path:{}/doma-source", frozen.display())),
        "{asked}"
    );
    assert!(frozen.join("doma-source/nix/tests/reboot.nix").is_file());

    // Nobody asks the network in a test. The line itself is fine.
    let line = examples("TESTING.md")
        .into_iter()
        .find(|line| line.contains("https://"))
        .unwrap();
    assert!(
        computer
            .shell(&format!("{line} --help"))
            .ok()
            .out
            .contains("--vm")
    );

    let failed = computer.shell("cd doma && doma test --source . --vm --case desktop");
    assert_eq!(failed.exit, 1);
    let failure = &failed.json()["cases"][0]["failure"];
    assert!(
        failure["message"]
            .as_str()
            .unwrap()
            .contains("the greeter never came")
    );
    assert!(
        computer
            .read("asked")
            .contains("#checks.x86_64-linux.vm-desktop")
            || cfg!(not(target_arch = "x86_64"))
    );
    // What can't be built was never tested, and that isn't the same.
    let broken = computer.shell("cd doma && doma test --source . --vm --case broken");
    assert_eq!(broken.exit, 8);
    let failure = &broken.json()["cases"][0]["failure"];
    assert_eq!(failure["code"], "build-failed");
    let unknown = computer.shell("cd doma && doma test --vm --case nothing");
    assert_eq!((unknown.exit, unknown.error().as_str()), (4, "not-found"));
}
