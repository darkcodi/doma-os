//! Getting everything back from the owner's repository, and changing the Doma build, over the bus, where a job goes through
//! several programs.

mod common;

use common::{Activation, Computer, Prompt, error, git, in_time};
use doma_bus::types::{Answer, JobState, Opened, PendingState};
use std::fs;
use std::path::PathBuf;

/// What the owner pushed from the computer before. Returns the folder it came from, and the repository on the Git host.
fn pushed(computer: &Computer, text: &str) -> (PathBuf, PathBuf) {
    let (work, host) = (computer.outside("work"), computer.outside("host.git"));
    fs::create_dir_all(work.join("home")).unwrap();
    fs::write(work.join("doma.toml"), text).unwrap();
    fs::write(work.join("home/notes.txt"), "mine").unwrap();
    // Doma 0.1.0 made a folder for it.
    fs::create_dir_all(work.join("hosts/thinkpad")).unwrap();
    fs::write(work.join("hosts/thinkpad/doma.toml"), OWN).unwrap();
    git(&work, &["init", "--quiet", "--initial-branch=main"]);
    git(&work, &["add", "--all"]);
    git(&work, &["commit", "--quiet", "--message", "Start"]);
    let to = host.to_str().unwrap();
    git(&work, &["clone", "--quiet", "--bare", ".", to]);
    (work, host)
}

const SETUP: &str = "schema = 1\nname = \"Mine\"\nbuild = \"1.0\"\n";
const OWN: &str = "[software]\napps = [\"krita\"]\n";
const NOTES: &str = "[files]\n\"~/notes.txt\" = { include = true }\n";

async fn open(computer: &Computer, source: &str) -> Opened {
    let opened = in_time(computer.proxy().await.open(source, "")).await;
    serde_json::from_str(&opened.unwrap()).unwrap()
}

#[tokio::test]
async fn a_new_computer_gets_everything_back() {
    let mut computer = Computer::empty().await;
    let private = computer.outside("host.git").display().to_string();
    // Version 0.2 had a public repository, too.
    let git_section =
        format!("[git]\nprivate = \"{private}\"\npublic = \"https://example.org/x\"\n");
    let text = format!("{SETUP}{git_section}{NOTES}");
    let (work, host) = pushed(&computer, &text);
    let inside = r#"{"computer":"desktop","hardware":{"platform":"x86_64-linux","firmware":true}}"#;
    let hardware = computer.outside("system/doma/hardware.json");
    fs::write(hardware, inside).unwrap();

    computer.start().await;
    let (prompt, _bus) = Prompt::on(&computer, "no").await;
    let service = computer.proxy().await;
    let opened = open(&computer, host.to_str().unwrap()).await;
    let krita = |change: &doma_profile::Difference| change.key.contains("krita");
    assert!(
        !opened.snapshot.is_empty() && opened.differences.iter().any(krita),
        "it gets everything that the one before had"
    );
    // A program that isn't one of Doma's own has to ask.
    let refused = in_time(service.use_here(&opened.snapshot, &[])).await;
    assert_eq!(error(refused).0, "Denied");
    assert_eq!(prompt.asked()[0].differences, opened.differences);
    assert!(!computer.home(".config/doma/doma.toml").exists());
    *prompt.answer.lock().unwrap() = "yes";

    let mut listener = computer.listen().await;
    let job = in_time(service.use_here(&opened.snapshot, &[]));
    let done = listener.end_of(&job.await.unwrap()).await;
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
        computer.read(".config/doma/hosts/thinkpad/hardware.toml"),
        "platform = \"x86_64-linux\"\nfirmware = true\n",
        "with what is in this one"
    );

    // Nothing else gets in on top of that.
    let (code, text) = error(service.open(host.to_str().unwrap(), "").await);
    assert_eq!(code, "Refused");
    assert!(text.contains("Get changes"), "{text}");
}

