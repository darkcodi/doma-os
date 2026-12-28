//! Opening, using and sharing over the bus, where a job goes through several programs.

mod common;

use common::{Activation, Computer, Prompt, git, in_time};
use doma_bus::types::{JobState, Opened, PendingState, ShareReview};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};

const LOCK: &str = r#"{"nodes":{"doma":{"original":{"type":"github","owner":"darkcodi","repo":"doma-os"},"locked":{"type":"github","owner":"darkcodi","repo":"doma-os","rev":"1111111111111111111111111111111111111111","narHash":"sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}},"root":{"inputs":{"doma":"doma"}}},"root":"root","version":7}"#;

const MIRA: &str = r#"schema = 1
name = "Mira's studio"
build = "1.0"

[software]
apps = ["blender"]

[services]
remote-sign-in = true

[files]
"~/notes.txt" = { include = true }
"#;

fn mira(computer: &Computer) -> String {
    let folder = computer.outside("mira");
    fs::create_dir_all(folder.join("home")).unwrap();
    fs::write(folder.join("doma.toml"), MIRA).unwrap();
    fs::write(folder.join("flake.lock"), LOCK).unwrap();
    fs::write(folder.join("home/notes.txt"), "Mira's notes").unwrap();
    folder.display().to_string()
}

async fn open(computer: &Computer, source: &str) -> Opened {
    let opened = in_time(computer.proxy().await.open(source, "")).await;
    serde_json::from_str(&opened.unwrap()).unwrap()
}

#[tokio::test]
async fn using_a_setup_takes_a_yes_and_ends_with_the_desktop_that_was_reviewed() {
    let computer = Computer::with(common::PROFILE).await;
    let helper = Activation::default();
    let _helper = helper.on(&computer).await;
    let service = computer.proxy().await;
    let opened = open(&computer, &mira(&computer)).await;
    assert!(opened.differences[0].sensitive);

    // A program that isn't one of Doma's own has to ask.
    let (prompt, bus) = Prompt::on(&computer, "no").await;
    let refused = in_time(service.use_here(&opened.snapshot, &[])).await;
    assert_eq!(common::error(refused).0, "Denied");
    assert_eq!(prompt.asked()[0].differences, opened.differences);
    assert_eq!(computer.doma_toml(), common::PROFILE);
    assert!(helper.calls().is_empty());
    *prompt.answer.lock().unwrap() = "yes";

    let mut listener = computer.listen().await;
    let job = in_time(service.use_here(&opened.snapshot, &[]))
        .await
        .unwrap();
    let done = listener.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let result = done.result.unwrap();
    assert_eq!(result["needs-restart"], false, "{result}");
    assert!(result["generation"].is_u64(), "{result}");
    assert_eq!(result["new-files"], serde_json::json!(["~/notes.txt"]));
    assert_eq!(computer.read("notes.txt"), "Mira's notes");
    let setup = computer.setup().await;
    assert_eq!(setup.software.apps, ["blender"]);
    assert!(setup.keep.folders.contains(&"~/Documents".to_owned()));
    let calls = helper.calls();
    assert!(
        calls.iter().any(|call| call.starts_with("switch")),
        "{calls:?}"
    );
    // It arrives as a change that can be looked at, committed or undone.
    let status = computer
        .status_until(|status| status.pending.is_empty() && !status.uncommitted.is_empty())
        .await;
    assert!(
        status
            .uncommitted
            .iter()
            .any(|change| change.difference.key.contains("blender"))
    );
    drop(bus);
}

