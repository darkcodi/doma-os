//! What isn't committed, pushed or active: Your changes, commits, pushes, building and activating.

mod common;

use common::{Activation, Computer, PROFILE, Prompt, error, git, in_time};
use doma_bus::types::{JobState, Pending, PendingState, Status, Version};
use doma_profile::{Change, Computers, Shortcut};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

fn add_app(app: &str) -> Change {
    Change::AddApp {
        app: app.into(),
        computers: Computers::All,
    }
}

fn wallpaper(file: &str) -> Change {
    Change::Set {
        key: "appearance.wallpaper".into(),
        value: json!({"file": file, "fit": "fill"}),
        computers: Computers::All,
    }
}

fn include(path: &str) -> Change {
    Change::SetFile {
        path: path.into(),
        include: Some(true),
        encrypted: None,
        computers: Computers::All,
    }
}

/// The profile as the first version, and the service.
async fn committed(text: &str) -> Computer {
    let mut computer = Computer::empty().await;
    computer.write(".config/doma/doma.toml", text);
    computer.commit_by_hand();
    computer.start().await;
    computer
}

#[tokio::test]
async fn a_change_keeps_the_time_it_was_made_when_the_file_changes_again() {
    let computer = committed(PROFILE).await;
    computer.status().await;
    let file = computer.home(".config/doma/doma.toml");
    let written = || {
        let time = std::time::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let file = std::fs::File::options().append(true).open(&file).unwrap();
        file.set_modified(time).unwrap();
    };
    let whens = |status: Status| -> Vec<String> {
        let changes = status.uncommitted.into_iter();
        changes.map(|change| change.when.unwrap()).collect()
    };
    computer.apply(&[add_app("blender")]).await.unwrap();
    let before = whens(computer.status().await);
    assert_eq!(before.len(), 1);
    computer.apply(&[add_app("gimp")]).await.unwrap();
    written();
    let after = whens(computer.status().await);
    assert_eq!(after.len(), 2);
    assert_eq!(after[0], before[0]);
    assert!(after[1] != before[0]);
}

#[tokio::test]
async fn three_clicks_are_three_changes_and_go_into_versions_one_by_one() {
    let computer = committed(PROFILE).await;
    computer.write("Pictures/harbor.jpg", "a picture");
    let status = computer.status().await;
    assert_eq!((status.uncommitted.len(), status.pending.len()), (0, 0));
    assert_eq!(status.computer.as_deref(), Some("desktop"));
    assert_eq!(
        (status.computers, status.notice),
        (vec!["desktop".into()], None)
    );

    let shortcut = Change::SetShortcut {
        shortcut: Shortcut {
            keys: "Super+B".into(),
            open: Some("blender".into()),
            action: None,
            run: None,
        },
        computers: Computers::All,
    };
    computer
        .apply(&[
            add_app("blender"),
            shortcut,
            wallpaper("~/Pictures/harbor.jpg"),
        ])
        .await
        .unwrap();
    let status = computer.status().await;
    let texts: Vec<&str> = status
        .uncommitted
        .iter()
        .map(|c| &*c.difference.text)
        .collect();
    assert_eq!(
        texts,
        [
            "Blender installed",
            "Super + B opens Blender",
            "Wallpaper: harbor.jpg"
        ]
    );
    // Only the app isn't there at once, and nobody has to build it.
    let waits = |one: &Pending| {
        let key = &one.difference.key;
        key == "software.apps.blender" && one.state == PendingState::Building
    };
    assert!(status.pending.iter().all(waits), "{:?}", status.pending);

    let profile = computer.proxy().await;
    let picture = &status.uncommitted[2];
    assert_eq!(picture.files, ["assets/harbor.jpg", "doma.toml"]);
    let diff = profile.diff(&[&picture.id]).await.unwrap();
    assert!(
        diff.contains("+wallpaper = ") && !diff.contains("blender"),
        "{diff}"
    );
    let version = in_time(profile.commit("A new wallpaper", &[&picture.id]))
        .await
        .unwrap();
    assert_eq!(computer.git(&["rev-parse", "HEAD"]), version);
    let committed = computer.git(&["show", "HEAD:doma.toml"]);
    assert!(committed.contains("harbor.jpg") && !committed.contains("blender"));
    let status = computer.status().await;
    assert_eq!(status.uncommitted.len(), 2);
    assert_eq!(status.unpushed, ["A new wallpaper", "Start"]);

    in_time(profile.commit("", &[])).await.unwrap();
    assert_eq!(
        computer.git(&["log", "-1", "--format=%s"]),
        "Blender installed and 1 more"
    );
    assert_eq!(computer.git(&["status", "--porcelain"]), "");
    assert_eq!(error(profile.commit("", &[]).await).0, "Refused");
    assert_eq!(error(profile.diff(&["0123"]).await).0, "NotFound");
}

