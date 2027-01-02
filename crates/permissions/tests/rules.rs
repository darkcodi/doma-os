//! May it?

mod common;
use common::*;
use doma_permissions::*;

#[test]
fn a_new_app_is_asked_about_most_and_gets_no_camera_and_nothing_at_home() {
    let app = App::default();
    for request in [
        net("blender.org"),
        read("~/a"),
        program("ffmpeg", From::YourApps),
        link("firefox"),
        Request::Screen,
        Request::Clipboard,
    ] {
        assert_eq!(verdict(&app, &request), Verdict::Ask, "{request:?}");
    }
    for request in [
        device(Some("nas.local"), None),
        Request::Camera,
        Request::Microphone,
    ] {
        assert_eq!(verdict(&app, &request), Verdict::No, "{request:?}");
    }
    assert_eq!(verdict(&app, &program("qemu", From::App)), Verdict::Yes);
}

#[test]
fn everything_is_everything_but_the_switches_for_camera_and_microphone() {
    let app = App {
        everything: true,
        files: vec![line("~/Secret", May::No)],
        ..App::default()
    };
    let everywhere = Everywhere {
        closed_folders: vec!["~/Secret".into()],
        camera_off: true,
        microphone_off: false,
    };
    assert_eq!(app.verdict(&everywhere, &read("~/Secret/a")), Verdict::Yes);
    assert_eq!(app.verdict(&everywhere, &Request::Microphone), Verdict::Yes);
    assert_eq!(app.verdict(&everywhere, &Request::Camera), Verdict::No);
}

#[test]
fn the_address_that_says_it_most_exactly_counts() {
    let app = with(
        &[
            ("*", true),
            ("*.blender.org", false),
            ("*.download.blender.org", true),
            ("bad.download.blender.org", false),
        ],
        &[],
    );
    for (name, expected) in [
        ("example.org", Verdict::Yes),
        ("blender.org", Verdict::No),
        ("www.blender.org", Verdict::No),
        ("WWW.Blender.ORG.", Verdict::No),
        ("notblender.org", Verdict::Yes),
        ("download.blender.org", Verdict::Yes),
        ("a.b.download.blender.org", Verdict::Yes),
        ("bad.download.blender.org", Verdict::No),
        ("very.bad.download.blender.org", Verdict::Yes),
        ("blender.org.example.net", Verdict::Yes),
    ] {
        assert_eq!(verdict(&app, &net(name)), expected, "{name}");
    }
}

#[test]
fn a_no_beats_a_yes_for_the_same_address() {
    for order in [[true, false], [false, true]] {
        let app = with(&order.map(|allow| ("*.blender.org", allow)), &[]);
        assert_eq!(verdict(&app, &net("www.blender.org")), Verdict::No);
    }
}

#[test]
fn numbers_are_compared_as_numbers() {
    let app = with(&[("203.0.113.7", true), ("[2001:db8::1]", true)], &[]);
    for (ip, expected) in [
        ("203.0.113.7", Verdict::Yes),
        ("::ffff:203.0.113.7", Verdict::Yes),
        ("2001:db8:0:0::1", Verdict::Yes),
        ("203.0.113.70", Verdict::Ask),
    ] {
        assert_eq!(verdict(&app, &number(ip)), expected, "{ip}");
    }
    // Looked up as a name, it is the same number.
    assert_eq!(verdict(&app, &net("203.0.113.7")), Verdict::Yes);
    // A no for a number also counts for a name that leads there.
    let app = with(&[("203.0.113.7", false), ("*.example.org", true)], &[]);
    let both = Request::Internet {
        name: Some("www.example.org".into()),
        ip: Some("203.0.113.7".parse().unwrap()),
        port: None,
    };
    assert_eq!(verdict(&app, &both), Verdict::No);
    // Every number, and no name.
    let app = with(&[("*.*.*.*", false)], &[]);
    assert_eq!(verdict(&app, &number("198.51.100.1")), Verdict::No);
    assert_eq!(verdict(&app, &number("2001:db8::9")), Verdict::No);
    assert_eq!(verdict(&app, &net("example.org")), Verdict::Ask);
}

