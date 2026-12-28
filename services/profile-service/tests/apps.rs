//! Apps that need no part of the system: from a change of the profile to the folder that every session looks into.

mod common;

use common::{
    Activation, Computer, Listener, Network, PROFILE, Prompt, Signal, error, git, in_time,
    kill_when, lock,
};
use doma_bus::types::{Incoming, Job, JobState, Pending, PendingState, Reach, Status, Version};
use doma_profile::{Activation as Takes, Change, Computers, Profile};
use doma_profile_service::builds::{self, Keys};
use doma_profile_service::places::Places;
use doma_profile_service::service::Loaded;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Notify;

fn add(app: &str) -> Change {
    Change::AddApp {
        app: app.into(),
        computers: Computers::All,
    }
}

fn remove(app: &str) -> Change {
    Change::RemoveApp {
        app: app.into(),
        computers: Computers::All,
    }
}

fn set(key: &str, value: Value) -> Change {
    Change::Set {
        key: key.into(),
        value,
        computers: Computers::All,
    }
}

/// A computer with Firefox, whose owner agrees to everything.
struct Session {
    computer: Computer,
    helper: Activation,
    prompt: Prompt,
    listener: Listener,
    _buses: [zbus::Connection; 2],
}

impl Session {
    async fn new() -> Session {
        Session::with(|_| {}).await
    }

    /// Nobody has set it up yet, and it has Firefox from its installation.
    async fn on_a_new_computer() -> Session {
        let computer = Computer::empty().await;
        // Its sets are of the nixpkgs that it was installed with.
        computer.write(LOCK, lock('1'));
        computer.has_apps(&["firefox".into()]);
        fs::remove_dir_all(computer.home(".config/doma")).unwrap();
        // What the installation has left of its setup.
        let installed = computer.outside("installed");
        fs::create_dir(&installed).unwrap();
        let text =
            "schema = 1\nname = \"New\"\nbuild = \"1.0\"\n[software]\napps = [\"firefox\"]\n";
        fs::write(installed.join("doma.toml"), text).unwrap();
        let setup = Profile::load(&installed, None).and_then(|profile| profile.setup(None));
        let setup = serde_json::to_string(&setup.unwrap()).unwrap();
        for (name, text) in [("setup.json", setup), ("flake.lock", lock('1'))] {
            fs::write(computer.outside("system/doma").join(name), text).unwrap();
        }
        Session::start(computer).await
    }

    /// `how` changes something before the first start.
    async fn with(how: impl FnOnce(&Computer)) -> Session {
        let mut computer = Computer::empty().await;
        computer.write(".config/doma/doma.toml", PROFILE);
        how(&computer);
        if !computer.home(".config/doma/.git").exists() {
            computer.commit_by_hand();
        }
        let mut session = Session::start(computer).await;
        // Notes down what is running.
        session.computer.status().await;
        session
    }

    async fn start(mut computer: Computer) -> Session {
        let helper = Activation::default();
        let bus = helper.on(&computer).await;
        let (prompt, prompt_bus) = Prompt::on(&computer, "yes").await;
        computer.start().await;
        let listener = computer.listen().await;
        Session {
            computer,
            helper,
            prompt,
            listener,
            _buses: [bus, prompt_bus],
        }
    }

    /// The next time that a job of this kind is in this state.
    async fn job(&mut self, kind: &str, about: Option<&str>, state: JobState) -> Job {
        loop {
            if let Signal::Job(job) = self.listener.next().await
                && job.kind == kind
                && job.about.as_deref() == about
                && job.state == state
            {
                return job;
            }
        }
    }

    /// The next time that a job of this kind says this.
    async fn says(&mut self, kind: &str, text: &str) -> Job {
        loop {
            if let Signal::Job(job) = self.listener.next().await
                && (&*job.kind, &*job.text) == (kind, text)
            {
                return job;
            }
        }
    }

    async fn end_of(&mut self, job: zbus::Result<String>) -> Job {
        self.listener.end_of(&job.unwrap()).await
    }

    /// Builds the present profile and activates it.
    async fn activate(&mut self) -> Job {
        let profile = self.computer.proxy().await;
        let built = in_time(profile.build()).await;
        let built = self.end_of(built).await;
        let snapshot = built
            .result
            .as_ref()
            .map(|result| result["snapshot"].clone());
        let Some(Value::String(snapshot)) = snapshot else {
            panic!("{built:?}");
        };
        let activated = in_time(profile.activate(&snapshot)).await;
        self.end_of(activated).await
    }

    async fn commit(&self, message: &str) -> String {
        let commit = self.computer.proxy().await;
        in_time(commit.commit(message, &[])).await.unwrap()
    }

    async fn visit(&mut self, version: &str) -> Job {
        let profile = self.computer.proxy().await;
        let job = in_time(profile.visit(version)).await;
        self.end_of(job).await
    }

    async fn end_visit(&mut self) -> Job {
        let profile = self.computer.proxy().await;
        let job = in_time(profile.end_visit()).await;
        self.end_of(job).await
    }
}

fn of<'a>(status: &'a Status, app: &str) -> &'a Pending {
    let key = format!("software.apps.{app}");
    let mut pending = status.pending.iter();
    let found = pending.find(|one| one.difference.key == key);
    found.unwrap_or_else(|| panic!("{app}: {:?}", status.pending))
}

/// Which app of which nixpkgs a session finds.
fn version(computer: &Computer, app: &str) -> String {
    let program = computer.outside("apps/amber/profile/bin").join(app);
    fs::read_to_string(program).unwrap().trim().to_owned()
}

#[tokio::test]
async fn an_app_is_there_without_a_build_and_goes_the_same_way() {
    let mut session = Session::new().await;
    let computer = &session.computer;
    assert_eq!(computer.apps(), ["firefox"]);
    let go_on = computer.hold("blender");
    let applied = computer.apply(&[add("blender")]).await.unwrap();
    assert_eq!(applied.activation, Takes::Live);
    // From the first moment on, although nobody may have looked yet.
    let status = computer.status().await;
    let blender = of(&status, "blender");
    assert_eq!(blender.state, PendingState::Building);
    assert_eq!(blender.difference.activation, Takes::Live);
    assert_eq!((&blender.snapshot, &blender.error), (&None, &None));
    let first = session
        .job("apps", Some("blender"), JobState::Running)
        .await;
    assert_eq!(first.text, "Getting Blender ready");
    let next = session
        .job("apps", Some("blender"), JobState::Running)
        .await;
    assert_eq!(next.text, "Downloading blender");
    assert_eq!(session.computer.apps(), ["firefox"]);
    go_on();
    session.job("apps", Some("blender"), JobState::Done).await;
    let computer = &session.computer;
    assert_eq!(computer.settled().await, ["blender", "firefox"]);
    assert!(computer.status().await.pending.is_empty());
    assert!(session.helper.calls().is_empty(), "no system was built");
    let set = computer.set();
    let roots = fs::read_dir(computer.outside("apps/amber/doma")).unwrap();
    let mut roots = roots.map(|root| root.unwrap().path().canonicalize().unwrap());
    assert!(roots.any(|root| root == set), "it is kept");

    computer.apply(&[remove("firefox")]).await.unwrap();
    let job = session
        .job("apps", Some("firefox"), JobState::Running)
        .await;
    assert_eq!(job.text, "Taking Firefox out");
    assert_eq!(session.computer.settled().await, ["blender"]);
    // Undo needs neither Nix nor a job. The set is still there.
    session.computer.asked_nix();
    let service = session.computer.proxy().await;
    in_time(service.undo("software.apps.firefox"))
        .await
        .unwrap();
    assert_eq!(session.computer.settled().await, ["blender", "firefox"]);
    assert_eq!(session.computer.set(), set);
    assert_eq!(session.computer.asked_nix(), [""; 0]);
}

#[tokio::test]
async fn three_at_once_dont_wait_for_each_other_and_one_can_fail() {
    let mut session = Session::new().await;
    let computer = &session.computer;
    let go_on = computer.hold("blender");
    let why = "Cannot build '/nix/store/x-gimp.drv'.\nReason: builder failed with exit code 1.";
    fs::write(computer.nix("fails/gimp"), why).unwrap();
    let all = [add("blender"), add("gimp"), add("krita")];
    computer.apply(&all).await.unwrap();
    let failed = session.job("apps", Some("gimp"), JobState::Failed).await;
    assert_eq!(failed.error.as_deref(), Some(why));
    // The large one is still on its way, and the small one is there.
    let computer = &session.computer;
    let is_open = |status: &Status, app: &str| {
        let mut pending = status.pending.iter();
        pending.any(|one| one.difference.key.ends_with(app))
    };
    let status = computer
        .status_until(|status| !is_open(status, "krita"))
        .await;
    assert_eq!(computer.apps(), ["firefox", "krita"]);
    assert_eq!(of(&status, "blender").state, PendingState::Building);
    let gimp = of(&status, "gimp");
    assert_eq!(gimp.state, PendingState::Failed);
    assert_eq!(gimp.error.as_deref(), Some(why));
    go_on();
    assert_eq!(computer.settled().await, ["blender", "firefox", "krita"]);

    // Nothing is tried again by itself, also if something else changes. Retry does.
    computer.asked_nix();
    computer.apply(&[add("inkscape")]).await.unwrap();
    computer.settled().await;
    let asked = computer.asked_nix().join("\n");
    assert!(
        asked.contains("inkscape") && !asked.contains("gimp"),
        "{asked}"
    );
    let service = computer.proxy().await;
    let job = in_time(service.build()).await;
    let end = session.end_of(job).await;
    assert_eq!((end.state, &*end.kind), (JobState::Failed, "build"));
    assert_eq!(end.error.as_deref(), Some(why));
    let computer = &session.computer;
    fs::remove_file(computer.nix("fails/gimp")).unwrap();
    let job = in_time(service.build()).await;
    let end = session.end_of(job).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let all = ["blender", "firefox", "gimp", "inkscape", "krita"];
    assert_eq!(session.computer.apps(), all);
    assert!(session.helper.calls().is_empty());
}

