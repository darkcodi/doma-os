//! The real service on a bus of its own, with callers that lie, that vanish, and that come together.

mod common;
use common::*;
use doma_desktop::{Seen, Sight, fake::Fake};
use doma_permissions::*;
use futures_util::StreamExt;
use std::fs;
use std::os::unix::fs::symlink;

const DENIED: &str = "os.doma.Error.Denied";

/// What another one of these programs does, see `common`.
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

fn yes() -> Answer {
    Answer {
        allow: true,
        ..Answer::default()
    }
}

fn text<T: serde::Serialize>(what: &T) -> String {
    serde_json::to_string(what).unwrap()
}

#[tokio::test]
async fn the_first_start_has_a_window_and_the_second_none() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    let room = computer.room().await;
    let wanted = Start {
        at_first: [(Kind::Internet, Level::Yes)].into(),
        ..start("krita")
    };

    // Cancel changes nothing.
    let starts = room.starts(&wanted);
    let (first, click) = owner.first_start().await;
    assert_eq!((&*first.app, &*first.name), ("krita", "KRITA"));
    assert_eq!(first.levels[&Kind::Internet], Level::Yes);
    assert_eq!(first.levels[&Kind::Folders], Level::Ask);
    assert_eq!(first.levels[&Kind::Camera], Level::No);
    click
        .send(FirstStart {
            start: false,
            ..first
        })
        .unwrap();
    assert!(!started(starts).await.start);
    assert!(!computer.app("krita").await.decided);

    let starts = room.starts(&wanted);
    let (first, click) = owner.first_start().await;
    let mut levels = first.levels.clone();
    levels.insert(Kind::Camera, Level::Yes);
    click
        .send(FirstStart {
            start: true,
            levels,
            ..first
        })
        .unwrap();
    let begun = started(starts).await;
    assert!(begun.start && begun.app.decided && !begun.app.everything);
    assert_eq!(begun.app.level(Kind::Camera), Level::Yes);

    // Also after another start of the service.
    let kept: App =
        serde_json::from_slice(&fs::read(computer.answers("krita.json")).unwrap()).unwrap();
    assert_eq!(kept.level(Kind::Camera), Level::Yes);
    let again = computer.room().await.run("krita").await;
    assert_ne!(again.run, begun.run);
    owner.sees_nothing();
}

#[tokio::test]
async fn two_starts_at_once_have_one_window() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    let (one, two) = (computer.room().await, computer.room().await);
    for says in [false, true] {
        let (first, second) = (one.starts(&start("krita")), two.starts(&start("krita")));
        let (window, click) = owner.first_start().await;
        // Both are in there, because they are served in the order they came, and this one after them.
        for room in [&one, &two] {
            room.call("Apps", &[]).await.unwrap();
        }
        click
            .send(FirstStart {
                start: says,
                ..window
            })
            .unwrap();
        assert_eq!(started(first).await.start, says);
        assert_eq!(started(second).await.start, says);
    }
    owner.sees_nothing();
}

#[tokio::test]
async fn the_window_goes_with_the_last_room_that_waits_for_it() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    let (one, two) = (computer.room().await, computer.room().await);
    let _one = one.starts(&start("krita"));
    let (_, _click) = owner.first_start().await;
    let _two = two.starts(&start("krita"));
    two.call("Apps", &[]).await.unwrap();
    one.ends();
    two.ends();
    owner.sees_go("krita").await;
    // The next one begins from the beginning.
    let three = computer.room().await;
    let _three = three.starts(&start("krita"));
    owner.first_start().await;
}

#[tokio::test]
async fn yes_everywhere_keeps_the_room_and_its_restrictions() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    let room = computer.room().await;
    let starts = room.starts(&start("krita"));
    let (first, click) = owner.first_start().await;
    let levels = first
        .levels
        .keys()
        .map(|kind| (*kind, Level::Yes))
        .collect();
    click
        .send(FirstStart {
            start: true,
            levels,
            ..first
        })
        .unwrap();
    let begun = started(starts).await;
    assert!(begun.start && begun.app.decided && !begun.app.everything);
    assert_eq!(
        begun.app.levels,
        Kind::ALL.map(|kind| (kind, Level::Yes)).into()
    );
    assert_eq!(
        verdict(room.wants(&begun.run, &read("~/.config/doma"))).await,
        Verdict::No
    );
    assert!(!room.run("krita").await.app.everything);
    owner.sees_nothing();
}