#[test]
fn names_in_other_alphabets_have_one_form() {
    let app = with(&[("*.xn--mnchen-3ya.de", true)], &[]);
    for name in ["münchen.de", "www.MÜNCHEN.de", "xn--mnchen-3ya.de"] {
        assert_eq!(verdict(&app, &net(name)), Verdict::Yes, "{name}");
    }
    // The first letter is Cyrillic.
    let app = with(&[("apple.com", true)], &[]);
    assert_eq!(verdict(&app, &net("аpple.com")), Verdict::Ask);
}

#[test]
fn what_is_no_name_gets_nowhere() {
    let app = with(&[("*", true)], &[]);
    let long = "a".repeat(64) + ".org";
    let longer = "a.".repeat(130) + "org";
    for name in [
        "",
        ".",
        "a..b",
        ".org",
        "a.b..",
        "%62lender.org",
        "a b.org",
        "a/b.org",
        "a@b.org",
        "*.org",
        "a:80",
        "127.1",
        "0x7f.1",
        "2130706433",
        "0x7f000001",
        "1.2.3.4.5",
        "a\0.org",
        "a\n.org",
        "xn--a.org",
        &long,
        &longer,
    ] {
        assert_eq!(verdict(&app, &net(name)), Verdict::No, "{name:?}");
    }
}

#[test]
fn an_answer_for_the_internet_lets_nothing_through_at_home() {
    let mut app = with(&[("*", true), ("*.example.org", true)], &[]);
    app.levels.insert(Kind::Internet, Level::Yes);
    let lies = |ip: &str| Request::Internet {
        name: Some("www.example.org".into()),
        ip: Some(ip.parse().unwrap()),
        port: Some(80),
    };
    for ip in [
        "192.168.1.1",
        "10.0.0.1",
        "::ffff:192.168.1.1",
        "fd00::1",
        "100.100.1.1",
    ] {
        assert_eq!(verdict(&app, &number(ip)), Verdict::No, "{ip}");
        assert_eq!(verdict(&app, &lies(ip)), Verdict::No, "{ip}");
    }
    for name in [
        "nas",
        "printer.local",
        "fritz.box",
        "nas.fritz.box",
        "x.home.arpa",
    ] {
        assert_eq!(verdict(&app, &net(name)), Verdict::No, "{name}");
    }
    app.levels.insert(Kind::Home, Level::Ask);
    app.at_home = vec![address("192.168.1.7", true), address("printer.local", true)];
    assert_eq!(verdict(&app, &number("192.168.1.7")), Verdict::Yes);
    assert_eq!(verdict(&app, &number("192.168.1.8")), Verdict::Ask);
    let printer = device(Some("printer.local"), Some("192.168.1.9"));
    assert_eq!(verdict(&app, &printer), Verdict::Yes);
    // And the other way round.
    let app = App {
        at_home: vec![address("*", true)],
        ..App::default()
    };
    assert_eq!(verdict(&app, &number("203.0.113.7")), Verdict::Ask);
    assert_eq!(verdict(&app, &number("192.168.1.1")), Verdict::Yes);
}

#[test]
fn this_computer_itself_is_out_of_reach() {
    let mut app = with(&[("*", true)], &[]);
    app.levels
        .extend([(Kind::Internet, Level::Yes), (Kind::Home, Level::Yes)]);
    for ip in [
        "127.0.0.1",
        "127.9.9.9",
        "::1",
        "0.0.0.0",
        "::",
        "::ffff:127.0.0.1",
        "::127.0.0.1",
    ] {
        assert_eq!(verdict(&app, &number(ip)), Verdict::No, "{ip}");
        assert_eq!(verdict(&app, &device(None, Some(ip))), Verdict::No, "{ip}");
    }
    for name in [
        "localhost",
        "LOCALHOST.",
        "a.localhost",
        "localhost.localdomain",
        "127.0.0.1",
    ] {
        assert_eq!(verdict(&app, &net(name)), Verdict::No, "{name}");
    }
}

