//! Updates over the bus: what was found is shown, taken into the profile once it has passed its test, and not before.
//! `crates/updates` tests how new versions are looked for and tried out.

mod common;

use common::{Activation, Computer, error, in_time};
use doma_bus::types::{JobState, Updates};
use doma_profile::{Change, Computers};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;

const REVISIONS: [&str; 2] = [
    "1111111111111111111111111111111111111111",
    "2222222222222222222222222222222222222222",
];

fn lock(revision: &str) -> String {
    let input = |owner: &str, repo: &str| {
        serde_json::json!({
            "original": {"type": "github", "owner": owner, "repo": repo},
            "locked": {
                "type": "github", "owner": owner, "repo": repo, "rev": revision,
                "narHash": "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            },
        })
    };
    let mut doma = input("darkcodi", "doma-os");
    doma["inputs"] = serde_json::json!({"nixpkgs": "nixpkgs"});
    serde_json::json!({
        "nodes": {
            "doma": doma,
            "nixpkgs": input("NixOS", "nixpkgs"),
            "root": {"inputs": {"doma": "doma"}},
        },
        "root": "root",
        "version": 7,
    })
    .to_string()
}

/// What a look has left in Doma's state.
fn found(old: &str, tested: bool) -> String {
    serde_json::json!({
        "checked": "2026-12-24T14:05:00Z",
        "base": hex::encode(Sha256::digest(old)),
        "base-build": "1.0",
        "build": "1.1",
        "lock": lock(REVISIONS[1]),
        "tested": tested,
        "list": [{
            "name": "firefox", "title": "Firefox", "from": "146.0", "to": "146.0.1",
            "security": true, "tested": tested,
        }],
    })
    .to_string()
}

async fn shown(computer: &Computer) -> Updates {
    let updates = in_time(computer.proxy().await.updates()).await.unwrap();
    serde_json::from_str(&updates).unwrap()
}

#[tokio::test]
async fn only_tested_versions_are_taken() {
    let mut computer = Computer::empty().await;
    computer.write(".config/doma/doma.toml", common::PROFILE);
    let old = lock(REVISIONS[0]);
    computer.write(".config/doma/flake.lock", &old);
    computer.start().await;
    let service = computer.proxy().await;
    let mut listener = computer.listen().await;
    assert_eq!(
        shown(&computer).await,
        Updates::default(),
        "nobody has looked"
    );
    let job = in_time(service.update()).await.unwrap();
    assert_eq!(listener.end_of(&job).await.code.as_deref(), Some("refused"));

    let state = ".local/state/doma/updates.json";
    computer.write(state, found(&old, false));
    let updates = shown(&computer).await;
    assert_eq!(updates.checked.as_deref(), Some("2026-12-24T14:05:00Z"));
    assert!(updates.list[0].security && !updates.list[0].tested);
    // Nobody can try them out here, because there is no Nix that works.
    script(&computer, "nix", "echo 'error: out of order' >&2; exit 1");
    let job = in_time(service.update()).await.unwrap();
    let failed = listener.end_of(&job).await;
    assert!(failed.error.unwrap().contains("out of order"));
    assert_eq!(failed.code.as_deref(), Some("not-together"));
    assert_eq!(computer.read(".config/doma/flake.lock"), old);
    // Every window can say why.
    let trouble = shown(&computer).await.trouble.unwrap();
    assert!(trouble.contains("out of order"), "{trouble}");

    computer.write(state, found(&old, true));
    let job = in_time(service.update()).await.unwrap();
    let done = listener.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(computer.read(".config/doma/flake.lock"), lock(REVISIONS[1]));
    let wanted = common::PROFILE.replace("build = \"1.0\"", "build = \"1.1\"");
    assert_eq!(computer.doma_toml(), wanted, "one line, and nothing else");
    assert!(shown(&computer).await.list.is_empty(), "up to date");
    // It waits for a build and for a commit, like any other change.
    let status = computer
        .status_until(|status| status.pending.iter().any(|p| p.difference.key == "lock"))
        .await;
    assert!(
        status
            .uncommitted
            .iter()
            .any(|change| change.difference.key == "lock")
    );

    // Found for other versions than those that are here now.
    computer.write(state, found(&old, true));
    computer.write(
        ".config/doma/flake.lock",
        lock(REVISIONS[0]).replace("AAAA=", "AAAB="),
    );
    assert_eq!(shown(&computer).await, Updates::default());
    let job = in_time(service.update()).await.unwrap();
    assert_eq!(listener.end_of(&job).await.code.as_deref(), Some("changed"));
}

#[tokio::test]
async fn without_a_profile_there_is_nothing_to_update() {
    let mut computer = Computer::empty().await;
    computer.start().await;
    let service = computer.proxy().await;
    assert_eq!(shown(&computer).await, Updates::default());
    assert_eq!(error(service.look_for_updates().await).0, "NotFound");
    assert_eq!(error(service.update().await).0, "NotFound");
}

/// `crates/updates` tests what a repository offers.
#[tokio::test]
async fn nobody_waits_for_a_repository_that_doesnt_answer() {
    let mut computer = Computer::empty().await;
    computer.start().await;
    let service = computer.proxy().await;
    let refused = in_time(service.builds_at("file:///etc", "")).await;
    assert_eq!(error(refused).0, "Refused");

    // It takes the call, and says nothing.
    let host = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("https://{}/mira/doma", host.local_addr().unwrap());
    let asking = {
        let service = service.clone();
        tokio::spawn(async move { service.builds_at(&address, "").await })
    };
    let (line, _) = in_time(host.accept()).await.unwrap();
    assert_eq!(shown(&computer).await, Updates::default());
    assert!(!asking.is_finished());
    drop((line, host));
    let (_, text) = error(in_time(asking).await.unwrap());
    assert!(text.contains("127.0.0.1"), "{text}");
}

/// Puts a stand-in for a program in front of the real one.
fn script(computer: &Computer, name: &str, text: &str) {
    let path = computer.outside("bin").join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(&path);
    std::fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
}

/// Stand-ins for Git and Nix: Doma's repository with its releases 1.0 and 1.1, and what Nix downloads from there. Git
/// does everything else as always.
fn network(computer: &Computer) {
    let source = computer.outside("source");
    let own: Value = serde_json::from_str(&lock(REVISIONS[1])).unwrap();
    let own = json!({
        "nodes": {"nixpkgs": own["nodes"]["nixpkgs"], "root": {"inputs": {"nixpkgs": "nixpkgs"}}},
        "root": "root", "version": 7,
    });
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("flake.lock"), own.to_string()).unwrap();
    let path = std::env::var_os("PATH").unwrap();
    let git = std::env::split_paths(&path).map(|folder| folder.join("git"));
    let git = git.into_iter().find(|git| git.is_file()).unwrap();
    let [first, second] = REVISIONS;
    let answer = json!({
        "hash": "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        "locked": {"type": "github", "owner": "darkcodi", "repo": "doma-os", "rev": "REVISION"},
        "storePath": source,
    });
    for (name, script) in [
        (
            "git",
            format!(
                "case \" $* \" in *' ls-remote '*) printf '{first}\\trefs/tags/v1.0\\n{second}\\trefs/tags/v1.1\\n'; exit;; esac\n\
                 exec '{}' \"$@\"",
                git.display()
            ),
        ),
        (
            "nix",
            format!(
                "for word; do case $word in github:darkcodi/doma-os/*) echo '{answer}' | sed \"s/REVISION/${{word##*/}}/\"; exit;; esac; done\n\
                 echo \"error: not expected: $*\" >&2; exit 1"
            ),
        ),
    ] {
        self::script(computer, name, &script);
    }
}

