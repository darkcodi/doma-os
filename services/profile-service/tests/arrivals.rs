//! **Get changes**: two computers, one repository.

mod common;

use common::{Activation, Computer, Listener, PROFILE, error, git, in_time};
use doma_bus::types::{Answer, Incoming, Job, JobState};
use doma_profile::{Change, Computers, FolderState};
use serde_json::json;
use std::path::PathBuf;

fn set(key: &str, value: serde_json::Value) -> Change {
    Change::Set {
        key: key.into(),
        value,
        computers: Computers::All,
    }
}

/// The owner's computer, and a clone in which a thinkpad works.
struct Two {
    computer: Computer,
    thinkpad: PathBuf,
}

impl Two {
    /// Both have this profile. The service doesn't run yet.
    async fn with(text: &str) -> Two {
        let computer = Computer::empty().await;
        let root = computer.outside("");
        git(
            &root,
            &[
                "init",
                "--quiet",
                "--bare",
                "--initial-branch",
                "main",
                "remote.git",
            ],
        );
        let address = computer.outside("remote.git").display().to_string();
        let text = format!("{text}\n[git]\nprivate = \"file://{address}\"\n");
        computer.write(".config/doma/doma.toml", text);
        for name in ["desktop", "thinkpad"] {
            computer.write(
                &format!(".config/doma/hosts/{name}/hardware.toml"),
                "platform = \"x86_64-linux\"\n",
            );
        }
        computer.commit_by_hand();
        computer.git(&["remote", "add", "origin", &address]);
        computer.git(&["push", "--quiet", "--set-upstream", "origin", "main"]);
        git(&root, &["clone", "--quiet", "remote.git", "thinkpad"]);
        let thinkpad = computer.outside("thinkpad");
        Two { computer, thinkpad }
    }

    /// The thinkpad replaces something in `doma.toml` and pushes that.
    fn there(&self, message: &str, from: &str, to: &str) {
        let place = self.thinkpad.join("doma.toml");
        let text = std::fs::read_to_string(&place).unwrap();
        assert!(text.contains(from));
        std::fs::write(&place, text.replace(from, to)).unwrap();
        self.push(message);
    }

    fn push(&self, message: &str) {
        git(&self.thinkpad, &["add", "--all"]);
        let message = format!("{message}\n\nDoma-Computer: thinkpad");
        git(
            &self.thinkpad,
            &["commit", "--quiet", "--message", &message],
        );
        git(&self.thinkpad, &["push", "--quiet"]);
    }

    async fn look(&self, listener: &mut Listener) {
        let job = in_time(self.computer.proxy().await.look()).await.unwrap();
        assert_eq!(listener.end_of(&job).await.state, JobState::Done);
    }

    async fn incoming(&self) -> Incoming {
        let incoming = in_time(self.computer.proxy().await.incoming())
            .await
            .unwrap();
        serde_json::from_str(&incoming).unwrap()
    }

    async fn get(&self, listener: &mut Listener, answers: &[Answer]) -> Job {
        let answers = serde_json::to_string(answers).unwrap();
        let job = in_time(self.computer.proxy().await.get_changes(&answers))
            .await
            .unwrap();
        listener.end_of(&job).await
    }
}