#[test]
fn every_number_has_its_place() {
    let own = [
        ("203.0.113.20".parse().unwrap(), 24),
        ("2001:db8:1:2::20".parse().unwrap(), 64),
        ("198.51.100.9".parse().unwrap(), 0),
    ];
    for (ip, expected) in [
        ("8.8.8.8", Place::Internet),
        ("172.15.0.1", Place::Internet),
        ("172.16.0.1", Place::Home),
        ("172.31.255.255", Place::Home),
        ("172.32.0.1", Place::Internet),
        ("169.254.169.254", Place::Home),
        ("100.63.0.1", Place::Internet),
        ("100.64.0.1", Place::Home),
        ("100.127.255.255", Place::Home),
        ("100.128.0.1", Place::Internet),
        ("224.0.0.251", Place::Home),
        ("239.255.255.250", Place::Home),
        ("255.255.255.255", Place::Home),
        ("0.1.2.3", Place::Computer),
        ("2606:4700::1", Place::Internet),
        ("fc00::1", Place::Home),
        ("fd7a:115c:a1e0::1", Place::Home),
        ("fe80::1", Place::Home),
        ("ff02::fb", Place::Home),
        ("64:ff9b::c0a8:101", Place::Home),
        ("64:ff9b::808:808", Place::Internet),
        ("2002:c0a8:101::1", Place::Home),
        ("2002:7f00:1::1", Place::Computer),
        // Only at home because of the networks that this computer is in.
        ("203.0.113.20", Place::Computer),
        ("::ffff:203.0.113.20", Place::Computer),
        ("203.0.113.21", Place::Home),
        ("203.0.114.21", Place::Internet),
        ("2001:db8:1:2::99", Place::Home),
        ("2001:db8:1:3::99", Place::Internet),
        ("198.51.100.9", Place::Computer),
        ("198.51.100.10", Place::Internet),
    ] {
        assert_eq!(place(ip.parse().unwrap(), &own), expected, "{ip}");
    }
}

#[test]
fn the_longest_path_counts_and_parts_are_whole() {
    let app = with(
        &[],
        &[
            ("~/Pictures", May::Read),
            ("~/Pictures/Work", May::ReadAndChange),
            ("~/Pictures/Work/old", May::No),
            ("~/Music", May::EmptyFolder),
            ("/run/media/me/stick", May::Read),
        ],
    );
    for (path, reads, changes) in [
        ("~/Pictures", Verdict::Yes, Verdict::Ask),
        ("~/Pictures/sea.png", Verdict::Yes, Verdict::Ask),
        ("~//Pictures/./sea.png", Verdict::Yes, Verdict::Ask),
        ("~/Pic", Verdict::Ask, Verdict::Ask),
        ("~/Pictures2/sea.png", Verdict::Ask, Verdict::Ask),
        ("~/pictures/sea.png", Verdict::Ask, Verdict::Ask),
        ("~/Pictures/Work/a/b", Verdict::Yes, Verdict::Yes),
        ("~/Pictures/Work/old/a", Verdict::No, Verdict::No),
        ("~/Music/a", Verdict::EmptyFolder, Verdict::EmptyFolder),
        ("~", Verdict::Ask, Verdict::Ask),
        ("/run/media/me/stick/a", Verdict::Yes, Verdict::Ask),
        ("/run/media/me", Verdict::Ask, Verdict::Ask),
        // Not a path.
        ("~/Pictures/../Documents/a", Verdict::No, Verdict::No),
        ("~/Pictures/Work/..", Verdict::No, Verdict::No),
        ("..", Verdict::No, Verdict::No),
        ("Pictures/a", Verdict::No, Verdict::No),
        ("~me/Pictures", Verdict::No, Verdict::No),
        ("", Verdict::No, Verdict::No),
        ("~/Pictures/a\0b", Verdict::No, Verdict::No),
    ] {
        assert_eq!(verdict(&app, &read(path)), reads, "reads {path}");
        assert_eq!(verdict(&app, &write(path)), changes, "changes {path}");
    }
}