#[tokio::test]
async fn a_new_computer_joins_the_others() {
    let mut computer = Computer::empty().await;
    // What the owner pushed from their other computer.
    let work = computer.outside("work");
    let host = computer.outside("host.git");
    fs::create_dir_all(work.join("home")).unwrap();
    let private = host.display();
    let text = format!(
        "schema = 1\nname = \"Mine\"\nbuild = \"1.0\"\n[git]\nprivate = \"{private}\"\n[files]\n\"~/notes.txt\" = {{ include = true }}\n"
    );
    fs::write(work.join("doma.toml"), &text).unwrap();
    fs::write(work.join("home/notes.txt"), "mine").unwrap();
    for name in ["attic", "thinkpad"] {
        let folder = work.join("hosts").join(name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("doma.toml"), "[software]\napps = [\"krita\"]\n").unwrap();
    }
    git(&work, &["init", "--quiet", "--initial-branch=main"]);
    git(&work, &["add", "--all"]);
    git(&work, &["commit", "--quiet", "--message", "Start"]);
    git(
        &work,
        &["clone", "--quiet", "--bare", ".", host.to_str().unwrap()],
    );
    let inside = r#"{"computer":"desktop","hardware":{"platform":"x86_64-linux","firmware":true}}"#;
    fs::write(computer.outside("system/doma/hardware.json"), inside).unwrap();

    computer.start().await;
    let (_prompt, _bus) = Prompt::on(&computer, "yes").await;
    let service = computer.proxy().await;
    let opened = open(&computer, host.to_str().unwrap()).await;
    let krita = |change: &doma_profile::Difference| change.key.contains("krita");
    assert!(
        !opened.snapshot.is_empty() && !opened.differences.iter().any(krita),
        "it gets what all of them have, and doesn't have to be one of them"
    );
    let mut listener = computer.listen().await;
    let job = in_time(service.use_here(&opened.snapshot, &[]))
        .await
        .unwrap();
    let done = listener.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(
        computer.doma_toml(),
        text,
        "the same profile, to the letter"
    );
    assert_eq!(computer.read("notes.txt"), "mine");
    let head = computer.git(&["rev-parse", "HEAD"]);
    assert_eq!(head, git(&work, &["rev-parse", "HEAD"]), "with its history");
    assert_eq!(
        computer.read(".config/doma/hosts/desktop/hardware.toml"),
        "platform = \"x86_64-linux\"\nfirmware = true\n",
        "it is one of the computers now"
    );
}

#[tokio::test]
async fn a_review_is_shared_once_and_as_it_was() {
    let computer = Computer::with(common::PROFILE).await;
    let (prompt, _bus) = Prompt::on(&computer, "yes").await;
    let service = computer.proxy().await;
    let target = computer.outside("mine.doma");
    let request = serde_json::json!({"form": "bundle", "target": target}).to_string();
    let review = in_time(service.review_share(&request, Vec::new()))
        .await
        .unwrap();
    let review: ShareReview = serde_json::from_str(&review).unwrap();
    assert!(!target.exists());
    assert_eq!(
        common::error(service.share("sha256-other").await).0,
        "NotFound"
    );

    let mut listener = computer.listen().await;
    let job = in_time(service.share(&review.id)).await.unwrap();
    let done = listener.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(done.result.unwrap()["path"], target.to_str().unwrap());
    assert_eq!(prompt.asked().len(), 1);
    let opened = open(&computer, target.to_str().unwrap()).await;
    assert_eq!(common::id(&opened.snapshot), review.snapshot);
    assert_eq!(
        common::error(service.share(&review.id).await).0,
        "NotFound",
        "once"
    );
}

#[tokio::test]
async fn a_setup_that_cant_be_built_says_so_in_the_tray() {
    let computer = Computer::with(common::PROFILE).await;
    let helper = Activation::default();
    let _helper = helper.on(&computer).await;
    let (_prompt, _bus) = Prompt::on(&computer, "yes").await;
    let service = computer.proxy().await;
    let opened = open(&computer, &mira(&computer)).await;
    let why = "Blender can't be built.\n\nerror: builder failed";
    *helper.fails.lock().unwrap() = Some(why.into());
    let mut listener = computer.listen().await;
    let job = in_time(service.use_here(&opened.snapshot, &[]))
        .await
        .unwrap();
    let end = listener.end_of(&job).await;
    assert_eq!(end.state, JobState::Failed);
    assert_eq!(end.error.as_deref(), Some("Blender can't be built."));
    let pending = computer.status().await.pending;
    assert!(!pending.is_empty());
    for pending in &pending {
        assert_eq!(pending.state, PendingState::Failed, "{pending:?}");
        assert_eq!(pending.error, end.error);
        assert_eq!(pending.log.as_deref(), Some("error: builder failed"));
    }
    // Retry.
    *helper.fails.lock().unwrap() = None;
    let job = in_time(service.build()).await.unwrap();
    assert_eq!(listener.end_of(&job).await.state, JobState::Done);
}

