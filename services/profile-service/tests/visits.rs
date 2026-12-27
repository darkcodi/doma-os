//! History: going to another version and back, with the profile and the system together.

mod common;

use common::{Activation, Computer, Listener, PROFILE, Prompt, error, in_time};
use doma_bus::types::{Generation, JobState, Reach, Version, Visit};
use doma_profile::{Change, Computers, Difference};
use serde_json::json;
use std::sync::Mutex;

fn set(key: &str, value: serde_json::Value) -> Change {
    Change::Set {
        key: key.into(),
        value,
        computers: Computers::All,
    }
}

fn add_app(app: &str) -> Change {
    Change::AddApp {
        app: app.into(),
        computers: Computers::All,
    }
}

struct Session {
    computer: Computer,
    helper: Activation,
    prompt: Prompt,
    listener: Listener,
    _buses: [zbus::Connection; 2],
}

impl Session {
    async fn new() -> Session {
        let mut computer = Computer::empty().await;
        computer.write(".config/doma/doma.toml", PROFILE);
        computer.commit_by_hand();
        computer.start().await;
        let helper = Activation::default();
        let bus = helper.on(&computer).await;
        let (prompt, prompt_bus) = Prompt::on(&computer, "yes").await;
        let listener = computer.listen().await;
        computer.status().await;
        Session {
            computer,
            helper,
            prompt,
            listener,
            _buses: [bus, prompt_bus],
        }
    }

    async fn activate(&mut self) {
        let profile = self.computer.proxy().await;
        let job = in_time(profile.build()).await.unwrap();
        let end = self.listener.end_of(&job).await;
        let snapshot = end.result.unwrap()["snapshot"].as_str().unwrap().to_owned();
        let job = in_time(profile.activate(&snapshot)).await.unwrap();
        assert_eq!(self.listener.end_of(&job).await.state, JobState::Done);
    }

    async fn commit(&self, message: &str) -> String {
        in_time(self.computer.proxy().await.commit(message, &[]))
            .await
            .unwrap()
    }

    /// Waits until the menu before the start has these names.
    async fn names(&self, wanted: &[(u64, &str)]) {
        let wanted: Vec<(u64, String)> = wanted
            .iter()
            .map(|(number, name)| (*number, (*name).into()))
            .collect();
        let heard = async {
            while *self.helper.names.lock().unwrap() != wanted {
                self.helper.named.notified().await;
            }
        };
        let done = tokio::time::timeout(std::time::Duration::from_secs(20), heard).await;
        let now = self.helper.names.lock().unwrap().clone();
        assert!(done.is_ok(), "{now:?} instead of {wanted:?}");
    }

    async fn versions(&self) -> Vec<Version> {
        let versions = in_time(self.computer.proxy().await.versions(0))
            .await
            .unwrap();
        serde_json::from_str(&versions).unwrap()
    }
}

