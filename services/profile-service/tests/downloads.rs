//! Apps that came as a file.

mod common;

use common::{Computer, Listener, PROFILE, error};
use doma_bus::types::{Job, JobState};
use doma_downloads::Download;
use std::io::Write;

/// A `.deb` with one app, not packed any further.
fn package(name: &str) -> Vec<u8> {
    let tar = |files: &[(&str, String)]| {
        let mut tar = tar::Builder::new(Vec::new());
        for (path, text) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o755);
            tar.append_data(&mut header, path, text.as_bytes()).unwrap();
        }
        tar.into_inner().unwrap()
    };
    let entry = format!("[Desktop Entry]\nName={name}\nExec=tool %U\n");
    let members = [
        ("debian-binary", b"2.0\n".to_vec()),
        (
            "control.tar",
            tar(&[("control", format!("Package: {name}\nVersion: 1.2\n"))]),
        ),
        (
            "data.tar",
            tar(&[
                ("usr/bin/tool", "#!/bin/sh\n".into()),
                ("usr/share/applications/tool.desktop", entry),
            ]),
        ),
    ];
    let mut out = b"!<arch>\n".to_vec();
    for (name, content) in members {
        writeln!(out, "{name:<16}{:<32}{:<10}`", 0, content.len()).unwrap();
        out.extend(content);
    }
    out
}

struct Session {
    computer: Computer,
    listener: Listener,
}

impl Session {
    async fn new() -> Session {
        let computer = Computer::with(PROFILE).await;
        let listener = computer.listen().await;
        // The stand-in for Nix looks only at what is asked for.
        let maker = computer.outside("store/22222222222222222222222222222222-make-parts.nix");
        std::fs::write(&maker, "parts").unwrap();
        std::os::unix::fs::symlink(maker, computer.outside("system/doma/make-parts.nix")).unwrap();
        Session { computer, listener }
    }

    fn save(&self, name: &str, bytes: &[u8]) -> String {
        self.computer.write(name, bytes);
        self.computer.home(name).to_str().unwrap().to_owned()
    }

    /// How a job ends, which has to be like this.
    async fn ends(&mut self, job: &str, state: JobState) -> Job {
        let job = self.listener.end_of(job).await;
        assert_eq!(job.state, state, "{job:?}");
        job
    }

    async fn there(&self) -> Vec<Download> {
        let list = self.computer.proxy().await.downloads().await.unwrap();
        serde_json::from_str(&list).unwrap()
    }
}

#[tokio::test]
async fn a_file_becomes_an_app_and_the_first_one_brings_what_all_need() {
    let mut session = Session::new().await;
    let proxy = session.computer.proxy().await;
    let file = session.save("Downloads/a.deb", &package("alpha"));
    let job = proxy.add_download(&file).await.unwrap();
    let done = session.ends(&job, JobState::Done).await;
    let there = session.there().await;
    assert_eq!(there.len(), 1);
    assert_eq!((&*there[0].title, &*there[0].version), ("alpha", "1.2"));
    assert_eq!(done.result, Some(serde_json::json!({ "id": there[0].id })));
    let folder = ".local/share/doma/downloads";
    let entry = session
        .computer
        .read(&format!("{folder}/applications/{}.desktop", there[0].id));
    assert!(
        entry.contains(&format!("Exec=doma-room open {} %U\n", there[0].id)),
        "{entry}"
    );
    assert!(
        entry.contains("X-Doma-Exec=\"/usr/bin/tool\" %U\n"),
        "{entry}"
    );
    // The link is a root, so what it leads to stays.
    let system = session.computer.home(&format!("{folder}/.system"));
    assert!(system.join("bin/usual-linux").exists());
    assert_eq!(
        session.computer.asked_nix(),
        ["eval usual-linux", "build usual-linux"]
    );

    // The next one has it already. And whoever only needs that gets it, too.
    let file = session.save("Downloads/b", &package("beta"));
    let job = proxy.add_download(&file).await.unwrap();
    session.ends(&job, JobState::Done).await;
    let job = proxy.get_usual_linux().await.unwrap();
    let done = session.ends(&job, JobState::Done).await;
    let path = done.result.unwrap()["path"].as_str().unwrap().to_owned();
    assert_eq!(system.canonicalize().unwrap().to_str(), Some(&*path));
    assert!(session.computer.asked_nix().is_empty());

    let there = session.there().await;
    proxy.remove_download(&there[0].id).await.unwrap();
    assert_eq!(session.there().await, there[1..]);
}

#[tokio::test]
async fn what_goes_wrong_is_said_and_can_be_tried_again() {
    let mut session = Session::new().await;
    let proxy = session.computer.proxy().await;
    let file = session.save("Downloads/letter.deb", b"Dear all,");
    let job = proxy.add_download(&file).await.unwrap();
    let failed = session.ends(&job, JobState::Failed).await;
    let text = "letter.deb can't be opened, because it isn't an AppImage, a .deb or a .rpm.";
    assert_eq!(failed.error.as_deref(), Some(text));
    assert!(session.computer.asked_nix().is_empty());

    let file = session.save("Downloads/a.deb", &package("alpha"));
    std::fs::write(session.computer.nix("offline"), "").unwrap();
    let job = proxy.add_download(&file).await.unwrap();
    let failed = session.ends(&job, JobState::Failed).await;
    assert_eq!(failed.code.as_deref(), Some("not-reachable"));
    std::fs::remove_file(session.computer.nix("offline")).unwrap();
    let job = proxy.add_download(&file).await.unwrap();
    session.ends(&job, JobState::Done).await;
    assert_eq!(session.there().await.len(), 1);
}

#[tokio::test]
async fn a_program_from_outside_needs_the_owner() {
    let session = Session::new().await;
    let file = session.save("Downloads/a.deb", &package("alpha"));
    let (prompt, _prompt_bus) = common::Prompt::on(&session.computer, "no").await;
    let proxy = session.computer.proxy().await;
    let refused = proxy.add_download(&file).await;
    assert_eq!(error(refused).0, "Denied");
    let refused = proxy.remove_download("download.x.y").await;
    assert_eq!(error(refused).0, "Denied");
    assert_eq!(prompt.asked().len(), 2);
    assert!(session.there().await.is_empty());
}