#[tokio::test]
async fn many_at_once_are_worked_out_hardly_more_than_once_each() {
    let session = Session::new().await;
    let computer = &session.computer;
    let names: Vec<String> = (b'a'..=b'p')
        .map(|one| format!("app-{}", one as char))
        .collect();
    let all: Vec<Change> = names.iter().map(|name| add(name)).collect();
    computer.asked_nix();
    computer.apply(&all).await.unwrap();
    assert_eq!(computer.settled().await.len(), names.len() + 1);
    let asked = computer.asked_nix();
    let count = asked.iter().filter(|call| call.starts_with("eval")).count();
    // If each of them had to begin anew whenever another one is there, it would be more than a hundred.
    assert!(count <= 2 * names.len(), "{count} times: {asked:#?}");
}

#[tokio::test]
async fn what_isnt_wanted_any_more_isnt_downloaded_any_more() {
    let mut session = Session::new().await;
    let computer = &session.computer;
    let _held = computer.hold("blender");
    computer.apply(&[add("blender")]).await.unwrap();
    let mut said = session
        .job("apps", Some("blender"), JobState::Running)
        .await;
    while said.text != "Downloading blender" {
        said = session
            .job("apps", Some("blender"), JobState::Running)
            .await;
    }
    session.computer.apply(&[remove("blender")]).await.unwrap();
    session
        .job("apps", Some("blender"), JobState::Cancelled)
        .await;
    assert_eq!(session.computer.settled().await, ["firefox"]);
    assert!(session.computer.status().await.pending.is_empty());

    // The owner can stop it as well, and want it again later.
    let computer = &session.computer;
    computer.apply(&[add("blender")]).await.unwrap();
    let job = session
        .job("apps", Some("blender"), JobState::Running)
        .await;
    let service = session.computer.proxy().await;
    in_time(service.cancel(&job.id)).await.unwrap();
    session
        .job("apps", Some("blender"), JobState::Cancelled)
        .await;
    let status = session.computer.status().await;
    assert_eq!(of(&status, "blender").state, PendingState::Waiting);
    session.computer.apply(&[add("krita")]).await.unwrap();
    assert_eq!(session.computer.settled().await, ["firefox", "krita"]);
    let status = session.computer.status().await;
    assert_eq!(of(&status, "blender").state, PendingState::Waiting);
    fs::remove_file(session.computer.nix("hold/blender")).unwrap();
    let job = in_time(service.build()).await;
    assert_eq!(session.end_of(job).await.state, JobState::Done);
    assert_eq!(session.computer.apps(), ["blender", "firefox", "krita"]);
}

#[tokio::test]
async fn an_edit_by_hand_counts_and_a_mistake_changes_nothing() {
    let mut session = Session::new().await;
    let computer = &session.computer;
    let text = PROFILE.replace("\"firefox\",", "\"firefox\", \"krita\", \"blendr\",");
    fs::write(computer.nix("lacks/blendr"), "").unwrap();
    // First somebody is in the middle of it.
    computer.write(".config/doma/doma.toml", format!("{text}\n[softw"));
    computer
        .status_until(|status| status.notice.is_some())
        .await;
    assert_eq!(computer.apps(), ["firefox"]);
    computer.write(".config/doma/doma.toml", &text);
    let failed = session.job("apps", Some("blendr"), JobState::Failed).await;
    let why = "software.apps: nixpkgs has no package named \"blendr\".";
    assert_eq!(failed.error.as_deref(), Some(why));
    assert_eq!(session.computer.settled().await, ["firefox", "krita"]);
    let status = session.computer.status().await;
    assert_eq!(status.pending.len(), 1);
    assert_eq!(of(&status, "blendr").error.as_deref(), Some(why));
    // The word is right now.
    let text = text.replace("blendr", "blender");
    session.computer.write(".config/doma/doma.toml", text);
    session.job("apps", Some("blender"), JobState::Done).await;
    assert_eq!(
        session.computer.settled().await,
        ["blender", "firefox", "krita"]
    );
}

#[tokio::test]
async fn without_a_network_or_room_the_reason_has_a_name() {
    let mut session = Session::new().await;
    for (trouble, code, says) in [
        ("offline", "not-reachable", "The download broke off."),
        ("full", "disk-full", "The disk is full."),
    ] {
        let computer = &session.computer;
        fs::write(computer.nix(trouble), "").unwrap();
        computer.apply(&[add("blender")]).await.unwrap();
        let failed = session.job("apps", Some("blender"), JobState::Failed).await;
        assert_eq!(failed.code.as_deref(), Some(code));
        let error = failed.error.unwrap();
        assert!(error.starts_with(says) && !error.contains('\n'), "{error}");
        let computer = &session.computer;
        let status = computer.status().await;
        assert_eq!(of(&status, "blender").error.as_ref(), Some(&error));
        assert!(of(&status, "blender").log.is_some());
        // What is on the disk goes on working.
        computer
            .apply(&[add("gimp"), remove("firefox")])
            .await
            .unwrap();
        assert_eq!(computer.settled().await, [""; 0]);
        computer.apply(&[add("firefox")]).await.unwrap();
        assert_eq!(computer.settled().await, ["firefox"]);
        fs::remove_file(computer.nix(trouble)).unwrap();
        computer
            .apply(&[remove("blender"), remove("gimp")])
            .await
            .unwrap();
        computer.settled().await;
        assert!(computer.status().await.pending.is_empty());
    }
}

/// After a restart, somebody has to see that the apps are for another system. Waits for that.
async fn has_apps_of(computer: &Computer, revision: char, apps: &[&str]) {
    let is_there = |status: &Status| {
        let all = |app: &&str| version(computer, app) == from(app, revision);
        status.pending.is_empty() && computer.apps() == *apps && apps.iter().all(all)
    };
    computer.status_until(is_there).await;
}

const LOCK: &str = ".config/doma/flake.lock";

fn from(app: &str, revision: char) -> String {
    format!("{app} of {}", revision.to_string().repeat(40))
}

/// Installing an app never brings another version of one, and activating a system brings those that belong to it.
#[tokio::test]
async fn a_system_and_its_apps_change_together_whatever_was_installed_meanwhile() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    assert_eq!(version(&session.computer, "firefox"), from("firefox", '1'));
    session.computer.write(LOCK, lock('2'));
    let is_lock = |one: &Pending| one.difference.key == "lock";
    session
        .computer
        .status_until(|status| status.pending.iter().any(is_lock))
        .await;
    let profile = session.computer.proxy().await;
    let built = in_time(profile.build()).await;
    let built = session.end_of(built).await;
    let snapshot = built.result.unwrap()["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();

    // Days go by.
    let computer = &session.computer;
    computer.apply(&[add("krita"), add("gimp")]).await.unwrap();
    computer.settled().await;
    computer.apply(&[remove("gimp")]).await.unwrap();
    assert_eq!(computer.settled().await, ["firefox", "krita"]);
    assert_eq!(version(computer, "krita"), from("krita", '1'));
    let status = computer.status().await;
    let [one] = &status.pending[..] else {
        panic!("{:?}", status.pending);
    };
    // The system that was built is still the right one.
    assert_eq!((is_lock(one), one.state), (true, PendingState::Built));
    assert_eq!(one.snapshot.as_ref(), Some(&snapshot));

    let activated = in_time(profile.activate(&snapshot)).await;
    let end = session.end_of(activated).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    // When the job has ended, both are there.
    let computer = &session.computer;
    assert_eq!(computer.apps(), ["firefox", "krita"]);
    for app in ["firefox", "krita"] {
        assert_eq!(version(computer, app), from(app, '2'));
    }
    computer.settled().await;
    assert!(computer.status().await.pending.is_empty());
    assert_eq!(session.helper.calls(), ["prepare", "prepare", "switch now"]);
}

/// What is ready to be activated has its apps on the disk, and nobody sees that.
#[tokio::test]
async fn the_apps_for_the_next_system_are_there_before_the_click() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    let before = session.computer.set();
    session.computer.write(LOCK, lock('2'));
    session
        .computer
        .status_until(|status| !status.pending.is_empty())
        .await;
    let profile = session.computer.proxy().await;
    let built = in_time(profile.build()).await;
    session.end_of(built).await;
    let maker = {
        let systems = session.computer.read(".local/state/doma/systems.json");
        let systems: Value = serde_json::from_str(&systems).unwrap();
        let ready = systems.as_object().unwrap().values().next().unwrap();
        let system = Path::new(ready["system"].as_str().unwrap()).to_owned();
        system.join("doma/make-apps.nix").canonicalize().unwrap()
    };
    let root = session.computer.root_of(&maker, &["firefox".into()]);
    tokio::task::spawn_blocking(move || kill_when(|| root.exists(), 0))
        .await
        .unwrap();
    assert_eq!(session.computer.set(), before, "it doesn't count yet");
    session.computer.asked_nix();
    session.activate().await;
    assert_eq!(version(&session.computer, "firefox"), from("firefox", '2'));
    assert_eq!(session.computer.asked_nix(), [""; 0]);
}

