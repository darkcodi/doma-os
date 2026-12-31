//! A Doma build that is a folder on this computer.

mod common;

use common::{Activation, Computer, Prompt, error, in_time};
use doma_bus::types::{JobState, Opened, PendingState, Sources};
use doma_profile::{Change, Computers};

const MINE: &str = "schema = 1\nname = \"Mine\"\nbuild = \"1.0\"\n";

fn a_doma_folder(computer: &Computer) {
    computer.write("src/doma/flake.nix", "{ outputs = _: { }; }");
    computer.write(
        "src/doma/flake.lock",
        r#"{"nodes":{"root":{}},"root":"root","version":7}"#,
    );
}

/// System Properties restores the review window when a switch replaces the profile service.
#[tokio::test]
async fn a_folder_review_survives_the_service_and_an_identical_checkout() {
    let mut computer = Computer::with(MINE).await;
    a_doma_folder(&computer);
    let folder = computer.home("src/doma").display().to_string();
    let other = computer.home("src/other").display().to_string();
    std::fs::create_dir(&other).unwrap();
    for file in ["flake.nix", "flake.lock"] {
        std::fs::copy(format!("{folder}/{file}"), format!("{other}/{file}")).unwrap();
    }
    let profile = computer.proxy().await;
    let opened: Opened =
        serde_json::from_str(&profile.open_on("", "", &folder).await.unwrap()).unwrap();
    let another: Opened =
        serde_json::from_str(&profile.open_on("", "", &other).await.unwrap()).unwrap();
    assert_ne!(opened.snapshot, another.snapshot);
    drop(profile);
    computer.stop().await;
    computer.start().await;
    let _prompt = Prompt::on(&computer, "yes").await;
    let profile = computer.proxy().await;
    let mut jobs = computer.listen().await;
    for review in [Some(opened), None] {
        let review = match review {
            Some(review) => review,
            None => {
                // Reselect the same folder after editing it.
                computer.write("src/doma/flake.nix", "{ outputs = _: { }; } # edited");
                serde_json::from_str(&profile.open_on("", "", &folder).await.unwrap()).unwrap()
            }
        };
        let job = in_time(profile.use_here(&review.snapshot, &[]))
            .await
            .unwrap();
        let job = jobs.end_of(&job).await;
        assert_eq!(job.state, JobState::Done, "{job:?}");
        let local = computer.read(".local/state/doma/local.toml");
        assert!(local.contains(&folder), "{local}");
    }
}

/// **Change…** beside "Doma build" in System Properties, with a folder.
#[tokio::test]
async fn a_build_from_a_folder_is_built_and_activated() {
    let computer = Computer::with(MINE).await;
    a_doma_folder(&computer);
    let helper = Activation::default();
    let _served = helper.on(&computer).await;
    let _prompt = Prompt::on(&computer, "yes").await;
    let profile = computer.proxy().await;
    let mut jobs = computer.listen().await;
    let folder = computer.home("src/doma").display().to_string();
    // Twice, because the source in there may have changed.
    for round in 1..=2 {
        let opened = profile.open_on("", "", &folder).await.unwrap();
        let opened: Opened = serde_json::from_str(&opened).unwrap();
        let job = in_time(profile.use_here(&opened.snapshot, &[]))
            .await
            .unwrap();
        let job = jobs.end_of(&job).await;
        assert_eq!(job.state, JobState::Done, "{job:?}");
        let switched = helper
            .calls()
            .iter()
            .filter(|call| call.starts_with("switch"))
            .count();
        assert_eq!(switched, round, "{:?}", helper.calls());
        let pending = computer.status().await.pending;
        assert!(
            !pending.iter().any(|p| p.state == PendingState::Waiting),
            "{pending:?}"
        );
    }

    // Any other build takes its place, also the one that the profile has named all the time.
    let release = Change::Set {
        key: "build".into(),
        value: "1.0".into(),
        computers: Computers::All,
    };
    computer.apply(&[release]).await.unwrap();
    let job = in_time(profile.build()).await.unwrap();
    assert_eq!(jobs.end_of(&job).await.state, JobState::Done);
    let pending = computer.status().await.pending;
    assert_eq!(pending[0].difference.text, "Doma 1.0");
    assert_eq!(pending[0].state, PendingState::Built);
    let local = computer.read(".local/state/doma/local.toml");
    assert!(!local.contains("src/doma"), "{local}");
}