#[tokio::test]
async fn there_and_back() {
    let mut session = Session::new().await;
    let computer = &session.computer;
    let first = computer.git(&["rev-parse", "HEAD"]);
    computer.write("harbor.jpg", "a picture");
    let picture = json!({"file": "~/harbor.jpg", "fit": "fill"});
    computer
        .apply(&[set("appearance.wallpaper", picture)])
        .await
        .unwrap();
    session.commit("Wallpaper").await;
    session.computer.apply(&[add_app("blender")]).await.unwrap();
    session.activate().await;
    let with_blender = session.commit("Blender").await;
    std::fs::create_dir_all(session.computer.home("Sample")).unwrap();
    let keep = Change::Keep {
        folder: "~/Sample".into(),
        computers: Computers::All,
    };
    let printing = set("services.printing", json!(true));
    session.computer.apply(&[printing, keep]).await.unwrap();
    session.activate().await;
    session.commit("Printing").await;
    // One more, without committing it.
    session
        .computer
        .apply(&[set("night-light.on", json!(true))])
        .await
        .unwrap();
    let before = session.computer.doma_toml();
    let calls = session.helper.calls().len();

    let versions = session.versions().await;
    let messages: Vec<&str> = versions.iter().map(|version| &*version.message).collect();
    assert_eq!(messages, ["Printing", "Blender", "Wallpaper", "Start"]);
    // Blender's system is on the disk, the first one was never built by Doma.
    let reach: Vec<Reach> = versions.iter().map(|version| version.reach).collect();
    assert_eq!(reach[..2], [Reach::RightAway, Reach::RightAway]);
    assert_eq!(reach[3], Reach::Build);

    let profile = session.computer.proxy().await;
    let visit: Visit = serde_json::from_str(&profile.compare(&first).await.unwrap()).unwrap();
    let keys: Vec<&str> = visit.differences.iter().map(|d| &*d.key).collect();
    assert!(keys.contains(&"software.apps.blender") && !keys.iter().any(|k| k.starts_with("keep")));

    let job = in_time(profile.visit(&first)).await.unwrap();
    let end = session.listener.end_of(&job).await;
    assert_eq!(end.state, JobState::Done, "{end:?}");
    assert_eq!(
        end.result,
        Some(json!({"generation": 3, "needs-restart": false}))
    );
    assert_eq!(session.helper.calls()[calls..], ["prepare", "switch now"]);
    let setup = session.computer.setup().await;
    assert_eq!(setup.software.apps, ["firefox"]);
    assert!(setup.appearance.wallpaper.is_none() && !setup.night_light.on);
    assert!(setup.keep.folders.contains(&"~/Sample".into()));
    let status = session.computer.status().await;
    assert_eq!(status.visiting.unwrap().message, "Start");
    assert!(status.pending.is_empty(), "{:?}", status.pending);

    // A change has to wait for the owner's decision.
    let refused = session.computer.apply(&[add_app("gimp")]).await;
    assert!(error(refused).1.contains("older version"));

    // On to another one. Only its system has to be switched to.
    let job = in_time(profile.visit(&with_blender)).await.unwrap();
    assert_eq!(session.listener.end_of(&job).await.state, JobState::Done);
    assert!(
        session
            .computer
            .setup()
            .await
            .software
            .apps
            .contains(&"blender".into())
    );

    let job = in_time(profile.end_visit()).await.unwrap();
    let end = session.listener.end_of(&job).await;
    // The second system that was activated here, and not a new one.
    assert_eq!(
        end.result,
        Some(json!({"generation": 2, "needs-restart": false})),
        "{end:?}"
    );
    assert_eq!(session.helper.calls().last().unwrap(), "go to 2 now");
    assert_eq!(session.computer.doma_toml(), before);
    let status = session.computer.status().await;
    assert!(status.visiting.is_none() && status.pending.is_empty());
    let left: Vec<&str> = status
        .uncommitted
        .iter()
        .map(|c| &*c.difference.text)
        .collect();
    assert_eq!(left, ["Night light on"]);
    assert_eq!(error(profile.end_visit().await).0, "Refused");
}

#[tokio::test]
async fn return_doesnt_activate_what_wasnt_active() {
    let mut session = Session::new().await;
    session
        .computer
        .apply(&[set("night-light.on", json!(true))])
        .await
        .unwrap();
    let night = session.commit("Night light").await;
    let first = session.computer.git(&["rev-parse", "HEAD~1"]);
    session.computer.apply(&[add_app("blender")]).await.unwrap();
    let profile = session.computer.proxy().await;
    let job = in_time(profile.visit(&first)).await.unwrap();
    let end = session.listener.end_of(&job).await;
    // Blender was never built, so the running system is that of the first version already.
    assert_eq!(
        end.result,
        Some(json!({"generation": null, "needs-restart": false}))
    );
    let job = in_time(profile.end_visit()).await.unwrap();
    assert_eq!(session.listener.end_of(&job).await.state, JobState::Done);
    assert!(session.helper.calls().is_empty());
    let status = session.computer.status().await;
    assert_eq!(status.pending.len(), 1);
    assert_eq!(status.uncommitted.len(), 1);
    assert_eq!(session.computer.git(&["rev-parse", "HEAD"]), night);
}

#[tokio::test]
async fn a_version_that_never_got_its_restart_doesnt_start_after_the_return() {
    let mut session = Session::new().await;
    session.computer.apply(&[add_app("blender")]).await.unwrap();
    session.activate().await;
    let blender = session.commit("Blender").await;
    session
        .computer
        .apply(&[set("night-light.on", json!(true))])
        .await
        .unwrap();
    session.commit("Night light").await;
    let first = session.computer.git(&["rev-parse", "HEAD~2"]);

    *session.helper.needs_restart.lock().unwrap() = true;
    let profile = session.computer.proxy().await;
    let go = async |session: &mut Session, job: zbus::Result<String>| {
        let end = session.listener.end_of(&job.unwrap()).await;
        assert_eq!(end.state, JobState::Done, "{end:?}");
        end.result.unwrap()["needs-restart"].as_bool().unwrap()
    };
    let job = in_time(profile.visit(&first)).await;
    assert!(go(&mut session, job).await);
    assert_eq!(session.helper.calls().last().unwrap(), "switch next-boot");

    // The owner didn't want to restart now.
    let job = in_time(profile.end_visit()).await;
    assert!(!go(&mut session, job).await, "nothing else was running");
    assert_eq!(
        session.helper.calls().last().unwrap(),
        "go to 1 now",
        "the next start is this system again"
    );

    // A visit to a version that runs already does the same.
    let job = in_time(profile.visit(&first)).await;
    assert!(go(&mut session, job).await);
    let job = in_time(profile.visit(&blender)).await;
    assert!(!go(&mut session, job).await);
    assert_eq!(session.helper.calls().last().unwrap(), "go to 1 now");
    let calls = session.helper.calls().len();
    let job = in_time(profile.end_visit()).await;
    assert!(!go(&mut session, job).await);
    assert_eq!(session.helper.calls().len(), calls, "and only once");
}