/// A fork with something new on its branch, and a Nix that writes down what it is asked. As long as the file `slow` is there,
/// its downloads never end. Returns the older commit and the newer one.
fn fork(computer: &Computer) -> [String; 2] {
    let at = |name: &str| computer.outside(name).display().to_string();
    let source = computer.outside("source");
    std::fs::create_dir_all(source.join("nix")).unwrap();
    let git = |words: &[&str]| common::git(&source, words);
    git(&["init", "--quiet", "--initial-branch", "main"]);
    git(&["config", "uploadpack.allowFilter", "true"]);
    let commit = |message: &str| {
        git(&["add", "--all"]);
        git(&["commit", "--quiet", "--message", message]);
        git(&["rev-parse", "HEAD"]).trim().to_owned()
    };
    // No channel, so nobody is asked about newer packages.
    let own: Value = serde_json::from_str(&lock(REVISIONS[0])).unwrap();
    let own = json!({
        "nodes": {"nixpkgs": own["nodes"]["nixpkgs"], "root": {"inputs": {"nixpkgs": "nixpkgs"}}},
        "root": "root", "version": 7,
    });
    std::fs::write(source.join("flake.nix"), "{ }").unwrap();
    std::fs::write(source.join("flake.lock"), own.to_string()).unwrap();
    let old = commit("Doma");
    let program = json!({"narHash": "sha256-A", "narSize": 9, "fileSize": 130_000_000});
    let platform = format!("{}-linux", std::env::consts::ARCH);
    let programs = json!({platform: {"/nix/store/x-doma": program}});
    std::fs::write(source.join("nix/programs.json"), programs.to_string()).unwrap();
    let new = commit("Bigger icons");
    // The real Git, which finds the fork on this computer.
    let path = std::env::var_os("PATH").unwrap();
    let mut programs = std::env::split_paths(&path).map(|folder| folder.join("git"));
    let program = programs.find(|git| git.is_file()).unwrap();
    let git = format!(
        "export GIT_ALLOW_PROTOCOL=file\nexec '{}' -c 'url.file://{}.insteadOf=https://git.example.org/mira/doma' \"$@\"",
        program.display(),
        source.display()
    );
    script(computer, "git", &git);
    let pinned = json!({
        "hash": "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        "locked": {"type": "git", "url": "https://git.example.org/mira/doma", "rev": new},
        "storePath": source,
    });
    let nix = format!(
        "echo \"$*\" >> '{asked}'\n\
         case \"$*\" in\n\
         *prefetch*) echo '{pinned}';;\n\
         build*nixos-system*) if [ -e '{slow}' ]; then case \"$*\" in *--dry-run*) ;;\n\
         *) sleep 1000 & echo $! > '{begun}'; wait;; esac; fi;; esac\n\
         case \"$*\" in *prefetch*) ;; *) exec '{others}' \"$@\";; esac",
        others = at("nix/nix"),
        asked = at("asked"),
        slow = at("slow"),
        begun = at("begun"),
    );
    script(computer, "nix", &nix);
    [old, new]
}