#[tokio::test]
async fn an_included_file_goes_along_and_stays_an_ordinary_file() {
    let computer = committed(PROFILE).await;
    computer.write("film/a.txt", "one");
    computer.write("film/.git/config", "somebody else's");
    computer.write("film/sub/b.txt", "two");
    computer.write("film/secret/c.txt", "three");
    let leave_out = Change::SetFile {
        path: "~/film/secret".into(),
        include: Some(false),
        encrypted: None,
        computers: Computers::All,
    };
    computer
        .apply(&[include("~/film"), leave_out])
        .await
        .unwrap();
    let folder = computer.about("~/film/a.txt").await;
    assert!(folder.included && !folder.encrypted);
    let profile = computer.proxy().await;
    in_time(profile.commit("My film", &[])).await.unwrap();
    let files = computer.git(&["ls-tree", "-r", "--name-only", "HEAD"]);
    assert_eq!(files, "doma.toml\nhome/film/a.txt\nhome/film/sub/b.txt");

    // Any program can change it. Nobody is told, but the next look at Your changes notices.
    computer.write("film/a.txt", "another");
    let status = computer
        .status_until(|status| !status.uncommitted.is_empty())
        .await;
    assert_eq!(
        status.uncommitted[0].difference.text,
        "~/film/a.txt changed"
    );
    std::fs::remove_file(computer.home("film/sub/b.txt")).unwrap();
    in_time(profile.commit("", &[])).await.unwrap();
    let files = computer.git(&["ls-tree", "-r", "--name-only", "HEAD"]);
    assert_eq!(files, "doma.toml\nhome/film/a.txt");
    assert_eq!(computer.git(&["show", "HEAD:home/film/a.txt"]), "another");

    // Everything is gone at once. That may be `mv`, so it is only said.
    std::fs::rename(computer.home("film"), computer.home("moved")).unwrap();
    let status = computer
        .status_until(|status| status.notice.is_some())
        .await;
    assert_eq!(
        status.notice.as_deref(),
        Some("~/film is in the profile, but the file is gone.")
    );
    assert_eq!(status.uncommitted.len(), 0);
}