#[tokio::test]
async fn where_everything_came_from_is_where_it_is_pushed() {
    let mut computer = Computer::empty().await;
    let (_, host) = pushed(&computer, &format!("{SETUP}{NOTES}"));
    computer.start().await;
    let (_prompt, _bus) = Prompt::on(&computer, "yes").await;
    let opened = open(&computer, host.to_str().unwrap()).await;
    let mut listener = computer.listen().await;
    let service = computer.proxy().await;
    let job = in_time(service.use_here(&opened.snapshot, &[]));
    let done = listener.end_of(&job.await.unwrap()).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let private = computer.setup().await.git.private;
    assert_eq!(private.as_deref(), host.to_str());
}

#[tokio::test]
async fn a_build_that_doesnt_work_says_so_in_the_tray() {
    let computer = Computer::with(common::PROFILE).await;
    let helper = Activation::default();
    let _helper = helper.on(&computer).await;
    let (_prompt, _bus) = Prompt::on(&computer, "yes").await;
    let service = computer.proxy().await;
    let mut setup = computer.setup().await;
    setup.build = "1.1".into();
    let printing = setup.services.get("printing") == Some(&true);
    setup.services.insert("printing".into(), !printing);
    let setup = serde_json::to_string(&setup).unwrap();
    // It runs Doma 1.1 already, so nobody has to ask GitHub what that is made of. Printing differs, so there is something to
    // build.
    for (name, text) in [("setup.json", setup), ("flake.lock", common::lock('1'))] {
        std::fs::write(computer.outside("system/doma").join(name), text).unwrap();
    }
    let opened = in_time(service.open_on("", "", "1.1")).await.unwrap();
    let opened: Opened = serde_json::from_str(&opened).unwrap();
    let why = "Doma can't be built.\n\nerror: builder failed";
    *helper.fails.lock().unwrap() = Some(why.into());
    let mut listener = computer.listen().await;
    let job = in_time(service.use_here(&opened.snapshot, &[]));
    let end = listener.end_of(&job.await.unwrap()).await;
    assert_eq!(end.state, JobState::Failed);
    assert_eq!(end.error.as_deref(), Some("Doma can't be built."));
    let pending = computer.status().await.pending;
    assert!(!pending.is_empty());
    for pending in &pending {
        assert_eq!(pending.state, PendingState::Failed, "{pending:?}");
        assert_eq!(pending.log.as_deref(), Some("error: builder failed"));
    }
    // Retry.
    *helper.fails.lock().unwrap() = None;
    let job = in_time(service.build()).await.unwrap();
    assert_eq!(listener.end_of(&job).await.state, JobState::Done);
}