/// The owner may be on the internet through a phone (docs/DECISIONS.md).
#[tokio::test]
async fn a_check_only_asks_and_an_update_can_be_stopped() {
    let mut computer = Computer::empty().await;
    let [first, second] = fork(&computer);
    let build = "https://git.example.org/mira/doma#main";
    let profile = common::PROFILE.replace("\"1.0\"", &format!("{build:?}"));
    computer.write(".config/doma/doma.toml", &profile);
    let mut old: Value = serde_json::from_str(&lock(&first)).unwrap();
    let address = json!({"type": "git", "url": "https://git.example.org/mira/doma", "ref": "main"});
    old["nodes"]["doma"]["original"] = address;
    old["nodes"]["nixpkgs"] =
        serde_json::from_str::<Value>(&lock(REVISIONS[0])).unwrap()["nodes"]["nixpkgs"].clone();
    computer.write(".config/doma/flake.lock", old.to_string());
    computer.start().await;
    let helper = Activation::default();
    let _helper = helper.on(&computer).await;
    let service = computer.proxy().await;
    let mut listener = computer.listen().await;
    let asked = || std::fs::read_to_string(computer.outside("asked")).unwrap_or_default();
    let is_ended = |job: &doma_bus::types::Job| job.state != JobState::Running;

    let job = in_time(service.look_for_updates()).await.unwrap();
    let done = listener.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let found = shown(&computer).await;
    let doma = &found.list[0];
    assert_eq!((&*doma.name, &*doma.to), ("doma", &second[..7]));
    assert_eq!(found.download, Some(130_000_000));
    // The running system is on the disk. Nothing else was asked, and nothing goes on after it.
    let only_looked = |asked: &str| asked.lines().all(|line| line.starts_with("path-info"));
    assert!(only_looked(&asked()), "{}", asked());

    std::fs::write(computer.outside("slow"), "").unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(computer.outside("begun"))
        .status();
    assert!(made.unwrap().success());
    let job = in_time(service.update()).await.unwrap();
    // Whoever opens it waits until the stand-in has begun.
    let begun = computer.outside("begun");
    let (tell, told) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || tell.send(std::fs::read_to_string(begun).unwrap()));
    let sleeper = tokio::select! {
        sleeper = told => sleeper.unwrap(),
        ended = listener.end_of(&job) => panic!("{ended:?}\n{}", asked()),
    };
    // Another window that wants the same waits for the same job.
    assert_eq!(in_time(service.update()).await.unwrap(), job);
    in_time(service.cancel(&job)).await.unwrap();
    let stopped = listener.end_of(&job).await;
    assert!(is_ended(&stopped));
    assert_eq!((stopped.state, stopped.error), (JobState::Cancelled, None));
    // Everything is as before the click.
    assert_eq!(computer.read(".config/doma/flake.lock"), old.to_string());
    assert_eq!(computer.doma_toml(), profile);
    assert!(computer.status().await.pending.is_empty());
    let after = shown(&computer).await;
    assert_eq!((&after.trouble, after.compiles), (&None, false));
    assert_eq!((&after.list, after.download), (&found.list, found.download));
    assert!(helper.calls().is_empty());
    let sleeper = std::path::Path::new("/proc").join(sleeper.trim());
    in_time(async {
        while std::fs::read_to_string(sleeper.join("stat")).is_ok_and(|it| !it.contains(") Z ")) {
            tokio::task::yield_now().await;
        }
    })
    .await;

    // It can be started again, and what is here by now isn't downloaded twice.
    std::fs::remove_file(computer.outside("slow")).unwrap();
    let job = in_time(service.update()).await.unwrap();
    let done = listener.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(asked().matches("prefetch").count(), 1);
    let now: Value = serde_json::from_str(&computer.read(".config/doma/flake.lock")).unwrap();
    assert_eq!(now["nodes"]["doma"]["locked"]["rev"], *second);
    // It was made ready before it got into the profile.
    let status = computer
        .status_until(|status| status.pending.iter().any(|p| p.snapshot.is_some()))
        .await;
    assert_eq!(status.pending[0].difference.key, "lock");
    assert_eq!(helper.calls(), ["prepare"]);
}