#[tokio::test]
async fn callers_that_lie_get_nothing() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    computer.knows("krita").await;
    let room = computer.room().await;
    let run = room.run("krita").await.run;
    let (other, settings) = (
        computer.room().await,
        computer.program("doma-settings").await,
    );
    let (portal, stranger) = (
        computer.program("doma-portal").await,
        computer.program("backup-tool").await,
    );
    let command = computer.program("doma").await;

    let change = text(&[Change::Everything { on: true }]);
    let everywhere = text(&Everywhere::default());
    let start = text(&start("krita"));
    let request = text(&read("~/Documents/a"));
    let files = text(&[FileRule {
        path: "~/Documents".into(),
        may: May::ReadAndChange,
        is_folder: true,
        last_used: None,
        until_closed: false,
    }]);
    let requests = format!("[{request}]");
    for (who, name) in [
        (&other, "another room"),
        (&settings, "a window"),
        (&stranger, "a stranger"),
        (&command, "doma"),
    ] {
        for (method, thing) in [("Ask", &request), ("Chosen", &files), ("Used", &requests)] {
            for run in [&*run, "krita", "", "run-0"] {
                let answer = who.call(method, &[run, thing]).await;
                assert_eq!(answer.unwrap_err(), DENIED, "{name}: {method} for {run}");
            }
        }
    }
    for (who, name) in [
        (&room, "a room"),
        (&portal, "the portal"),
        (&stranger, "a stranger"),
        (&command, "doma"),
    ] {
        assert_eq!(
            who.call("Change", &["krita", &change]).await.unwrap_err(),
            DENIED,
            "{name}"
        );
        assert_eq!(
            who.call("SetEverywhere", &[&everywhere]).await.unwrap_err(),
            DENIED,
            "{name}"
        );
    }
    for (who, name) in [
        (&settings, "a window"),
        (&portal, "the portal"),
        (&stranger, "a stranger"),
        (&command, "doma"),
    ] {
        assert_eq!(
            who.call("Start", &[&start]).await.unwrap_err(),
            DENIED,
            "{name}"
        );
    }
    // The room itself doesn't get further with the name of the app, and nobody with rubbish.
    assert_eq!(
        room.call("Ask", &["krita", &request]).await.unwrap_err(),
        DENIED
    );
    for (method, args) in [
        ("Ask", [&*run, "{}"]),
        ("Ask", [&run, r#"{"wants": "the-moon"}"#]),
        ("Used", [&run, "1"]),
        ("Chosen", [&run, "null"]),
    ] {
        assert!(room.call(method, &args).await.is_err(), "{method} {args:?}");
    }
    let nobody = text(&Start {
        app: "../../.bashrc".into(),
        ..Start::default()
    });
    assert!(room.call("Start", &[&nobody]).await.is_err());
    owner.sees_nothing();
    let app = computer.app("krita").await;
    assert!(!app.everything && app.files.is_empty());

    // The portal names the app.
    portal.call("Chosen", &["krita", &files]).await.unwrap();
    assert_eq!(
        verdict(portal.wants("krita", &read("~/Documents/a"))).await,
        Verdict::Yes
    );
    assert_eq!(
        verdict(room.wants(&run, &read("~/Documents/a"))).await,
        Verdict::Yes
    );
}

#[tokio::test]
async fn one_question_at_a_time_and_none_twice() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    for app in ["krita", "blender"] {
        computer.knows(app).await;
    }
    let (krita, blender) = (computer.room().await, computer.room().await);
    let (paints, renders) = (
        krita.run("krita").await.run,
        blender.run("blender").await.run,
    );

    let sea = krita.wants(&paints, &read("~/Pictures/sea.png"));
    let (question, click) = owner.question().await;
    assert_eq!((&*question.app, &*question.name), ("krita", "KRITA"));
    assert_eq!(question.request, read("~/Pictures/sea.png"));

    // The same one again, in another way to write it, one that the same answer settles, and two others.
    let home = computer.path("home/Pictures/./sea.png");
    let same = krita.wants(&paints, &read(home.to_str().unwrap()));
    let sky = krita.wants(&paints, &read("~/Pictures/sky.png"));
    let document = krita.wants(&paints, &read("~/Documents/a"));
    krita.call("Apps", &[]).await.unwrap();
    let scene = blender.wants(&renders, &read("~/Pictures/sea.png"));
    blender.call("Apps", &[]).await.unwrap();
    owner.sees_nothing();

    click
        .send(Answer {
            wider: Some("~/Pictures".into()),
            ..yes()
        })
        .unwrap();
    for answer in [sea, same, sky] {
        assert_eq!(verdict(answer).await, Verdict::Yes);
    }
    let (question, click) = owner.question().await;
    assert_eq!(question.request, read("~/Documents/a"));
    click.send(Answer::default()).unwrap();
    assert_eq!(verdict(document).await, Verdict::No);
    let (question, click) = owner.question().await;
    assert_eq!(question.app, "blender");
    click.send(yes()).unwrap();
    assert_eq!(verdict(scene).await, Verdict::Yes);

    // All of it is remembered.
    assert_eq!(
        verdict(krita.wants(&paints, &read("~/Documents/a"))).await,
        Verdict::No
    );
    let kept: App =
        serde_json::from_slice(&fs::read(computer.answers("krita.json")).unwrap()).unwrap();
    assert_eq!(kept.files.len(), 2);
    owner.sees_nothing();
}