#[test]
fn a_line_for_reading_holds_although_everything_else_is_allowed() {
    let mut app = with(&[], &[("~/Documents", May::Read)]);
    app.levels.insert(Kind::Folders, Level::Yes);
    assert_eq!(verdict(&app, &write("~/a")), Verdict::Yes);
    assert_eq!(verdict(&app, &write("~/Documents/a")), Verdict::Ask);
    app.levels.insert(Kind::Folders, Level::No);
    assert_eq!(verdict(&app, &read("~/Documents/a")), Verdict::Yes);
    assert_eq!(verdict(&app, &write("~/Documents/a")), Verdict::No);
    assert_eq!(verdict(&app, &read("~/a")), Verdict::No);
}

#[test]
fn nobody_gets_a_closed_folder_or_what_doma_keeps() {
    let mut app = with(
        &[],
        &[
            ("~/Secret/a", May::ReadAndChange),
            ("~", May::ReadAndChange),
        ],
    );
    app.levels.insert(Kind::Folders, Level::Yes);
    let everywhere = Everywhere {
        closed_folders: vec!["~/Secret/".into()],
        ..Everywhere::default()
    };
    for (path, expected) in [
        ("~/Secret", Verdict::No),
        ("~/Secret/a", Verdict::No),
        ("~/./Secret//b", Verdict::No),
        ("~/Secrets", Verdict::Yes),
        ("~/.local/state/doma/permissions/krita.json", Verdict::No),
        (
            "~/.local/share/doma/rooms/firefox/home/.ssh/id",
            Verdict::No,
        ),
        // Home is what the owner made, and not the settings of other apps.
        ("~/.ssh/id_ed25519", Verdict::No),
        ("~/Work/.env", Verdict::Yes),
    ] {
        assert_eq!(app.verdict(&everywhere, &read(path)), expected, "{path}");
    }
    app.files.push(line("~/.config/krita.conf", May::Read));
    assert_eq!(verdict(&app, &read("~/.config/krita.conf")), Verdict::Yes);
    assert_eq!(verdict(&app, &read("~/.config/other.conf")), Verdict::No);
}

#[test]
fn a_folder_with_something_closed_in_it_stays_where_it_is() {
    let app = with(
        &[],
        &[("~/Work", May::ReadAndChange), ("~/Work/a/pay", May::No)],
    );
    let everywhere = Everywhere {
        closed_folders: vec!["~/Pictures/Secret".into()],
        ..Everywhere::default()
    };
    for (folder, expected) in [
        ("~/Work", true),
        ("~/Work/a", true),
        ("~/Work/b", false),
        ("~/Pictures", true),
        ("~/Pictures/Secret", false),
        ("~", true),
    ] {
        assert_eq!(
            app.has_closed_inside(&everywhere, folder),
            expected,
            "{folder}"
        );
    }
}

#[test]
fn programs_go_by_their_line_and_else_by_where_they_are_from() {
    let mut app = App {
        programs: vec![
            started("ffmpeg", From::App, Some(Level::Ask)),
            started("melt", From::App, None),
            started("ffmpeg", From::YourApps, Some(Level::No)),
            started("firefox", From::YourApps, Some(Level::Yes)),
        ],
        ..App::default()
    };
    assert_eq!(verdict(&app, &program("ffmpeg", From::App)), Verdict::Ask);
    assert_eq!(verdict(&app, &program("melt", From::App)), Verdict::Yes);
    assert_eq!(
        verdict(&app, &program("ffmpeg", From::YourApps)),
        Verdict::No
    );
    assert_eq!(
        verdict(&app, &program("firefox", From::YourApps)),
        Verdict::Yes
    );
    assert_eq!(verdict(&app, &link("firefox")), Verdict::Ask);
    assert_eq!(verdict(&app, &link("thunderbird")), Verdict::Ask);
    app.own_programs = Some(Level::No);
    app.levels.insert(Kind::Programs, Level::Yes);
    assert_eq!(verdict(&app, &program("melt", From::App)), Verdict::No);
    assert_eq!(verdict(&app, &link("thunderbird")), Verdict::Yes);
}