#[tokio::test]
async fn a_new_computer_gets_the_files_and_deletes_none() {
    let mut computer = Computer::empty().await;
    let text = format!("{PROFILE}\n[files]\n\"~/notes\" = {{ include = true }}\n");
    computer.write(".config/doma/doma.toml", text);
    computer.write(".config/doma/home/notes/a.txt", "from the other one");
    computer.write(".config/doma/home/notes/b.txt", "also");
    computer.write("notes/b.txt", "mine");
    computer.commit_by_hand();
    computer.start().await;
    let status = computer
        .status_until(|status| {
            status
                .uncommitted
                .iter()
                .any(|c| c.difference.key.ends_with("b.txt"))
        })
        .await;
    assert_eq!(status.uncommitted.len(), 1);
    in_time(async {
        let seen = computer.home(".local/state/doma/files.json");
        while !std::fs::read_to_string(&seen).is_ok_and(|seen| seen.contains("a.txt")) {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert_eq!(computer.read("notes/a.txt"), "from the other one");
    assert_eq!(computer.read("notes/b.txt"), "mine", "never replaced");
    // Once it has been here, a missing file is a deleted one.
    std::fs::remove_file(computer.home("notes/a.txt")).unwrap();
    let status = computer
        .status_until(|status| status.uncommitted.len() == 2)
        .await;
    let texts: Vec<&str> = status
        .uncommitted
        .iter()
        .map(|c| &*c.difference.text)
        .collect();
    assert!(texts.iter().any(|text| text.contains("a.txt")), "{texts:?}");
}

#[tokio::test]
async fn a_version_reaches_the_other_computer() {
    let computer = Computer::empty().await;
    let there = computer.outside("remote.git");
    git(
        computer.outside("").as_path(),
        &[
            "init",
            "--quiet",
            "--bare",
            "--initial-branch",
            "main",
            "remote.git",
        ],
    );
    let mut computer = computer;
    let address = there.display();
    let text = format!("{PROFILE}\n[git]\nprivate = \"file://{address}\"\n");
    computer.write(".config/doma/doma.toml", &text);
    computer.commit_by_hand();
    computer.start().await;
    let profile = computer.proxy().await;
    let mut listener = computer.listen().await;

    let job = profile.push().await.unwrap();
    let end = listener.end_of(&job).await;
    assert_eq!(
        (end.state, end.result),
        (JobState::Done, Some(json!({"versions": 1})))
    );
    assert!(computer.status().await.unpushed.is_empty());
    let state: doma_bus::types::GitState =
        serde_json::from_str(&profile.git_state().await.unwrap()).unwrap();
    assert_eq!(state.pushed.unwrap().message, "Start");

    // The other computer pushes something.
    git(
        computer.outside("").as_path(),
        &["clone", "--quiet", "remote.git", "other"],
    );
    let other = computer.outside("other");
    std::fs::write(other.join("doma.toml"), text.replace("firefox", "krita")).unwrap();
    git(
        &other,
        &[
            "commit",
            "--quiet",
            "--all",
            "--message",
            "Krita\n\nDoma-Computer: thinkpad",
        ],
    );
    git(&other, &["push", "--quiet"]);
    let job = profile.look().await.unwrap();
    assert_eq!(
        listener.end_of(&job).await.result,
        Some(json!({"versions": 1}))
    );
    let status = computer.status().await;
    assert_eq!(
        (&*status.incoming[0].computer, status.incoming[0].versions),
        ("thinkpad", 1)
    );
    assert!(status.looked.is_some() && status.newest.is_some());

    computer.apply(&[add_app("blender")]).await.unwrap();
    in_time(profile.commit("Blender", &[])).await.unwrap();
    let job = profile.push().await.unwrap();
    let end = listener.end_of(&job).await;
    assert_eq!(
        (end.state, end.code.as_deref()),
        (JobState::Failed, Some("needs-changes"))
    );
}

/// `services/push-check` tests the look itself. This one is about the way to it, and no window can open here.
#[tokio::test]
async fn a_version_with_a_key_in_it_stays_here() {
    let mut computer = Computer::empty().await;
    let key = doma_key_finder::fake::github(1);
    let text = format!(
        "{PROFILE}\n[git]\nprivate = \"git@git.shop.example:doma.git\"\n\n[[shortcut]]\nkeys = \"Super+B\"\nrun = \"upload {key}\"\n"
    );
    let line = 1 + text.lines().position(|line| line.contains(&key)).unwrap();
    computer.write(".config/doma/doma.toml", &text);
    computer.commit_by_hand();
    computer.start().await;
    let mut listener = computer.listen().await;
    let job = computer.proxy().await.push().await.unwrap();
    let end = listener.end_of(&job).await;
    assert_eq!(end.state, JobState::Failed);
    let error = end.error.unwrap();
    for part in [
        "Your versions stay here",
        &format!("doma.toml, line {line}"),
        &key[..8],
    ] {
        assert!(error.contains(part), "{part} is missing in: {error}");
    }
    assert!(!error.contains(&key[..14]), "{error}");
}

#[tokio::test]
async fn without_an_address_a_push_says_where_to_enter_one() {
    let computer = committed(PROFILE).await;
    let mut listener = computer.listen().await;
    let job = computer.proxy().await.push().await.unwrap();
    let end = listener.end_of(&job).await;
    assert_eq!(end.code.as_deref(), Some("no-repository"));
    assert!(end.error.unwrap().contains("Control Panel"));
}

#[tokio::test]
async fn an_app_with_a_part_of_the_system_is_built_and_then_activated_after_a_click() {
    let computer = committed(PROFILE).await;
    let helper = Activation::default();
    let _bus = helper.on(&computer).await;
    let (prompt, _prompt_bus) = Prompt::on(&computer, "no").await;
    let profile = computer.proxy().await;
    let mut listener = computer.listen().await;
    computer.status().await;
    computer.apply(&[add_app("steam")]).await.unwrap();

    let job = in_time(profile.build()).await.unwrap();
    let said = listener.all_of(&job).await;
    assert_eq!(said[0].text, "Building: Steam installed");
    let end = said.last().unwrap();
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let snapshot = end.result.as_ref().unwrap()["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();
    let status = computer.status().await;
    assert_eq!(status.pending[0].state, PendingState::Built);
    assert_eq!(status.pending[0].snapshot.as_ref(), Some(&snapshot));

    // A new wallpaper doesn't ask for another build.
    computer.write("a.jpg", "a picture");
    computer.apply(&[wallpaper("~/a.jpg")]).await.unwrap();
    assert_eq!(
        computer.status().await.pending[0].state,
        PendingState::Built
    );

    assert_eq!(error(profile.activate("sha256-0").await).0, "Refused");
    assert_eq!(error(profile.activate(&snapshot).await).0, "Denied");
    assert_eq!(prompt.asked()[0].differences[0].text, "Steam installed");
    assert_eq!(helper.calls(), ["prepare"]);
    *prompt.answer.lock().unwrap() = "yes";
    let job = in_time(profile.activate(&snapshot)).await.unwrap();
    let end = listener.end_of(&job).await;
    assert_eq!(
        end.result,
        Some(json!({"generation": 1, "needs-restart": false})),
        "{end:?}"
    );
    assert_eq!(helper.calls(), ["prepare", "prepare", "switch now"]);
    assert!(computer.status().await.pending.is_empty());
}

#[tokio::test]
async fn a_kernel_waits_for_the_restart() {
    let computer = committed(PROFILE).await;
    let helper = Activation::default();
    *helper.needs_restart.lock().unwrap() = true;
    let _bus = helper.on(&computer).await;
    let (_prompt, _prompt_bus) = Prompt::on(&computer, "yes").await;
    let profile = computer.proxy().await;
    let mut listener = computer.listen().await;
    computer.status().await;
    let kernel = Change::Set {
        key: "system.kernel".into(),
        value: json!("latest"),
        computers: Computers::All,
    };
    computer.apply(&[kernel]).await.unwrap();
    let job = in_time(profile.build()).await.unwrap();
    let end = listener.end_of(&job).await;
    let snapshot = end.result.unwrap()["snapshot"].as_str().unwrap().to_owned();
    // This helper is an older one, and doesn't say why.
    let restart = computer.status().await.restart;
    assert_eq!(restart.as_deref(), Some("It needs a restart."));
    let job = in_time(profile.activate(&snapshot)).await.unwrap();
    let end = listener.end_of(&job).await;
    assert_eq!(
        end.result,
        Some(json!({"generation": 1, "needs-restart": true}))
    );
    assert_eq!(helper.calls().last().unwrap(), "switch next-boot");
    let status = computer.status().await;
    assert_eq!(status.pending[0].state, PendingState::NeedsRestart);
    assert_eq!(status.restart, None);
}

/// An update changes no setting, only the lock file.
#[tokio::test]
async fn an_update_with_a_new_kernel_says_so_before_and_after_the_click() {
    let computer = committed(PROFILE).await;
    let helper = Activation::default();
    *helper.needs_restart.lock().unwrap() = true;
    *helper.reasons.lock().unwrap() = Some(vec!["kernel".into()]);
    let _bus = helper.on(&computer).await;
    let (_prompt, _prompt_bus) = Prompt::on(&computer, "yes").await;
    let profile = computer.proxy().await;
    let mut listener = computer.listen().await;
    computer.status().await;
    let lock = r#"{"nodes": {"root": {}}, "root": "root", "version": 7}"#;
    computer.write(".config/doma/flake.lock", lock);
    let of_lock = |status: &Status, state| {
        let mut pending = status.pending.iter();
        pending.any(|pending| pending.difference.key == "lock" && pending.state == state)
    };
    computer
        .status_until(|status| of_lock(status, PendingState::Waiting))
        .await;
    let job = in_time(profile.build()).await.unwrap();
    let end = listener.end_of(&job).await;
    let snapshot = end.result.unwrap()["snapshot"].as_str().unwrap().to_owned();
    let status = computer.status().await;
    assert!(of_lock(&status, PendingState::Built), "{status:?}");
    assert_eq!(
        status.restart.as_deref(),
        Some("It needs a restart, because the kernel is new.")
    );
    let job = in_time(profile.activate(&snapshot)).await.unwrap();
    listener.end_of(&job).await;
    let status = computer.status().await;
    assert!(of_lock(&status, PendingState::NeedsRestart), "{status:?}");
}

/// Everything is active, and only the first picture of the next start will be another one.
#[tokio::test]
async fn a_new_unlock_screen_shows_after_a_restart() {
    let computer = committed(PROFILE).await;
    let folder = computer.folder.path();
    let start = |system: &str, picture: &str| {
        // One entry of an archive as Linux wants it, and the end.
        let entry = |name: &str, content: &str| {
            let sizes = [
                0o100_644,
                0,
                0,
                0,
                0,
                content.len(),
                0,
                0,
                0,
                0,
                name.len() + 1,
                0,
            ];
            let sizes: String = sizes.iter().map(|size| format!("{size:08x}")).collect();
            let padded = |mut text: String, before: usize| {
                while !(before + text.len()).is_multiple_of(4) {
                    text.push('\0');
                }
                text
            };
            let head = padded(format!("07070100000000{sizes}{name}\0"), 0);
            head + &padded(content.to_owned(), 0)
        };
        let hash = system.chars().next().unwrap().to_string().repeat(32);
        let theme = format!("nix/store/{hash}-doma-splash/night.png");
        let whole = [
            entry("etc/crypttab", "doma"),
            entry(&theme, picture),
            entry("TRAILER!!!", ""),
        ];
        std::fs::create_dir_all(folder.join(system)).unwrap();
        std::fs::write(folder.join(system).join("initrd"), whole.concat()).unwrap();
    };
    start("booted-system", "three houses");
    start("system", "three houses");
    let _listener = computer.listen().await;
    assert_eq!(computer.status().await.pending, []);

    // A switch makes this another file. Here, it is the same one with something else in it.
    let other = folder.join("system/initrd");
    start("system", "four houses");
    std::fs::rename(&other, folder.join("system/new")).unwrap();
    std::os::unix::fs::symlink("new", &other).unwrap();
    computer.write(".config/doma/doma.toml", computer.doma_toml() + "\n");
    let status = computer
        .status_until(|status| !status.pending.is_empty())
        .await;
    let [part] = &status.pending[..] else {
        panic!("{status:?}");
    };
    assert_eq!(part.difference.text, "The unlock screen");
    assert!(part.shows_at_next_start() && part.state == PendingState::NeedsRestart);
}

#[tokio::test]
async fn a_failed_build_can_be_undone() {
    let computer = committed(PROFILE).await;
    let helper = Activation::default();
    let why = "This version couldn't be built. The running system is unchanged.\n\nerror: boom\nlast line";
    *helper.fails.lock().unwrap() = Some(why.into());
    let _bus = helper.on(&computer).await;
    let profile = computer.proxy().await;
    let mut listener = computer.listen().await;
    computer.status().await;
    computer
        .apply(&[add_app("steam"), add_app("bleachbit")])
        .await
        .unwrap();
    let job = in_time(profile.build()).await.unwrap();
    let end = listener.end_of(&job).await;
    assert_eq!(
        (end.state, end.code.as_deref()),
        (JobState::Failed, Some("build-failed"))
    );
    let short = "This version couldn't be built. The running system is unchanged.";
    assert_eq!(end.error.as_deref(), Some(short));
    let status = computer.status().await;
    let pending = &status.pending[0];
    assert_eq!(
        (pending.state, pending.error.as_deref()),
        (PendingState::Failed, Some(short))
    );
    assert_eq!(pending.log.as_deref(), Some("error: boom\nlast line"));

    // By the ID of the uncommitted change.
    let change = status
        .uncommitted
        .iter()
        .find(|c| c.difference.key == "software.apps.steam");
    in_time(profile.undo(&change.unwrap().id)).await.unwrap();
    let apps = computer.setup().await.software.apps;
    assert!(!apps.contains(&"steam".into()) && apps.contains(&"bleachbit".into()));
    assert_eq!(
        computer.status().await.pending[0].state,
        PendingState::Waiting
    );
    // By its key, although it is committed.
    in_time(profile.commit("BleachBit", &[])).await.unwrap();
    in_time(profile.undo("software.apps.bleachbit"))
        .await
        .unwrap();
    assert_eq!(computer.doma_toml(), PROFILE);
    assert!(computer.status().await.pending.is_empty());
    assert_eq!(
        error(profile.undo("software.apps.krita").await).0,
        "NotFound"
    );
}

#[tokio::test]
async fn a_file_goes_back_to_the_last_version_and_what_was_in_it_stays_in_history() {
    let mut computer = Computer::empty().await;
    let text = format!("{PROFILE}\n[files]\n\"~/notes\" = {{ include = true }}\n");
    computer.write(".config/doma/doma.toml", text);
    for (name, content) in [("a.txt", "first"), ("b.txt", "stays")] {
        computer.write(&format!(".config/doma/home/notes/{name}"), content);
        computer.write(&format!("notes/{name}"), content);
    }
    computer.commit_by_hand();
    computer.start().await;
    let profile = computer.proxy().await;
    let of = |status: &Status, name: &str| {
        let mut all = status.uncommitted.iter();
        all.find(|c| c.difference.key.ends_with(name))
            .map(|c| c.id.clone())
    };

    computer.write("notes/a.txt", "an edit that was wrong");
    computer.write("notes/b.txt", "an edit that is right");
    let status = computer
        .status_until(|status| status.uncommitted.len() == 2)
        .await;
    in_time(profile.undo(&of(&status, "a.txt").unwrap()))
        .await
        .unwrap();
    assert_eq!(computer.read("notes/a.txt"), "first");
    assert_eq!(computer.read("notes/b.txt"), "an edit that is right");
    let status = computer.status().await;
    assert_eq!((of(&status, "a.txt"), status.uncommitted.len()), (None, 1));
    let versions = in_time(profile.versions(5)).await.unwrap();
    let versions: Vec<Version> = serde_json::from_str(&versions).unwrap();
    let kept = format!("{}:home/notes/a.txt", versions[0].id);
    assert_eq!(computer.git(&["show", &kept]), "an edit that was wrong");

    // One that was deleted comes back.
    std::fs::remove_file(computer.home("notes/a.txt")).unwrap();
    let status = computer
        .status_until(|status| of(status, "a.txt").is_some())
        .await;
    in_time(profile.undo(&of(&status, "a.txt").unwrap()))
        .await
        .unwrap();
    assert_eq!(computer.read("notes/a.txt"), "first");

    // A new one has nothing to go back to, and Doma doesn't delete it.
    computer.write("notes/c.txt", "new");
    let status = computer
        .status_until(|status| of(status, "c.txt").is_some())
        .await;
    let refused = error(profile.undo(&of(&status, "c.txt").unwrap()).await);
    assert!(refused.1.contains("is new"), "{refused:?}");
    assert_eq!(computer.read("notes/c.txt"), "new");
}

#[tokio::test]
async fn a_newer_build_replaces_the_running_one() {
    let computer = committed(PROFILE).await;
    let helper = Activation::default();
    let go = Arc::new(Notify::new());
    *helper.wait.lock().unwrap() = Some(Arc::clone(&go));
    let _bus = helper.on(&computer).await;
    let profile = computer.proxy().await;
    let mut listener = computer.listen().await;
    computer.status().await;
    computer.apply(&[add_app("steam")]).await.unwrap();
    let first = in_time(profile.build()).await.unwrap();
    assert_eq!(
        in_time(profile.build()).await.unwrap(),
        first,
        "the same build"
    );
    while listener.until(&first, JobState::Running).await.percent != Some(40) {}
    assert_eq!(
        computer.status().await.pending[0].state,
        PendingState::Building
    );

    // An app that needs no build changes nothing about it.
    computer.apply(&[add_app("krita")]).await.unwrap();
    assert_eq!(in_time(profile.build()).await.unwrap(), first);
    computer.apply(&[add_app("bleachbit")]).await.unwrap();
    let second = in_time(profile.build()).await.unwrap();
    assert_ne!(first, second);
    assert_eq!(listener.end_of(&first).await.state, JobState::Cancelled);
    while listener.until(&second, JobState::Running).await.percent != Some(40) {}
    go.notify_waiters();
    assert_eq!(listener.end_of(&second).await.state, JobState::Done);
    // The app has a job of its own.
    computer.settled().await;
    let status = computer.status().await;
    assert!(
        status
            .pending
            .iter()
            .all(|p| p.state == PendingState::Built)
    );
}

#[tokio::test]
async fn without_the_helper_a_build_says_so() {
    let computer = committed(PROFILE).await;
    let mut listener = computer.listen().await;
    let job = in_time(computer.proxy().await.build()).await.unwrap();
    assert_eq!(
        listener.end_of(&job).await.code.as_deref(),
        Some("unavailable")
    );
}

#[tokio::test]
async fn the_running_system_says_what_is_active() {
    for is_older in [false, true] {
        let mut computer = Computer::empty().await;
        let software = json!({"apps": ["krita", "steam"]});
        let setup = json!({"schema": 1, "name": "A", "build": "1.0", "software": software});
        std::fs::write(
            computer.outside("system/doma/setup.json"),
            setup.to_string(),
        )
        .unwrap();
        computer.write(".config/doma/doma.toml", PROFILE);
        computer.commit_by_hand();
        if is_older {
            computer.is_older();
        }
        computer.start().await;
        let pending = computer.status().await.pending;
        let texts: Vec<&str> = pending.iter().map(|p| &*p.difference.text).collect();
        match is_older {
            // What was wanted when the system was built says nothing about the apps of today.
            false => assert_eq!(texts, ["Steam removed"]),
            true => assert_eq!(
                texts,
                ["Firefox installed", "Krita removed", "Steam removed"]
            ),
        }
        let waits = |one: &Pending| {
            (one.state, one.difference.activation)
                == (PendingState::Waiting, doma_profile::Activation::Rebuild)
        };
        assert!(pending.iter().all(waits), "{pending:?}");
    }
}

#[tokio::test]
async fn a_file_that_cant_be_encrypted_holds_up_nothing_else() {
    let computer = committed(PROFILE).await;
    let encrypt = |path: &str| Change::SetFile {
        path: path.into(),
        include: Some(true),
        encrypted: Some(true),
        computers: Computers::All,
    };
    computer.write(".aws/credentials", "secret");
    computer
        .apply(&[encrypt("~/.aws/credentials")])
        .await
        .unwrap();
    computer.apply(&[add_app("blender")]).await.unwrap();
    let status = computer.status().await;
    assert!(status.needs_recovery_key);
    let notice = status.notice.unwrap();
    assert!(notice.starts_with("~/.aws/credentials can't go into your repository yet."));
    assert!(notice.contains("recovery key"), "{notice}");
    let id = |part: &str| {
        let mut all = status.uncommitted.iter();
        let found = all.find(|change| change.difference.key.contains(part));
        found.unwrap().id.clone()
    };
    let profile = computer.proxy().await;
    in_time(profile.diff(&[])).await.unwrap();
    let first = computer.git(&["rev-parse", "HEAD"]);
    in_time(profile.compare(&first)).await.unwrap();
    // The entry alone would look as if the file were safe.
    for changes in [vec![id("credentials")], Vec::new()] {
        let changes: Vec<&str> = changes.iter().map(String::as_str).collect();
        let refused = error(in_time(profile.commit("Keys", &changes)).await);
        assert_eq!((refused.0.as_str(), refused.1), ("Refused", notice.clone()));
    }
    let blender = in_time(profile.commit("Blender", &[&id("blender")])).await;
    assert_eq!(computer.git(&["rev-parse", "HEAD"]), blender.unwrap());
    computer.apply(&[add_app("krita")]).await.unwrap();
    in_time(profile.undo("software.apps.krita")).await.unwrap();

    // With a key, it goes in like anything else.
    computer.set_up_secrets().await;
    in_time(profile.commit("Keys", &[])).await.unwrap();
    let files = computer.git(&["ls-files", "secrets"]);
    assert!(files.contains("credentials.age"), "{files}");
    let status = computer.status().await;
    assert!(!status.needs_recovery_key);
    assert_eq!((status.notice, status.uncommitted.len()), (None, 0));
}

#[tokio::test]
async fn a_new_computer_can_commit_before_it_may_read_the_secrets() {
    let mut computer = committed(PROFILE).await;
    computer.set_up_secrets().await;
    computer.write(".ssh/config", "Host a");
    let include = Change::SetFile {
        path: "~/.ssh/config".into(),
        include: Some(true),
        encrypted: Some(true),
        computers: Computers::All,
    };
    computer.apply(&[include]).await.unwrap();
    let profile = computer.proxy().await;
    in_time(profile.commit("Encrypted", &[])).await.unwrap();
    // From here on, this is another computer: it has another key, and a file of its own.
    computer.stop().await;
    std::fs::remove_file(computer.home(".local/state/doma/key")).unwrap();
    computer.write(".ssh/config", "Host b");
    computer.start().await;
    computer.apply(&[add_app("blender")]).await.unwrap();
    let status = computer.status().await;
    assert!(status.needs_recovery_key);
    let notice = status.notice.unwrap();
    assert!(notice.contains("~/.ssh/config"), "{notice}");
    let profile = computer.proxy().await;
    in_time(profile.commit("Blender", &[])).await.unwrap();
    let log = computer.git(&["log", "-1", "--format=%s", "--name-only"]);
    assert_eq!(log, "Blender\n\ndoma.toml");
    assert_eq!(computer.read(".ssh/config"), "Host b");
}

/// Builds the present profile and activates it.
async fn activate(computer: &Computer, listener: &mut common::Listener) -> String {
    let profile = computer.proxy().await;
    let job = in_time(profile.build()).await.unwrap();
    let end = listener.end_of(&job).await;
    let snapshot = end.result.unwrap()["snapshot"].as_str().unwrap().to_owned();
    let job = in_time(profile.activate(&snapshot)).await.unwrap();
    assert_eq!(listener.end_of(&job).await.state, JobState::Done);
    snapshot
}

#[tokio::test]
async fn a_kernel_that_was_taken_back_doesnt_start_the_next_time() {
    let computer = committed(PROFILE).await;
    let helper = Activation::default();
    let _bus = helper.on(&computer).await;
    let (_prompt, _prompt_bus) = Prompt::on(&computer, "yes").await;
    let mut listener = computer.listen().await;
    computer.status().await;
    computer.apply(&[add_app("steam")]).await.unwrap();
    activate(&computer, &mut listener).await;
    let kernel = Change::Set {
        key: "system.kernel".into(),
        value: json!("latest"),
        computers: Computers::All,
    };
    // With Undo, and by hand.
    for by_hand in [false, true] {
        let before = computer.doma_toml();
        *helper.needs_restart.lock().unwrap() = true;
        computer.apply(std::slice::from_ref(&kernel)).await.unwrap();
        activate(&computer, &mut listener).await;
        assert_eq!(helper.calls().last().unwrap(), "switch next-boot");
        computer
            .status_until(|status| {
                let mut pending = status.pending.iter();
                pending.any(|pending| pending.state == PendingState::NeedsRestart)
            })
            .await;
        if by_hand {
            computer.write(".config/doma/doma.toml", before);
        } else {
            let profile = computer.proxy().await;
            in_time(profile.undo("system.kernel")).await.unwrap();
        }
        in_time(async {
            while helper.calls().last().unwrap() != "go to 1 now" {
                listener.next().await;
            }
        })
        .await;
        assert!(computer.status().await.pending.is_empty());
    }
}

#[tokio::test]
async fn the_prompt_shows_what_a_built_version_changes_and_not_what_the_profile_says_by_now() {
    let computer = committed(PROFILE).await;
    let helper = Activation::default();
    let _bus = helper.on(&computer).await;
    let (prompt, _prompt_bus) = Prompt::on(&computer, "yes").await;
    let mut listener = computer.listen().await;
    computer.status().await;
    let before = computer.doma_toml();
    let port = Change::Set {
        key: "network.open-ports".into(),
        value: json!([22]),
        computers: Computers::All,
    };
    computer.apply(&[port, add_app("steam")]).await.unwrap();
    let profile = computer.proxy().await;
    let job = in_time(profile.build()).await.unwrap();
    let end = listener.end_of(&job).await;
    let snapshot = end.result.unwrap()["snapshot"].as_str().unwrap().to_owned();
    computer.write(".config/doma/doma.toml", before);
    while !listener
        .changed()
        .await
        .iter()
        .any(|key| key.contains("steam"))
    {}

    *prompt.answer.lock().unwrap() = "no";
    let refused = in_time(profile.activate(&snapshot)).await;
    assert_eq!(error(refused).0, "Denied");
    let asked = prompt.asked().pop().unwrap();
    let texts: Vec<&str> = asked.differences.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(asked.differences.iter().any(|d| d.sensitive), "{texts:?}");
    assert!(texts.contains(&"Steam installed"), "{texts:?}");
}

#[tokio::test]
async fn stored_passwords_go_along_with_a_build() {
    let computer = committed(PROFILE).await;
    let helper = Activation::default();
    let _bus = helper.on(&computer).await;
    let mut listener = computer.listen().await;
    computer.status().await;
    computer.set_up_secrets().await;
    computer.set_secret("wifi-home", b"correct horse").await;
    let wifi = Change::Set {
        key: "wifi".into(),
        value: json!([{"name": "Home", "password": "wifi-home"}]),
        computers: Computers::All,
    };
    computer.apply(&[wifi]).await.unwrap();
    let profile = computer.proxy().await;
    let job = in_time(profile.build()).await.unwrap();
    let end = listener.end_of(&job).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let sent = helper.passwords.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert!(sent[0]["secrets"]["wifi-home"].is_string());
    let key = sent[0]["identity"].as_str().unwrap();
    assert!(key.starts_with("/persistent/") && key.ends_with("/.local/state/doma/key"));
}

#[tokio::test]
async fn a_program_from_outside_stops_a_service_only_if_the_owner_agrees() {
    let computer = committed(PROFILE).await;
    let helper = Activation::default();
    let _bus = helper.on(&computer).await;
    let (prompt, _prompt_bus) = Prompt::on(&computer, "no").await;
    let profile = computer.proxy().await;
    // Nobody is asked about something that isn't a service.
    for (name, act) in [
        ("../x", "stop"),
        ("a.service b.service", "stop"),
        ("-.mount", "stop"),
        ("docker", "mask"),
    ] {
        assert_eq!(
            error(profile.service(name, act).await).0,
            "Refused",
            "{name} {act}"
        );
    }
    assert!(prompt.asked().is_empty());
    assert_eq!(error(profile.service("docker", "stop").await).0, "Denied");
    assert_eq!(prompt.asked()[0].wants, "stop the service docker");
    assert!(helper.calls().is_empty());
    *prompt.answer.lock().unwrap() = "yes";
    profile.service("docker", "restart").await.unwrap();
    assert_eq!(helper.calls(), ["service docker restart"]);
}

#[tokio::test]
async fn git_author_is_local_and_only_changes_new_commits() {
    use doma_bus::types::GitAuthor;
    let computer = committed(PROFILE).await;
    let profile = computer.proxy().await;
    let before = computer.git(&["show", "-s", "--format=%an <%ae>"]);
    computer.git(&["config", "--local", "user.name", "Mira"]);
    let partial: GitAuthor = serde_json::from_str(&profile.git_author().await.unwrap()).unwrap();
    assert_eq!(partial.name, "Mira");
    assert!(partial.email.is_empty());
    assert!(profile.set_git_author("Other", "no address").await.is_err());
    assert!(
        profile
            .set_git_author("Mira\n[other]", "me@example.org")
            .await
            .is_err()
    );
    assert_eq!(computer.git(&["config", "--local", "user.name"]), "Mira");
    let email = "12345678+miravale@users.noreply.github.com";
    profile.set_git_author("Mira Vale", email).await.unwrap();
    computer.apply(&[add_app("blender")]).await.unwrap();
    profile.commit("Studio", &[]).await.unwrap();
    assert_eq!(
        computer.git(&["show", "-s", "--format=%an <%ae>|%cn <%ce>"]),
        format!("Mira Vale <{email}>|Mira Vale <{email}>")
    );
    assert_eq!(
        computer.git(&["show", "-s", "--format=%an <%ae>", "HEAD^"]),
        before
    );
    profile
        .set_git_author("Mira", "mira@example.org")
        .await
        .unwrap();
    assert_eq!(
        computer.git(&["config", "--local", "user.email"]),
        "mira@example.org"
    );
    assert!(computer.status().await.uncommitted.is_empty());
}

/// Waits until the profile has this answer.
async fn says(listener: &mut common::Listener, file: &std::path::Path, what: &str) {
    while !std::fs::read_to_string(file).is_ok_and(|text| text.contains(what)) {
        listener.next().await;
    }
}

#[tokio::test]
async fn answers_travel_over_the_bus_and_only_the_owner_takes_one_back() {
    use doma_permissions::files::{ARRIVING, Here};
    use doma_permissions::{App, Kept, Lines};
    let computer = committed(PROFILE).await;
    let (prompt, _prompt_bus) = Prompt::on(&computer, "no").await;
    let profile = computer.proxy().await;
    let mut listener = computer.listen().await;
    let folder = computer.home(".local/state/doma/permissions");
    std::fs::create_dir_all(&folder).unwrap();
    // As the permission service does it.
    let answer = |level: &str| {
        let lines = Lines::from([("internet".into(), level.into())]);
        let app = App::new("blender").with_lines(&lines).unwrap();
        std::fs::write(
            folder.join("blender.json"),
            serde_json::to_vec(&app).unwrap(),
        )
        .unwrap();
    };
    let counts = || {
        let here = Here::read(&folder).unwrap();
        here.apps["blender"].as_ref().unwrap().kept()["internet"].clone()
    };
    let file = computer.home(".config/doma/permissions.toml");
    answer("yes");
    profile.answers_changed().await.unwrap();
    says(&mut listener, &file, "app.blender.internet = \"yes\"").await;
    profile.commit("", &[]).await.unwrap();
    answer("no");
    profile.answers_changed().await.unwrap();
    says(&mut listener, &file, "app.blender.internet = \"no\"").await;
    let change = computer.status().await.uncommitted.remove(0).difference;
    assert_eq!(change.text, "What Blender may do: Internet No");

    // A program from outside can't get the right back by itself.
    let undone = profile.undo("permissions.blender").await;
    assert_eq!(error(undone).0, "Denied");
    let wants = "take back what you have answered about an app";
    assert_eq!(prompt.asked()[0].wants, wants);
    assert!(counts() == "no" && !folder.join(ARRIVING).exists());
    *prompt.answer.lock().unwrap() = "yes";
    profile.undo("permissions.blender").await.unwrap();
    says(&mut listener, &file, "\"yes\"").await;
    assert_eq!(counts(), "yes");

    // An edit by hand counts, too.
    std::fs::write(&file, "app.blender.internet = \"ask\"\n").unwrap();
    while counts() != "ask" {
        listener.next().await;
    }
}