#[tokio::test]
async fn expired_questions_cannot_save_a_late_answer_or_own_the_next_attempt() {
    use rustix::time::{ClockId, clock_gettime};
    use std::time::Duration;

    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    computer.knows("krita").await;
    let room = computer.room().await;
    let run = room.run("krita").await.run;
    let timed = |request: &Request, wait: Duration| {
        let now = Duration::try_from(clock_gettime(ClockId::Monotonic)).unwrap();
        let end = (now + wait).as_nanos().to_string();
        room.ask("AskUntil", &[&run, &text(request), &end])
    };
    let file = read("~/Documents/a");
    let site = Request::Internet {
        name: Some("one.example".into()),
        ip: None,
        port: None,
    };

    // A short-lived duplicate must not close an ordinary question. A different
    // question queued behind it expires without ever reaching the owner.
    let ordinary = room.wants(&run, &file);
    let (_, click) = owner.question().await;
    let duplicate = timed(&file, Duration::from_millis(200));
    let queued = timed(&site, Duration::from_millis(200));
    for call in [duplicate, queued] {
        assert_eq!(verdict(call).await, Verdict::No);
    }
    owner.sees_nothing();
    click.send(yes()).unwrap();
    assert_eq!(verdict(ordinary).await, Verdict::Yes);
    // Even an existing grant can't make an expired request succeed.
    assert_eq!(verdict(timed(&file, Duration::ZERO)).await, Verdict::No);

    let first = timed(&site, Duration::from_secs(1));
    let (shown, late) = owner.question().await;
    assert_eq!(shown.request, site);
    assert_eq!(verdict(first).await, Verdict::No);
    owner.sees_go("krita").await;
    let retry = timed(&site, DEADLINE);
    let (shown, fresh) = owner.question().await;
    assert_eq!(shown.request, site);
    late.send(yes()).unwrap();
    fresh
        .send(Answer {
            allow: true,
            once: true,
            ..Answer::default()
        })
        .unwrap();
    assert_eq!(verdict(retry).await, Verdict::Yes);
    let app = computer.app("krita").await;
    assert_eq!(app.verdict(&Everywhere::default(), &site), Verdict::Ask);
    assert!(app.addresses.is_empty() && app.noes.is_empty());
    let saved: App =
        serde_json::from_slice(&fs::read(computer.answers("krita.json")).unwrap()).unwrap();
    assert!(saved.addresses.is_empty() && saved.noes.is_empty());
    owner.sees_nothing();
}

#[tokio::test]
async fn nobody_remembers_a_question_that_nobody_has_answered() {
    let mut computer = Computer::new().await;
    computer.start(&["--question", "1"]).await;
    let mut owner = Owner::at(&computer).await;
    computer.knows("krita").await;
    let room = computer.room().await;
    let run = room.run("krita").await.run;
    for _ in 0..3 {
        let answer = room.wants(&run, &read("~/Documents/a"));
        let (_, _click) = owner.question().await;
        assert_eq!(verdict(answer).await, Verdict::No);
        owner.sees_go("krita").await;
    }
    let app = computer.app("krita").await;
    assert!(app.files.is_empty() && app.noes.is_empty());
}

