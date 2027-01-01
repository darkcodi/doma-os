//! Apps from Flathub: those that the profile names are there, and no others.

mod common;

use common::{Activation, Computer, Listener, PROFILE, Prompt, error, in_time};
use doma_bus::types::{Job, JobState, PendingState, Status, Update, Updates};
use doma_profile::{Change, Computers};
use serde_json::json;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

const PAINT: &str = "org.example.Paint";
const KEY: &str = "software.flathub.org.example.Paint";
const FOLDER: &str = ".local/share/doma/flathub";
const LOCK: &str = ".config/doma/flake.lock";

fn commit(digit: char) -> String {
    digit.to_string().repeat(64)
}

struct Session {
    computer: Computer,
    listener: Listener,
}

impl Session {
    async fn new() -> Session {
        let computer = Computer::with(PROFILE).await;
        let listener = computer.listen().await;
        let session = Session { computer, listener };
        fs::create_dir_all(session.flatpak("latest")).unwrap();
        fs::create_dir_all(session.flatpak("bin")).unwrap();
        let ours = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/common/bin/flatpak");
        symlink(ours, session.flatpak("bin/flatpak")).unwrap();
        // The stand-in for Nix only makes folders with texts in them.
        fs::create_dir_all(session.computer.home(FOLDER)).unwrap();
        symlink(
            session.flatpak(""),
            session.computer.home(FOLDER).join(".flatpak"),
        )
        .unwrap();
        fs::write(session.flatpak("latest").join(PAINT), commit('a')).unwrap();
        session
    }

    /// Something that the stand-in for Flatpak looks at.
    fn flatpak(&self, name: &str) -> PathBuf {
        self.computer.outside("flatpak").join(name)
    }

    fn asked(&self) -> Vec<String> {
        let text = fs::read_to_string(self.flatpak("calls")).unwrap_or_default();
        let _ = fs::remove_file(self.flatpak("calls"));
        text.lines().map(String::from).collect()
    }

    async fn set(&self, value: Option<String>) {
        let (key, computers) = (KEY.to_owned(), Computers::All);
        let change = match value {
            Some(commit) => Change::Set {
                key,
                value: json!(commit),
                computers,
            },
            None => Change::Unset { key, computers },
        };
        self.computer.apply(&[change]).await.unwrap();
    }

    /// The version that is there, once nothing is left to do.
    async fn settled(&self) -> Option<String> {
        self.computer
            .status_until(|status| status.pending.is_empty())
            .await;
        let active = self
            .computer
            .home(FOLDER)
            .join("app")
            .join(PAINT)
            .join("current/active");
        Some(fs::read_link(active).ok()?.to_str()?.to_owned())
    }

    async fn failed(&self) -> Status {
        let has_failed = |status: &Status| {
            status
                .pending
                .iter()
                .any(|p| p.state == PendingState::Failed)
        };
        self.computer.status_until(has_failed).await
    }

    async fn ends(&mut self, job: &str) -> Job {
        self.listener.end_of(job).await
    }
}

#[tokio::test]
async fn an_app_comes_with_its_version_and_goes_again() {
    let mut session = Session::new().await;
    let proxy = session.computer.proxy().await;
    let job = proxy.install_from_flathub(PAINT).await.unwrap();
    let done = session.ends(&job).await;
    assert_eq!(
        (done.state, done.about.as_deref()),
        (JobState::Done, Some(PAINT)),
        "{done:?}"
    );
    // The profile says which version it is, so another computer gets the same one.
    let text = session.computer.doma_toml();
    assert!(
        text.contains(&format!("\"{PAINT}\" = \"{}\"", commit('a'))),
        "{text}"
    );
    assert_eq!(session.settled().await, Some(commit('a')));
    assert_eq!(
        session.asked(),
        [
            "remote-add --if-not-exists KEY flathub https://dl.flathub.org/repo/",
            "remote-info --show-commit flathub org.example.Paint",
            "install flathub org.example.Paint",
        ]
    );
    let entry = format!("{FOLDER}/applications/flathub.{PAINT}.desktop");
    let text = session.computer.read(&entry);
    assert!(
        text.contains("\nName=The Painter\n") && text.contains("\nCategories=Graphics;\n"),
        "{text}"
    );
    assert!(
        text.contains("\nMimeType=x-scheme-handler/paint;\n"),
        "{text}"
    );
    assert!(
        text.contains(&format!("\"--command=paint\" \"{PAINT}\" %U\n")),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "current/active/export/share/icons/hicolor/64x64/apps/{PAINT}.png\n"
        )),
        "{text}"
    );

    assert!(
        text.contains(&format!("\nStartupWMClass={PAINT}\n")),
        "{text}"
    );

    // Another computer has gone to an older version.
    session.set(Some(commit('b'))).await;
    assert_eq!(session.settled().await, Some(commit('b')));
    assert_eq!(
        session.asked(),
        [format!("update --commit={} {PAINT}", commit('b'))]
    );

    session.set(None).await;
    assert_eq!(session.settled().await, None);
    assert!(!session.computer.home(&entry).exists());
    assert_eq!(
        session.asked(),
        [&format!("uninstall {PAINT}"), "uninstall --unused"]
    );
}

