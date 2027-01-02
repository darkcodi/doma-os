//! What comes of a click, and of a change in a window.

mod common;
use common::*;
use doma_permissions::*;

fn wider(answer: Answer, wider: &str) -> Answer {
    Answer {
        wider: Some(wider.into()),
        ..answer
    }
}

fn once(answer: Answer) -> Answer {
    Answer {
        once: true,
        ..answer
    }
}

fn until_closed(answer: Answer) -> Answer {
    Answer {
        until_closed: true,
        ..answer
    }
}

fn change(answer: Answer) -> Answer {
    Answer {
        change: true,
        ..answer
    }
}

fn asked_about_everything() -> App {
    App {
        levels: Kind::ALL.map(|kind| (kind, Level::Ask)).into(),
        own_programs: Some(Level::Ask),
        ..App::default()
    }
}

fn requests() -> Vec<Request> {
    vec![
        net("download.blender.org"),
        net("blender.org"),
        number("203.0.113.7"),
        number("2001:db8::7"),
        device(Some("nas.fritz.box"), Some("192.168.1.7")),
        device(None, Some("192.168.1.8")),
        read("~/Pictures/2026/sea.png"),
        write("~/Pictures/2026/sea.png"),
        read("~"),
        write("/run/media/me/stick/a"),
        program("ffmpeg", From::App),
        program("ffmpeg", From::YourApps),
        link("firefox"),
        Request::Screen,
        Request::Camera,
        Request::Microphone,
        Request::Clipboard,
    ]
}

/// Whatever was there before and whatever is clicked: the answer counts for what was asked, and as long as it should.
#[test]
fn an_answer_counts_for_what_was_asked() {
    let mut reads = asked_about_everything();
    reads.files = vec![
        line("~/Pictures", May::Read),
        line("~/Pictures/2026", May::Read),
        line("/run/media/me/stick", May::Read),
    ];
    for before in [asked_about_everything(), reads] {
        for request in requests() {
            if verdict(&before, &request) != Verdict::Ask {
                continue;
            }
            let wide = [
                None,
                request.wider(),
                Some("*".into()),
                Some("nonsense".into()),
            ];
            for bits in 0..8 {
                for wide in &wide {
                    let answer = Answer {
                        allow: bits & 1 > 0,
                        change: true,
                        until_closed: bits & 2 > 0,
                        once: bits & 4 > 0,
                        wider: wide.clone(),
                    };
                    let mut app = before.clone();
                    let expected = if answer.allow {
                        Verdict::Yes
                    } else {
                        Verdict::No
                    };
                    let what = format!("{request:?} {answer:?}");
                    assert_eq!(app.answered(&request, &answer), expected, "{what}");
                    let later = if answer.once { Verdict::Ask } else { expected };
                    assert_eq!(verdict(&app, &request), later, "{what} {app:?}");
                    app.close();
                    let gone = answer.once || answer.until_closed;
                    let later = if gone { Verdict::Ask } else { expected };
                    assert_eq!(verdict(&app, &request), later, "closed: {what} {app:?}");
                }
            }
        }
    }
}

#[test]
fn a_yes_counts_for_no_more_than_was_said() {
    let mut app = App::default();
    app.answered(&net("download.blender.org"), &yes());
    assert_eq!(verdict(&app, &net("www.blender.org")), Verdict::Ask);
    app.answered(&net("www.blender.org"), &wider(yes(), "*.blender.org"));
    assert_eq!(verdict(&app, &net("blender.org")), Verdict::Yes);
    assert_eq!(verdict(&app, &net("example.org")), Verdict::Ask);

    app.answered(&read("~/Pictures/sea.png"), &yes());
    assert_eq!(verdict(&app, &read("~/Pictures/sky.png")), Verdict::Ask);
    app.answered(&read("~/Pictures/sky.png"), &wider(yes(), "~/Pictures"));
    assert_eq!(verdict(&app, &read("~/Pictures/a/b.png")), Verdict::Yes);
    assert_eq!(verdict(&app, &write("~/Pictures/a/b.png")), Verdict::Ask);
    assert_eq!(verdict(&app, &read("~/Documents/a")), Verdict::Ask);

    // Reading everything is not changing everything.
    app.answered(&read("~/Documents/a"), &wider(yes(), "*"));
    assert_eq!(verdict(&app, &read("~/Music/a")), Verdict::Yes);
    assert_eq!(verdict(&app, &write("~/Music/a")), Verdict::Ask);
    assert_eq!(verdict(&app, &read("/run/media/me/a")), Verdict::Ask);
    app.answered(&write("~/Music/a"), &change(wider(yes(), "*")));
    assert_eq!(verdict(&app, &write("~/Music/a")), Verdict::Yes);
}