#[tokio::test]
async fn a_failed_switch_takes_the_profile_back() {
    let mut session = Session::new().await;
    let first = session.computer.git(&["rev-parse", "HEAD"]);
    session.computer.apply(&[add_app("blender")]).await.unwrap();
    session.activate().await;
    session.commit("Blender").await;
    session
        .computer
        .apply(&[set("night-light.on", json!(true))])
        .await
        .unwrap();
    let before = session.computer.doma_toml();
    let profile = session.computer.proxy().await;

    // It can't be built, so nothing begins.
    *session.helper.fails.lock().unwrap() = Some("Not enough disk space.".into());
    let job = in_time(profile.visit(&first)).await.unwrap();
    let end = session.listener.end_of(&job).await;
    assert_eq!(end.error.as_deref(), Some("Not enough disk space."));
    assert_eq!(session.computer.doma_toml(), before);
    *session.helper.fails.lock().unwrap() = None;

    *session.helper.switch_fails.lock().unwrap() = Some("Back on the version before.".into());
    let job = in_time(profile.visit(&first)).await.unwrap();
    let end = session.listener.end_of(&job).await;
    assert_eq!(end.error.as_deref(), Some("Back on the version before."));
    assert_eq!(session.computer.doma_toml(), before);
    let status = session.computer.status().await;
    assert!(status.visiting.is_none() && status.pending.is_empty());
    assert_eq!(status.uncommitted.len(), 1);
}

#[tokio::test]
async fn keeping_a_version_makes_a_new_one_on_top() {
    let mut session = Session::new().await;
    let first = session.computer.git(&["rev-parse", "HEAD"]);
    session
        .computer
        .apply(&[set("night-light.on", json!(true))])
        .await
        .unwrap();
    session.commit("Night light").await;
    let profile = session.computer.proxy().await;
    assert_eq!(error(profile.keep_version().await).0, "Refused");
    let job = in_time(profile.visit(&first)).await.unwrap();
    assert_eq!(session.listener.end_of(&job).await.state, JobState::Done);
    let kept = in_time(profile.keep_version()).await.unwrap();
    assert_eq!(session.computer.git(&["rev-parse", "HEAD"]), kept);
    assert_eq!(
        session.computer.git(&["log", "-1", "--format=%s"]),
        "Back to \"Start\""
    );
    assert!(session.computer.status().await.visiting.is_none());
    session.computer.apply(&[add_app("blender")]).await.unwrap();

    let said: Vec<Difference> =
        serde_json::from_str(&profile.changes_in(&kept).await.unwrap()).unwrap();
    assert_eq!(said[0].text, "Night light off");
    let diff = profile.diff_of(&kept).await.unwrap();
    assert!(
        diff.starts_with("diff --git a/doma.toml") && diff.contains("-on = true"),
        "{diff}"
    );
    let diff = profile.diff_of(&first[..10]).await.unwrap();
    assert!(
        diff.contains("new file") && diff.contains("+schema = 1"),
        "{diff}"
    );
    for bad in ["--output=/tmp/x", "0123456789", "", "HEAD"] {
        assert_eq!(error(profile.diff_of(bad).await).0, "NotFound", "{bad}");
    }
}

#[tokio::test]
async fn another_program_cant_send_the_owner_back_in_time() {
    let mut session = Session::new().await;
    let first = session.computer.git(&["rev-parse", "HEAD"]);
    session
        .computer
        .apply(&[set("night-light.on", json!(true))])
        .await
        .unwrap();
    session.commit("Night light").await;
    *session.prompt.answer.lock().unwrap() = "no";
    let profile = session.computer.proxy().await;
    assert_eq!(error(profile.visit(&first).await).0, "Denied");
    let asked = session.prompt.asked();
    assert_eq!(asked.last().unwrap().wants, "go to the version \"Start\"");
    assert_eq!(asked.last().unwrap().differences[0].text, "Night light off");
    assert_eq!(error(profile.visit("0000000").await).0, "NotFound");
    // The visit survives a restart of the service.
    *session.prompt.answer.lock().unwrap() = "yes";
    let job = in_time(profile.visit(&first)).await.unwrap();
    session.listener.end_of(&job).await;
    session.computer.stop().await;
    session.computer.start().await;
    assert!(session.computer.status().await.visiting.is_some());
}