#[tokio::test]
async fn the_questions_of_an_app_go_with_it() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    for app in ["krita", "blender"] {
        computer.knows(app).await;
    }
    let (krita, blender) = (computer.room().await, computer.room().await);
    let (paints, renders) = (
        krita.run("krita").await.run,
        blender.run("blender").await.run,
    );
    let first = krita.wants(&paints, &read("~/a"));
    let (_, click) = owner.question().await;
    click
        .send(Answer {
            until_closed: true,
            ..yes()
        })
        .unwrap();
    assert_eq!(verdict(first).await, Verdict::Yes);
    let _lost = [
        krita.wants(&paints, &read("~/b")),
        krita.wants(&paints, &read("~/c")),
    ];
    let (_, _click) = owner.question().await;
    let scene = blender.wants(&renders, &read("~/d"));
    blender.call("Apps", &[]).await.unwrap();

    let proxy = computer.proxy().await;
    let mut changes = proxy.receive_permissions_changed().await.unwrap();
    krita.ends();
    owner.sees_go("krita").await;
    let (question, click) = owner.question().await;
    assert_eq!(question.app, "blender");
    click.send(yes()).unwrap();
    assert_eq!(verdict(scene).await, Verdict::Yes);
    // And so does what was allowed only until then.
    let change = soon("news", changes.next()).await.unwrap();
    assert_eq!(change.args().unwrap().app, "krita");
    assert!(computer.app("krita").await.files.is_empty());
    let kept = fs::read_to_string(computer.answers("krita.json")).unwrap();
    assert!(!kept.contains("~/a"));
}

#[tokio::test]
async fn an_app_that_nobody_sees_waits_with_its_question() {
    let mut computer = Computer::new().await;
    let desktop = Fake::start(&computer.path("run")).unwrap();
    computer.start(&["--young", "0"]).await;
    let mut owner = Owner::at(&computer).await;
    for app in ["krita", "blender"] {
        computer.knows(app).await;
    }
    let (krita, blender) = (computer.room().await, computer.room().await);
    let (paints, renders) = (
        krita.run("krita").await.run,
        blender.run("blender").await.run,
    );
    let window = |app: &str, pid: Option<u32>, sight| Seen {
        app: app.into(),
        pid,
        sight,
        runs: None,
    };
    desktop.set_seen(vec![
        window("some.name", Some(krita.pid), Sight::Hidden),
        window("Blender", None, Sight::Part),
    ]);
    // The one in the back asks first, and the other one gets the question.
    let hidden = krita.wants(&paints, &read("~/a"));
    krita.call("Apps", &[]).await.unwrap();
    let seen = blender.wants(&renders, &read("~/a"));
    let (question, click) = owner.question().await;
    assert_eq!(question.app, "blender");
    click.send(yes()).unwrap();
    assert_eq!(verdict(seen).await, Verdict::Yes);

    desktop.set_seen(vec![window("some.name", Some(krita.pid), Sight::Front)]);
    let (question, click) = owner.question().await;
    assert_eq!(question.app, "krita");
    click.send(yes()).unwrap();
    assert_eq!(verdict(hidden).await, Verdict::Yes);
    // Nobody watches the windows without a question.
    let program = tokio::task::spawn_blocking(move || {
        desktop.wait_for("permission-service", "the end of the watch", |program| {
            program.gone.then_some(())
        })
    });
    program.await.unwrap();
}

/// Gives the computer a system, as Nix does.
fn system(computer: &Computer, number: u32, has_isolation: bool) {
    let system = computer.path(&format!("store/{number}-nixos-system"));
    fs::create_dir_all(system.join("doma")).unwrap();
    fs::write(system.join("doma/setup.json"), "{}").unwrap();
    let services = system.join("sw/share/dbus-1/services");
    fs::create_dir_all(&services).unwrap();
    if has_isolation {
        fs::write(services.join("os.doma.Permissions.service"), "").unwrap();
    }
    let link = computer.path(&format!("profiles/system-{number}-link"));
    symlink(&system, link).unwrap();
}

fn installs(computer: &Computer, app: &str) {
    let entry = computer.path(&format!("data/applications/{app}.desktop"));
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    fs::write(entry, "[Desktop Entry]\nType=Application\n").unwrap();
}

#[tokio::test]
async fn apps_from_before_go_on_as_they_were_and_later_ones_dont() {
    let mut computer = Computer::new().await;
    system(&computer, 1, false);
    system(&computer, 2, true);
    for app in ["firefox", "kde/krita"] {
        installs(&computer, app);
    }
    computer.start(&[]).await;
    let mut owner = Owner::at(&computer).await;
    let room = computer.room().await;
    assert!(room.run("firefox").await.app.everything);
    assert!(room.run("kde-krita").await.app.everything);
    owner.sees_nothing();
    let all: Vec<App> =
        serde_json::from_str(&computer.proxy().await.apps().await.unwrap()).unwrap();
    assert_eq!(all.len(), 2);

    // It never happens again: not after a crash, and not for what the owner has decided since then.
    computer.change("firefox", &[Change::Forget]).await.unwrap();
    installs(&computer, "blender");
    computer.kill();
    computer.start(&[]).await;
    assert!(!computer.app("firefox").await.everything);
    assert!(computer.app("kde-krita").await.everything);
    assert!(!computer.app("blender").await.everything);
    // Not even if somebody clears its note away.
    computer.kill();
    fs::remove_file(computer.answers(".begun.json")).unwrap();
    computer.start(&[]).await;
    assert!(!computer.app("blender").await.everything);
}