#[tokio::test]
async fn the_name_of_the_running_build_leads_to_its_folder() {
    let mut computer = Computer::empty().await;
    computer.write(".config/doma/doma.toml", MINE);
    a_doma_folder(&computer);
    let recorded = computer.outside("system/doma/snapshot.json");
    std::fs::create_dir_all(recorded.parent().unwrap()).unwrap();
    let running = r#"{"id":"","format":1,"schema":1,"entry":"doma.toml","build":{"from":"folder"},"files":{}}"#;
    std::fs::write(recorded, running).unwrap();
    computer.start().await;
    let profile = computer.proxy().await;
    let sources: Sources = serde_json::from_str(&profile.sources().await.unwrap()).unwrap();
    let mine = sources.build;
    assert_eq!(mine, "A folder on this computer");

    let (code, _) = error(profile.open_on("", "", &mine).await);
    assert_eq!(code, "NotFound");

    let folder = computer.home("src/doma").display().to_string();
    computer.write(
        ".local/state/doma/local.toml",
        format!("computer = \"desktop\"\nbuild = {folder:?}\n"),
    );
    let opened = profile.open_on("", "", &mine).await.unwrap();
    let opened: Opened = serde_json::from_str(&opened).unwrap();
    assert_eq!(opened.name, "Mine");
    assert_eq!(opened.build, "a folder on this computer");
}

/// What runs is what the system was made from, and not what the profile calls it.
#[tokio::test]
async fn a_build_is_shown_with_its_commit() {
    let (commit, hash) = ("2".repeat(40), "a".repeat(64));
    let lock = serde_json::json!({"version": 7, "root": "root", "nodes": {
        "root": {"inputs": {"doma": "doma"}},
        "doma": {
            "original": {"type": "indirect", "id": "doma"},
            "locked": {"type": "github", "owner": "darkcodi", "repo": "doma-os", "rev": commit, "lastModified": 1798106400},
        },
    }});
    let release = serde_json::json!({"from": "release", "version": "1.0"});
    let url = "https://example.org/mira/doma";
    let fork = serde_json::json!({"from": "repository", "url": url, "commit": commit});
    for (build, known, name, official) in [
        (&release, "", "1.0", true),
        (&release, hash.as_str(), "1.0", false),
        (&fork, "", url, false),
    ] {
        let mut computer = Computer::empty().await;
        computer.write(".config/doma/doma.toml", MINE);
        computer.write(".local/state/doma/other-code", format!("{known}\n"));
        let recorded = computer.outside("system/doma");
        std::fs::create_dir_all(&recorded).unwrap();
        let manifest = serde_json::json!({
            "id": "", "format": 1, "schema": 1, "entry": "doma.toml", "build": build,
            "files": {"flake.lock": {"sha256": hash, "size": 1}},
        });
        // The author's name for their build is still in the setup.
        let setup = serde_json::json!({"schema": 1, "name": "Theirs", "build": "1.0"});
        for (file, content) in [
            ("snapshot.json", &manifest),
            ("setup.json", &setup),
            ("flake.lock", &lock),
        ] {
            std::fs::write(recorded.join(file), content.to_string()).unwrap();
        }
        computer.start().await;
        let profile = computer.proxy().await;
        let sources: Sources = serde_json::from_str(&profile.sources().await.unwrap()).unwrap();
        assert_eq!(sources.build, name);
        assert_eq!(sources.build_revision.as_deref(), Some(commit.as_str()));
        assert_eq!(sources.build_time.as_deref(), Some("2026-12-24T10:00:00Z"));
        assert_eq!(sources.official_build, official);
    }
}