/// One click in Doma Update does everything, and brings nothing along that the owner hasn't heard of.
#[tokio::test]
async fn new_versions_are_installed_with_one_request() {
    for meanwhile in [false, true] {
        let mut computer = Computer::empty().await;
        let [first, _] = fork(&computer);
        let build = "https://git.example.org/mira/doma#main";
        let profile = common::PROFILE.replace("\"1.0\"", &format!("{build:?}"));
        computer.write(".config/doma/doma.toml", &profile);
        let mut old: Value = serde_json::from_str(&lock(&first)).unwrap();
        old["nodes"]["doma"]["original"] =
            json!({"type": "git", "url": "https://git.example.org/mira/doma", "ref": "main"});
        computer.write(".config/doma/flake.lock", old.to_string());
        computer.start().await;
        let helper = Activation::default();
        let _helper = helper.on(&computer).await;
        // This test isn't one of Doma's own programs, so the owner is asked.
        let (prompt, _prompt) = common::Prompt::on(&computer, "yes").await;
        let service = computer.proxy().await;
        let mut listener = computer.listen().await;
        computer.status().await;
        let job = in_time(service.look_for_updates()).await.unwrap();
        assert_eq!(listener.end_of(&job).await.state, JobState::Done);
        let app = |app: &str| Change::AddApp {
            app: app.into(),
            computers: Computers::All,
        };
        // Krita doesn't wait for anything, so nobody has to know of it.
        let apps = [app("bleachbit"), app("krita")];
        computer.apply(&apps).await.unwrap();
        if meanwhile {
            computer.apply(&[app("steam")]).await.unwrap();
        }
        let known = vec!["software.apps.bleachbit".to_owned()];
        let job = in_time(service.install_updates(known)).await.unwrap();
        let done = listener.end_of(&job).await;
        assert_eq!(
            (done.state, &*done.kind),
            (JobState::Done, "update"),
            "{done:?}"
        );
        let asked = prompt.asked().pop().unwrap();
        assert_eq!(asked.wants, "install new versions");
        let next = done.result.unwrap()["activate"].as_str().map(str::to_owned);
        assert_eq!(next.is_none(), meanwhile);
        match next {
            Some(next) => {
                let done = listener.end_of(&next).await;
                assert_eq!(
                    (done.state, &*done.kind),
                    (JobState::Done, "activate"),
                    "{done:?}"
                );
                assert_eq!(computer.settled().await, ["firefox", "krita"]);
                assert!(computer.status().await.pending.is_empty());
            }
            // It is ready, and waits for the owner.
            None => {
                computer.settled().await;
                let pending = computer.status().await.pending;
                assert_eq!(pending.len(), 3, "{pending:?}");
                assert!(pending.iter().all(|one| one.snapshot.is_some()));
                assert_eq!(helper.calls(), ["prepare"]);
            }
        }
    }

    // Whoever isn't trusted gets nothing.
    let mut computer = Computer::empty().await;
    computer.write(".config/doma/doma.toml", common::PROFILE);
    computer.start().await;
    let _prompt = common::Prompt::on(&computer, "no").await;
    let refused = in_time(computer.proxy().await.install_updates(Vec::new())).await;
    assert_eq!(error(refused).0, "Denied");
}