#[test]
fn use_is_noted_at_the_line_that_counts() {
    let mut app = with(
        &[("*.example.org", true), ("www.example.org", true)],
        &[("~", May::Read), ("~/Pictures", May::Read)],
    );
    assert!(app.used(&net("www.example.org"), NOW));
    assert!(!app.used(&net("www.example.org"), NOW));
    assert!(app.used(&read("~/Pictures/a"), NOW));
    assert!(app.used(&program("ffmpeg", From::App), NOW));
    assert!(!app.used(&net("example.net"), NOW));
    assert!(!app.used(&Request::Screen, NOW));
    let used: Vec<_> = app.addresses.iter().map(|line| line.last_used).collect();
    assert_eq!(used, [None, Some(NOW)]);
    let used: Vec<_> = app.files.iter().map(|line| line.last_used).collect();
    assert_eq!(used, [None, Some(NOW)]);
    let ffmpeg = &app.programs[0];
    assert_eq!((ffmpeg.answer, ffmpeg.last_started), (None, Some(NOW)));
    // An app can't fill the disk with names.
    app.programs
        .push(started("firefox", From::YourApps, Some(Level::No)));
    for n in 0..2000 {
        app.used(&program(&format!("p{n}"), From::App), NOW + n);
    }
    assert_eq!(app.programs.len(), 501);
    assert_eq!(verdict(&app, &link("firefox")), Verdict::No);
}

#[test]
fn a_file_from_an_older_or_newer_doma_is_read() {
    let app: App = serde_json::from_str(r#"{"app": "krita", "of-tomorrow": [1]}"#).unwrap();
    assert_eq!(app.app, "krita");
    assert!(!app.decided && !app.everything);
}

#[test]
fn an_old_no_can_say_what_it_stops() {
    let mut app = with(
        &[("*.example.org", false), ("*.*.*.*", false)],
        &[
            ("~/Documents", May::No),
            ("~/Pictures", May::Read),
            ("~", May::Read),
        ],
    );
    app.levels = [(Kind::Camera, Level::No), (Kind::Home, Level::No)].into();
    app.only_read = vec![line("~/Pictures", May::Read)];
    app.programs = vec![started("firefox", From::YourApps, Some(Level::No))];
    app.date_noes(NOW);
    app.date_noes(NOW + 60);
    let everywhere = Everywhere {
        closed_folders: vec!["~/Secret".into()],
        ..Everywhere::default()
    };
    for (request, what) in [
        (read("~/Documents/a/b"), Some("read Documents")),
        (write("~/Documents/a/b"), Some("change Documents")),
        (write("~/Pictures/a"), Some("change Pictures")),
        (net("www.example.org"), Some("reach example.org")),
        (number("203.0.113.7"), Some("reach 203.0.113.7")),
        (link("firefox"), Some("open FIREFOX")),
        (Request::Camera, Some("use the camera")),
        // Nobody has said anything about these, nobody is told about them, or they aren't refused.
        (Request::Microphone, None),
        (device(None, Some("192.168.1.1")), None),
        (read("~/Secret/a"), None),
        (read("~/Music/a"), None),
        (net("blender.org"), None),
    ] {
        let refusal = app.refusal(&everywhere, &request);
        assert_eq!(refusal.as_ref().map(|no| &*no.what), what, "{request:?}");
        assert!(
            refusal.is_none_or(|no| no.since == Some(NOW)),
            "{request:?}"
        );
    }
    app.files.clear();
    app.date_noes(NOW);
    assert!(!app.said_no.contains_key("read ~/Documents"));
}

/// What another app opens in this one can be a copy, in memory until the owner signs out. That is chosen as any other file.
#[test]
fn a_copy_from_another_app_is_chosen_until_this_one_is_closed() {
    let mut app = App::default();
    let file = |path: &str| FileRule {
        path: path.into(),
        may: May::ReadAndChange,
        is_folder: false,
        last_used: None,
        until_closed: false,
    };
    let copy = "/run/user/1000/doma/opened/77-0/a.txt";
    app.chosen(&Everywhere::default(), &[file(copy)]).unwrap();
    assert!(app.files[0].until_closed);
    for other in [
        "/run/user/1000/doma/opened",
        "/run/user/1000/doma/desktop.sock",
        "/run/user/1000/doma/opened/../desktop.sock",
        "/run/user/1000/bus",
    ] {
        assert!(
            app.chosen(&Everywhere::default(), &[file(other)]).is_err(),
            "{other}"
        );
    }
    app.close();
    assert!(app.files.is_empty());
}
