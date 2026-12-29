//! What apps may do, between the two real services on one bus, and in a repository that others write to.

mod common;

use common::{Computer, Listener, PROFILE, Prompt, error, git, in_time};
use doma_bus::types::{Answer, JobState};
use doma_bus::{PERMISSIONS, PermissionsProxy};
use doma_permissions::{App, Change, FileRule, Kept, Kind, Level, May};
use std::path::PathBuf;
use std::process::{Child, Command};

const FILE: &str = "hosts/desktop/permissions.toml";
const CLICK: &str = "DOMA_TEST_CLICK";

/// This program again, as Control Panel: the permission service knows its callers by the program that they run.
#[test]
fn clicks() {
    let Ok(click) = std::env::var(CLICK) else {
        return;
    };
    let (app, change): (String, String) = serde_json::from_str(&click).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let bus = zbus::Connection::session().await.unwrap();
        let changed = PermissionsProxy::new(&bus)
            .await
            .unwrap()
            .change(&app, &change)
            .await;
        changed.unwrap();
    });
    std::process::exit(0);
}

/// A computer with both services, and a clone of its repository in which somebody else works.
struct Two {
    computer: Computer,
    listener: Listener,
    prompt: Prompt,
    permissions: Option<Child>,
    clone: PathBuf,
    _prompt_bus: zbus::Connection,
}

impl Drop for Two {
    fn drop(&mut self) {
        self.permissions_end();
    }
}

impl Two {
    async fn new() -> Two {
        let mut computer = Computer::empty().await;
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
        let text = format!(
            "{PROFILE}\n[git]\nprivate = \"file://{address}\"\n[changes]\nauto-commit = false\n"
        );
        computer.write(".config/doma/doma.toml", text);
        computer.write(
            ".config/doma/hosts/desktop/hardware.toml",
            "platform = \"x86_64-linux\"\n",
        );
        computer.commit_by_hand();
        computer.git(&["remote", "add", "origin", &address]);
        computer.git(&["push", "--quiet", "--set-upstream", "origin", "main"]);
        git(&root, &["clone", "--quiet", "remote.git", "clone"]);
        computer.start().await;
        let (prompt, prompt_bus) = Prompt::on(&computer, "yes").await;
        let mut two = Two {
            listener: computer.listen().await,
            clone: computer.outside("clone"),
            prompt,
            permissions: None,
            _prompt_bus: prompt_bus,
            computer,
        };
        two.permissions_start().await;
        two
    }

    /// `doma-permission-service` or `doma-settings`, in a folder with nothing but Doma's programs.
    fn program(&self, name: &str, from: PathBuf) -> Command {
        let place = self.computer.outside("doma/bin").join(name);
        if !place.exists() {
            std::fs::create_dir_all(place.parent().unwrap()).unwrap();
            // `cp` writes it, because a program that this process has open for writing can't be started.
            assert!(
                Command::new("cp")
                    .arg(&from)
                    .arg(&place)
                    .status()
                    .unwrap()
                    .success(),
                "{from:?}"
            );
        }
        let mut command = Command::new(place);
        command
            .env("DBUS_SESSION_BUS_ADDRESS", self.computer.address())
            .env("HOME", self.computer.home(""))
            .env("XDG_RUNTIME_DIR", self.computer.outside("run"))
            .env("XDG_DATA_DIRS", self.computer.outside("data"))
            .env("DOMA_SCREEN", "test")
            .env_remove("DOMA_STATE")
            .env_remove("XDG_DATA_HOME");
        command
    }

    async fn permissions_start(&mut self) {
        let built = PathBuf::from(env!("CARGO_BIN_EXE_doma-profile-service"));
        let built = built
            .with_file_name("examples")
            .join("doma-permission-service");
        assert!(
            built.exists(),
            "{built:?} is missing. Run cargo test for the whole package."
        );
        let mut service = self.program("doma-permission-service", built);
        self.permissions = Some(service.args(["--linger", "300"]).spawn().unwrap());
        let dbus = zbus::fdo::DBusProxy::new(&self.computer.connection)
            .await
            .unwrap();
        while !dbus
            .name_has_owner(PERMISSIONS.bus.try_into().unwrap())
            .await
            .unwrap()
        {
            tokio::task::yield_now().await;
        }
    }

    /// Without any chance to say something.
    fn permissions_end(&mut self) {
        if let Some(mut service) = self.permissions.take() {
            let _ = service.kill();
            let _ = service.wait();
        }
    }

    /// The owner clicks something in Control Panel.
    fn click(&self, app: &str, changes: &[Change]) -> Child {
        let click = (app, serde_json::to_string(changes).unwrap());
        let mut settings = self.program("doma-settings", std::env::current_exe().unwrap());
        settings
            .args(["clicks", "--exact"])
            .env(CLICK, serde_json::to_string(&click).unwrap())
            .stdout(std::process::Stdio::null());
        settings.spawn().unwrap()
    }