/// **Change…** and **Other versions…** in System Properties only name another build. The lock file says which code it is, so it
/// has to follow. Otherwise the old code would run under the new name.
#[tokio::test]
async fn another_release_brings_its_own_code() {
    let system: Value = serde_json::from_str(&lock(REVISIONS[0])).unwrap();
    // As the first system brings it, as an update writes it, and as an update of a branch does.
    let of = |original: Value| {
        let mut lock = system.clone();
        lock["nodes"]["doma"]["original"] = original;
        lock.to_string()
    };
    let release = json!({"type": "github", "owner": "darkcodi", "repo": "doma-os", "ref": "1.0"});
    let mut branch = release.clone();
    branch["ref"] = json!("main");
    let main = "https://github.com/darkcodi/doma-os#main";
    for (before, original) in [
        ("1.0", json!({"type": "indirect", "id": "doma"})),
        ("1.0", release),
        (main, branch),
    ] {
        let mut computer = Computer::empty().await;
        network(&computer);
        let profile = common::PROFILE.replace("\"1.0\"", &format!("{before:?}"));
        computer.write(".config/doma/doma.toml", profile);
        computer.write(".config/doma/flake.lock", of(original.clone()));
        computer.start().await;
        let _helper = Activation::default().on(&computer).await;
        let _prompt = common::Prompt::on(&computer, "yes").await;
        let mut listener = computer.listen().await;
        // Notes down what is running.
        computer.status().await;
        let change = Change::Set {
            key: "build".into(),
            value: "1.1".into(),
            computers: Computers::All,
        };
        computer.apply(&[change]).await.unwrap();
        let service = computer.proxy().await;
        let job = in_time(service.build()).await.unwrap();
        let done = listener.end_of(&job).await;
        assert_eq!(done.state, JobState::Done, "{before} {original}: {done:?}");
        let now: Value = serde_json::from_str(&computer.read(".config/doma/flake.lock")).unwrap();
        let doma = &now["nodes"]["doma"];
        assert_eq!(doma["locked"]["rev"], REVISIONS[1], "{before} {original}");
        assert_eq!(doma["original"]["ref"], "1.1");
        // Your changes knows that it is ready.
        let pending = computer.status().await.pending;
        assert!(pending.iter().all(|p| p.snapshot.is_some()), "{pending:?}");

        // Building once more asks nobody.
        std::fs::remove_dir_all(computer.outside("bin")).unwrap();
        let job = in_time(service.build()).await.unwrap();
        assert_eq!(listener.end_of(&job).await.state, JobState::Done);
    }
}