#[test]
fn an_answer_that_is_not_about_the_question_counts_only_for_the_question() {
    for wide in [
        "*.org",
        "*.example.net",
        "org",
        "*.*",
        "https://blender.org",
        "",
        "*.Blender.org",
    ] {
        let mut app = App::default();
        app.answered(&net("www.blender.org"), &wider(yes(), wide));
        let addresses: Vec<_> = app.addresses.iter().map(|line| &*line.address).collect();
        assert_eq!(addresses, ["www.blender.org"], "{wide}");
    }
    for wide in [
        "~/Documents",
        "~/Pictures/..",
        "Pictures",
        "~/Pic",
        "~/Pictures/",
        "/",
    ] {
        let mut app = App::default();
        app.answered(&read("~/Pictures/sea.png"), &wider(yes(), wide));
        let files: Vec<_> = app.files.iter().map(|line| &*line.path).collect();
        assert_eq!(files, ["~/Pictures/sea.png"], "{wide}");
    }
}

#[test]
fn what_an_app_may_read_it_goes_on_reading_after_a_no_to_changing_it() {
    let mut app = with(&[], &[("~/Pictures", May::Read)]);
    let sea = "~/Pictures/sea.png";
    assert_eq!(app.answered(&write(sea), &no()), Verdict::No);
    assert_eq!(verdict(&app, &write(sea)), Verdict::No);
    assert_eq!(verdict(&app, &read(sea)), Verdict::Yes);
    assert_eq!(verdict(&app, &write("~/Pictures/sky.png")), Verdict::Ask);
    // The second one counts for the whole folder.
    app.answered(&write("~/Pictures/sky.png"), &no());
    assert_eq!(verdict(&app, &write("~/Pictures/b.png")), Verdict::No);
    assert_eq!(verdict(&app, &read("~/Pictures/b.png")), Verdict::Yes);
    // Until the owner thinks again.
    let file = line("~/Pictures", May::ReadAndChange);
    app.apply(&[Change::File { file }]).unwrap();
    assert_eq!(verdict(&app, &write(sea)), Verdict::Yes);
}

#[test]
fn a_yes_without_changing_is_a_no_to_changing() {
    let mut app = App::default();
    let sea = "~/Pictures/sea.png";
    assert_eq!(app.answered(&write(sea), &yes()), Verdict::No);
    assert_eq!(verdict(&app, &read(sea)), Verdict::Yes);
    assert_eq!(verdict(&app, &write(sea)), Verdict::No);
}

#[test]
fn a_right_until_the_app_is_closed_leaves_the_one_before() {
    let mut app = with(&[], &[("~/Pictures/a", May::Read)]);
    let picture = "~/Pictures/a/sea.png";
    app.answered(
        &write(picture),
        &change(until_closed(wider(yes(), "~/Pictures"))),
    );
    assert_eq!(verdict(&app, &write(picture)), Verdict::Yes);
    assert!(app.close());
    assert_eq!(app.files, [line("~/Pictures/a", May::Read)]);
    assert!(!app.close());
}