#[tokio::test]
async fn an_app_from_before_is_asked_about_once_it_may_not_do_everything() {
    let mut computer = Computer::new().await;
    system(&computer, 1, false);
    installs(&computer, "firefox");
    computer.start(&[]).await;
    let mut owner = Owner::at(&computer).await;
    let room = computer.room().await;
    let everything = |on| [Change::Everything { on }];
    computer
        .change("firefox", &everything(false))
        .await
        .unwrap();
    let starts = room.starts(&start("firefox"));
    let (first, click) = owner.first_start().await;
    assert_eq!(first.levels[&Kind::Folders], Level::Ask);
    let first = FirstStart {
        start: true,
        ..first
    };
    click.send(first).unwrap();
    assert!(!started(starts).await.app.everything);
    // Even an old window cannot switch it back to running outside.
    for on in [true, false] {
        computer.change("firefox", &everything(on)).await.unwrap();
        let app = room.run("firefox").await.app;
        assert!(!app.everything && app.decided);
        assert_eq!(app.level(Kind::Folders), Level::Yes);
    }
    owner.sees_nothing();
}

#[tokio::test]
async fn a_new_computer_has_no_apps_from_before() {
    let mut computer = Computer::new().await;
    system(&computer, 1, true);
    // One of another Linux says nothing about Doma.
    fs::create_dir_all(computer.path("store/old")).unwrap();
    symlink(
        computer.path("store/old"),
        computer.path("profiles/system-0-link"),
    )
    .unwrap();
    installs(&computer, "firefox");
    // Doma's state is there from the first minute.
    fs::create_dir_all(computer.path("home/.local/state/doma/windows")).unwrap();
    computer.start(&[]).await;
    assert!(!computer.app("firefox").await.everything);
    // Going back to an older Doma later changes nothing about that.
    computer.kill();
    system(&computer, 2, false);
    computer.start(&[]).await;
    assert!(!computer.app("firefox").await.everything);
}

#[tokio::test]
async fn a_broken_file_allows_nothing() {
    let mut computer = Computer::new().await;
    system(&computer, 1, false);
    installs(&computer, "krita");
    let folder = computer.answers("");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join(".begun.json"),
        r#"{"apps-from-before": ["krita"]}"#,
    )
    .unwrap();
    fs::write(folder.join("krita.json"), r#"{"everything": true, "deci"#).unwrap();
    fs::write(folder.join(".everywhere.json"), "").unwrap();
    for _ in 0..2 {
        computer.start(&[]).await;
        let app = computer.app("krita").await;
        assert!(!app.everything && !app.decided);
        let everywhere = computer.proxy().await.everywhere().await.unwrap();
        let everywhere: Everywhere = serde_json::from_str(&everywhere).unwrap();
        assert!(everywhere.camera_off && everywhere.microphone_off);
        computer.kill();
    }
    let aside = fs::read_to_string(folder.join("krita.json.unreadable")).unwrap();
    assert!(aside.contains("deci"));
}

#[tokio::test]
async fn a_crash_of_the_service_ends_no_app() {
    let mut computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    for app in ["krita", "blender"] {
        computer.knows(app).await;
    }
    let (krita, blender) = (computer.room().await, computer.room().await);
    let (paints, renders) = (
        krita.run("krita").await.run,
        blender.run("blender").await.run,
    );
    for (room, run) in [(&krita, &paints), (&blender, &renders)] {
        let answer = room.wants(run, &read("~/a"));
        let (_, click) = owner.question().await;
        click
            .send(Answer {
                until_closed: true,
                ..yes()
            })
            .unwrap();
        assert_eq!(verdict(answer).await, Verdict::Yes);
    }
    computer.kill();
    blender.ends();
    computer.start(&[]).await;
    assert_eq!(
        verdict(krita.wants(&paints, &read("~/a"))).await,
        Verdict::Yes
    );
    assert!(computer.app("blender").await.files.is_empty());
    let other = computer.room().await;
    let answer = other.call("Ask", &[&paints, &text(&read("~/a"))]).await;
    assert_eq!(answer.unwrap_err(), DENIED);
}