/// The new nixpkgs has no Krita any more. The owner would lose it, so nothing happens. An app that isn't there yet doesn't hold
/// anything up.
#[tokio::test]
async fn an_activation_takes_no_app_away() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    let new = '2'.to_string().repeat(40);
    fs::write(session.computer.nix("lacks/krita"), &new).unwrap();
    fs::write(session.computer.nix("lacks/blender"), "").unwrap();
    session.computer.apply(&[add("krita")]).await.unwrap();
    session.computer.settled().await;
    session.computer.apply(&[add("blender")]).await.unwrap();
    session.computer.settled().await;
    let set = session.computer.set();
    session.computer.write(LOCK, lock('2'));
    session
        .computer
        .status_until(|status| status.pending.len() == 2)
        .await;
    let end = session.activate().await;
    assert_eq!(end.state, JobState::Failed);
    let why = end.error.unwrap();
    assert!(why.contains("no package named \"krita\""), "{why}");
    assert_eq!(session.computer.set(), set);
    assert!(
        !session
            .helper
            .calls()
            .iter()
            .any(|call| call.starts_with("switch"))
    );

    session.computer.apply(&[remove("krita")]).await.unwrap();
    session.computer.settled().await;
    let end = session.activate().await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(version(&session.computer, "firefox"), from("firefox", '2'));
    session.computer.settled().await;
    let status = session.computer.status().await;
    assert_eq!(of(&status, "blender").state, PendingState::Failed);
}

/// An app that only the next system can have comes with it, and isn't broken.
#[tokio::test]
async fn an_app_that_is_newer_than_the_system_waits_for_the_next_one() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    let old = '1'.to_string().repeat(40);
    fs::write(session.computer.nix("lacks/krita"), &old).unwrap();
    session.computer.write(LOCK, lock('2'));
    session
        .computer
        .status_until(|status| !status.pending.is_empty())
        .await;
    session.computer.apply(&[add("krita")]).await.unwrap();
    session.job("apps", Some("krita"), JobState::Done).await;
    let status = session.computer.status().await;
    let krita = of(&status, "krita");
    assert_eq!((krita.state, &krita.error), (PendingState::Waiting, &None));
    assert_eq!(krita.snapshot, None);
    // Once that is built, another build wouldn't help any more.
    let profile = session.computer.proxy().await;
    let built = in_time(profile.build()).await;
    session.end_of(built).await;
    session.computer.settled().await;
    let status = session.computer.status().await;
    let krita = of(&status, "krita");
    assert_eq!((krita.state, &krita.error), (PendingState::Waiting, &None));
    assert!(krita.snapshot.is_some());
    assert_eq!(krita.snapshot, status.pending[0].snapshot);
    let end = session.activate().await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(session.computer.apps(), ["firefox", "krita"]);
    assert_eq!(version(&session.computer, "krita"), from("krita", '2'));
}

/// Whoever clicks **Retry** sees at once that it is tried again, also if the system is ready or on its way.
#[tokio::test]
async fn retry_beside_a_system_shows_at_once() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    let go = Arc::new(Notify::new());
    *session.helper.wait.lock().unwrap() = Some(Arc::clone(&go));
    let offline = session.computer.nix("offline");
    session.computer.write(LOCK, lock('2'));
    session
        .computer
        .status_until(|status| !status.pending.is_empty())
        .await;
    let service = session.computer.proxy().await;
    let build = in_time(service.build()).await.unwrap();
    for app in ["blender", "gimp"] {
        let computer = &session.computer;
        fs::write(&offline, "").unwrap();
        computer.apply(&[add(app)]).await.unwrap();
        session.job("apps", Some(app), JobState::Failed).await;
        fs::remove_file(&offline).unwrap();
        let computer = &session.computer;
        let _held = computer.hold(app);
        // The service remembers this one.
        let status = computer.status().await;
        assert_eq!(of(&status, app).state, PendingState::Failed);
        let job = in_time(service.build()).await.unwrap();
        let status = computer.status().await;
        assert_eq!(of(&status, app).state, PendingState::Building, "{app}");
        if app == "blender" {
            assert_eq!(job, build, "it joins the one that goes on");
            go.notify_one();
            assert_eq!(session.listener.end_of(&job).await.state, JobState::Done);
        } else {
            assert_eq!(status.pending[0].state, PendingState::Built);
        }
    }
}

/// An app on its way is no reason to go on with a system that nobody wants any more.
#[tokio::test]
async fn a_build_that_nobody_wants_ends_beside_a_download() {
    let mut session = Session::new().await;
    let go = Arc::new(Notify::new());
    *session.helper.wait.lock().unwrap() = Some(Arc::clone(&go));
    let _held = session.computer.hold("blender");
    let service = session.computer.proxy().await;
    let all = [add("steam"), add("blender")];
    session.computer.apply(&all).await.unwrap();
    let system = in_time(service.build()).await.unwrap();
    session.listener.until(&system, JobState::Running).await;
    session.computer.apply(&[remove("steam")]).await.unwrap();
    let apps = in_time(service.build()).await.unwrap();
    assert_ne!(system, apps);
    let end = session.listener.end_of(&system).await;
    assert_eq!(end.state, JobState::Cancelled);
    let status = session.computer.status().await;
    assert_eq!(status.pending.len(), 1);
    assert_eq!(of(&status, "blender").state, PendingState::Building);
}

async fn versions(computer: &Computer) -> Vec<Version> {
    let versions = in_time(computer.proxy().await.versions(0)).await.unwrap();
    serde_json::from_str(&versions).unwrap()
}

#[tokio::test]
async fn a_visit_there_and_back_takes_the_apps_along() {
    let mut session = Session::new().await;
    let first = session.computer.git(&["rev-parse", "HEAD"]);
    session.computer.apply(&[add("krita")]).await.unwrap();
    session.computer.settled().await;
    let krita = session.commit("Krita").await;
    session
        .computer
        .apply(&[remove("firefox"), set("night-light.on", json!(true))])
        .await
        .unwrap();
    session.computer.settled().await;
    session.commit("Only Krita").await;
    // Not committed, and not there either.
    let why = "Cannot build it.";
    fs::write(session.computer.nix("fails/gimp"), why).unwrap();
    session
        .computer
        .apply(&[add("gimp"), add("blender")])
        .await
        .unwrap();
    assert_eq!(session.computer.settled().await, ["blender", "krita"]);
    let (before, set) = (session.computer.doma_toml(), session.computer.set());

    let all = versions(&session.computer).await;
    let reach: Vec<(&str, Reach)> = all.iter().map(|v| (&*v.message, v.reach)).collect();
    let there = Reach::RightAway;
    assert_eq!(
        reach,
        [("Only Krita", there), ("Krita", there), ("Start", there)]
    );
    session.computer.asked_nix();
    let end = session.visit(&first).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    // The system stays, and the profile and the apps have moved together.
    assert_eq!(session.computer.apps(), ["firefox"]);
    assert_eq!(session.computer.setup().await.software.apps, ["firefox"]);
    assert!(session.helper.calls().is_empty());
    assert!(session.computer.status().await.pending.is_empty());
    let refused = session.computer.apply(&[add("inkscape")]).await;
    assert!(error(refused).1.contains("older version"));
    session.visit(&krita).await;
    assert_eq!(session.computer.apps(), ["firefox", "krita"]);
    assert_eq!(session.computer.asked_nix(), [""; 0]);

    let end = session.end_visit().await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(
        (session.computer.doma_toml(), session.computer.set()),
        (before, set)
    );
    // Nobody has asked for it again, except that this is another wish than the one of the visit.
    session.computer.settled().await;
    let status = session.computer.status().await;
    assert_eq!(status.pending.len(), 1, "{:?}", status.pending);
    assert_eq!(of(&status, "gimp").state, PendingState::Failed);
}