#[tokio::test]
async fn folder_updates_build_only_changed_source_and_switch_in_one_click() {
    let mut computer = Computer::empty().await;
    computer.write(".config/doma/doma.toml", MINE);
    computer.write(".config/doma/flake.lock", common::lock('1'));
    computer.start().await;
    a_doma_folder(&computer);
    let helper = Activation::default();
    let _served = helper.on(&computer).await;
    let _prompt = Prompt::on(&computer, "yes").await;
    let profile = computer.proxy().await;
    let mut jobs = computer.listen().await;
    let folder = computer.home("src/doma").display().to_string();
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(&folder)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    let opened: Opened =
        serde_json::from_str(&profile.open_on("", "", &folder).await.unwrap()).unwrap();
    let job = profile.use_here(&opened.snapshot, &[]).await.unwrap();
    assert_eq!(jobs.end_of(&job).await.state, JobState::Done);
    let before = helper.calls();
    computer.write("src/doma/target/debug/doma", "irrelevant");
    computer.write("src/doma/.git/description", "irrelevant");
    let shown = || async {
        serde_json::from_str::<doma_bus::types::Updates>(&profile.updates().await.unwrap()).unwrap()
    };
    for changed in [false, true, false, true] {
        let source = if changed {
            "{ outputs = _: { }; } # fixed"
        } else {
            "{ outputs = _: { }; }"
        };
        computer.write("src/doma/flake.nix", source);
        let job = profile.look_for_updates().await.unwrap();
        let done = jobs.end_of(&job).await;
        assert_eq!(done.state, JobState::Done, "{done:?}");
        let updates = shown().await;
        assert!(updates.from_folder && updates.checked.is_some());
        assert_eq!(updates.list.len(), usize::from(changed));
        assert_eq!(helper.calls(), before);
    }
    assert_eq!(shown().await.list[0].name, "doma");
    let job = profile.install_updates(vec![]).await.unwrap();
    let done = jobs.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(&helper.calls()[before.len()..], ["prepare", "switch now"]);
    assert_eq!(computer.doma_toml(), MINE);
    assert_eq!(computer.read(".config/doma/flake.lock"), common::lock('1'));
    assert!(shown().await.list.is_empty());
    let job = profile.look_for_updates().await.unwrap();
    assert_eq!(jobs.end_of(&job).await.state, JobState::Done);
    assert!(shown().await.list.is_empty());
}

#[tokio::test]
async fn folder_install_freezes_edits_at_the_click_but_still_checks_the_profile() {
    let computer = Computer::with(MINE).await;
    a_doma_folder(&computer);
    let helper = Activation::default();
    let _served = helper.on(&computer).await;
    let _prompt = Prompt::on(&computer, "yes").await;
    let profile = computer.proxy().await;
    let mut jobs = computer.listen().await;
    let folder = computer.home("src/doma").display().to_string();
    let opened: Opened =
        serde_json::from_str(&profile.open_on("", "", &folder).await.unwrap()).unwrap();
    let job = profile.use_here(&opened.snapshot, &[]).await.unwrap();
    assert_eq!(jobs.end_of(&job).await.state, JobState::Done);
    let before = helper.calls();
    let source = "src/doma/flake.nix";
    let original = computer.read(source);
    computer.write(source, format!("{original} # first edit"));
    let job = profile.look_for_updates().await.unwrap();
    assert_eq!(jobs.end_of(&job).await.state, JobState::Done);

    // An identical tree at another path isn't the folder that was checked.
    let local = ".local/state/doma/local.toml";
    let choice = computer.read(local);
    let other = computer.home("src/other");
    std::os::unix::fs::symlink(&folder, &other).unwrap();
    computer.write(local, choice.replace(&folder, other.to_str().unwrap()));
    let job = profile.install_updates(vec![]).await.unwrap();
    let done = jobs.end_of(&job).await;
    assert_eq!(done.code.as_deref(), Some("changed"), "{done:?}");
    assert_eq!(helper.calls(), before);
    computer.write(local, choice);

    // Changes to the profile, even ones that need no build, still require another check.
    computer.write(source, format!("{original} # second edit"));
    computer.write(".config/doma/doma.toml", MINE.replace("Mine", "Other"));
    let job = profile.install_updates(vec![]).await.unwrap();
    let done = jobs.end_of(&job).await;
    assert_eq!(done.code.as_deref(), Some("changed"), "{done:?}");
    assert_eq!(helper.calls(), before);
    computer.write(".config/doma/doma.toml", MINE);

    // An edit after the check goes into the build. No new check or second click is needed.
    let job = profile.install_updates(vec![]).await.unwrap();
    let done = jobs.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(&helper.calls()[before.len()..], ["prepare", "switch now"]);
    let job = profile.look_for_updates().await.unwrap();
    assert_eq!(jobs.end_of(&job).await.state, JobState::Done);
    let shown: doma_bus::types::Updates =
        serde_json::from_str(&profile.updates().await.unwrap()).unwrap();
    assert!(shown.list.is_empty(), "the second edit should be running");

    let before = helper.calls();
    let current = computer.read(source);
    computer.write(source, original);
    let job = profile.look_for_updates().await.unwrap();
    assert_eq!(jobs.end_of(&job).await.state, JobState::Done);
    computer.write(source, current);
    let job = profile.install_updates(vec![]).await.unwrap();
    assert_eq!(jobs.end_of(&job).await.state, JobState::Done);
    assert_eq!(helper.calls(), before, "nothing to rebuild after a revert");
    let shown: doma_bus::types::Updates =
        serde_json::from_str(&profile.updates().await.unwrap()).unwrap();
    assert!(shown.list.is_empty());
}

