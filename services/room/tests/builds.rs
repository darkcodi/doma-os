//! The line to the build server, with a script in place of `doma-build-server`. That one has tests of its own.

mod bubble;

use bubble::{LONG, gate};
use doma_permissions::{App, Everywhere, Verdict};
use doma_room::builds::{Desk, serve};
use std::os::unix::fs::PermissionsExt;
use tokio::io::AsyncReadExt;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;

#[tokio::test(flavor = "multi_thread")]
async fn only_an_app_that_may_start_cargo_builds() {
    let folder = tempfile::tempdir().unwrap();
    let server = folder.path().join("doma-build-server");
    // It says what it was started with, and stays until the app is gone.
    std::fs::write(&server, "#!/bin/sh\necho \"$*\" >&0\nread -r _\n").unwrap();
    std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (gate, mut questions) = gate(Verdict::No, &[("cargo", Verdict::Ask)]);
    let (_answers, now) = watch::channel((App::default(), Everywhere::default()));
    let socket = folder.path().join("build.sock");
    let desk = Desk {
        app: "film".into(),
        name: "Film".into(),
        gate: gate.clone(),
        now,
        server,
    };
    let builds = serve(UnixListener::bind(&socket).unwrap(), desk);

    let mut line = UnixStream::connect(&socket).await.unwrap();
    questions.next().await.answer(Verdict::No);
    let mut said = Vec::new();
    tokio::time::timeout(LONG, line.read_to_end(&mut said))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(said, [2], "and nothing was started");

    let mut line = UnixStream::connect(&socket).await.unwrap();
    questions.next().await.answer(Verdict::Yes);
    let wanted = "for-room --app film --name Film --offline\n";
    let mut said = vec![0; wanted.len()];
    tokio::time::timeout(LONG, line.read_exact(&mut said))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(String::from_utf8(said).unwrap(), wanted);
    // With the room, the build ends.
    drop(builds);
    let mut rest = Vec::new();
    tokio::time::timeout(LONG, line.read_to_end(&mut rest))
        .await
        .unwrap()
        .unwrap();
    assert!(rest.is_empty());
    questions.none();
}

#[cfg(feature = "workflow-proof")]
#[tokio::test]
async fn knowing_the_build_socket_is_no_proof_of_the_callers_group() {
    use doma_launch_proof::Identity;
    use doma_room::builds::serve_managed;
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("build.sock");
    let who = Identity {
        app: "claude".into(),
        group: 7,
    };
    let app = App {
        app: who.app.clone(),
        ..App::default()
    };
    let (answers, now) = watch::channel((app, Everywhere::default()));
    let (gate, _) = gate(Verdict::Yes, &[]);
    let desk = || Desk {
        app: who.app.clone(),
        name: "Claude Desktop".into(),
        gate: gate.clone(),
        now: now.clone(),
        server: folder.path().join("must-not-run"),
    };
    let listen = || UnixListener::bind(&socket).unwrap();
    let server = serve_managed(listen(), desk(), who.clone()).unwrap();
    let mut line = UnixStream::connect(&socket).await.unwrap();
    let mut response = Vec::new();
    tokio::time::timeout(LONG, line.read_to_end(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(response, [2]);
    assert!(gate.looked.lock().unwrap().is_empty());
    drop(server);

    answers.send_modify(|(app, _)| app.everything = true);
    let other = UnixListener::bind(folder.path().join("legacy")).unwrap();
    assert!(serve_managed(other, desk(), who.clone()).is_err());
    answers.send_modify(|(app, _)| {
        app.everything = false;
        app.app = "other".into();
    });
    let other = UnixListener::bind(folder.path().join("other")).unwrap();
    assert!(serve_managed(other, desk(), who.clone()).is_err());
}
