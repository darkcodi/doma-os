//! Apps from Flathub: those that the profile names are there, and no others.

mod common;

use common::{Computer, Listener, PROFILE, error, in_time};
use doma_bus::types::{Job, JobState, PendingState, Status};
use doma_profile::{Change, Computers};
use serde_json::json;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

const PAINT: &str = "org.example.Paint";
const KEY: &str = "software.flathub.org.example.Paint";
const FOLDER: &str = ".local/share/doma/flathub";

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