/// The session manager, as far as it matters for a switch.
struct Desktop {
    build: Mutex<String>,
    replaced: tokio::sync::mpsc::UnboundedSender<String>,
}

#[zbus::interface(name = "os.doma.Session1")]
impl Desktop {
    #[zbus(property)]
    fn build(&self) -> String {
        self.build.lock().unwrap().clone()
    }

    fn replace(&self, build: String) {
        *self.build.lock().unwrap() = build.clone();
        self.replaced.send(build).unwrap();
    }
}

#[tokio::test]
async fn another_build_of_the_desktop_takes_over_and_this_service_makes_room() {
    let mut session = Session::new().await;
    let builds = ["a", "b"].map(|name| {
        let program = session
            .computer
            .outside(&format!("{name}/bin/doma-compositor"));
        let build = program.parent().unwrap().parent().unwrap();
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::create_dir_all(build.join("share/doma")).unwrap();
        std::fs::write(build.join("share/doma/session.toml"), "").unwrap();
        // The programs themselves are somewhere else, and the same in both.
        let compositor = session.computer.outside("compositor");
        std::fs::write(&compositor, "").unwrap();
        std::os::unix::fs::symlink(&compositor, &program).unwrap();
        build.canonicalize().unwrap()
    });
    let (replaced, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let desktop = Desktop {
        build: Mutex::new(builds[0].display().to_string()),
        replaced,
    };
    let bus = session.computer.other().await;
    let server = bus.object_server();
    server.at("/os/doma/Session", desktop).await.unwrap();
    bus.request_name("os.doma.Session").await.unwrap();
    let packages = session.computer.outside("system/sw");
    let has = |build: &std::path::Path| {
        let _ = std::fs::remove_file(&packages);
        std::os::unix::fs::symlink(build, &packages).unwrap();
    };

    // The same desktop: only the system is another one.
    has(&builds[0]);
    session.activate().await;
    session.computer.apply(&[add_app("gimp")]).await.unwrap();
    // Another one. The answer for the window that waits for it comes first.
    has(&builds[1]);
    session.activate().await;
    assert_eq!(
        in_time(heard.recv()).await.unwrap(),
        builds[1].display().to_string()
    );
    assert!(heard.try_recv().is_err(), "once is enough");
    assert!(session.computer.ends().await.success());
}

#[tokio::test]
async fn the_menu_before_the_start_has_the_names_of_history() {
    let mut session = Session::new().await;
    // Activated first and committed later, as most people do it.
    session.computer.apply(&[add_app("blender")]).await.unwrap();
    session.activate().await;
    session.commit("Add Blender\n\nFor the film").await;
    session.names(&[(1, "Add Blender")]).await;

    // The other way around.
    session.computer.apply(&[add_app("gimp")]).await.unwrap();
    session.commit("Add GIMP").await;
    session.activate().await;
    session.names(&[(1, "Add Blender"), (2, "Add GIMP")]).await;

    // No other system, and no other name.
    session
        .computer
        .apply(&[set("night-light.on", json!(true))])
        .await
        .unwrap();
    session.commit("Night light").await;
    session
        .computer
        .apply(&[add_app("inkscape")])
        .await
        .unwrap();
    session.activate().await;
    session.commit("Add Inkscape").await;
    let all = [(1, "Add Blender"), (2, "Add GIMP"), (3, "Add Inkscape")];
    session.names(&all).await;
}

#[tokio::test]
async fn the_system_that_the_installer_has_made_has_a_name_too() {
    let session = Session::new().await;
    // Nobody here has built it.
    session.helper.generations.lock().unwrap().push(Generation {
        number: 1,
        system: "/nix/store/somewhere-nixos-system".into(),
        snapshot: None,
        time: "2026-12-24T14:05:00+01:00".into(),
        current: true,
        booted: true,
    });
    let first = session.versions().await.pop().unwrap().message;
    session
        .computer
        .apply(&[set("night-light.on", json!(true))])
        .await
        .unwrap();
    session.commit("Night light").await;
    session.names(&[(1, first.trim())]).await;
}