/// A version whose apps can't be had any more, and one whose switch fails: nothing has moved.
#[tokio::test]
async fn a_visit_that_fails_moves_nothing() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    session.computer.apply(&[add("krita")]).await.unwrap();
    session.computer.settled().await;
    let krita = session.commit("Krita").await;
    session.computer.apply(&[remove("krita")]).await.unwrap();
    session.computer.settled().await;
    session.computer.write(LOCK, lock('2'));
    session
        .computer
        .status_until(|status| !status.pending.is_empty())
        .await;
    session.activate().await;
    session.commit("Newer").await;
    let before = (session.computer.doma_toml(), session.computer.set());
    let is_as_before = |session: &Session| {
        let now = (session.computer.doma_toml(), session.computer.set());
        assert_eq!(now, before);
    };

    // Everything of Krita has been cleared away.
    fs::remove_dir_all(session.computer.outside("apps/amber/doma")).unwrap();
    fs::remove_file(session.computer.nix("here/krita")).unwrap();
    fs::write(session.computer.nix("offline"), "").unwrap();
    let all = versions(&session.computer).await;
    assert_eq!(all[1].reach, Reach::Build);
    let end = session.visit(&krita).await;
    assert_eq!(end.code.as_deref(), Some("not-reachable"), "{end:?}");
    is_as_before(&session);
    let status = session.computer.status().await;
    assert!(status.visiting.is_none() && status.pending.is_empty());

    fs::remove_file(session.computer.nix("offline")).unwrap();
    let why = "Back on the version before.";
    *session.helper.switch_fails.lock().unwrap() = Some(why.into());
    let end = session.visit(&krita).await;
    assert_eq!(end.error.as_deref(), Some(why));
    is_as_before(&session);
    session.computer.settled().await;
    is_as_before(&session);

    let end = session.visit(&krita).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(session.computer.apps(), ["firefox", "krita"]);
    assert_eq!(version(&session.computer, "krita"), from("krita", '1'));
    session.end_visit().await;
    is_as_before(&session);
}

/// Many versions have the same system. Going to one of them doesn't make another.
#[tokio::test]
async fn versions_with_the_same_system_share_it() {
    let mut session = Session::new().await;
    session.computer.apply(&[add("steam")]).await.unwrap();
    session.activate().await;
    session.commit("Steam").await;
    session.computer.apply(&[add("krita")]).await.unwrap();
    session.computer.settled().await;
    let krita = session.commit("Krita").await;
    session
        .computer
        .apply(&[set("services.printing", json!(true))])
        .await
        .unwrap();
    session.activate().await;
    session.commit("Printing").await;
    let systems = |session: &Session| {
        let generations = session.helper.generations.lock().unwrap().clone();
        let systems: Vec<String> = generations.into_iter().map(|one| one.system).collect();
        systems
    };
    let [_, with_steam] = &systems(&session)[..] else {
        panic!()
    };
    let end = session.visit(&krita).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    // Nobody has built one for Krita. It is the one from before.
    assert_eq!(&systems(&session)[0], with_steam);
    assert_eq!(session.computer.apps(), ["firefox", "krita"]);
}

/// Return needs a restart: until then, everything stays as it is on the visit, and the owner can install something all the same.
#[tokio::test]
async fn a_return_that_needs_a_restart_keeps_the_apps_back() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    let first = session.computer.git(&["rev-parse", "HEAD"]);
    session.computer.write(LOCK, lock('2'));
    session
        .computer
        .apply(&[add("krita"), remove("firefox")])
        .await
        .unwrap();
    // Another kernel.
    *session.helper.needs_restart.lock().unwrap() = true;
    *session.helper.reasons.lock().unwrap() = Some(vec!["kernel".into()]);
    let end = session.activate().await;
    assert_eq!(end.result.unwrap()["needs-restart"], true);
    session.commit("Newer").await;
    // Until the restart, the apps are those for the system that runs.
    assert_eq!(session.computer.settled().await, ["krita"]);
    assert_eq!(version(&session.computer, "krita"), from("krita", '1'));
    session.computer.restart(&session.helper).await;
    session.listener = session.computer.listen().await;
    has_apps_of(&session.computer, '2', &["krita"]).await;

    // There, with a restart.
    let end = session.visit(&first).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(end.result.unwrap()["needs-restart"], true);
    let states = |status: &Status| {
        let mut pending: Vec<_> = status.pending.iter().collect();
        pending.retain(|one| one.difference.key.starts_with("software.apps"));
        let states = pending.iter().map(|one| one.state);
        states.collect::<Vec<PendingState>>()
    };
    let status = session.computer.status().await;
    assert_eq!(states(&status), [PendingState::NeedsRestart; 2]);
    assert_eq!(session.computer.apps(), ["krita"]);
    session.computer.restart(&session.helper).await;
    session.listener = session.computer.listen().await;
    has_apps_of(&session.computer, '1', &["firefox"]).await;

    // And back.
    let end = session.end_visit().await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(end.result.unwrap()["needs-restart"], true);
    let status = session.computer.status().await;
    assert!(status.visiting.is_none());
    let all: Vec<_> = status.pending.iter().map(|one| one.state).collect();
    assert_eq!(all, [PendingState::NeedsRestart; 3], "{:?}", status.pending);
    assert_eq!(session.computer.apps(), ["firefox"]);
    session.computer.apply(&[add("gimp")]).await.unwrap();
    session.job("apps", Some("gimp"), JobState::Done).await;
    assert_eq!(session.computer.settled().await, ["firefox", "gimp"]);
    assert_eq!(version(&session.computer, "gimp"), from("gimp", '1'));
    session.computer.restart(&session.helper).await;
    has_apps_of(&session.computer, '2', &["gimp", "krita"]).await;
}

/// The start of the computer looks at where a visit leads.
#[tokio::test]
async fn a_visit_that_cant_begin_leaves_the_one_from_before() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    let first = session.computer.git(&["rev-parse", "HEAD"]);
    let mut versions = Vec::new();
    for (revision, message) in [('2', "Two"), ('3', "Three")] {
        update(&mut session, revision).await;
        session.activate().await;
        versions.push(session.commit(message).await);
    }
    let refs = session.computer.home(".config/doma/.git/refs/doma");
    fs::create_dir_all(refs.join("visit")).unwrap();
    let allow = |allowed: bool| {
        use std::os::unix::fs::PermissionsExt;
        let mode = if allowed { 0o755 } else { 0o555 };
        fs::set_permissions(refs.join("visit"), fs::Permissions::from_mode(mode)).unwrap();
    };
    let origin = session.computer.home(".local/state/doma/visit.json");
    allow(false);
    let end = session.visit(&versions[0]).await;
    assert_eq!(end.state, JobState::Failed, "{end:?}");
    assert!(!origin.exists());
    allow(true);
    let end = session.visit(&versions[0]).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let before = fs::read_to_string(&origin).unwrap();
    allow(false);
    let end = session.visit(&first).await;
    assert_eq!(end.state, JobState::Failed, "{end:?}");
    allow(true);
    assert_eq!(fs::read_to_string(&origin).unwrap(), before);
}

/// Where the service would note the system of the present profile.
fn keys(computer: &Computer) -> Keys {
    let places = Places {
        home: computer.home(""),
        profile: computer.home(".config/doma"),
        state: computer.home(".local/state/doma"),
        system: computer.outside("system"),
        about: computer.outside("system.json"),
        greeter: computer.outside("greeter"),
        programs: computer.outside("build/bin"),
        apps: computer.outside("apps/amber"),
        profiles: computer.outside("profiles"),
        firmware: computer.outside("efivars"),
    };
    let loaded = Loaded::read(&places).unwrap().unwrap();
    let machine = builds::machine(&places, &loaded);
    builds::keys(&places, &places.profile, &loaded.setup, &machine).unwrap()
}

/// Doma 0.2.1 notes a system by all of its apps. It has built the first one that leaves them out.
#[tokio::test]
async fn a_system_that_an_older_doma_has_built_is_found_with_other_apps() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    update(&mut session, '2').await;
    session.activate().await;
    session.commit("Two").await;
    session.computer.stop().await;
    let path = ".local/state/doma/systems.json";
    let keys = keys(&session.computer);
    let mut systems: Value = serde_json::from_str(&session.computer.read(path)).unwrap();
    let noted = systems.as_object_mut().unwrap();
    let ready = noted.remove(&keys.apart).unwrap();
    noted.insert(keys.inside, ready);
    session.computer.write(path, systems.to_string());
    session.computer.start().await;
    session.listener = session.computer.listen().await;

    session.computer.apply(&[add("krita")]).await.unwrap();
    session.computer.settled().await;
    let krita = session.commit("Krita").await;
    update(&mut session, '3').await;
    session.activate().await;
    session.commit("Three").await;
    let all = versions(&session.computer).await;
    assert_eq!(
        (&*all[1].message, all[1].reach),
        ("Krita", Reach::RightAway)
    );
    let calls = session.helper.calls().len();
    session.visit(&krita).await;
    let calls = session.helper.calls().split_off(calls);
    assert_eq!(calls, ["prepare", "switch now"]);
    let generations = session.helper.generations.lock().unwrap();
    let systems: Vec<&str> = generations.iter().map(|one| &*one.system).collect();
    assert_eq!(systems[0], systems[2]);
}

// While other work goes on.

/// A version from History can take an hour to build. Until its system is there, the profile is still this one.
#[tokio::test]
async fn apps_come_and_go_while_another_system_is_built() {
    let mut session = Session::new().await;
    let first = session.computer.git(&["rev-parse", "HEAD"]);
    let printing = [set("services.printing", json!(true))];
    session.computer.apply(&printing).await.unwrap();
    session.activate().await;
    session.commit("Printing").await;
    let _held = session.computer.hold("blender");
    session.computer.apply(&[add("blender")]).await.unwrap();
    session.says("apps", "Downloading blender").await;
    let go_on = session.helper.holds();
    let profile = session.computer.proxy().await;
    let visit = in_time(profile.visit(&first)).await.unwrap();
    session.says("visit", "Building Blender").await;

    let changes = [remove("blender"), add("krita")];
    session.computer.apply(&changes).await.unwrap();
    session
        .job("apps", Some("blender"), JobState::Cancelled)
        .await;
    let computer = &session.computer;
    let both = ["firefox", "krita"];
    computer.status_until(|_| computer.apps() == both).await;
    let still = in_time(profile.job(&visit)).await.unwrap();
    let still: Job = serde_json::from_str(&still).unwrap();
    assert_eq!(still.state, JobState::Running);
    go_on();
    let end = session.listener.end_of(&visit).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(session.computer.apps(), ["firefox"]);
    session.end_visit().await;
    assert_eq!(session.computer.settled().await, both);
}