    fn clicks(&self, app: &str, changes: &[Change]) {
        assert!(self.click(app, changes).wait().unwrap().success());
    }

    /// What counts for an app, as the permission service says it.
    async fn counts(&self, app: &str) -> doma_permissions::Lines {
        let service = PermissionsProxy::new(&self.computer.connection)
            .await
            .unwrap();
        let app: App = serde_json::from_str(&service.app(app).await.unwrap()).unwrap();
        app.kept()
    }

    async fn until_counts(&self, app: &str, line: &str, value: Option<&str>) {
        let rule = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal);
        let rule = rule.interface(PERMISSIONS.interface).build().unwrap();
        let mut news = zbus::MessageStream::for_match_rule(rule, &self.computer.connection, None)
            .await
            .unwrap();
        while self.counts(app).await.get(line).map(String::as_str) != value {
            in_time(futures_util::StreamExt::next(&mut news))
                .await
                .unwrap()
                .unwrap();
        }
    }

    fn profile(&self) -> String {
        std::fs::read_to_string(self.computer.home(".config/doma").join(FILE)).unwrap_or_default()
    }

    async fn until_profile(&mut self, what: &str) {
        while !self.profile().contains(what) {
            self.listener.next().await;
        }
    }

    /// Somebody else pushes this.
    fn there(&self, change: impl Fn(String) -> String) {
        git(&self.clone, &["pull", "--quiet"]);
        let place = self.clone.join(FILE);
        let text = std::fs::read_to_string(&place).unwrap_or_default();
        std::fs::write(&place, change(text)).unwrap();
        git(&self.clone, &["add", "--all"]);
        git(
            &self.clone,
            &[
                "commit",
                "--quiet",
                "--message",
                "Elsewhere\n\nDoma-Computer: thinkpad",
            ],
        );
        git(&self.clone, &["push", "--quiet"]);
    }

    async fn job(&mut self, job: zbus::Result<String>) -> JobState {
        self.listener.end_of(&job.unwrap()).await.state
    }

    async fn commit_and_push(&mut self) -> String {
        let profile = self.computer.proxy().await;
        let version = in_time(profile.commit("", &[])).await.unwrap();
        let job = in_time(profile.push()).await;
        assert_eq!(self.job(job).await, JobState::Done);
        version
    }

    async fn look(&mut self) {
        let job = in_time(self.computer.proxy().await.look()).await;
        assert_eq!(self.job(job).await, JobState::Done);
    }
}

fn secret(may: May) -> Change {
    let file = FileRule {
        path: "~/Secret".into(),
        may,
        is_folder: true,
        last_used: None,
        until_closed: false,
    };
    Change::File { file }
}

fn internet(level: Level) -> Change {
    Change::Level {
        kind: Kind::Internet,
        level,
    }
}

const SECRET: &str = "folder ~/Secret";

#[tokio::test]
async fn an_answer_goes_through_both_services_and_back() {
    let mut two = Two::new().await;
    two.computer.status().await;
    let profile = two.computer.proxy().await;

    // Two clicks at the same moment.
    let clicks = [
        two.click("blender", &[secret(May::No)]),
        two.click("gimp", &[internet(Level::Yes)]),
    ];
    for mut click in clicks {
        assert!(click.wait().unwrap().success());
    }
    assert_eq!(
        two.counts("blender").await[SECRET],
        "no",
        "it counts at once"
    );
    two.until_profile("app.blender.folder.\"~/Secret\" = \"no\"")
        .await;
    two.until_profile("app.gimp.internet = \"yes\"").await;
    let first = two.commit_and_push().await;

    // From another clone. A program from outside Doma only gets it here if the owner agrees.
    two.there(|text| text.replace("\"no\"", "\"read\"") + "app.krita.camera = \"no\"\n");
    two.look().await;
    *two.prompt.answer.lock().unwrap() = "no";
    let got = in_time(profile.get_changes("")).await;
    assert_eq!(error(got).0, "Denied");
    let asked = two.prompt.asked().pop().unwrap();
    assert_eq!(asked.wants, "let apps do more than now");
    assert_eq!(
        asked.differences[0].text,
        "What Blender may do: ~/Secret Read"
    );
    assert_eq!(two.counts("blender").await[SECRET], "no");
    *two.prompt.answer.lock().unwrap() = "yes";
    let got = in_time(profile.get_changes("")).await;
    assert_eq!(two.job(got).await, JobState::Done);
    two.until_counts("blender", SECRET, Some("read")).await;
    two.until_counts("krita", "camera", Some("no")).await;

    // Taken away again, and discarded.
    two.clicks("blender", &[secret(May::No)]);
    two.until_profile("\"~/Secret\" = \"no\"").await;
    in_time(profile.undo("permissions.blender")).await.unwrap();
    two.until_counts("blender", SECRET, Some("read")).await;
    assert!(two.computer.status().await.uncommitted.is_empty());

    // Taken away while nobody writes the profile, then committed. Going back in History leaves it.
    two.computer.stop().await;
    two.clicks("blender", &[secret(May::No)]);
    two.computer.start().await;
    two.until_profile("\"~/Secret\" = \"no\"").await;
    let profile = two.computer.proxy().await;
    in_time(profile.commit("", &[])).await.unwrap();
    for goes in [true, false] {
        let job = match goes {
            true => profile.visit(&first).await,
            false => profile.end_visit().await,
        };
        assert_eq!(two.job(job).await, JobState::Done);
        two.computer.status().await;
        assert_eq!(two.counts("blender").await[SECRET], "no");
        assert!(two.profile().contains("\"~/Secret\" = \"no\""));
    }

    // A no from elsewhere, while the permission service is gone.
    two.permissions_end();
    let job = in_time(profile.push()).await;
    assert_eq!(two.job(job).await, JobState::Done);
    two.there(|text| text.replace("app.gimp.internet = \"yes\"", "app.gimp.internet = \"no\""));
    two.look().await;
    let got = in_time(two.computer.proxy().await.get_changes("")).await;
    assert_eq!(two.job(got).await, JobState::Done);
    two.permissions_start().await;
    assert_eq!(two.counts("gimp").await["internet"], "no");
    // Nothing is left to do, and nothing is uncommitted.
    assert!(two.computer.status().await.uncommitted.is_empty());
    assert!(
        !two.computer
            .home(".local/state/doma/permissions/.arriving.json")
            .exists()
    );
}

