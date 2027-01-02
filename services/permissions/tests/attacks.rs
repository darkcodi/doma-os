//! Apps that slip something into a question, that ask until somebody gives in, or that borrow a name.

// Every test program uses another part of it.
#[allow(dead_code)]
mod common;

use common::*;
use doma_permissions::{Answer, Change, Kind, Level, Request, Start, Verdict};

/// Not a test: what the made-up programs do.
#[test]
fn acts() {
    act();
}

fn read(path: &str) -> Request {
    Request::File {
        path: path.into(),
        is_folder: false,
        change: false,
    }
}

fn link(target: &str) -> Request {
    Request::Open {
        with: "firefox".into(),
        name: "Firefox".into(),
        target: target.into(),
    }
}

fn command(command: &str) -> Request {
    Request::Program {
        program: "bash".into(),
        from: doma_permissions::From::YourApps,
        command: command.into(),
    }
}

/// **Open**, or **Don't open**, without **Don't ask again**.
fn once(allow: bool) -> Answer {
    Answer {
        allow,
        once: true,
        ..Answer::default()
    }
}

#[tokio::test]
async fn a_saved_run_needs_the_same_room_and_process_after_a_restart() {
    use serde_json::{Value, json};
    use std::fs;

    let mut computer = Computer::started().await;
    computer.knows("krita").await;
    let room = computer.room().await;
    let wrong_pid = room.run("krita").await.run;
    let stranger = room.run("krita").await.run;
    computer.kill();

    let path = computer.path("run/doma/permission-runs.json");
    let mut saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let runs = &mut saved["runs"];
    assert_eq!(runs[&wrong_pid]["pid"], room.pid);
    runs[&wrong_pid]["pid"] = json!(std::process::id());
    runs[&stranger]["sender"] = json!(computer.connection.unique_name().unwrap().as_str());
    runs[&stranger]["pid"] = json!(std::process::id());
    fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    computer.start(&[]).await;
    assert_eq!(
        room.call("Used", &[&wrong_pid, "[]"]).await.unwrap_err(),
        "os.doma.Error.Denied"
    );
    let reply = computer.proxy().await.used(&stranger, "[]").await;
    assert!(
        matches!(reply, Err(zbus::Error::MethodError(name, ..)) if name == "os.doma.Error.Denied")
    );
}

#[tokio::test]
async fn a_yes_counts_only_for_the_link_that_was_shown() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    computer.knows("telegram").await;
    let room = computer.room().await;
    let run = room.run("telegram").await.run;
    for (harmless, hidden) in [
        (
            link("https://doma.example/"),
            link("https://evil.example/?all=your-letters"),
        ),
        (command("bash --version"), command("bash -c 'rm -r ~'")),
    ] {
        let shown = room.wants(&run, &harmless);
        let (question, click) = owner.question().await;
        assert_eq!(question.request, harmless);
        // While the owner reads, the app wants something else from the same program.
        let slipped_in = room.wants(&run, &hidden);
        room.call("Apps", &[]).await.unwrap();
        click.send(once(true)).unwrap();
        assert_eq!(verdict(shown).await, Verdict::Yes);
        let (question, click) = owner.question().await;
        assert_eq!(question.request, hidden, "it is a question of its own");
        click.send(once(false)).unwrap();
        assert_eq!(verdict(slipped_in).await, Verdict::No);
    }
}

#[tokio::test]
async fn remembering_open_with_firefox_never_answers_a_command() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    computer.knows("telegram").await;
    let room = computer.room().await;
    let run = room.run("telegram").await.run;
    let open = link("https://doma.example/");
    let asked = room.wants(&run, &open);
    let (question, click) = owner.question().await;
    assert_eq!(question.request, open);
    click
        .send(Answer {
            allow: true,
            ..Answer::default()
        })
        .unwrap();
    assert_eq!(verdict(asked).await, Verdict::Yes);
    let start = Request::Program {
        program: "firefox".into(),
        from: doma_permissions::From::YourApps,
        command: "firefox --profile test".into(),
    };
    let asked = room.wants(&run, &start);
    let (question, click) = owner.question().await;
    assert_eq!(question.request, start);
    click.send(Answer::default()).unwrap();
    assert_eq!(verdict(asked).await, Verdict::No);
    assert_eq!(verdict(room.wants(&run, &open)).await, Verdict::Yes);
    owner.sees_nothing();
}