const MIRA: &str = r#"schema = 1
name = "Mira's studio"
build = "1.0"

[software]
apps = ["blender"]

[services]
remote-sign-in = true
"#;

/// The owner's repository on the Git host, with this setup in it.
fn pushed(computer: &Computer, lock_file: &str) -> String {
    let (work, host) = (computer.outside("work"), computer.outside("host.git"));
    fs::create_dir(&work).unwrap();
    fs::write(work.join("doma.toml"), MIRA).unwrap();
    fs::write(work.join("flake.lock"), lock_file).unwrap();
    common::git(&work, &["init", "--quiet", "--initial-branch=main"]);
    common::git(&work, &["add", "--all"]);
    common::git(&work, &["commit", "--quiet", "--message", "Start"]);
    let host = host.to_str().unwrap().to_owned();
    common::git(&work, &["clone", "--quiet", "--bare", ".", &host]);
    host
}

/// A setup that is used here is in the profile before its system is built, also if its apps can't be had.
#[tokio::test]
async fn a_setup_without_its_apps_is_in_the_profile_all_the_same() {
    let mut session = Session::on_a_new_computer().await;
    let host = pushed(&session.computer, &lock('1'));
    let service = session.computer.proxy().await;
    let opened = in_time(service.open(&host, "")).await;
    let opened: Value = serde_json::from_str(&opened.unwrap()).unwrap();
    fs::write(session.computer.nix("offline"), "").unwrap();

    let snapshot = opened["snapshot"].as_str().unwrap();
    let job = in_time(service.use_here(snapshot, &[])).await.unwrap();
    let end = session.listener.end_of(&job).await;
    assert_eq!(end.code.as_deref(), Some("not-reachable"), "{end:?}");
    let says = "The download broke off. The setup is in your profile already, but its apps are still missing.";
    assert_eq!(end.error.as_deref(), Some(says));
    let setup = session.computer.setup().await;
    assert_eq!(setup.software.apps, ["blender"]);
    assert_eq!(session.computer.apps(), ["firefox"]);
}

/// A setup from elsewhere can bring another kernel. Its apps are for its own system, so they wait together with it, and
/// until then everything stays as it is.
#[tokio::test]
async fn a_setup_that_needs_a_restart_keeps_its_apps_back() {
    let mut session = Session::on_a_new_computer().await;
    let host = pushed(&session.computer, &lock('2'));
    let service = session.computer.proxy().await;
    let opened = in_time(service.open(&host, "")).await;
    let opened: Value = serde_json::from_str(&opened.unwrap()).unwrap();
    *session.helper.needs_restart.lock().unwrap() = true;
    *session.helper.reasons.lock().unwrap() = Some(vec!["kernel".into()]);
    let snapshot = opened["snapshot"].as_str().unwrap();
    let job = in_time(service.use_here(snapshot, &[])).await;
    let end = session.end_of(job).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(end.result.unwrap()["needs-restart"], true);
    let status = session.computer.status().await;
    for app in ["blender", "firefox"] {
        assert_eq!(of(&status, app).state, PendingState::NeedsRestart, "{app}");
    }

    // Whatever the owner wants after that counts at once, for the system that runs.
    session.computer.apply(&[add("gimp")]).await.unwrap();
    session.job("apps", Some("gimp"), JobState::Done).await;
    assert_eq!(session.computer.settled().await, ["firefox", "gimp"]);
    assert_eq!(version(&session.computer, "gimp"), from("gimp", '1'));
    session.computer.restart(&session.helper).await;
    has_apps_of(&session.computer, '2', &["blender", "gimp"]).await;
}

// For the next system.

/// Changes the versions of everything, and builds that. Returns what makes the sets for it.
async fn update(session: &mut Session, revision: char) -> PathBuf {
    session.computer.write(LOCK, lock(revision));
    let is_lock = |one: &Pending| one.difference.key == "lock";
    session
        .computer
        .status_until(|status| status.pending.iter().any(is_lock))
        .await;
    let profile = session.computer.proxy().await;
    let built = in_time(profile.build()).await;
    let end = session.end_of(built).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    let system = session.helper.newest().system;
    let maker = Path::new(&system).join("doma/make-apps.nix");
    maker.canonicalize().unwrap()
}

/// Waits for something that nobody tells anybody about.
async fn until(what: impl Fn() -> bool + Send + 'static) {
    let look = tokio::task::spawn_blocking(move || kill_when(what, 0));
    look.await.unwrap();
}

async fn until_there(computer: &Computer, maker: &Path, apps: &[&str]) {
    let apps: Vec<String> = apps.iter().map(|app| (*app).into()).collect();
    let root = computer.root_of(maker, &apps);
    until(move || root.exists()).await;
}

/// What nobody sees doesn't bring back what the owner has stopped or removed.
#[tokio::test]
async fn the_next_system_gets_only_the_apps_that_are_still_wanted() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    session.computer.apply(&[add("blender")]).await.unwrap();
    session.computer.settled().await;
    let next = update(&mut session, '2').await;
    until_there(&session.computer, &next, &["blender", "firefox"]).await;
    session.computer.asked_nix();
    let _held = session.computer.hold("gimp");
    session.computer.apply(&[add("gimp")]).await.unwrap();
    let job = session.says("apps", "Downloading gimp").await;
    let service = session.computer.proxy().await;
    in_time(service.cancel(&job.id)).await.unwrap();
    session.job("apps", Some("gimp"), JobState::Cancelled).await;
    session.computer.apply(&[add("krita")]).await.unwrap();
    session.job("apps", Some("krita"), JobState::Done).await;
    until_there(&session.computer, &next, &["blender", "firefox", "krita"]).await;
    let asked = session.computer.asked_nix();
    let gimp = asked.iter().filter(|call| call.contains("gimp"));
    assert_eq!(
        gimp.count(),
        2,
        "only the owner has asked for it: {asked:?}"
    );

    // Its version for the next system isn't on the disk.
    let changes = [remove("gimp"), add("inkscape")];
    session.computer.apply(&changes).await.unwrap();
    session.computer.settled().await;
    let all = ["blender", "firefox", "inkscape", "krita"];
    until_there(&session.computer, &next, &all).await;
    fs::remove_file(session.computer.nix("here/blender")).unwrap();
    let _held = session.computer.hold("blender");
    session.computer.asked_nix();
    let next = update(&mut session, '3').await;
    let calls = session.computer.nix("calls");
    let is_asked = move || {
        let calls = fs::read_to_string(&calls).unwrap_or_default();
        calls.contains("build blender firefox inkscape krita")
    };
    until(is_asked).await;
    let build = session.computer.nix_builds().unwrap();
    session.computer.apply(&[remove("blender")]).await.unwrap();
    until(move || !build.exists()).await;
    until_there(&session.computer, &next, &["firefox", "inkscape", "krita"]).await;
}

/// It isn't there now, so it has time.
#[tokio::test]
async fn an_app_that_cant_be_built_doesnt_hold_up_an_update() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    fs::write(session.computer.nix("fails/gimp"), "Cannot build it.").unwrap();
    session.computer.apply(&[add("gimp")]).await.unwrap();
    session.job("apps", Some("gimp"), JobState::Failed).await;
    let next = update(&mut session, '2').await;
    session.computer.settled().await;
    until_there(&session.computer, &next, &["firefox"]).await;
    session.computer.asked_nix();
    let profile = session.computer.proxy().await;
    let snapshot = session.helper.newest().snapshot;
    let activated = in_time(profile.activate(&snapshot)).await;
    let end = session.end_of(activated).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(version(&session.computer, "firefox"), from("firefox", '2'));
    session.job("apps", Some("gimp"), JobState::Failed).await;
    let asked = session.computer.asked_nix();
    let gimp = |call: &&String| call.starts_with("build") && call.contains("gimp");
    assert_eq!(asked.iter().filter(gimp).count(), 1, "{asked:?}");
}

// Who may, and what it costs.