/// Doma was installed on a new computer, from the repository of one that still runs. The new one takes its place and doesn't
/// stand beside it.
#[tokio::test]
async fn a_fresh_computer_takes_the_place_of_the_one_in_the_setup() {
    let mut computer = Computer::empty().await;
    let there = computer.outside("host.git").display().to_string();
    let git_section = format!("[git]\nprivate = \"{there}\"\n");
    let (work, host) = pushed(&computer, &format!("{SETUP}{git_section}{NOTES}"));
    let old = "platform = \"aarch64-linux\"\nfirmware = false\n";
    fs::write(work.join("hosts/thinkpad/hardware.toml"), old).unwrap();
    let recovery = doma_secrets::RecoveryKey::generate();
    let old_key = computer.outside("old-key");
    let secrets = doma_secrets::Secrets::open(&work, &old_key).unwrap();
    secrets.set_up("thinkpad", &recovery).unwrap();
    let all = doma_secrets::For::All;
    let password = b"correct horse";
    secrets
        .encrypt_password("wifi-home", password, &all)
        .unwrap();
    git(&work, &["add", "--all"]);
    git(&work, &["commit", "--quiet", "--message", "A password"]);
    git(&work, &["push", "--quiet", &there, "main"]);
    let inside = r#"{"computer":"doma","hardware":{"platform":"x86_64-linux","firmware":true}}"#;
    fs::write(computer.outside("system/doma/hardware.json"), inside).unwrap();

    computer.start().await;
    let mut listener = computer.listen().await;
    let service = computer.proxy().await;
    {
        let (_prompt, _bus) = Prompt::on(&computer, "yes").await;
        let opened = open(&computer, &there).await;
        let job = in_time(service.use_here(&opened.snapshot, &[])).await;
        let done = listener.end_of(&job.unwrap()).await;
        assert_eq!(done.state, JobState::Done, "{done:?}");
    }
    // Its name, its hardware, and nobody beside it. The format of the files is what it was.
    let status = computer.status().await;
    assert_eq!(status.computer.as_deref(), Some("thinkpad"));
    assert_eq!(status.computers, ["thinkpad"]);
    let here = |file: &str| computer.read(&format!(".config/doma/hosts/thinkpad/{file}"));
    assert_eq!(
        here("hardware.toml"),
        "platform = \"x86_64-linux\"\nfirmware = true\n"
    );
    assert_eq!(here("doma.toml"), OWN);

    // The secrets open with the recovery key, and then the key of the computer before opens nothing any more.
    let access = || async { in_time(service.access()).await.unwrap() };
    assert!(access().await.contains("not-allowed"));
    computer.type_recovery_key("Recover", &recovery).await;
    assert!(!access().await.contains("not-allowed"));
    let now = doma_secrets::Secrets::open(&computer.home(".config/doma"), &old_key).unwrap();
    assert!(now.read_password("wifi-home").is_err());

    // The one before still runs and pushes afterwards. Git refuses, and nothing is overwritten.
    let id = in_time(service.commit("Install Doma again", &[]))
        .await
        .unwrap();
    let job = in_time(service.push()).await.unwrap();
    let done = listener.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    fs::write(work.join("home/notes.txt"), "from the old one").unwrap();
    git(
        &work,
        &["commit", "--quiet", "--all", "--message", "Too late"],
    );
    let push = std::process::Command::new("git")
        .arg("-C")
        .arg(&work)
        .args(["push", "--quiet", &there, "HEAD:main"])
        .output()
        .unwrap();
    assert!(!push.status.success());
    assert!(git(&host, &["rev-parse", "main"]).starts_with(id.trim()));
}