#[tokio::test]
async fn after_three_noes_an_app_has_to_wait_and_the_others_dont() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    for app in ["krita", "blender"] {
        computer.knows(app).await;
    }
    let (krita, blender) = (computer.room().await, computer.room().await);
    let paints = krita.run("krita").await.run;
    let renders = blender.run("blender").await.run;
    // Another folder each time, so that no second no ends it.
    let wants: Vec<_> = (0..5)
        .map(|n| krita.wants(&paints, &read(&format!("~/{n}/sea.png"))))
        .collect();
    krita.call("Apps", &[]).await.unwrap();
    let scene = blender.wants(&renders, &read("~/scene.png"));
    blender.call("Apps", &[]).await.unwrap();
    for _ in 0..3 {
        let (question, click) = owner.question().await;
        assert_eq!(question.app, "krita");
        click.send(Answer::default()).unwrap();
    }
    let (question, click) = owner.question().await;
    assert_eq!(question.app, "blender", "krita has asked long before");
    click.send(once(true)).unwrap();
    assert_eq!(verdict(scene).await, Verdict::Yes);
    // Starting again doesn't help it, as long as something of it runs.
    let again = krita.run("krita").await.run;
    let more = krita.wants(&again, &read("~/more/sea.png"));
    krita.call("Apps", &[]).await.unwrap();
    owner.sees_nothing();
    // Whoever goes to its properties wants to hear of it.
    let change = Change::Level {
        kind: Kind::Folders,
        level: Level::Ask,
    };
    computer.change("krita", &[change]).await.unwrap();
    for _ in 0..3 {
        let (question, click) = owner.question().await;
        assert_eq!(question.app, "krita");
        click.send(once(true)).unwrap();
    }
    for (n, wants) in wants.into_iter().chain([more]).enumerate() {
        let expected = if n < 3 { Verdict::No } else { Verdict::Yes };
        assert_eq!(verdict(wants).await, expected, "{n}");
    }
}

#[tokio::test]
async fn a_stranger_with_a_borrowed_name_says_where_it_is_from() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    let desktop_file = "[Desktop Entry]\nType=Application\nName=Files of Ana\nExec=x\n";
    let place = computer.path("data/applications/files.desktop");
    std::fs::write(place, desktop_file).unwrap();
    computer.knows("firefox").await;
    let room = computer.room().await;
    let start = |app: &str, name: &str| Start {
        app: app.into(),
        name: name.into(),
        ..Start::default()
    };
    let firefox = started(room.starts(&start("firefox", "Firefox"))).await;
    assert!(firefox.start);
    for (app, name, called) in [
        (
            "download.a.0123456789ab",
            "FireFox ",
            "FireFox  (downloaded)",
        ),
        (
            "flathub.org.x.Doma",
            "Doma Control Panel",
            "Doma Control Panel (from Flathub)",
        ),
        (
            "flathub.org.x.b",
            "Files of Ana",
            "Files of Ana (from Flathub)",
        ),
        // A Cyrillic letter, and a digit.
        (
            "flathub.org.x.d",
            "Fir\u{435}fox",
            "Fir\u{435}fox (from Flathub)",
        ),
        ("flathub.org.x.e", "F1refox", "F1refox (from Flathub)"),
        ("flathub.org.x.f", "D\u{43e}ma", "D\u{43e}ma (from Flathub)"),
        ("flathub.org.kde.krita", "Krita", "Krita"),
        ("download.c.0123456789ab", "Krita", "Krita (downloaded)"),
        ("org.gimp.GIMP", "Firefox", "Firefox"),
    ] {
        let starts = room.starts(&start(app, name));
        let (window, click) = owner.first_start().await;
        assert_eq!(window.name, called);
        click.send(window).unwrap();
        assert!(!started(starts).await.start);
    }
}

#[tokio::test]
async fn what_was_allowed_until_an_app_is_closed_is_not_there_when_it_starts_again() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    computer.knows("krita").await;
    // The portal asks for an app that has just ended.
    let portal = computer.program("doma-portal").await;
    let asked = portal.wants("krita", &Request::Camera);
    let (_, click) = owner.question().await;
    let until_closed = Answer {
        allow: true,
        until_closed: true,
        ..Answer::default()
    };
    click.send(until_closed).unwrap();
    assert_eq!(verdict(asked).await, Verdict::Yes);
    let room = computer.room().await;
    let started = room.run("krita").await;
    assert_eq!(started.app.level(Kind::Camera), Level::Ask);
}

#[tokio::test]
async fn the_owner_hears_who_keeps_the_camera_after_it_was_turned_off() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    let camera = |level| Change::Level {
        kind: Kind::Camera,
        level,
    };
    for (app, level) in [("zoom", Level::Yes), ("krita", Level::Ask)] {
        computer.knows(app).await;
        computer.change(app, &[camera(level)]).await.unwrap();
    }
    let room = computer.room().await;
    for app in ["zoom", "krita", "zoom"] {
        room.run(app).await;
    }
    let off = doma_permissions::Everywhere {
        camera_off: true,
        ..Default::default()
    };
    computer.set_everywhere(&off).await;
    let Sees::Balloon { title, address, .. } = owner.sees().await else {
        panic!("no balloon");
    };
    assert_eq!(title, "ZOOM can still use the camera");
    assert_eq!(address, "doma:settings/app/zoom?general");
    room.call("Apps", &[]).await.unwrap();
    owner.sees_nothing();
}