/// No **Activate** comes later that would ask.
#[tokio::test]
async fn another_program_needs_a_yes_to_install_or_remove_an_app() {
    let session = Session::new().await;
    let (computer, prompt) = (&session.computer, &session.prompt);
    let service = computer.proxy().await;
    *prompt.answer.lock().unwrap() = "no";
    let wants = || {
        let ask = prompt.asked().pop().unwrap();
        let texts = ask.differences.iter().map(|one| one.text.clone());
        (ask.wants, texts.collect::<Vec<String>>())
    };
    let refused = computer.apply(&[add("krita")]).await;
    assert_eq!(error(refused).0, "Denied");
    assert_eq!(
        wants(),
        ("install Krita".into(), vec!["Krita installed".into()])
    );
    let refused = computer.apply(&[add("krita"), remove("firefox")]).await;
    assert_eq!(error(refused).0, "Denied");
    assert_eq!(wants().0, "install and remove apps");
    assert_eq!(
        (computer.doma_toml(), computer.apps()),
        (PROFILE.into(), vec!["firefox".into()])
    );

    // One that waits for Activate is asked about there, as ever.
    let asked = prompt.asked().len();
    computer.apply(&[add("steam")]).await.unwrap();
    assert_eq!(prompt.asked().len(), asked);

    // Undo, by both of its names, and committed or not.
    computer.write(
        ".config/doma/doma.toml",
        PROFILE.replace("firefox", "krita"),
    );
    computer
        .status_until(|status| status.uncommitted.len() == 2)
        .await;
    let refused = in_time(service.undo("software.apps.krita")).await;
    assert_eq!(error(refused).0, "Denied");
    assert_eq!(
        wants(),
        ("remove Krita".into(), vec!["Krita removed".into()])
    );
    fs::write(computer.nix("fails/gimp"), "Cannot build it.").unwrap();
    computer.write(".config/doma/doma.toml", PROFILE.replace("firefox", "gimp"));
    computer
        .status_until(|status| {
            let mut pending = status.pending.iter();
            pending.any(|one| one.state == PendingState::Failed)
        })
        .await;
    in_time(service.commit("GIMP", &[])).await.unwrap();
    let refused = in_time(service.undo("software.apps.gimp")).await;
    assert_eq!(error(refused).0, "Denied");
    assert_eq!(wants().0, "remove GIMP");
    *prompt.answer.lock().unwrap() = "yes";
    in_time(service.undo("software.apps.gimp")).await.unwrap();
    assert_eq!(computer.settled().await, [""; 0]);
}

/// Two computers have this profile, and the other one's clone of it is in `thinkpad`.
fn is_shared(computer: &Computer, text: &str) {
    let address = computer.outside("shared.git");
    let text = text.to_owned() + &format!("\n[git]\nprivate = \"{}\"\n", address.display());
    computer.write(".config/doma/doma.toml", text);
    let hardware = "platform = \"x86_64-linux\"\n";
    for name in ["desktop", "thinkpad"] {
        let file = format!(".config/doma/hosts/{name}/hardware.toml");
        computer.write(&file, hardware);
    }
    computer.commit_by_hand();
    let root = computer.folder.path();
    let bare = ["--bare", "home/.config/doma", "shared.git"];
    git(root, &[&["clone", "--quiet"][..], &bare].concat());
    git(root, &["clone", "--quiet", "shared.git", "thinkpad"]);
    computer.git(&["remote", "add", "origin", address.to_str().unwrap()]);
    computer.git(&["fetch", "--quiet", "origin"]);
}

/// The other computer writes a file and pushes that.
fn push(there: &Path, file: &str, text: impl AsRef<[u8]>) {
    fs::write(there.join(file), text).unwrap();
    git(there, &["add", "--all"]);
    git(there, &["commit", "--quiet", "--message", "There"]);
    git(there, &["push", "--quiet"]);
}

#[tokio::test]
async fn changes_from_another_computer_need_the_same_yes() {
    let mut session = Session::with(|computer| is_shared(computer, PROFILE)).await;
    let there = session.computer.outside("thinkpad");
    let service = session.computer.proxy().await;
    *session.prompt.answer.lock().unwrap() = "no";

    // Only for the other one.
    push(
        &there,
        "hosts/thinkpad/doma.toml",
        "[software]\napps = [\"gimp\"]\n",
    );
    let job = in_time(service.look()).await;
    session.end_of(job).await;
    let job = in_time(service.get_changes("")).await;
    assert_eq!(session.end_of(job).await.state, JobState::Done);
    assert!(session.prompt.asked().is_empty());

    let text = fs::read_to_string(there.join("doma.toml")).unwrap();
    push(&there, "doma.toml", text.replace("firefox", "krita"));
    let job = in_time(service.look()).await;
    session.end_of(job).await;
    assert_eq!(error(in_time(service.get_changes("")).await).0, "Denied");
    let ask = session.prompt.asked().pop().unwrap();
    assert_eq!(
        (&*ask.wants, ask.differences.len()),
        ("install and remove apps", 2)
    );
    assert_eq!(session.computer.setup().await.software.apps, ["firefox"]);
    *session.prompt.answer.lock().unwrap() = "yes";
    let job = in_time(service.get_changes("")).await;
    assert_eq!(session.end_of(job).await.state, JobState::Done);
    assert_eq!(session.computer.settled().await, ["krita"]);
}

/// The merged profile can't be read before somebody has chosen a side, so nobody knows before what is in it.
#[tokio::test]
async fn an_answer_that_brings_an_app_needs_the_same_yes() {
    let night = |on: bool| format!("[night-light]\non = {on}\n");
    let imports = "imports = [\"one.toml\", \"two.toml\"]\n\n[software]";
    let base = PROFILE.replace("\n[software]", imports);
    let mut session = Session::with(|computer| {
        for file in ["one.toml", "two.toml"] {
            computer.write(&format!(".config/doma/{file}"), "");
        }
        is_shared(computer, &base);
    })
    .await;
    session
        .computer
        .write(".config/doma/one.toml", night(false));
    let there = session.computer.outside("thinkpad");
    fs::write(there.join("two.toml"), night(true)).unwrap();
    let text = fs::read_to_string(there.join("doma.toml")).unwrap();
    let text = text.replace("\"firefox\",", "\"firefox\", \"krita\",");
    push(&there, "doma.toml", text);
    let service = session.computer.proxy().await;
    let job = in_time(service.look()).await;
    session.end_of(job).await;
    let incoming = in_time(service.incoming()).await.unwrap();
    let incoming: Incoming = serde_json::from_str(&incoming).unwrap();
    assert!(incoming.differences.is_empty(), "{incoming:?}");
    let answers = json!([{"question": incoming.questions[0].id, "keep": "there"}]).to_string();

    *session.prompt.answer.lock().unwrap() = "no";
    let refused = in_time(service.get_changes(&answers)).await;
    assert_eq!(error(refused).0, "Denied");
    assert_eq!(session.prompt.asked().pop().unwrap().wants, "install Krita");
    *session.prompt.answer.lock().unwrap() = "yes";
    let job = in_time(service.get_changes(&answers)).await;
    let end = session.end_of(job).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(session.computer.settled().await, ["firefox", "krita"]);
}

/// The new name is only in the profile afterwards, and so are the apps that are only for it.
#[tokio::test]
async fn a_new_name_for_this_computer_hides_no_app() {
    let session = Session::with(|computer| {
        for name in ["desktop", "thinkpad"] {
            let file = format!(".config/doma/hosts/{name}/hardware.toml");
            computer.write(&file, "platform = \"x86_64-linux\"\n");
        }
    })
    .await;
    let (computer, prompt) = (&session.computer, &session.prompt);
    *prompt.answer.lock().unwrap() = "no";
    let rename = |from: &str, to: &str| Change::RenameComputer {
        from: from.into(),
        to: to.into(),
    };
    let only = |app: &str, computer: &str| Change::AddApp {
        app: app.into(),
        computers: Computers::Only(vec![computer.into()]),
    };
    let refused = computer
        .apply(&[rename("desktop", "laptop"), only("krita", "laptop")])
        .await;
    assert_eq!(error(refused).0, "Denied");
    assert_eq!(prompt.asked().pop().unwrap().wants, "install Krita");
    *prompt.answer.lock().unwrap() = "yes";
    computer.apply(&[only("krita", "desktop")]).await.unwrap();
    assert_eq!(computer.settled().await, ["firefox", "krita"]);
    // This changes nothing about the apps.
    let asked = prompt.asked().len();
    let twice = [rename("desktop", "laptop"), rename("laptop", "studio")];
    computer.apply(&twice).await.unwrap();
    assert_eq!(prompt.asked().len(), asked);
    assert_eq!(computer.settled().await, ["firefox", "krita"]);
}

/// The owner may be on the internet through a phone (docs/DECISIONS.md).
#[tokio::test]
async fn where_every_byte_costs_only_a_click_downloads_an_app() {
    let mut session = Session::new().await;
    let network = Network::on(&session.computer).await;
    network.costs(true);
    // Wishes that nobody has just clicked for.
    session.computer.stop().await;
    let text = PROFILE.replace("\"firefox\",", "\"krita\", \"gimp\",");
    session.computer.write(".config/doma/doma.toml", text);
    session.computer.start().await;
    session.listener = session.computer.listen().await;
    // What needs no network is done.
    let status = session
        .computer
        .status_until(|_| session.computer.apps().is_empty())
        .await;
    let waits = |one: &Pending| one.state == PendingState::Waiting;
    assert!(status.pending.iter().all(waits), "{:?}", status.pending);
    let asked = session.computer.asked_nix().join("\n");
    assert!(!asked.contains("krita"), "{asked}");

    // A click counts, also here.
    session.computer.apply(&[add("blender")]).await.unwrap();
    session.job("apps", Some("blender"), JobState::Done).await;
    assert_eq!(session.computer.settled().await, ["blender"]);
    network.connected().await;
    session.computer.status().await;
    assert_eq!(session.computer.apps(), ["blender"]);
    // At home again.
    network.costs(false);
    network.connected().await;
    let all = ["blender", "gimp", "krita"];
    session
        .computer
        .status_until(|_| session.computer.apps() == all)
        .await;

    // Asking for it is a click as well.
    network.costs(true);
    session.computer.stop().await;
    let text = PROFILE.replace("\"firefox\",", "\"inkscape\",");
    session.computer.write(".config/doma/doma.toml", text);
    session.computer.start().await;
    session.listener = session.computer.listen().await;
    session
        .computer
        .status_until(|status| status.pending.iter().all(waits))
        .await;
    let service = session.computer.proxy().await;
    let job = in_time(service.build()).await;
    assert_eq!(session.end_of(job).await.state, JobState::Done);
    assert_eq!(session.computer.apps(), ["inkscape"]);
}