#[tokio::test]
async fn both_sides_have_changed_the_same_answer() {
    let mut two = Two::new().await;
    two.computer.status().await;
    two.clicks("blender", &[secret(May::Read)]);
    two.until_profile("\"read\"").await;
    two.commit_and_push().await;
    two.there(|text| text.replace("\"read\"", "\"read-and-change\""));
    two.look().await;
    two.clicks("blender", &[secret(May::No)]);
    two.until_profile("\"no\"").await;
    let profile = two.computer.proxy().await;
    let incoming = in_time(profile.incoming()).await.unwrap();
    let incoming: doma_bus::types::Incoming = serde_json::from_str(&incoming).unwrap();
    let answers = |keep: &str| {
        let answer = Answer {
            question: incoming.questions[0].id.clone(),
            keep: keep.into(),
        };
        serde_json::to_string(&[answer]).unwrap()
    };
    let got = in_time(profile.get_changes(&answers("here"))).await;
    assert_eq!(two.job(got).await, JobState::Done);
    two.computer.status().await;
    assert_eq!(two.counts("blender").await[SECRET], "no");
}

/// Without a click, Doma gets what takes rights away, and nothing that gives an app more.
#[tokio::test]
async fn more_rights_never_come_without_a_click() {
    let mut two = Two::new().await;
    two.computer.status().await;
    two.clicks("blender", &[secret(May::No), internet(Level::Yes)]);
    two.until_profile("\"no\"").await;
    two.computer.write(
        ".config/doma/hosts/desktop/doma.toml",
        "[changes]\nautomatic = true\n",
    );
    two.commit_and_push().await;
    let login = two.computer.other().await;
    login.request_name("org.freedesktop.login1").await.unwrap();
    // Only a service that starts now hears about it.
    two.computer.stop().await;
    two.computer.start().await;
    two.computer.status().await;
    let wakes_up = || async {
        let (path, interface) = ("/org/freedesktop/login1", "org.freedesktop.login1.Manager");
        login
            .emit_signal(None::<&str>, path, interface, "PrepareForSleep", &false)
            .await
            .unwrap();
    };
    let gets = async |two: &mut Two| loop {
        if let common::Signal::Job(job) = two.listener.next().await
            && job.kind == "get-changes"
            && job.state != JobState::Running
        {
            break job.state;
        }
    };
    two.there(|text| text.replace("internet = \"yes\"", "internet = \"no\""));
    wakes_up().await;
    assert_eq!(gets(&mut two).await, JobState::Done);
    two.until_counts("blender", "internet", Some("no")).await;

    two.there(|text| {
        text.replace("\"~/Secret\" = \"no\"", "\"~/Secret\" = \"read\"")
            + "app.krita.everything = \"yes\"\n"
    });
    wakes_up().await;
    gets(&mut two).await;
    let status = two.computer.status().await;
    assert_eq!(status.incoming.len(), 1, "it waits in Your changes");
    assert_eq!(two.counts("blender").await[SECRET], "no");
    assert!(two.counts("krita").await.is_empty());
}