/// docs/SHARING.md, "Moving to a new computer". The window sends `~/` when somebody presses **Add** in their home folder
/// without choosing anything.
#[tokio::test]
async fn the_whole_home_folder_goes_along() {
    let computer = Computer::with(common::PROFILE).await;
    let (_prompt, _bus) = Prompt::on(&computer, "yes").await;
    for (path, text) in [
        ("Documents/plan.txt", "the plan"),
        (".bashrc", "alias"),
        (".config/app/settings", "blue"),
        (".config/shut/x", "x"),
        (".cache/junk", "junk"),
        ("Scratch/x", "x"),
    ] {
        computer.write(path, text);
    }
    let elsewhere = computer.outside("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("secret"), "not in the home folder").unwrap();
    symlink(&elsewhere, computer.home("Documents/link")).unwrap();
    let shut = computer.home(".config/shut");
    fs::set_permissions(&shut, PermissionsExt::from_mode(0o000)).unwrap();

    let service = computer.proxy().await;
    let target = computer.home("Documents/mine.doma");
    let request = serde_json::json!({
        "form": "bundle",
        "target": "~/Documents/mine.doma",
        "extra": ["~/", "~/Documents"],
    });
    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(b"four small boats sail").unwrap();
    drop(writer);
    let passphrase = vec![zbus::Fd::from(std::os::fd::OwnedFd::from(reader))];
    let review = in_time(service.review_share(&request.to_string(), passphrase)).await;
    let review: ShareReview = serde_json::from_str(&review.unwrap()).unwrap();
    let extra: Vec<&str> = review.extra.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        extra,
        [
            "~/.bashrc",
            "~/.config/app/settings",
            "~/.config/doma/doma.toml",
            "~/Documents/link",
            "~/Documents/plan.txt",
        ],
        "each of them once"
    );
    let stays: Vec<_> = review.warnings.iter().map(|w| w.path.as_deref()).collect();
    for path in ["~/", "~/.config/shut", "~/.local/state/doma"] {
        assert!(stays.contains(&Some(path)), "{path} isn't in {stays:?}");
    }

    // The desktop goes on while the owner reads that.
    computer.write(".config/app/settings", "green");
    let mut listener = computer.listen().await;
    let job = in_time(service.share(&review.id)).await.unwrap();
    let done = listener.end_of(&job).await;
    fs::set_permissions(&shut, PermissionsExt::from_mode(0o700)).unwrap();
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let arrived = computer.outside("arrived");
    doma_snapshot::bundle::unpack_other_files(
        fs::File::open(&target).unwrap(),
        Some(&"four small boats sail".to_owned().into()),
        &arrived,
        &mut |_| true,
    )
    .unwrap();
    let read = |path: &str| fs::read_to_string(arrived.join(path)).unwrap();
    assert_eq!(read("Documents/plan.txt"), "the plan");
    assert_eq!(read(".config/app/settings"), "green");
    assert_eq!(
        fs::read_link(arrived.join("Documents/link")).unwrap(),
        elsewhere
    );
    for path in [
        ".cache",
        "Scratch",
        ".config/shut",
        ".local/state/doma",
        "Documents/mine.doma",
    ] {
        let there = fs::symlink_metadata(arrived.join(path));
        assert!(there.is_err(), "{path}");
    }
}