/// An update takes minutes, and an app that comes in the meantime doesn't make it old.
#[tokio::test]
async fn an_app_that_is_installed_during_an_update_holds_nothing_up() {
    let mut computer = Computer::empty().await;
    let [first, _] = fork(&computer);
    let build = "https://git.example.org/mira/doma#main";
    let profile = common::PROFILE.replace("\"1.0\"", &format!("{build:?}"));
    computer.write(".config/doma/doma.toml", &profile);
    let mut old: Value = serde_json::from_str(&lock(&first)).unwrap();
    old["nodes"]["doma"]["original"] =
        json!({"type": "git", "url": "https://git.example.org/mira/doma", "ref": "main"});
    old["nodes"]["nixpkgs"] =
        serde_json::from_str::<Value>(&lock(REVISIONS[0])).unwrap()["nodes"]["nixpkgs"].clone();
    computer.write(".config/doma/flake.lock", old.to_string());
    computer.start().await;
    let helper = Activation::default();
    let _helper = helper.on(&computer).await;
    let service = computer.proxy().await;
    let mut listener = computer.listen().await;
    computer.status().await;
    let job = in_time(service.look_for_updates()).await.unwrap();
    assert_eq!(listener.end_of(&job).await.state, JobState::Done);

    std::fs::write(computer.outside("slow"), "").unwrap();
    let begun = computer.outside("begun");
    let made = std::process::Command::new("mkfifo").arg(&begun).status();
    assert!(made.unwrap().success());
    let job = in_time(service.update()).await.unwrap();
    let sleeper = tokio::task::spawn_blocking(move || std::fs::read_to_string(begun).unwrap());
    let sleeper = in_time(sleeper).await.unwrap();
    let app = Change::AddApp {
        app: "krita".into(),
        computers: Computers::All,
    };
    computer.apply(&[app]).await.unwrap();
    assert_eq!(computer.settled().await, ["firefox", "krita"]);
    // The download is over.
    std::fs::remove_file(computer.outside("slow")).unwrap();
    let ended = std::process::Command::new("kill")
        .arg(sleeper.trim())
        .status();
    assert!(ended.unwrap().success());
    let done = listener.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    // It was tried out without Krita, and is ready with it.
    let status = computer.status().await;
    let ready: Vec<&str> = status
        .pending
        .iter()
        .filter(|one| one.state == doma_bus::types::PendingState::Built)
        .map(|one| &*one.difference.key)
        .collect();
    assert_eq!(ready, ["lock"], "{:?}", status.pending);
    let snapshot = status.pending[0].snapshot.clone().unwrap();
    let job = in_time(service.activate(&snapshot)).await.unwrap();
    let done = listener.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(computer.settled().await, ["firefox", "krita"]);
    assert!(computer.status().await.pending.is_empty());
    assert_eq!(helper.calls(), ["prepare", "prepare", "switch now"]);
}