#[tokio::test]
async fn both_sides_come_together_and_ask_where_they_differ() {
    let mut two = Two::with(&format!("{PROFILE}\n[night-light]\nwarmth = 3400\n")).await;
    two.there(
        "Krita, warmer",
        "  \"firefox\", # the browser\n",
        "  \"firefox\", # the browser\n  \"krita\",\n",
    );
    two.there("Warmer", "warmth = 3400", "warmth = 2700");
    // Nobody keeps this one any more over there.
    two.there("Nothing in Documents", "  \"~/Documents\",\n", "");
    two.computer.start().await;
    let mut listener = two.computer.listen().await;
    let warmer = set("night-light.warmth", json!(5000));
    let printing = set("services.printing", json!(true));
    two.computer.apply(&[warmer]).await.unwrap();
    in_time(two.computer.proxy().await.commit("Colder", &[]))
        .await
        .unwrap();
    two.computer.apply(&[printing]).await.unwrap();
    two.look(&mut listener).await;
    let status = two.computer.status().await;
    assert_eq!(
        (&*status.incoming[0].computer, status.incoming[0].versions),
        ("thinkpad", 3)
    );

    let incoming = two.incoming().await;
    assert_eq!(incoming.versions.len(), 3);
    assert!(
        incoming
            .differences
            .iter()
            .any(|d| d.text == "Krita installed")
    );
    let [question] = incoming.questions.as_slice() else {
        panic!("{:?}", incoming.questions)
    };
    assert_eq!(question.from, "thinkpad");

    let before = two.computer.doma_toml();
    let end = two.get(&mut listener, &[]).await;
    assert_eq!(
        (end.state, end.code.as_deref()),
        (JobState::Failed, Some("needs-answer"))
    );
    assert_eq!(two.computer.doma_toml(), before);

    let theirs = Answer {
        question: question.id.clone(),
        keep: "there".into(),
    };
    let end = two.get(&mut listener, &[theirs]).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let version = two.computer.git(&["rev-parse", "HEAD"]);
    assert_eq!(end.result, Some(json!({"version": version})));
    let setup = two.computer.setup().await;
    assert_eq!(setup.night_light.warmth, 2700);
    assert!(setup.software.apps.contains(&"krita".into()));
    assert!(setup.services["printing"]);
    // Another computer never takes a folder away here.
    assert_eq!(
        two.computer.about("~/Documents").await.state,
        FolderState::Persistent
    );
    let status = two.computer.status().await;
    assert!(status.incoming.is_empty() && status.newest.is_none());
    let left: Vec<&str> = status
        .uncommitted
        .iter()
        .map(|c| &*c.difference.key)
        .collect();
    assert!(left.contains(&"services.printing"), "{left:?}");
    assert_eq!(
        two.computer.git(&["log", "-1", "--format=%s"]),
        "Got changes from thinkpad"
    );
    // Once more is nothing.
    assert_eq!(two.get(&mut listener, &[]).await.state, JobState::Done);
}

#[tokio::test]
async fn files_arrive_in_the_home_folder_and_replace_nothing_unasked() {
    let text = format!("{PROFILE}\n[files]\n\"~/notes\" = {{ include = true }}\n");
    let mut two = Two::with(&text).await;
    let notes = two.thinkpad.join("home/notes");
    std::fs::create_dir_all(&notes).unwrap();
    std::fs::write(notes.join("new.txt"), "from the thinkpad").unwrap();
    std::fs::write(notes.join("both.txt"), "theirs").unwrap();
    std::os::unix::fs::symlink("new.txt", notes.join("link")).unwrap();
    two.push("Notes");
    two.computer.write("notes/both.txt", "mine");
    two.computer.start().await;
    let mut listener = two.computer.listen().await;
    two.look(&mut listener).await;
    let incoming = two.incoming().await;
    let [question] = incoming.questions.as_slice() else {
        panic!("{:?}", incoming.questions)
    };
    let both = Answer {
        question: question.id.clone(),
        keep: "both".into(),
    };
    let end = two.get(&mut listener, &[both]).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(two.computer.read("notes/new.txt"), "from the thinkpad");
    assert_eq!(
        std::fs::read_link(two.computer.home("notes/link")).unwrap(),
        PathBuf::from("new.txt")
    );
    assert_eq!(two.computer.read("notes/both.txt"), "mine");
    assert_eq!(
        two.computer.read("notes/both (from thinkpad).txt"),
        "theirs"
    );

    // An older state of a file that nobody touched here is replaced.
    std::fs::write(notes.join("new.txt"), "a second state").unwrap();
    two.push("More notes");
    two.look(&mut listener).await;
    assert!(two.incoming().await.questions.is_empty());
    assert_eq!(two.get(&mut listener, &[]).await.state, JobState::Done);
    assert_eq!(two.computer.read("notes/new.txt"), "a second state");
    let left = std::fs::read_dir(two.computer.home("notes")).unwrap();
    let left: Vec<_> = left.map(|entry| entry.unwrap().file_name()).collect();
    assert!(
        !left
            .iter()
            .any(|name| name.to_str().unwrap().starts_with(".doma")),
        "{left:?}"
    );
}