#[test]
fn a_second_no_counts_for_the_folder_the_site_and_the_program() {
    // Each pair, and then what nobody is asked about any more, and what is still a question.
    let cases = [
        (
            read("~/Docs/a"),
            read("~/Docs/b"),
            read("~/Docs/c/d"),
            read("~/Work/a"),
        ),
        (
            net("a.example.co.uk"),
            net("b.example.co.uk"),
            net("example.co.uk"),
            net("other.co.uk"),
        ),
        (
            number("203.0.113.7"),
            number("198.51.100.7"),
            number("2001:db8::1"),
            net("example.org"),
        ),
        (
            device(None, Some("192.168.1.1")),
            device(None, Some("192.168.1.2")),
            device(Some("nas.local"), None),
            net("example.org"),
        ),
    ];
    for (first, second, quiet, still) in cases {
        let mut app = asked_about_everything();
        app.answered(&first, &no());
        assert_eq!(verdict(&app, &second), Verdict::Ask, "{second:?}");
        app.answered(&second, &no());
        assert_eq!(verdict(&app, &quiet), Verdict::No, "{quiet:?}");
        assert_eq!(verdict(&app, &still), Verdict::Ask, "{still:?}");
        app.close();
        assert_eq!(verdict(&app, &quiet), Verdict::No, "{quiet:?}");
    }
    // Names under these belong to different people.
    let mut app = App::default();
    app.answered(&net("one.github.io"), &no());
    app.answered(&net("two.github.io"), &no());
    assert_eq!(verdict(&app, &net("three.github.io")), Verdict::Ask);
}

#[test]
fn a_yes_in_the_folder_outlives_the_second_no() {
    let mut app = App::default();
    app.answered(&read("~/Docs/good"), &yes());
    app.answered(&read("~/Docs/a"), &no());
    app.answered(&read("~/Docs/b"), &no());
    assert_eq!(verdict(&app, &read("~/Docs/good")), Verdict::Yes);
}

#[test]
fn closing_the_window_twice_is_a_no_until_the_app_is_closed() {
    for request in requests() {
        let mut app = asked_about_everything();
        app.answered(&request, &once(no()));
        assert_eq!(verdict(&app, &request), Verdict::Ask, "{request:?}");
        app.answered(&request, &once(no()));
        assert_eq!(verdict(&app, &request), Verdict::No, "{request:?}");
        app.close();
        assert_eq!(verdict(&app, &request), Verdict::Ask, "{request:?}");
    }
    // The same folder twice says nothing about the ones beside it.
    let mut app = App::default();
    app.answered(&read("~/Docs"), &once(no()));
    app.answered(&read("~/Docs"), &once(no()));
    assert_eq!(verdict(&app, &read("~/Music")), Verdict::Ask);
}

#[test]
fn whoever_was_in_the_windows_starts_to_count_anew() {
    let mut app = App::default();
    app.answered(&read("~/Docs/a"), &no());
    let path = "~/Docs/a".into();
    app.apply(&[Change::RemoveFile { path }]).unwrap();
    app.answered(&read("~/Docs/b"), &no());
    assert_eq!(verdict(&app, &read("~/Docs/c")), Verdict::Ask);
}

#[test]
fn the_middle_button_names_a_folder_or_a_site() {
    for (request, expected) in [
        (read("~/Pictures/sea.png"), Some("~/Pictures")),
        (read("~"), None),
        (net("download.blender.org"), Some("*.blender.org")),
        (net("me.github.io"), Some("*.me.github.io")),
        (net("github.io"), None),
        (net("www.example.co.uk"), Some("*.example.co.uk")),
        (number("203.0.113.7"), None),
        (Request::Screen, None),
    ] {
        assert_eq!(request.wider().as_deref(), expected, "{request:?}");
    }
}