// Other systems.

/// All apps are a part of a system from before there were sets.
#[tokio::test]
async fn a_system_without_a_maker_builds_its_apps_as_ever() {
    let mut session = Session::with(|computer| computer.is_older()).await;
    *session.helper.makes_older.lock().unwrap() = true;
    let applied = session.computer.apply(&[add("krita")]).await.unwrap();
    assert_eq!(applied.activation, Takes::Rebuild);
    assert!(session.prompt.asked().is_empty(), "Activate asks");
    let status = session.computer.status().await;
    let krita = of(&status, "krita");
    assert_eq!(krita.state, PendingState::Waiting);
    assert_eq!(krita.difference.activation, Takes::Rebuild);
    let end = session.activate().await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(session.prompt.asked().pop().unwrap().differences.len(), 1);
    assert!(session.computer.status().await.pending.is_empty());
    session.commit("Krita").await;
    let first = session.computer.git(&["rev-parse", "HEAD~1"]);

    // The next build of Doma has sets. The system brings what the profile wants, and the link gets its first one.
    *session.helper.makes_older.lock().unwrap() = false;
    session.computer.write(LOCK, lock('2'));
    session
        .computer
        .status_until(|status| !status.pending.is_empty())
        .await;
    let end = session.activate().await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(session.computer.apps(), ["firefox", "krita"]);
    session.computer.apply(&[remove("krita")]).await.unwrap();
    assert_eq!(session.computer.settled().await, ["firefox"]);
    session.commit("Newer").await;

    // There and back. The old system doesn't look at the link, so it stays.
    *session.helper.makes_older.lock().unwrap() = true;
    let set = session.computer.set();
    let end = session.visit(&first).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert!(session.computer.status().await.pending.is_empty());
    assert_eq!(session.computer.set(), set);
    let end = session.end_visit().await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    session.computer.settled().await;
    assert!(session.computer.status().await.pending.is_empty());
    assert_eq!(session.computer.set(), set);
}

/// In the live system of an image.
#[tokio::test]
async fn apps_that_are_fixed_stay_as_they_are() {
    let mut session = Session::with(|computer| {
        computer.has_apps(&["firefox".into()]);
        let fixed = computer.outside("system/etc/profiles/per-user");
        fs::create_dir_all(&fixed).unwrap();
        let link = computer.outside("apps/amber/profile");
        std::os::unix::fs::symlink(link.canonicalize().unwrap(), fixed.join("amber")).unwrap();
        fs::remove_file(link).unwrap();
        fs::write(computer.outside("system/doma/apps-fixed"), "").unwrap();
        fs::remove_file(computer.outside("system/doma/make-apps.nix")).unwrap();
    })
    .await;
    assert!(session.computer.status().await.pending.is_empty());
    session
        .computer
        .apply(&[add("krita"), remove("firefox")])
        .await
        .unwrap();
    let status = session.computer.status().await;
    for app in ["krita", "firefox"] {
        let why = "Doma can't build anything on this computer, because Nix isn't there.";
        assert_eq!(of(&status, app).state, PendingState::Failed);
        assert_eq!(of(&status, app).error.as_deref(), Some(why));
    }
    let service = session.computer.proxy().await;
    let job = in_time(service.build()).await;
    assert_eq!(
        session.end_of(job).await.code.as_deref(),
        Some("unavailable")
    );
    assert_eq!(session.computer.asked_nix(), [""; 0]);
}

// The service comes and goes.

#[tokio::test]
async fn a_first_profile_has_the_apps_that_are_there() {
    let mut computer = Computer::empty().await;
    computer.has_apps(&["firefox".into(), "krita".into()]);
    let setup = json!({"schema": 1, "name": "", "build": "1.0", "software": {"apps": []}});
    fs::write(
        computer.outside("system/doma/setup.json"),
        setup.to_string(),
    )
    .unwrap();
    computer.start().await;
    let set = computer.set();
    in_time(computer.proxy().await.create("Mine", "desktop"))
        .await
        .unwrap();
    assert_eq!(computer.setup().await.software.apps, ["firefox", "krita"]);
    let status = computer.status().await;
    assert!(status.pending.is_empty(), "{:?}", status.pending);
    assert_eq!(computer.settled().await, ["firefox", "krita"]);
    assert_eq!((computer.set(), computer.asked_nix()), (set, vec![]));
}

/// Nobody knows what is wanted, so nothing is taken away.
#[tokio::test]
async fn a_profile_that_cant_be_read_wants_nothing() {
    let mut session = Session::new().await;
    session.computer.apply(&[add("krita")]).await.unwrap();
    session.computer.settled().await;
    let text = session.computer.doma_toml();
    session.computer.stop().await;
    session.computer.write(".config/doma/doma.toml", "[softw");
    let recorded =
        json!({"schema": 1, "name": "A", "build": "1.0", "software": {"apps": ["gimp"]}});
    fs::write(
        session.computer.outside("system/doma/setup.json"),
        recorded.to_string(),
    )
    .unwrap();
    session.computer.start().await;
    assert!(session.computer.status().await.notice.is_some());
    // The session goes on with a copy, and that has the apps that are there.
    assert_eq!(
        session.computer.setup().await.software.apps,
        ["firefox", "krita"]
    );
    assert_eq!(session.computer.apps(), ["firefox", "krita"]);
    session
        .computer
        .write(".config/doma/doma.toml", text.replace("krita", "blender"));
    session
        .computer
        .status_until(|_| session.computer.apps() == ["blender", "firefox"])
        .await;
}

/// The session manager, as far as it matters for a switch.
struct Desktop(tokio::sync::mpsc::UnboundedSender<String>);

#[zbus::interface(name = "os.doma.Session1")]
impl Desktop {
    #[zbus(property)]
    fn build(&self) -> String {
        "/nix/store/old".into()
    }

    fn replace(&self, build: String) {
        self.0.send(build).unwrap();
    }
}