#[tokio::test]
async fn an_old_no_is_told_once() {
    let mut computer = Computer::new().await;
    let folder = computer.answers("");
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("krita.json"),
        r#"{"name": "Krita", "decided": true, "files": [{"path": "~/Documents", "may": "no", "is-folder": true}]}"#,
    )
    .unwrap();
    computer.start(&[]).await;
    let mut owner = Owner::at(&computer).await;
    let room = computer.room().await;
    let wanted = Start {
        name: String::new(),
        ..start("krita")
    };
    let run = started(room.starts(&wanted)).await.run;
    room.used(&run, &[read("~/Documents/a"), read("~/Documents/b")])
        .await;
    let Sees::Balloon {
        title,
        text,
        address,
    } = owner.sees().await
    else {
        panic!("no balloon");
    };
    assert_eq!(title, "Krita couldn't read Documents");
    assert_eq!(text, "You said no. Click here to change that.");
    assert_eq!(address, "doma:settings/app/krita?folders");
    assert_eq!(
        verdict(room.wants(&run, &read("~/Documents/c"))).await,
        Verdict::No
    );

    // Whoever has just said no knows it.
    let answer = room.wants(&run, &read("~/Music/a"));
    let (_, click) = owner.question().await;
    click.send(Answer::default()).unwrap();
    assert_eq!(verdict(answer).await, Verdict::No);
    room.used(&run, &[read("~/Music/a")]).await;
    // In the next run it is old.
    let again = room.run("krita").await.run;
    room.used(&again, &[read("~/Music/a")]).await;
    let Sees::Balloon { title, text, .. } = owner.sees().await else {
        panic!("no balloon");
    };
    assert_eq!(title, "KRITA couldn't read a");
    assert_eq!(text, "You said no today. Click here to change that.");
    owner.sees_nothing();
}