#[test]
fn what_the_owner_chose_in_a_dialog_is_allowed() {
    let mut app = with(
        &[],
        &[("~/Docs", May::No), ("~/Docs/b", May::ReadAndChange)],
    );
    let everywhere = Everywhere {
        closed_folders: vec!["~/Secret".into()],
        ..Everywhere::default()
    };
    let refused = app.chosen(
        &everywhere,
        &[
            line("~/Docs//a", May::ReadAndChange),
            line("~/Docs/b", May::Read),
            line("~/Secret/c", May::ReadAndChange),
            line("~/../d", May::ReadAndChange),
            line("/etc/passwd", May::ReadAndChange),
            line(
                "~/.local/state/doma/permissions/krita.json",
                May::ReadAndChange,
            ),
        ],
    );
    assert_eq!(refused.unwrap_err().lines().count(), 4);
    assert_eq!(app.files.len(), 3);
    assert_eq!(verdict(&app, &write("~/Docs/a")), Verdict::Yes);
    assert_eq!(verdict(&app, &write("~/Docs/b")), Verdict::Yes);
    assert_eq!(verdict(&app, &read("~/Docs/c")), Verdict::No);
}

#[test]
fn changes_apply_together_or_not_at_all() {
    let mut app = App::default();
    let good = Change::Address {
        address: address("*.Blender.org", true),
    };
    for bad in [
        "",
        "*.*",
        "a.*.org",
        "*blender.org",
        "https://blender.org/",
        "a b",
        "%2a.org",
        "a..b",
        "blender.org:443",
        "-",
        "127.0.0.1",
        "[::1]",
        "localhost",
        "*.localhost",
        "192.168.1.1",
        "nas",
        "*.fritz.box",
        "999.1.1.1",
        "xn--a",
    ] {
        let address = address(bad, true);
        let changes = [good.clone(), Change::Address { address }];
        let problem = app.apply(&changes).expect_err(bad);
        assert!(problem.ends_with('.'), "{problem}");
        assert_eq!(app, App::default());
    }
    app.apply(std::slice::from_ref(&good)).unwrap();
    app.apply(&[good]).unwrap();
    let addresses: Vec<_> = app.addresses.iter().map(|line| &*line.address).collect();
    assert_eq!(addresses, ["*.blender.org"]);
    let address = "*.BLENDER.org.".into();
    app.apply(&[Change::RemoveAddress { address }]).unwrap();
    assert!(app.addresses.is_empty());
    // At home, a whole ending and a number in any form are fine.
    for (typed, kept) in [
        ("192.168.1.1", "192.168.1.1"),
        ("[FD00:0::1]", "[fd00::1]"),
        ("*.local", "*.local"),
        ("NAS", "nas"),
        ("*", "*"),
    ] {
        let address = common::address(typed, true);
        app.apply(&[Change::DeviceAtHome { address }]).unwrap();
        assert_eq!(app.at_home.last().unwrap().address, kept);
    }
    let address = common::address("*.org", true);
    app.apply(&[Change::Address { address }]).unwrap();
}

#[test]
fn files_and_programs_that_are_none_are_refused() {
    let mut app = App::default();
    let long = format!("~/{}", "a".repeat(256));
    for bad in [
        "",
        "Pictures",
        "~/a/../b",
        "/etc/shadow",
        "/nix/store/x",
        "/run/user/1000/bus",
        "/proc/1",
        "~me",
        "~/a\nb",
        "~/.local/share/doma/rooms/firefox",
        &long,
    ] {
        let file = line(bad, May::Read);
        let problem = app.apply(&[Change::File { file }]).expect_err(bad);
        assert!(problem.len() < 200 && !problem.contains('\n'), "{problem}");
    }
    for good in ["~", "~/Pictures/", "/run/media/me/stick", "/mnt/disk"] {
        let file = line(good, May::Read);
        app.apply(&[Change::File { file }]).unwrap();
    }
    assert_eq!(app.files[1].path, "~/Pictures");
    for bad in ["", " ", "/usr/bin/bash", "a\nb", &"a".repeat(300)] {
        let program = started(bad, From::YourApps, Some(Level::Yes));
        app.apply(&[Change::Program { program }]).expect_err(bad);
    }
    let everywhere = Everywhere {
        closed_folders: vec!["~/b/".into(), "~/a".into(), "~//b".into()],
        camera_off: true,
        ..Everywhere::default()
    };
    assert_eq!(everywhere.checked().unwrap().closed_folders, ["~/a", "~/b"]);
}