#[tokio::test]
async fn what_goes_wrong_is_said_and_can_be_tried_again_or_undone() {
    let session = Session::new().await;
    let proxy = session.computer.proxy().await;
    fs::write(session.flatpak("offline"), "").unwrap();
    session.set(Some(commit('a'))).await;
    let status = session.failed().await;
    let [one] = &status.pending[..] else {
        panic!("{status:?}")
    };
    assert_eq!(one.difference.key, KEY);
    assert_eq!(one.difference.text, "Paint installed from Flathub");
    assert_eq!(one.error.as_deref(), Some("Flathub can't be reached."));
    assert!(one.log.as_ref().unwrap().contains("resolve hostname"));
    assert_eq!(one.app_of_the_set(), Some(PAINT));
    // **Retry**
    fs::remove_file(session.flatpak("offline")).unwrap();
    proxy.build().await.unwrap();
    assert_eq!(session.settled().await, Some(commit('a')));

    // **Undo** goes back to what was there at the last commit, also if Flathub can't be reached.
    fs::write(session.flatpak("offline"), "").unwrap();
    session.set(Some(commit('c'))).await;
    session.failed().await;
    proxy.undo(KEY).await.unwrap();
    assert_eq!(session.settled().await, None);

    let mut session = session;
    fs::remove_file(session.flatpak("offline")).unwrap();
    let job = proxy
        .install_from_flathub("org.example.None")
        .await
        .unwrap();
    let failed = session.ends(&job).await;
    assert_eq!(
        (failed.state, failed.code.as_deref()),
        (JobState::Failed, Some("not-found"))
    );
    let refused = proxy.install_from_flathub("--user/x.y").await;
    assert_eq!(error(refused).0, "NotFound");
}

/// The owner changes their mind while it is on its way.
#[tokio::test]
async fn a_download_that_nobody_wants_any_more_ends() {
    let session = Session::new().await;
    let hold = session.flatpak("hold");
    let made = std::process::Command::new("mkfifo").arg(&hold).status();
    assert!(made.unwrap().success());
    session.set(Some(commit('a'))).await;
    in_time(async {
        // Opening it for writing works once the stand-in reads.
        let hold = hold.clone();
        tokio::task::spawn_blocking(move || fs::OpenOptions::new().write(true).open(hold)).await
    })
    .await
    .unwrap()
    .unwrap();
    session.set(None).await;
    assert_eq!(session.settled().await, None);
}