#[tokio::test]
async fn the_next_service_goes_on_with_a_download() {
    let mut session = Session::new().await;
    let build = session.computer.outside("build");
    fs::create_dir_all(build.join("bin")).unwrap();
    fs::create_dir_all(build.join("share/doma")).unwrap();
    fs::write(build.join("share/doma/session.toml"), "").unwrap();
    fs::write(session.computer.outside("compositor"), "").unwrap();
    let program = build.join("bin/doma-compositor");
    std::os::unix::fs::symlink(session.computer.outside("compositor"), program).unwrap();
    let (replaced, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let bus = session.computer.other().await;
    let server = bus.object_server();
    server
        .at("/os/doma/Session", Desktop(replaced))
        .await
        .unwrap();
    bus.request_name("os.doma.Session").await.unwrap();

    let go_on = session.computer.hold("blender");
    session
        .computer
        .apply(&[add("blender"), add("steam")])
        .await
        .unwrap();
    while session
        .job("apps", Some("blender"), JobState::Running)
        .await
        .text
        != "Downloading blender"
    {}
    *session.helper.packages.lock().unwrap() = Some(build);
    let end = session.activate().await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    in_time(heard.recv()).await.unwrap();
    // It doesn't wait for a download that can take an hour.
    assert!(session.computer.ends().await.success());
    session.computer.start().await;
    let status = session.computer.status().await;
    assert_eq!(of(&status, "blender").state, PendingState::Building);
    go_on();
    assert_eq!(session.computer.settled().await, ["blender", "firefox"]);
}

/// The bus and the service manager only hear of it if there is something to hear.
#[tokio::test]
async fn an_app_with_a_service_is_found_by_the_bus() {
    let mut session = Session::new().await;
    fs::write(session.computer.nix("services/krita"), "").unwrap();
    let systemd = session.computer.other().await;
    let (told, mut hears) = tokio::sync::mpsc::unbounded_channel();
    struct Manager(tokio::sync::mpsc::UnboundedSender<()>);
    #[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
    impl Manager {
        fn reload(&self) {
            self.0.send(()).unwrap();
        }
    }
    let server = systemd.object_server();
    server
        .at("/org/freedesktop/systemd1", Manager(told))
        .await
        .unwrap();
    systemd
        .request_name("org.freedesktop.systemd1")
        .await
        .unwrap();
    session.computer.apply(&[add("gimp")]).await.unwrap();
    session.job("apps", Some("gimp"), JobState::Done).await;
    assert!(hears.try_recv().is_err());
    for change in [add("krita"), remove("krita")] {
        session.computer.apply(&[change]).await.unwrap();
        in_time(hears.recv()).await.unwrap();
        session.computer.settled().await;
    }
}

// Clearing away.

#[tokio::test]
async fn sets_that_nothing_needs_any_more_go_after_some_days() {
    let mut session = Session::new().await;
    let remembered = |computer: &Computer| -> Value {
        serde_json::from_str(&computer.read(".local/state/doma/app-sets.json")).unwrap()
    };
    let sets = |computer: &Computer| {
        let mut sets: Vec<Vec<String>> = Vec::new();
        for root in fs::read_dir(computer.outside("apps/amber/doma")).unwrap() {
            let programs = fs::read_dir(root.unwrap().path().join("bin")).unwrap();
            let mut names: Vec<String> = programs
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            sets.push(names);
        }
        sets.sort();
        sets
    };
    for app in ["krita", "gimp", "blender"] {
        session.computer.apply(&[add(app)]).await.unwrap();
        session.computer.settled().await;
    }
    let first = session.commit("All of them").await;
    session.computer.apply(&[remove("blender")]).await.unwrap();
    session.computer.settled().await;
    session
        .computer
        .apply(&[remove("gimp"), remove("krita")])
        .await
        .unwrap();
    session.computer.settled().await;
    // On a visit, the set that Return leads to is needed, however old it is.
    session.visit(&first).await;
    let all = sets(&session.computer);
    assert_eq!(all.len(), 4, "{all:?}");
    session.computer.stop().await;
    let mut old = remembered(&session.computer);
    for line in old.as_object_mut().unwrap().values_mut() {
        line["used"] = "2020-01-01T00:00:00Z".into();
    }
    // The one that counted last, and one that nothing speaks for but its time.
    let of = |apps: &[&str]| {
        let apps: Vec<String> = apps.iter().map(|app| (*app).into()).collect();
        doma_profile_service::sets::key(&session.computer.maker(), &apps)
    };
    old[of(&["firefox", "gimp", "krita"])]["used"] = "2020-01-02T00:00:00Z".into();
    let path = ".local/state/doma/app-sets.json";
    session.computer.write(path, old.to_string());
    session.computer.asked_nix();
    session.computer.start().await;
    let calls = session.computer.nix("calls");
    tokio::task::spawn_blocking(move || {
        kill_when(
            || fs::read_to_string(&calls).is_ok_and(|calls| calls.contains("gc")),
            0,
        )
    })
    .await
    .unwrap();
    let left = sets(&session.computer);
    let names = |apps: &[&str]| apps.iter().map(|app| (*app).to_owned()).collect::<Vec<_>>();
    let wanted = [
        names(&["blender", "firefox", "gimp", "krita"]),
        names(&["firefox"]),
        names(&["firefox", "gimp", "krita"]),
    ];
    assert_eq!(left, wanted);
    assert_eq!(remembered(&session.computer).as_object().unwrap().len(), 3);
}

/// Years go by for all sets, and which one was used last stays the same.
fn long_ago(computer: &Computer) {
    let path = ".local/state/doma/app-sets.json";
    let mut lines: Value = serde_json::from_str(&computer.read(path)).unwrap();
    for line in lines.as_object_mut().unwrap().values_mut() {
        let used = line["used"].as_str().unwrap();
        line["used"] = format!("2020{}", &used[4..]).into();
    }
    computer.write(path, lines.to_string());
}

async fn until_cleared(computer: &Computer) {
    let calls = computer.nix("calls");
    let is_cleared = move || fs::read_to_string(&calls).is_ok_and(|calls| calls.contains("gc"));
    until(is_cleared).await;
}

/// The version of the system before this one always stays, and it is no way back without its apps.
#[tokio::test]
async fn the_system_before_this_one_keeps_its_apps() {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    session.computer.apply(&[add("krita")]).await.unwrap();
    session.computer.settled().await;
    let first = session.computer.maker();
    let mut makers = Vec::new();
    for revision in ['2', '3'] {
        makers.push(update(&mut session, revision).await);
        let end = session.activate().await;
        assert_eq!(end.state, JobState::Done, "{end:?}");
        session.computer.settled().await;
    }
    for change in [add("gimp"), remove("gimp")] {
        session.computer.apply(&[change]).await.unwrap();
        session.computer.settled().await;
    }
    session.computer.stop().await;
    long_ago(&session.computer);
    let both = ["firefox".to_owned(), "krita".to_owned()];
    let is_there = |maker: &Path| session.computer.root_of(maker, &both).exists();
    assert!(is_there(&first) && makers.iter().all(|maker| is_there(maker)));
    session.computer.start().await;
    until_cleared(&session.computer).await;
    let is_there = |maker: &Path| session.computer.root_of(maker, &both).exists();
    assert!(!is_there(&first), "no version on the disk has it");
    assert!(makers.iter().all(|maker| is_there(maker)));
}

/// Whatever begins stops it, and then the owner signs out.
#[tokio::test]
async fn clearing_away_goes_on_after_the_next_sign_in() {
    let mut session = Session::new().await;
    for change in [add("krita"), add("gimp"), remove("gimp"), remove("krita")] {
        session.computer.apply(&[change]).await.unwrap();
        session.computer.settled().await;
    }
    session.computer.stop().await;
    long_ago(&session.computer);
    let _held = session.computer.hold("gc");
    session.computer.asked_nix();
    session.computer.start().await;
    session.listener = session.computer.listen().await;
    until_cleared(&session.computer).await;
    let service = session.computer.proxy().await;
    let job = in_time(service.build()).await;
    assert_eq!(session.end_of(job).await.state, JobState::Done);
    session.computer.stop().await;

    fs::remove_file(session.computer.nix("hold/gc")).unwrap();
    session.computer.asked_nix();
    session.computer.start().await;
    until_cleared(&session.computer).await;
    // Once is enough.
    let mark = session.computer.home(".local/state/doma/clear-away");
    until(move || !mark.exists()).await;
}

/// The computer has started with a system that nobody here has switched to. Its set isn't on the disk, and there is no network.
async fn with_another_system() -> Session {
    let mut session = Session::with(|computer| computer.write(LOCK, lock('1'))).await;
    session.computer.apply(&[add("krita")]).await.unwrap();
    session.computer.settled().await;
    let before = session.computer.set();
    session.computer.stop().await;
    for app in ["krita", "firefox"] {
        fs::remove_file(session.computer.nix("here").join(app)).unwrap();
    }
    fs::write(session.computer.nix("offline"), "").unwrap();
    session.computer.write(LOCK, lock('2'));
    session.computer.runs_another();
    session.computer.start().await;
    session.listener = session.computer.listen().await;
    let service = session.computer.proxy().await;
    let job = in_time(service.build()).await;
    let end = session.end_of(job).await;
    assert_eq!(end.code.as_deref(), Some("not-reachable"), "{end:?}");
    // Apps for another system are better than none.
    assert_eq!(session.computer.set(), before);
    assert_eq!(session.computer.apps(), ["firefox", "krita"]);
    session
}

/// Nothing can be taken out of a set that is for another system, and somebody has to say so.
#[tokio::test]
async fn an_app_that_cant_go_says_why() {
    let mut session = with_another_system().await;
    let computer = &session.computer;
    computer.apply(&[remove("krita")]).await.unwrap();
    assert_eq!(computer.settled().await, ["firefox", "krita"]);
    let status = computer.status().await;
    let krita = of(&status, "krita");
    assert_eq!(krita.state, PendingState::Failed);
    let why = krita.error.as_deref().unwrap();
    assert!(why.starts_with("The download broke off."), "{why}");
    let service = computer.proxy().await;
    let job = in_time(service.build()).await;
    let end = session.end_of(job).await;
    assert_eq!(end.code.as_deref(), Some("not-reachable"), "{end:?}");
    fs::remove_file(session.computer.nix("offline")).unwrap();
    let job = in_time(service.build()).await;
    let end = session.end_of(job).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    has_apps_of(&session.computer, '2', &["firefox"]).await;
}

#[tokio::test]
async fn another_system_gets_its_own_set_as_soon_as_that_can_be_had() {
    let mut session = with_another_system().await;
    let service = session.computer.proxy().await;
    session.computer.asked_nix();
    session.computer.status().await;
    assert_eq!(
        session.computer.asked_nix(),
        [""; 0],
        "nothing repeats by itself"
    );

    // One of them can't be had for this system at all.
    fs::remove_file(session.computer.nix("offline")).unwrap();
    fs::write(session.computer.nix("fails/krita"), "Cannot build it.").unwrap();
    let job = in_time(service.build()).await;
    let end = session.end_of(job).await;
    assert_eq!(end.error.as_deref(), Some("Cannot build it."), "{end:?}");
    assert_eq!(session.computer.apps(), ["firefox"]);
    assert_eq!(version(&session.computer, "firefox"), from("firefox", '2'));
    let status = session.computer.status().await;
    assert_eq!(of(&status, "krita").state, PendingState::Failed);
    fs::remove_file(session.computer.nix("fails/krita")).unwrap();
    let job = in_time(service.build()).await;
    let end = session.end_of(job).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    has_apps_of(&session.computer, '2', &["firefox", "krita"]).await;
}