#[test]
fn an_app_starts_again_when_it_loses_a_right_or_gets_the_camera() {
    let mut app = with(
        &[("*.blender.org", true)],
        &[("~/Pictures", May::ReadAndChange), ("~/Work", May::Read)],
    );
    app.levels.insert(Kind::Screen, Level::Yes);
    app.programs = vec![started("firefox", From::YourApps, Some(Level::Yes))];
    let restarts = |changes: &[Change]| {
        let mut new = app.clone();
        new.apply(changes).unwrap();
        app.needs_restart(&new)
    };
    let level = |kind, level| Change::Level { kind, level };
    let gives = [
        level(Kind::Microphone, Level::Yes),
        level(Kind::Camera, Level::Ask),
        level(Kind::Internet, Level::Yes),
        level(Kind::Folders, Level::No),
        Change::File {
            file: line("~/Work", May::ReadAndChange),
        },
        Change::File {
            file: line("~/Music", May::No),
        },
        Change::File {
            file: line("~/Pictures/a", May::ReadAndChange),
        },
        Change::Address {
            address: address("download.blender.org", true),
        },
    ];
    for change in &gives {
        assert!(!restarts(std::slice::from_ref(change)), "{change:?}");
    }
    let takes = [
        // Nobody can put it into a room that is there already.
        level(Kind::Camera, Level::Yes),
        level(Kind::Screen, Level::Ask),
        Change::File {
            file: line("~/Pictures", May::Read),
        },
        Change::File {
            file: line("~/Pictures/a", May::Read),
        },
        Change::RemoveFile {
            path: "~/Work".into(),
        },
        Change::Address {
            address: address("download.blender.org", false),
        },
        Change::RemoveAddress {
            address: "*.blender.org".into(),
        },
        Change::RemoveProgram {
            program: "firefox".into(),
            from: From::YourApps,
        },
        Change::OwnPrograms { level: Level::Ask },
        Change::Everything { on: true },
        Change::Forget,
    ];
    for change in &takes {
        assert!(restarts(std::slice::from_ref(change)), "{change:?}");
    }
}

#[test]
fn forgetting_leaves_a_new_app_with_its_name() {
    let mut app = with(&[("a.org", true)], &[]);
    app.name = "Krita".into();
    app.apply(&[Change::Everything { on: true }, Change::Forget])
        .unwrap();
    let new = App {
        app: "krita".into(),
        name: "Krita".into(),
        ..App::default()
    };
    assert_eq!(app, new);
}

#[test]
fn yes_in_all_rows_of_the_first_start_keeps_the_rules() {
    let rows = Kind::ALL
        .into_iter()
        .filter(|kind| *kind != Kind::Clipboard);
    let mut levels: std::collections::BTreeMap<_, _> =
        rows.map(|kind| (kind, Level::Yes)).collect();
    let mut app = with(
        &[("blocked.org", false)],
        &[("~/Private", May::EmptyFolder)],
    );
    app.levels.insert(Kind::Clipboard, Level::No);
    app.first_start(&levels);
    assert!(!app.everything && app.decided);
    assert_eq!(app.level(Kind::Clipboard), Level::No);
    assert_eq!(verdict(&app, &net("blocked.org")), Verdict::No);
    assert_eq!(verdict(&app, &read("~/Private")), Verdict::EmptyFolder);
    assert_eq!(verdict(&app, &read("~/.config/doma")), Verdict::No);
    levels.insert(Kind::Camera, Level::Ask);
    app.first_start(&levels);
    assert!(!app.everything);
    assert_eq!(app.level(Kind::Camera), Level::Ask);
}