#[tokio::test]
async fn a_change_in_a_window_counts_at_once() {
    let computer = Computer::started().await;
    let mut owner = Owner::at(&computer).await;
    computer.knows("krita").await;
    let room = computer.room().await;
    let run = room.run("krita").await.run;
    let answer = room.wants(&run, &read("~/Documents/a"));
    let (_, _click) = owner.question().await;
    let file = |may| Change::File {
        file: FileRule {
            path: computer.path("home/Documents").to_str().unwrap().into(),
            may,
            is_folder: true,
            last_used: None,
            until_closed: false,
        },
    };
    assert_eq!(
        computer.change("krita", &[file(May::Read)]).await.unwrap(),
        false
    );
    assert_eq!(verdict(answer).await, Verdict::Yes);
    owner.sees_go("krita").await;
    assert_eq!(computer.app("krita").await.files[0].path, "~/Documents");
    // It runs, and may have a file open.
    assert_eq!(
        computer.change("krita", &[file(May::No)]).await.unwrap(),
        true
    );
    assert_eq!(
        computer.change("blender", &[file(May::No)]).await.unwrap(),
        false
    );
    // All or nothing.
    let bad = Change::RemoveFile {
        path: "~/Documents".into(),
    };
    let worse = Change::Address {
        address: Address {
            address: "https://a.org/".into(),
            allow: true,
            last_used: None,
            until_closed: false,
        },
    };
    let refused = computer.change("krita", &[bad, worse]).await;
    assert_eq!(refused.unwrap_err(), "os.doma.Error.Refused");
    assert_eq!(computer.app("krita").await.files.len(), 1);

    // The way there can go over a link. The app comes by the real one, and that is what counts.
    std::fs::create_dir_all(computer.path("home/Data/deep")).unwrap();
    std::os::unix::fs::symlink("Data/deep", computer.path("home/way")).unwrap();
    let file = Change::File {
        file: FileRule {
            path: "~/way".into(),
            may: May::No,
            is_folder: true,
            last_used: None,
            until_closed: false,
        },
    };
    computer.change("krita", &[file]).await.unwrap();
    assert_eq!(computer.app("krita").await.files[1].path, "~/Data/deep");

    let answer = room.wants(&run, &read("~/Secret/a"));
    let (_, _click) = owner.question().await;
    let secret = computer.path("home/Secret/");
    computer
        .set_everywhere(&Everywhere {
            closed_folders: vec![secret.to_str().unwrap().into()],
            ..Everywhere::default()
        })
        .await;
    assert_eq!(verdict(answer).await, Verdict::No);
    owner.sees_go("krita").await;
    let everywhere = computer.proxy().await.everywhere().await.unwrap();
    assert!(everywhere.contains(r#""~/Secret""#), "{everywhere}");
}

#[tokio::test]
async fn it_stays_as_long_as_an_app_runs() {
    let mut computer = Computer::new().await;
    fs::write(computer.path("home/sea.png"), "").unwrap();
    let room = computer.room().await;
    let mut owner = Owner::at(&computer).await;
    // It ends itself if nobody comes, so everybody is here first.
    computer.start(&["--linger", "2"]).await;
    let wanted = Start {
        files: vec![
            computer.path("home/sea.png").to_str().unwrap().into(),
            "~/gone.png".into(),
            "https://example.org/".into(),
            "/etc/passwd".into(),
        ],
        ..start("krita")
    };
    let starts = room.starts(&wanted);
    let (first, click) = owner.first_start().await;
    click
        .send(FirstStart {
            start: true,
            ..first
        })
        .unwrap();
    let begun = started(starts).await;
    let files: Vec<_> = begun.app.files.iter().map(|line| &*line.path).collect();
    assert_eq!(files, ["~/sea.png"]);
    room.used(
        &begun.run,
        &[Request::Program {
            program: "ffmpeg".into(),
            from: From::App,
            command: String::new(),
        }],
    )
    .await;
    let on_disk = || fs::read_to_string(computer.answers("krita.json")).unwrap();
    assert!(!on_disk().contains("ffmpeg"));
    room.ends();
    computer.has_ended().await;
    assert!(
        fs::read_to_string(computer.answers("krita.json"))
            .unwrap()
            .contains("ffmpeg")
    );
    // And one that nobody asks anything.
    computer.spawn(&["--linger", "0"]);
    computer.has_ended().await;
}

#[tokio::test]
async fn the_portal_can_allow_recording_for_good_and_nothing_else() {
    let computer = Computer::started().await;
    computer.knows("obs").await;
    let portal = computer.program("doma-portal").await;
    // It has a window of its own for the question, so nobody asks a second time here.
    let mut owner = Owner::at(&computer).await;
    let asked = verdict(portal.wants("obs", &Request::Screen)).await;
    assert_eq!(asked, Verdict::No);
    owner.sees_nothing();
    let level = |kind, level| Change::Level { kind, level };
    let always = level(Kind::Screen, Level::Yes);
    for changes in [
        vec![],
        vec![level(Kind::Screen, Level::Ask)],
        vec![level(Kind::Camera, Level::Yes)],
        vec![always.clone(), always.clone()],
        vec![always.clone(), Change::Everything { on: true }],
    ] {
        let answer = portal.call("Change", &["obs", &text(&changes)]).await;
        assert_eq!(answer.unwrap_err(), DENIED, "{changes:?}");
    }
    let always = text(&[always]);
    // Nobody else gets in through this.
    for name in ["doma-room", "backup-tool", "doma"] {
        let other = computer.program(name).await;
        let answer = other.call("Change", &["obs", &always]).await;
        assert_eq!(answer.unwrap_err(), DENIED, "{name}");
    }
    portal.call("Change", &["obs", &always]).await.unwrap();
    assert_eq!(computer.app("obs").await.level(Kind::Screen), Level::Yes);
    portal
        .call("Used", &["obs", &text(&[Request::Screen])])
        .await
        .unwrap();
    // A no of the owner stands.
    let no = [level(Kind::Screen, Level::No)];
    computer.change("obs", &no).await.unwrap();
    let answer = portal.call("Change", &["obs", &always]).await;
    assert_eq!(answer.unwrap_err(), DENIED);
    assert_eq!(computer.app("obs").await.level(Kind::Screen), Level::No);
}

#[tokio::test]
async fn answers_from_the_profile_are_taken_before_anybody_asks() {
    use doma_permissions::files::{ARRIVING, Arrival, Arriving, TAKING};
    let mut computer = Computer::new().await;
    fs::create_dir_all(computer.answers("")).unwrap();
    let blender = |computer: &Computer| computer.answers("blender.json");
    let lines = |level: &str| Lines::from([("internet".into(), level.into())]);
    let arrives = |computer: &Computer, name: &str, was: Lines, then: Lines| {
        let all = Arriving([("blender".into(), Arrival { was, then })].into());
        fs::write(computer.answers(name), serde_json::to_vec(&all).unwrap()).unwrap();
    };
    let here = App::new("blender").with_lines(&lines("yes")).unwrap();
    fs::write(blender(&computer), serde_json::to_vec(&here).unwrap()).unwrap();
    // The service before this one crashed while it took an answer, and since then there was another one.
    arrives(&computer, TAKING, lines("yes"), lines("ask"));
    arrives(&computer, ARRIVING, lines("ask"), lines("no"));
    computer.start(&[]).await;
    assert_eq!(computer.app("blender").await.kept(), lines("no"));
    assert!(!computer.answers(TAKING).exists() && !computer.answers(ARRIVING).exists());
    let saved: App = serde_json::from_slice(&fs::read(blender(&computer)).unwrap()).unwrap();
    assert_eq!(saved.kept(), lines("no"));
    // While it runs, it hears about it. The owner has said something else here since, so a yes from elsewhere doesn't count.
    arrives(&computer, ARRIVING, lines("ask"), lines("yes"));
    computer.proxy().await.arrived().await.unwrap();
    assert_eq!(computer.app("blender").await.kept(), lines("no"));
    arrives(&computer, ARRIVING, lines("no"), lines("ask"));
    computer.proxy().await.arrived().await.unwrap();
    assert_eq!(computer.app("blender").await.kept(), lines("ask"));
}

#[tokio::test]
async fn an_answer_after_a_full_disk_stays_and_so_does_a_no_in_a_broken_file() {
    use doma_permissions::files::{ARRIVING, Arrival, Arriving, EVERYWHERE, IN_PROFILE, TAKING};
    let mut computer = Computer::new().await;
    fs::create_dir_all(computer.answers("")).unwrap();
    let file = computer.answers("blender.json");
    let lines = |level: &str| Lines::from([("internet".into(), level.into())]);
    let no = App::new("blender").with_lines(&lines("no")).unwrap();
    fs::write(&file, serde_json::to_vec(&no).unwrap()).unwrap();
    let more = Arrival {
        was: lines("no"),
        then: lines("yes"),
    };
    let more = serde_json::to_vec(&Arriving([("blender".into(), more)].into())).unwrap();
    computer.start(&[]).await;
    // Nothing can take the place of a folder, as if the disk were full.
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    fs::write(computer.answers(ARRIVING), &more).unwrap();
    computer.proxy().await.arrived().await.unwrap();
    assert_eq!(computer.app("blender").await.kept(), lines("yes"));
    assert!(computer.answers(TAKING).exists());
    fs::remove_dir(&file).unwrap();
    let level = Change::Level {
        kind: Kind::Internet,
        level: Level::No,
    };
    computer.change("blender", &[level]).await.unwrap();
    computer.kill();
    assert!(!computer.answers(TAKING).exists());
    // The power was gone before that could be removed.
    fs::write(computer.answers(TAKING), &more).unwrap();
    computer.start(&[]).await;
    assert_eq!(computer.app("blender").await.kept(), lines("no"));
    computer.kill();

    let all = [
        (
            "blender",
            [
                ("first-start", "answered"),
                ("internet", "yes"),
                ("folder ~/Secret", "no"),
            ]
            .as_slice(),
        ),
        ("", &[("folder ~/Diary", "closed")]),
    ];
    let all = all.map(|(app, lines)| {
        let lines = lines
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()));
        (app.to_owned(), lines.collect::<Lines>())
    });
    let all = std::collections::BTreeMap::from(all);
    fs::write(
        computer.answers(IN_PROFILE),
        serde_json::to_vec(&all).unwrap(),
    )
    .unwrap();
    fs::write(&file, "{").unwrap();
    fs::write(computer.answers(EVERYWHERE), "{").unwrap();
    computer.start(&[]).await;
    let blender = computer.app("blender").await;
    assert_eq!(
        blender.kept(),
        Lines::from([("folder ~/Secret".into(), "no".into())])
    );
    let everywhere = computer.proxy().await.everywhere().await.unwrap();
    let everywhere: Everywhere = serde_json::from_str(&everywhere).unwrap();
    assert!(everywhere.camera_off && everywhere.closes("~/Diary"));
    computer.kill();

    // Somebody has deleted both. Then all that the profile and this computer had agreed on counts, before anybody clicks.
    for file in [&file, &computer.answers(EVERYWHERE)] {
        fs::remove_file(file).unwrap();
    }
    computer.start(&[]).await;
    assert_eq!(computer.app("blender").await.kept(), all["blender"]);
    let everywhere = computer.proxy().await.everywhere().await.unwrap();
    let everywhere: Everywhere = serde_json::from_str(&everywhere).unwrap();
    assert!(!everywhere.camera_off && everywhere.closes("~/Diary"));
}