#[tokio::test]
async fn the_list_of_apps_becomes_a_catalog() {
    let mut session = Session::new().await;
    fs::write(
        session.flatpak("appstream.xml"),
        "<components><component type=\"desktop-application\"><id>org.example.Paint</id><name>Paint</name>\
         <bundle type=\"flatpak\">app/org.example.Paint/x86_64/stable</bundle></component></components>",
    )
    .unwrap();
    let job = session.computer.proxy().await.read_flathub().await.unwrap();
    let done = session.ends(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    let catalog = session.computer.home(".cache/doma/flathub/catalog.bin");
    let catalog = doma_updates::Catalog::open(&catalog).unwrap();
    assert_eq!(catalog.find(PAINT).unwrap().title, "Paint");
}

// Newer versions.

const DRAW: &str = "org.example.Draw";

impl Session {
    /// One with these two apps at the version `a`, and a Doma that has nothing newer.
    async fn with_two_apps() -> Session {
        let session = Session::new().await;
        fs::write(session.flatpak("latest").join(DRAW), commit('a')).unwrap();
        fs::create_dir_all(session.flatpak("refuses")).unwrap();
        fs::create_dir_all(session.flatpak("date")).unwrap();
        fs::write(session.flatpak("date").join(commit('a')), "2026-03-18").unwrap();
        let path = std::env::var_os("PATH").unwrap();
        let git = std::env::split_paths(&path).map(|folder| folder.join("git"));
        let git = git.into_iter().find(|git| git.is_file()).unwrap();
        let script = session.computer.outside("bin/git");
        fs::create_dir_all(script.parent().unwrap()).unwrap();
        let text = format!(
            "#!/bin/sh\ncase \" $* \" in *' ls-remote '*) printf '{}\\trefs/tags/v1.0\\n'; exit;; esac\nexec '{}' \"$@\"\n",
            "1".repeat(40),
            git.display()
        );
        fs::write(&script, text).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        session.computer.write(LOCK, common::lock('1'));
        for app in [PAINT, DRAW] {
            let change = Change::Set {
                key: format!("software.flathub.{app}"),
                value: json!(commit('a')),
                computers: Computers::All,
            };
            session.computer.apply(&[change]).await.unwrap();
        }
        session.are(['a', 'a']).await;
        session.asked();
        session
    }

    /// Waits until Paint and Draw are there in these versions, and nothing is left to do.
    async fn are(&self, versions: [char; 2]) {
        self.settled().await;
        let there = [PAINT, DRAW].map(|app| {
            let active = self.computer.home(FOLDER).join("app").join(app);
            let active = fs::read_link(active.join("current/active")).unwrap();
            active.to_str().unwrap().to_owned()
        });
        assert_eq!(there, versions.map(commit));
        let text = self.computer.doma_toml();
        for (app, version) in [PAINT, DRAW].into_iter().zip(versions) {
            let line = format!("\"{app}\" = \"{}\"", commit(version));
            assert!(text.contains(&line), "{line}\n{text}");
        }
    }

    fn flathub_has(&self, app: &str, version: char) {
        fs::write(self.flatpak("latest").join(app), commit(version)).unwrap();
    }

    /// Looks for updates, and returns the lines and the sentences.
    async fn look(&mut self) -> (Vec<Update>, Vec<String>) {
        let job = self.computer.proxy().await.look_for_updates().await;
        let done = self.ends(&job.unwrap()).await;
        assert_eq!(done.state, JobState::Done, "{done:?}");
        let updates = self.shown().await;
        assert!(updates.checked.is_some());
        assert_eq!(done.result, Some(json!({"updates": updates.list.len()})));
        (updates.list, updates.notes)
    }

    async fn shown(&self) -> Updates {
        let updates = in_time(self.computer.proxy().await.updates()).await;
        serde_json::from_str(&updates.unwrap()).unwrap()
    }

    async fn update(&mut self) -> Job {
        let job = self.computer.proxy().await.update().await.unwrap();
        self.ends(&job).await
    }
}

#[tokio::test]
async fn newer_versions_are_found_and_installed_together() {
    let mut session = Session::with_two_apps().await;
    assert_eq!(session.look().await, (vec![], vec![]));
    // One question for all of them.
    let list = "remote-ls --app --columns=application:f,commit:f flathub";
    assert_eq!(session.asked(), [list]);

    session.flathub_has(PAINT, 'b');
    let (list, notes) = session.look().await;
    let [paint] = &list[..] else {
        panic!("{list:?}")
    };
    assert_eq!(
        [&*paint.name, &paint.title, &paint.from, &paint.to],
        [
            "flathub.org.example.Paint",
            "Paint",
            "18 March",
            "17 September"
        ]
    );
    assert_eq!(paint.text.as_deref(), Some("New version from Flathub."));
    assert!(notes.is_empty(), "{notes:?}");
    // Nothing has changed by looking.
    session.are(['a', 'a']).await;
    session.asked();

    session.flathub_has(DRAW, 'c');
    session.look().await;
    session.asked();
    let done = session.update().await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(done.result, Some(json!({"files": ["doma.toml"]})));
    session.are(['b', 'c']).await;
    let asked = session.asked();
    let of = |what: &str, app: &str, version| {
        format!("update {what} --commit={} {app}", commit(version))
    };
    // Both are here before anything changes.
    assert_eq!(
        asked[..2],
        [of("--no-deploy", DRAW, 'c'), of("--no-deploy", PAINT, 'b')]
    );
    let mut rest = asked[2..].to_vec();
    rest.sort();
    assert_eq!(
        rest,
        [of("--no-pull", PAINT, 'b'), of("--no-pull", DRAW, 'c')]
    );
    assert!(session.shown().await.list.is_empty());
    let refused = session.update().await;
    assert_eq!(refused.code.as_deref(), Some("refused"), "{refused:?}");
}

#[tokio::test]
async fn an_app_that_cant_be_had_stays_and_the_others_go_on() {
    let mut session = Session::with_two_apps().await;
    session.flathub_has(PAINT, 'b');
    session.flathub_has(DRAW, 'b');
    assert_eq!(session.look().await.0.len(), 2);
    fs::write(session.flatpak("refuses").join(PAINT), "").unwrap();
    let done = session.update().await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    session.are(['a', 'b']).await;
    let shown = session.shown().await;
    assert_eq!(shown.list.len(), 1);
    assert_eq!(
        shown.notes,
        ["Paint stays at its old version, because Flathub doesn't have the new one any more."]
    );
    // With nothing else to do, it is what went wrong.
    let failed = session.update().await;
    assert_eq!(failed.code.as_deref(), Some("not-found"), "{failed:?}");
    fs::write(session.flatpak("offline"), "").unwrap();
    let failed = session.update().await;
    assert_eq!(failed.code.as_deref(), Some("not-reachable"), "{failed:?}");
    session.are(['a', 'b']).await;
}

#[tokio::test]
async fn a_flathub_that_doesnt_answer_holds_nothing_up() {
    let mut session = Session::with_two_apps().await;
    session.flathub_has(PAINT, 'b');
    assert_eq!(session.look().await.0.len(), 1);
    let silent = ["Flathub didn't answer, so there may be newer versions of its apps."];
    fs::write(session.flatpak("offline"), "").unwrap();
    let (list, notes) = session.look().await;
    // What was found before is still true.
    assert_eq!((list.len(), &notes[..]), (1, &silent.map(String::from)[..]));
    fs::remove_file(session.flatpak("offline")).unwrap();

    // Strangers write these answers.
    let a = &commit('a')[..12];
    for nonsense in ["", "<html>502</html>\n", "--user.x\taaaaaaaaaaaa\n"] {
        fs::write(session.flatpak("list"), nonsense).unwrap();
        assert_eq!(session.look().await.1, silent, "{nonsense}");
    }
    // It has taken Paint away.
    fs::write(session.flatpak("list"), format!("{DRAW}\t{a}\n")).unwrap();
    let gone = "Flathub doesn't have Paint any more, so it gets no new versions.";
    assert_eq!(session.look().await, (vec![], vec![gone.into()]));
    fs::remove_file(session.flatpak("list")).unwrap();

    // A server that is behind. Nobody goes back to a version with known holes by updating.
    session.flathub_has(PAINT, 'd');
    fs::write(session.flatpak("date").join(commit('d')), "2025-01-01").unwrap();
    assert_eq!(session.look().await, (vec![], vec![]));
    session.are(['a', 'a']).await;
}

#[tokio::test]
async fn without_an_app_from_there_nobody_asks_flathub() {
    let mut session = Session::with_two_apps().await;
    for app in [PAINT, DRAW] {
        let change = Change::Unset {
            key: format!("software.flathub.{app}"),
            computers: Computers::All,
        };
        session.computer.apply(&[change]).await.unwrap();
    }
    assert_eq!(session.settled().await, None);
    // The last one ends with this.
    in_time(
        session
            .computer
            .status_until(|status| status.pending.is_empty()),
    )
    .await;
    session.look().await;
    let asked = session.asked();
    assert!(
        !asked.iter().any(|call| call.starts_with("remote-")),
        "{asked:?}"
    );
}

/// The other updates come in the same change of the profile, and going back brings the version from before.
#[tokio::test]
async fn it_comes_with_the_new_doma_and_history_leads_back() {
    let mut session = Session::with_two_apps().await;
    let old = session.computer.read(LOCK);
    session.computer.git(&["add", "--all"]);
    session
        .computer
        .git(&["commit", "--quiet", "--message", "Two apps"]);
    let first = session
        .computer
        .git(&["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    session.flathub_has(PAINT, 'b');
    session.look().await;
    let found = json!({
        "checked": "2026-12-24T14:05:00Z", "base": common::sha256(old.as_bytes()), "base-build": "1.0", "build": "1.1",
        "lock": common::lock('2'), "tested": true,
        "list": [{"name": "firefox", "title": "Firefox", "from": "146.0", "to": "146.0.1", "tested": true}],
    });
    session
        .computer
        .write(".local/state/doma/updates.json", found.to_string());
    let shown = session.shown().await;
    let names: Vec<&str> = shown.list.iter().map(|update| &*update.name).collect();
    assert_eq!(names, ["firefox", "flathub.org.example.Paint"]);

    let done = session.update().await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(
        done.result,
        Some(json!({"files": ["flake.lock", "doma.toml"]}))
    );
    assert_eq!(session.computer.read(LOCK), common::lock('2'));
    let text = session.computer.doma_toml();
    assert!(
        text.contains("build = \"1.1\"") && text.contains(&commit('b')),
        "{text}"
    );

    // Another computer gets the profile, or somebody writes the older one here: the profile alone says which version it is.
    session.computer.git(&["add", "--all"]);
    session
        .computer
        .git(&["commit", "--quiet", "--message", "System update"]);
    session
        .computer
        .git(&["checkout", "--quiet", &first, "--", "."]);
    let is_old = |status: &Status| !status.pending.iter().any(|one| one.difference.key == KEY);
    let active = session
        .computer
        .home(FOLDER)
        .join("app")
        .join(PAINT)
        .join("current/active");
    in_time(async {
        while fs::read_link(&active).unwrap().to_str() != Some(&commit('a')) {
            session.listener.next().await;
        }
    })
    .await;
    session.computer.status_until(is_old).await;
    assert!(session.computer.doma_toml().contains(&commit('a')));
}

/// A browser mustn't stay at a version with holes because something else in the system is broken.
#[tokio::test]
async fn a_system_that_doesnt_work_holds_no_app_up() {
    let mut session = Session::with_two_apps().await;
    session.flathub_has(PAINT, 'b');
    session.look().await;
    let old = session.computer.read(LOCK);
    let found = json!({
        "checked": "2026-12-24T14:05:00Z", "base": common::sha256(old.as_bytes()), "base-build": "1.0", "build": "1.1",
        "lock": common::lock('2'), "tested": false,
        "list": [{"name": "firefox", "title": "Firefox", "from": "146.0", "to": "146.0.1"}],
    });
    session
        .computer
        .write(".local/state/doma/updates.json", found.to_string());
    let nix = session.computer.outside("bin/nix");
    fs::write(&nix, "#!/bin/sh\necho 'error: out of order' >&2; exit 1\n").unwrap();
    fs::set_permissions(&nix, fs::Permissions::from_mode(0o755)).unwrap();
    let failed = session.update().await;
    assert_eq!(failed.code.as_deref(), Some("not-together"), "{failed:?}");
    assert_eq!(session.computer.read(LOCK), old);
    session.are(['b', 'a']).await;
    let shown = session.shown().await;
    assert_eq!((shown.list.len(), shown.trouble.is_some()), (1, true));
}

#[tokio::test]
async fn a_visit_in_history_brings_the_version_from_then_and_the_return_the_new_one() {
    let mut session = Session::with_two_apps().await;
    let _helper = Activation::default().on(&session.computer).await;
    let _prompt = Prompt::on(&session.computer, "yes").await;
    let commit_all = |message: &str| {
        session.computer.git(&["add", "--all"]);
        session
            .computer
            .git(&["commit", "--quiet", "--message", message]);
        session
            .computer
            .git(&["rev-parse", "HEAD"])
            .trim()
            .to_owned()
    };
    let first = commit_all("Two apps");
    session.flathub_has(PAINT, 'b');
    session.look().await;
    assert_eq!(session.update().await.state, JobState::Done);
    session.are(['b', 'a']).await;
    session.computer.git(&["add", "--all"]);
    session
        .computer
        .git(&["commit", "--quiet", "--message", "A newer Paint"]);

    let profile = session.computer.proxy().await;
    let job = in_time(profile.visit(&first)).await.unwrap();
    let done = session.ends(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    session.are(['a', 'a']).await;
    let job = in_time(profile.end_visit()).await.unwrap();
    let done = session.ends(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    session.are(['b', 'a']).await;
}