#[test]
fn allow_everything_changes_only_the_listed_levels() {
    let all = Everywhere {
        camera_off: true,
        microphone_off: true,
        closed_folders: vec!["~/Secret".into()],
    };
    for change in [Change::AllowListed, Change::Everything { on: true }] {
        let mut app = with(
            &[("blocked.org", false)],
            &[("~/Read", May::Read), ("~/Hidden", May::EmptyFolder)],
        );
        app.decided = false;
        app.own_programs = Some(Level::No);
        app.programs
            .push(started("helper", From::YourApps, Some(Level::No)));
        app.apply(&[change]).unwrap();
        assert!(app.decided && !app.everything);
        assert_eq!(app.levels, Kind::ALL.map(|kind| (kind, Level::Yes)).into());
        assert!(!app.kept().contains_key("everything"));
        for request in [
            Request::Camera,
            Request::Microphone,
            read("~/Secret/a"),
            read("~/.config/doma"),
            read("~/.ssh/id_ed25519"),
            net("blocked.org"),
            program("helper", From::YourApps),
            program("other", From::App),
        ] {
            assert_eq!(app.verdict(&all, &request), Verdict::No, "{request:?}");
        }
        assert_eq!(verdict(&app, &write("~/Read/file")), Verdict::Ask);
        assert_eq!(verdict(&app, &read("~/Hidden")), Verdict::EmptyFolder);
        assert_eq!(verdict(&app, &net("ok.org")), Verdict::Yes);
        app.apply(&[Change::Level {
            kind: Kind::Internet,
            level: Level::No,
        }])
        .unwrap();
        assert_eq!(verdict(&app, &net("ok.org")), Verdict::No);
    }
}

#[test]
fn only_a_local_legacy_record_can_use_the_owners_home() {
    let mut app = App {
        decided: true,
        everything: true,
        ..App::default()
    };
    app.apply(&[Change::Everything { on: false }]).unwrap();
    assert_eq!(app, App::default());
    // One with answers of its own goes back to them.
    app.first_start(&[(Kind::Folders, Level::No)].into());
    let before = app.clone();
    app.everything = true;
    app.apply(&[Change::Everything { on: false }]).unwrap();
    assert_eq!(app, before);
}

#[test]
fn opening_a_link_never_grants_a_command() {
    let mut app = App::new("telegram");
    let open = link("firefox");
    let run = program("firefox", From::YourApps);
    assert_eq!(app.answered(&open, &once(yes())), Verdict::Yes);
    assert_eq!(verdict(&app, &open), Verdict::Ask);
    assert_eq!(app.answered(&open, &until_closed(yes())), Verdict::Yes);
    assert_eq!(verdict(&app, &run), Verdict::Ask);
    assert!(app.kept().is_empty());
    app.close();
    assert_eq!(verdict(&app, &open), Verdict::Ask);
    assert_eq!(app.answered(&open, &wider(yes(), "*")), Verdict::Yes);
    assert_eq!(verdict(&app, &link("another")), Verdict::Ask);
    let saved = app.kept();
    assert_eq!(saved["open-with firefox"], "yes");
    let fresh = App::new("telegram");
    assert_eq!(
        fresh.take(&Lines::new(), &saved, false).kept(),
        Lines::new()
    );
    let mut restored = App::agreed("telegram", &saved);
    assert_eq!(verdict(&restored, &open), Verdict::Yes);
    assert_eq!(verdict(&restored, &run), Verdict::Ask);
    assert_eq!(restored.answered(&run, &Answer::default()), Verdict::No);
    assert_eq!(verdict(&restored, &open), Verdict::Yes);
    assert_eq!(verdict(&restored, &run), Verdict::No);
}

#[test]
fn a_path_is_written_with_the_home_folder_in_short() {
    let written = |path: &str| written(path.as_ref(), "/home/me".as_ref());
    for (path, expected) in [
        ("/home/me/Pictures/sea.png", Some("~/Pictures/sea.png")),
        ("/home/me", Some("~")),
        ("/home/me//a/./b/", Some("~/a/b")),
        ("/home/meadow/a", Some("/home/meadow/a")),
        ("/run/media/me/a", Some("/run/media/me/a")),
        ("~/a", Some("~/a")),
        ("/home/me/../you/a", None),
        ("a", None),
        ("", None),
    ] {
        assert_eq!(written(path).as_deref(), expected, "{path}");
    }
}