/// A profile from version 0.1.0 with everything in it, also what only sharing needed, on a computer that was erased. The secrets
/// come with the recovery key, and from then on it is an ordinary profile.
#[tokio::test]
async fn an_old_profile_comes_back_with_its_secrets_and_goes_on() {
    let mut computer = Computer::empty().await;
    let host = computer.outside("host.git").display().to_string();
    let public = computer.outside("public.git");
    git(
        &computer.outside("."),
        &["init", "--quiet", "--bare", public.to_str().unwrap()],
    );
    let git_section = format!(
        "\n[git]\nprivate = \"{host}\" # mine\npublic = \"{}\"\n",
        public.display()
    );
    let files = "\n[files]\n\"~/notes.txt\" = { include = true }\n\"~/.token\" = { include = true, encrypted = true }\n";
    let shortcut = "\n[[shortcut]]\nkeys = \"Super+S\"\nopen = \"share\"\n";
    let text = format!("{}{git_section}{files}{shortcut}", common::PROFILE);
    let (work, _) = pushed(&computer, &text);
    let old_home = computer.outside("old-home");
    fs::create_dir_all(&old_home).unwrap();
    fs::write(old_home.join(".token"), "secret").unwrap();
    let key = doma_secrets::RecoveryKey::generate();
    let secrets = doma_secrets::Secrets::open(&work, &computer.outside("old-key")).unwrap();
    secrets.set_up("thinkpad", &key).unwrap();
    let all = doma_secrets::For::All;
    assert!(secrets.encrypt_file(&old_home, "~/.token", &all).unwrap());
    git(&work, &["add", "--all"]);
    git(&work, &["commit", "--quiet", "--message", "A token"]);
    git(&work, &["push", "--quiet", &host, "main"]);

    computer.start().await;
    let mut listener = computer.listen().await;
    let service = computer.proxy().await;
    {
        let (_prompt, _bus) = Prompt::on(&computer, "yes").await;
        let opened = open(&computer, &host).await;
        let job = in_time(service.use_here(&opened.snapshot, &[])).await;
        let done = listener.end_of(&job.unwrap()).await;
        assert_eq!(done.state, JobState::Done, "{done:?}");
        assert_eq!(done.result.unwrap()["pushes"], true);
    }
    assert_eq!(computer.read("notes.txt"), "mine");
    assert!(!computer.home(".token").exists(), "nobody can read it yet");
    computer.type_recovery_key("Recover", &key).await;
    assert_eq!(computer.read(".token"), "secret");

    // It changes, and what is gone stays in the file, so that an older Doma can still use it.
    let blender = doma_profile::Change::AddApp {
        app: "blender".into(),
        computers: doma_profile::Computers::All,
    };
    computer.apply(&[blender]).await.unwrap();
    computer.write("notes.txt", "mine, and more");
    computer.status().await;
    in_time(service.commit("Go on", &[])).await.unwrap();
    let toml = computer.doma_toml();
    assert!(toml.contains(&git_section) && toml.contains(shortcut) && toml.contains("blender"));

    // And it is pushed to the private one only.
    let job = in_time(service.push()).await.unwrap();
    assert_eq!(listener.end_of(&job).await.state, JobState::Done);
    let there = git(host.as_ref(), &["show", "main:home/notes.txt"]);
    assert_eq!(there, "mine, and more");
    assert_eq!(git(&public, &["for-each-ref"]), "");

    // Back to what was there on the old computer.
    let first = git(&work, &["rev-parse", "HEAD~1"]);
    let helper = Activation::default();
    let _helper = helper.on(&computer).await;
    let (_prompt, _bus) = Prompt::on(&computer, "yes").await;
    let job = in_time(service.visit(&first)).await.unwrap();
    let end = listener.end_of(&job).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(computer.setup().await.software.apps, ["firefox", "krita"]);
    let job = in_time(service.end_visit()).await.unwrap();
    assert_eq!(listener.end_of(&job).await.state, JobState::Done);
    assert_eq!(computer.doma_toml(), toml);
}

/// Where a computer has a profile already, such as the one of the image it was installed from, **Get changes** brings the rest.
#[tokio::test]
async fn a_profile_of_its_own_and_the_repository_become_one() {
    let mut computer = Computer::empty().await;
    let (_, host) = pushed(&computer, &format!("{}{NOTES}", common::PROFILE));
    let new = "schema = 1\nname = \"Doma\"\nbuild = \"1.0\"\n\n[software]\napps = [\"foot\"]\n";
    computer.write(".config/doma/doma.toml", new);
    computer.commit_by_hand();
    computer.start().await;
    let address = doma_profile::Change::Set {
        key: "git.private".into(),
        value: host.to_str().unwrap().into(),
        computers: doma_profile::Computers::All,
    };
    computer.apply(&[address]).await.unwrap();
    let mut listener = computer.listen().await;
    let service = computer.proxy().await;
    let job = in_time(service.look()).await.unwrap();
    assert_eq!(listener.end_of(&job).await.state, JobState::Done);
    let incoming = in_time(service.incoming()).await.unwrap();
    let incoming: doma_bus::types::Incoming = serde_json::from_str(&incoming).unwrap();
    let theirs = incoming.questions.iter().map(|question| Answer {
        question: question.id.clone(),
        keep: "there".into(),
    });
    let answers = serde_json::to_string(&theirs.collect::<Vec<_>>()).unwrap();
    let job = in_time(service.get_changes(&answers)).await.unwrap();
    let end = listener.end_of(&job).await;
    assert_eq!(end.state, JobState::Done, "{end:?} {answers}");
    let setup = computer.setup().await;
    assert_eq!(setup.software.apps, ["firefox", "foot"]);
    assert_eq!(setup.git.private.as_deref(), host.to_str());
    assert_eq!(computer.read("notes.txt"), "mine");
    let versions = computer.git(&["log", "--format=%s"]);
    assert!(versions.lines().count() >= 3, "{versions}");
}