#[tokio::test]
async fn what_arrives_is_built_and_waits_for_a_click() {
    let mut two = Two::with(PROFILE).await;
    two.there("Krita", "firefox", "krita");
    two.computer.start().await;
    let helper = Activation::default();
    let _bus = helper.on(&two.computer).await;
    let mut listener = two.computer.listen().await;
    two.computer.status().await;
    two.look(&mut listener).await;
    assert_eq!(two.get(&mut listener, &[]).await.state, JobState::Done);
    let status = two
        .computer
        .status_until(|status| status.pending.iter().any(|p| p.snapshot.is_some()))
        .await;
    assert_eq!(status.pending.len(), 2);
    assert_eq!(helper.calls(), ["prepare"]);
}

#[tokio::test]
async fn a_computer_that_does_it_alone_stops_only_for_questions_and_restarts() {
    let mut two = Two::with(PROFILE).await;
    two.computer.write(
        ".config/doma/hosts/desktop/doma.toml",
        "[changes]\nautomatic = true\n",
    );
    two.computer.git(&["add", "--all"]);
    two.computer
        .git(&["commit", "--quiet", "--message", "Alone"]);
    let helper = Activation::default();
    let _bus = helper.on(&two.computer).await;
    two.computer.start().await;
    two.computer.status().await;

    // The system tells everybody that it has woken up.
    let login = two.computer.other().await;
    login.request_name("org.freedesktop.login1").await.unwrap();
    let wake = || async {
        let (path, interface) = ("/org/freedesktop/login1", "org.freedesktop.login1.Manager");
        let told = login.emit_signal(None::<&str>, path, interface, "PrepareForSleep", &false);
        told.await
    };
    two.there("Krita", "firefox", "krita");
    let mut listener = two.computer.listen().await;
    wake().await.unwrap();
    let end = loop {
        if let common::Signal::Job(job) = listener.next().await
            && job.kind == "get-changes"
            && job.state != JobState::Running
        {
            break job;
        }
    };
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(helper.calls(), ["prepare", "switch now"]);
    assert!(
        two.computer
            .setup()
            .await
            .software
            .apps
            .contains(&"krita".into())
    );
    assert!(two.computer.status().await.pending.is_empty());

    // This one needs a restart, so it waits.
    *helper.needs_restart.lock().unwrap() = true;
    two.there(
        "Kernel",
        "[software]",
        "[system]\nkernel = \"latest\"\n\n[software]",
    );
    wake().await.unwrap();
    let status = two
        .computer
        .status_until(|status| status.pending.iter().any(|p| p.snapshot.is_some()))
        .await;
    assert_eq!(status.pending[0].difference.key, "system.kernel");
    assert!(!helper.calls().iter().any(|call| call == "switch next-boot"));
}

#[tokio::test]
async fn getting_changes_waits_for_the_end_of_a_visit() {
    let mut two = Two::with(PROFILE).await;
    two.computer.start().await;
    let (_prompt, _bus) = common::Prompt::on(&two.computer, "yes").await;
    let mut listener = two.computer.listen().await;
    let first = two.computer.git(&["rev-parse", "HEAD"]);
    two.computer
        .apply(&[set("night-light.on", json!(true))])
        .await
        .unwrap();
    let profile = two.computer.proxy().await;
    in_time(profile.commit("Night light", &[])).await.unwrap();
    let job = in_time(profile.visit(&first)).await.unwrap();
    assert_eq!(listener.end_of(&job).await.state, JobState::Done);
    assert_eq!(error(profile.incoming().await).0, "Refused");
    let end = two.get(&mut listener, &[]).await;
    assert_eq!(end.code.as_deref(), Some("on-a-visit"));
}
