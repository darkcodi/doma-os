//! **Get changes**: two computers, one repository.

mod common;

use common::{Activation, Computer, Listener, PROFILE, error, git, in_time, kill_when};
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
    // By hand, because a click counts for this computer alone, and then both sides could have their own.
    let warmer = two
        .computer
        .doma_toml()
        .replace("warmth = 3400", "warmth = 5000");
    let printing = set("services.printing", json!(true));
    two.computer.write(".config/doma/doma.toml", &warmer);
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
    let notes = ["thinkpad stopped keeping ~/Documents. This computer goes on keeping it."];
    assert_eq!(
        end.result,
        Some(json!({"version": version, "notes": notes}))
    );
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

/// NetworkManager, as far as the service asks it.
struct Network(std::sync::Arc<std::sync::atomic::AtomicU32>);

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl Network {
    #[zbus(property)]
    fn metered(&self) -> u32 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// The owner may be on the internet through a phone (docs/DECISIONS.md).
#[tokio::test]
async fn where_every_byte_costs_nothing_is_asked_without_a_click() {
    let mut two = Two::with(PROFILE).await;
    two.there("Krita", "firefox", "krita");
    let metered = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(3));
    let network = two.computer.other().await;
    let place = "/org/freedesktop/NetworkManager";
    let its_place = network.object_server();
    let stand_in = Network(std::sync::Arc::clone(&metered));
    its_place.at(place, stand_in).await.unwrap();
    let name = "org.freedesktop.NetworkManager";
    network.request_name(name).await.unwrap();
    two.computer.start().await;
    let connected = || network.emit_signal(None::<&str>, place, name, "StateChanged", &70_u32);
    // By the time it answers, it follows the network.
    two.computer.status().await;
    connected().await.unwrap();
    assert_eq!(two.computer.status().await.looked, None);
    // At home again. The first signal can come before the service listens.
    metered.store(4, std::sync::atomic::Ordering::Relaxed);
    let service = two.computer.proxy().await;
    in_time(async {
        loop {
            connected().await.unwrap();
            let status = in_time(service.status()).await.unwrap();
            let status: doma_bus::types::Status = serde_json::from_str(&status).unwrap();
            if status.looked.is_some() {
                assert_eq!(status.incoming[0].versions, 1);
                break;
            }
        }
    })
    .await;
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

const NOTES: &str = "[files]\n\"~/notes\" = { include = true }\n";

/// Both computers have `~/notes` with two files, and the service runs.
async fn with_notes(keep: &str) -> Two {
    let text = format!("schema = 1\nname = \"Mine\"\nbuild = \"1.0\"\n{keep}\n{NOTES}");
    let mut two = Two::with(&text).await;
    two.computer.write("notes/a.txt", "first");
    two.computer.write("notes/b.txt", "second");
    two.computer.start().await;
    in_time(two.computer.proxy().await.commit("Notes", &[]))
        .await
        .unwrap();
    two.computer.git(&["push", "--quiet", "origin", "main"]);
    git(&two.thinkpad, &["pull", "--quiet"]);
    two
}

fn allow_writing(folder: &std::path::Path, allowed: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if allowed { 0o755 } else { 0o555 };
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[tokio::test]
async fn a_file_that_cant_be_written_yet_is_named_and_never_overwritten() {
    let two = with_notes("").await;
    std::fs::write(two.thinkpad.join("home/notes/a.txt"), "from the thinkpad").unwrap();
    two.push("Notes");
    let mut listener = two.computer.listen().await;
    let notes = two.computer.home("notes");
    allow_writing(&notes, false);
    two.look(&mut listener).await;
    let job = two.get(&mut listener, &[]).await;
    assert_eq!(job.state, JobState::Done);
    let told = job.result.unwrap()["notes"].clone();
    let status = two.computer.status().await;
    let notice = status.notice.unwrap();
    assert_eq!(told, json!([notice]));
    assert!(
        notice.starts_with("~/notes/a.txt from your repository isn't here yet."),
        "{notice}"
    );
    assert!(notice.contains("isn't allowed to write"), "{notice}");
    assert!(status.uncommitted.is_empty(), "{:?}", status.uncommitted);

    // The owner goes on with the older file, and gets changes once more.
    two.computer.write("notes/a.txt", "first, and more");
    two.look(&mut listener).await;
    assert_eq!(two.get(&mut listener, &[]).await.state, JobState::Done);
    assert!(two.computer.status().await.notice.is_some());
    let stored = |file: &str| {
        two.computer
            .git(&["show", &format!("HEAD:home/notes/{file}")])
    };
    let app = Change::AddApp {
        app: "krita".into(),
        computers: Computers::All,
    };
    two.computer.apply(&[app]).await.unwrap();
    let profile = two.computer.proxy().await;
    in_time(profile.commit("Everything", &[])).await.unwrap();
    assert_eq!(stored("a.txt"), "from the thinkpad");

    // As soon as it can be written, both are there.
    allow_writing(&notes, true);
    let status = two
        .computer
        .status_until(|status| status.notice.is_none())
        .await;
    assert_eq!(status.uncommitted.len(), 2, "{:?}", status.uncommitted);
    let beside = "a (from your repository).txt";
    assert_eq!(two.computer.read("notes/a.txt"), "first, and more");
    assert_eq!(
        two.computer.read(&format!("notes/{beside}")),
        "from the thinkpad"
    );
    in_time(profile.commit("Both", &[])).await.unwrap();
    assert_eq!(stored("a.txt"), "first, and more");
    assert_eq!(stored(beside), "from the thinkpad");
}

#[tokio::test]
async fn files_that_a_crash_kept_from_arriving_come_with_the_next_start() {
    let mut two = with_notes("").await;
    for number in 0..40 {
        let name = format!("home/notes/{number}.txt");
        std::fs::write(two.thinkpad.join(name), format!("note {number}")).unwrap();
    }
    std::fs::write(two.thinkpad.join("home/notes/a.txt"), "from the thinkpad").unwrap();
    two.push("Many notes");
    let mut listener = two.computer.listen().await;
    let notes = two.computer.home("notes");
    allow_writing(&notes, false);
    two.look(&mut listener).await;
    assert_eq!(two.get(&mut listener, &[]).await.state, JobState::Done);
    two.computer.stop().await;
    allow_writing(&notes, true);
    two.computer.start().await;
    let status = two.computer.status().await;
    assert_eq!((status.notice, status.uncommitted.len()), (None, 0));
    assert_eq!(two.computer.read("notes/a.txt"), "from the thinkpad");
    assert_eq!(two.computer.read("notes/39.txt"), "note 39");
}

#[tokio::test]
async fn a_file_that_was_deleted_elsewhere_stays_out_until_the_owner_changes_it() {
    let two = with_notes("").await;
    std::fs::remove_file(two.thinkpad.join("home/notes/b.txt")).unwrap();
    two.push("Without b");
    let mut listener = two.computer.listen().await;
    two.look(&mut listener).await;
    assert_eq!(two.get(&mut listener, &[]).await.state, JobState::Done);
    let status = two.computer.status().await;
    assert!(status.uncommitted.is_empty(), "{:?}", status.uncommitted);
    assert_eq!(status.notice, None, "its folder is still included");
    assert_eq!(
        two.computer.read("notes/b.txt"),
        "second",
        "nothing deletes it here"
    );
    two.computer.write("notes/c.txt", "third");
    let profile = two.computer.proxy().await;
    in_time(profile.commit("Third", &[])).await.unwrap();
    let files = || two.computer.git(&["ls-files", "home"]);
    assert_eq!(files(), "home/notes/a.txt\nhome/notes/c.txt");

    two.computer
        .write("notes/b.txt", "second, and still needed");
    let status = two
        .computer
        .status_until(|s| !s.uncommitted.is_empty())
        .await;
    assert_eq!(status.uncommitted[0].files, ["home/notes/b.txt"]);
    in_time(profile.commit("Again", &[])).await.unwrap();
    assert_eq!(
        files(),
        "home/notes/a.txt\nhome/notes/b.txt\nhome/notes/c.txt"
    );
}

#[tokio::test]
async fn the_owner_hears_which_files_the_next_restart_takes() {
    let two = with_notes("[keep]\nfolders = [\"~/Documents\"]\n").await;
    std::fs::remove_dir_all(two.thinkpad.join("home")).unwrap();
    let place = two.thinkpad.join("doma.toml");
    let text = std::fs::read_to_string(&place).unwrap();
    let text = text.replace(NOTES, "").replace("\"~/Documents\"", "");
    std::fs::write(&place, text).unwrap();
    two.push("Tidied up");
    let mut listener = two.computer.listen().await;
    two.look(&mut listener).await;
    let job = two.get(&mut listener, &[]).await;
    let result = job.result.unwrap();
    let notes: Vec<String> = serde_json::from_value(result["notes"].clone()).unwrap();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[0].contains("the next restart clears them away"));
    assert!(notes[1].contains("goes on keeping"));
    let notice = two.computer.status().await.notice.unwrap();
    assert_eq!(
        notice,
        "Another computer left ~/notes/a.txt and ~/notes/b.txt out of your repository. They are still here, but the \
         next restart clears them away. To keep them, include them again or move them to a folder you keep."
    );
    // It goes once there is nothing to lose.
    let keep = Change::Keep {
        folder: "~/notes".into(),
        computers: Computers::All,
    };
    two.computer.apply(&[keep]).await.unwrap();
    assert_eq!(two.computer.status().await.notice, None);
    let result = json!(result["version"]);
    assert_eq!(result, json!(two.computer.git(&["rev-parse", "HEAD"])));
}

#[tokio::test]
async fn a_kill_while_files_arrive_loses_none_of_them() {
    const FILES: u32 = 60;
    let mut two = with_notes("").await;
    let mut halfway = 0;
    for round in 0..5_u32 {
        for number in 0..FILES {
            let name = format!("home/notes/{number}.txt");
            std::fs::write(two.thinkpad.join(name), format!("round {round}")).unwrap();
        }
        two.push("Many notes");
        let mut listener = two.computer.listen().await;
        two.look(&mut listener).await;
        let head = two.computer.git(&["rev-parse", "HEAD"]);
        in_time(two.computer.proxy().await.get_changes(""))
            .await
            .unwrap();
        let (branch, before) = (
            two.computer.home(".config/doma/.git/refs/heads/main"),
            head.clone(),
        );
        let moved = move || std::fs::read_to_string(&branch).is_ok_and(|now| now.trim() != before);
        tokio::task::spawn_blocking(move || kill_when(moved, u64::from(round) * 2))
            .await
            .unwrap();
        two.computer.stop().await;
        let is_new = |number: &u32| {
            let file = two.computer.home(&format!("notes/{number}.txt"));
            std::fs::read_to_string(file).is_ok_and(|text| text == format!("round {round}"))
        };
        let arrived = two.computer.git(&["rev-parse", "HEAD"]) != head;
        halfway += u32::from(arrived && !(0..FILES).all(|number| is_new(&number)));
        two.computer.start().await;
        let status = two.computer.status_until(|s| s.notice.is_none()).await;
        assert!(status.uncommitted.is_empty(), "{:?}", status.uncommitted);
        if !status.incoming.is_empty() {
            let mut listener = two.computer.listen().await;
            assert_eq!(two.get(&mut listener, &[]).await.state, JobState::Done);
            assert!(two.computer.status().await.uncommitted.is_empty());
        }
        for number in 0..FILES {
            let text = two.computer.read(&format!("notes/{number}.txt"));
            assert_eq!(text, format!("round {round}"), "{number}");
        }
    }
    assert!(halfway > 0, "none of the kills hit the files");
}

#[tokio::test]
async fn the_recovery_key_brings_what_came_while_this_computer_was_locked_out() {
    let files = "\n[files]\n\"~/.token\" = { include = true, encrypted = true }\n";
    let mut two = Two::with(&format!("{PROFILE}{files}")).await;
    two.computer.start().await;
    let mut listener = two.computer.listen().await;
    let key = two.computer.set_up_secrets().await;
    two.computer.write(".token", "old");
    two.computer.status().await;
    let service = two.computer.proxy().await;
    in_time(service.commit("A token", &[])).await.unwrap();
    let push = in_time(service.push()).await.unwrap();
    assert_eq!(listener.end_of(&push).await.state, JobState::Done);

    // The thinkpad takes this computer out and writes another token.
    git(&two.thinkpad, &["pull", "--quiet"]);
    let home = two.computer.outside("thinkpad-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".token"), "new").unwrap();
    let its_key = two.computer.outside("thinkpad-key");
    let open = || doma_secrets::Secrets::open(&two.thinkpad, &its_key).unwrap();
    open().recover("thinkpad", &key).unwrap();
    open().remove_computer("desktop").unwrap();
    let all = doma_secrets::For::All;
    assert!(open().encrypt_file(&home, "~/.token", &all).unwrap());
    two.push("Another token");

    two.look(&mut listener).await;
    assert_eq!(two.get(&mut listener, &[]).await.state, JobState::Done);
    assert_eq!(
        two.computer.read(".token"),
        "old",
        "it can't read the new one"
    );

    two.computer.type_recovery_key("Recover", &key).await;
    assert_eq!(two.computer.read(".token"), "new");
    // And looking at the changes takes nothing of that back.
    let status = two.computer.status().await;
    let texts: Vec<&str> = status
        .uncommitted
        .iter()
        .map(|c| &*c.difference.text)
        .collect();
    assert!(
        !texts.iter().any(|text| text.contains("token")),
        "{texts:?}"
    );
    assert_eq!(status.notice, None);
    assert_eq!(two.computer.read(".token"), "new");
}