#[tokio::test]
async fn install_joins_the_folder_switch_and_keeps_its_result() {
    for (fails, restart) in [(false, false), (false, true), (true, false)] {
        let computer = Computer::with(MINE).await;
        std::fs::write(
            computer.outside("system/doma/snapshot.json"),
            r#"{"id":"","format":1,"schema":1,"entry":"doma.toml","build":{"from":"release","version":"1.0"},"files":{}}"#,
        )
        .unwrap();
        a_doma_folder(&computer);
        let helper = Activation::default();
        *helper.needs_restart.lock().unwrap() = restart;
        if fails {
            *helper.fails.lock().unwrap() = Some("No space left for Doma.".into());
        }
        let release = helper.holds();
        let _served = helper.on(&computer).await;
        let _prompt = Prompt::on(&computer, "yes").await;
        let profile = computer.proxy().await;
        let mut jobs = computer.listen().await;
        let mut switches = computer.listen().await;
        let folder = computer.home("src/doma").display().to_string();
        let opened: Opened =
            serde_json::from_str(&profile.open_on("", "", &folder).await.unwrap()).unwrap();
        let switch = profile.use_here(&opened.snapshot, &[]).await.unwrap();
        helper.is_called("prepare").await;
        let look = profile.look_for_updates().await.unwrap();
        let done = jobs.end_of(&look).await;
        assert_eq!(done.state, JobState::Done, "{done:?}");
        // The pending change of build is already in the update. There are no
        // extra settings the user has to approve.
        let install = profile.install_updates(vec![]).await.unwrap();
        jobs.until(&install, JobState::Waiting).await;
        assert_eq!(helper.calls(), ["prepare"]);
        release();
        let original = switches.end_of(&switch).await;
        let joined = jobs.end_of(&install).await;
        assert_eq!(joined.state, original.state, "{joined:?}");
        if fails {
            assert_eq!(joined.state, JobState::Failed);
            assert_eq!(joined.error, original.error);
            assert_eq!(helper.calls(), ["prepare"]);
            // Only an explicit retry starts the failed switch again.
            *helper.fails.lock().unwrap() = None;
            let retry = profile.install_updates(vec![]).await.unwrap();
            let done = jobs.end_of(&retry).await;
            assert_eq!(done.state, JobState::Done, "{done:?}");
            assert_eq!(helper.calls(), ["prepare", "prepare", "switch now"]);
        } else {
            assert_eq!(joined.state, JobState::Done);
            assert_eq!(joined.result.unwrap()["needs-restart"], restart);
            let when = if restart {
                "switch next-boot"
            } else {
                "switch now"
            };
            assert_eq!(helper.calls(), ["prepare", when]);
        }
        let updates: doma_bus::types::Updates =
            serde_json::from_str(&profile.updates().await.unwrap()).unwrap();
        assert!(updates.list.is_empty());
    }
}

#[tokio::test]
async fn a_selected_server_never_falls_back_to_an_older_activation_helper() {
    let mut computer = Computer::empty().await;
    computer.write(
        ".config/doma/doma.toml",
        format!("{MINE}\n[build-server]\nenabled = true\nmode = \"local\"\n"),
    );
    // Simulate an already applied route. No real service manager or server.
    computer.write(
        ".local/state/doma/builds/settings.json",
        r#"{"enabled":true}"#,
    );
    computer.write(".local/state/doma/builds/serving", "");
    computer.start().await;
    a_doma_folder(&computer);
    let helper = Activation::default();
    let _served = helper.on(&computer).await;
    let _prompt = Prompt::on(&computer, "yes").await;
    let profile = computer.proxy().await;
    let mut jobs = computer.listen().await;
    let folder = computer.home("src/doma").display().to_string();
    let opened: Opened =
        serde_json::from_str(&profile.open_on("", "", &folder).await.unwrap()).unwrap();
    let job = profile.use_here(&opened.snapshot, &[]).await.unwrap();
    assert_eq!(jobs.end_of(&job).await.state, JobState::Done);
    let before = helper.calls();
    computer.write("src/doma/flake.nix", "{ outputs = _: { }; } # changed");
    let job = profile.look_for_updates().await.unwrap();
    assert_eq!(jobs.end_of(&job).await.state, JobState::Done);
    let updates = || async {
        serde_json::from_str::<doma_bus::types::Updates>(&profile.updates().await.unwrap()).unwrap()
    };
    assert!(
        updates().await.list[0]
            .text
            .as_ref()
            .unwrap()
            .contains("local build server")
    );
    let job = profile.install_updates(vec![]).await.unwrap();
    let done = jobs.end_of(&job).await;
    assert_eq!(done.state, JobState::Failed, "{done:?}");
    assert!(
        done.error.as_deref().unwrap().contains("activation helper"),
        "{done:?}"
    );
    assert_eq!(helper.calls(), before);
    assert_eq!(updates().await.list.len(), 1, "the owner can retry");
}

#[tokio::test]
async fn the_folder_preview_reads_the_chosen_snapshot_without_selecting_it() {
    use doma_bus::types::FolderPreview;
    let computer = Computer::with(MINE).await;
    a_doma_folder(&computer);
    let folder = computer.home("src/doma");
    let git = |args: &[&str]| common::git(&folder, args);
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "Installed"]);
    let current = git(&["rev-parse", "HEAD"]);
    let profile = computer.proxy().await;
    let open = || async {
        serde_json::from_str::<Opened>(&profile.open_on("", "", "~/src/doma").await.unwrap())
            .unwrap()
    };
    let old = open().await;
    let recorded = computer.outside("system/doma/snapshot.json");
    let manifest = computer.read(&format!(
        ".local/state/doma/snapshots/{}/snapshot.json",
        common::id(&old.snapshot)
    ));
    std::fs::write(&recorded, &manifest).unwrap();
    let running: Sources = serde_json::from_str(&profile.sources().await.unwrap()).unwrap();
    assert_eq!(running.build_revision.as_deref(), Some(current.as_str()));
    let local = computer.read(".local/state/doma/local.toml");
    computer.write("src/doma/flake.nix", "# Changed");
    git(&["commit", "-qam", "New version"]);
    let latest = git(&["rev-parse", "HEAD"]);
    std::fs::remove_file(folder.join("flake.lock")).unwrap();
    let next = open().await;
    computer.write(
        "src/doma/flake.lock",
        r#"{"nodes":{"root":{}},"root":"root","version":7}"#,
    );
    let (prompt, _present) = Prompt::on(&computer, "no").await;
    assert!(profile.folder_preview(&next.snapshot).await.is_err());
    *prompt.answer.lock().unwrap() = "yes";
    let preview = async |name: String| {
        let answer = profile.folder_preview(&name).await.unwrap();
        serde_json::from_str::<FolderPreview>(&answer).unwrap()
    };
    let shown = preview(next.snapshot).await;
    assert_eq!(shown.current.as_deref(), Some(current.as_str()));
    assert_eq!(shown.latest, Some(latest));
    assert_eq!(shown.behind, Some(1));
    assert_eq!(shown.commits[0].title, "New version");
    assert_eq!(shown.files, ["flake.lock", "flake.nix"]);
    assert_eq!(shown.current_edits, Some(false));
    assert_eq!(shown.edits, Some(true));
    // Without a recorded base there is no honest count, but a file comparison still works.
    let mut legacy: serde_json::Value = serde_json::from_str(&manifest).unwrap();
    legacy.as_object_mut().unwrap().remove("folder-revision");
    std::fs::write(recorded, legacy.to_string()).unwrap();
    let shown = preview("~/src/doma".into()).await;
    assert!(shown.current.is_none() && shown.behind.is_none());
    assert_eq!(shown.files, ["flake.nix"]);
    assert_eq!(shown.edits, Some(false));
    assert_eq!(computer.read(".local/state/doma/local.toml"), local);
    assert_eq!(computer.doma_toml(), MINE);
}

#[tokio::test]
async fn a_source_can_finish_preparing_with_the_window_closed_and_waits_for_activate() {
    use doma_bus::types::SourcePreparation;
    let mut computer = Computer::with(MINE).await;
    a_doma_folder(&computer);
    let helper = Activation::default();
    let release = helper.holds();
    let _served = helper.on(&computer).await;
    let (prompt, _present) = Prompt::on(&computer, "no").await;
    let profile = computer.proxy().await;
    let mut jobs = computer.listen().await;
    let source = computer.home("src/doma").display().to_string();
    let opened: Opened =
        serde_json::from_str(&profile.open_on("", "", &source).await.unwrap()).unwrap();
    assert!(profile.prepare_source(&opened.snapshot).await.is_err());
    assert!(helper.calls().is_empty());
    *prompt.answer.lock().unwrap() = "yes";
    let job = profile.prepare_source(&opened.snapshot).await.unwrap();
    helper.is_called("prepare").await;
    let pending: SourcePreparation =
        serde_json::from_str(&profile.source_preparation().await.unwrap()).unwrap();
    assert_eq!(pending.job.as_ref(), Some(&job));
    assert!(pending.snapshot.is_none());
    release();
    let finished = jobs.end_of(&job).await;
    assert_eq!(finished.state, JobState::Done, "{finished:?}");
    let snapshot = finished.result.unwrap()["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(helper.calls(), ["prepare"]);
    drop(profile);
    computer.stop().await;
    computer.start().await;

    let profile = computer.proxy().await;
    let pending: SourcePreparation =
        serde_json::from_str(&profile.source_preparation().await.unwrap()).unwrap();
    assert_eq!(pending.job, None);
    assert_eq!(pending.snapshot.as_deref(), Some(snapshot.as_str()));
    assert_eq!(pending.build.as_deref(), Some("A folder on this computer"));
    assert_eq!(helper.calls(), ["prepare"]);
    let mut jobs = computer.listen().await;
    let job = profile.activate(&snapshot).await.unwrap();
    let done = jobs.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(helper.calls(), ["prepare", "prepare", "switch now"]);
    let pending: SourcePreparation =
        serde_json::from_str(&profile.source_preparation().await.unwrap()).unwrap();
    assert_eq!(pending, SourcePreparation::default());
}

#[tokio::test]
async fn a_changed_folder_cannot_replace_the_reviewed_source_during_preparation() {
    let computer = Computer::with(MINE).await;
    a_doma_folder(&computer);
    let helper = Activation::default();
    let _served = helper.on(&computer).await;
    let profile = computer.proxy().await;
    let mut jobs = computer.listen().await;
    let local = computer.read(".local/state/doma/local.toml");
    let opened: Opened =
        serde_json::from_str(&profile.open_on("", "", "~/src/doma").await.unwrap()).unwrap();
    computer.write("src/doma/flake.nix", "# changed since the owner looked");
    let job = profile.prepare_source(&opened.snapshot).await.unwrap();
    let failed = jobs.end_of(&job).await;
    assert_eq!(failed.code.as_deref(), Some("changed"), "{failed:?}");
    assert_eq!(computer.read(".local/state/doma/local.toml"), local);
    assert!(helper.calls().is_empty());
}
