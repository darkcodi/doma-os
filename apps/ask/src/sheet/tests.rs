//! What each question says, and what comes of each click.

use super::*;

fn sheet(request: Request) -> Sheet {
    let question = Question {
        app: "gimp".into(),
        name: "GIMP".into(),
        icon: String::new(),
        request,
    };
    Sheet::new(&question, Some("/home/ana")).unwrap()
}

fn file(path: &str, is_folder: bool, change: bool) -> Sheet {
    sheet(Request::File {
        path: path.into(),
        is_folder,
        change,
    })
}

fn internet(name: Option<&str>, ip: Option<&str>) -> Sheet {
    sheet(Request::Internet {
        name: name.map(Into::into),
        ip: ip.map(|ip| ip.parse().unwrap()),
        port: None,
    })
}

fn open(target: &str) -> Sheet {
    sheet(Request::Open {
        with: "firefox".into(),
        name: "Firefox".into(),
        target: target.into(),
    })
}

fn words(sheet: &Sheet) -> Vec<&str> {
    sheet.buttons.iter().map(|b| &*b.words).collect()
}

fn default(sheet: &Sheet) -> &str {
    let all: Vec<_> = sheet.buttons.iter().filter(|b| b.is_default).collect();
    assert_eq!(all.len(), 1, "Return means one thing");
    &all[0].words
}

fn reaches(sheet: &Sheet) -> Vec<(&str, Option<&str>)> {
    let reach = sheet.reach.iter();
    reach.map(|r| (&*r.words, r.wider.as_deref())).collect()
}

#[test]
fn a_file_in_a_folder_of_yours() {
    for path in ["~/Pictures/sea.png", "/home/ana/Pictures/sea.png"] {
        let sheet = file(path, false, false);
        assert_eq!(sheet.head, "GIMP wants to open sea.png in Pictures.");
        assert_eq!(sheet.exactly, None);
        assert_eq!(
            words(&sheet),
            ["Only this file", "All of Pictures", "Don't allow"]
        );
        assert_eq!(default(&sheet), "Only this file");
        let mut picks = sheet.picks();
        assert_eq!(
            sheet.answer("this", &picks).unwrap(),
            Answer {
                allow: true,
                ..Answer::default()
            }
        );
        picks.ticked = vec![Tick::Change, Tick::UntilClosed];
        assert_eq!(
            sheet.answer("folder", &picks).unwrap(),
            Answer {
                allow: true,
                wider: Some("~/Pictures".into()),
                change: true,
                until_closed: true,
                once: false,
            }
        );
        let no = sheet.answer("deny", &picks).unwrap();
        assert!(!no.allow && !no.change && !no.once && no.wider.is_none());
        assert_eq!(sheet.answer("allow", &picks), None);
    }
}

#[test]
fn a_folder_has_no_only_this_file() {
    let sheet = file("~/Pictures/", true, false);
    assert_eq!(sheet.head, "GIMP wants to look into Pictures.");
    assert_eq!(words(&sheet), ["All of Pictures", "Don't allow"]);
    assert_eq!(default(&sheet), "All of Pictures");
    let answer = sheet.answer("folder", &sheet.picks()).unwrap();
    assert!(answer.allow && answer.wider.is_none(), "it asked for that");
}

#[test]
fn an_app_that_wants_to_change_something_says_so() {
    let sheet = file("~/Pictures/sea.png", false, true);
    assert_eq!(sheet.head, "GIMP wants to change sea.png in Pictures.");
    assert!(sheet.answer("this", &sheet.picks()).unwrap().change);
    let sheet = file("~/Pictures", true, true);
    assert_eq!(sheet.head, "GIMP wants to change files in Pictures.");
    assert_eq!(sheet.picks().ticked, [Tick::Change]);
}

#[test]
fn nobody_gives_all_of_home_away_in_passing() {
    let sheet = file("~/notes.txt", false, false);
    assert_eq!(sheet.head, "GIMP wants to open notes.txt in Home.");
    assert_eq!(words(&sheet), ["Only this file", "Don't allow"]);
    for path in [
        "~",
        "/home/ana/",
        "/home",
        "/home/bob",
        "/",
        "/run/media",
        "/run/media/ana",
        "~/a/..",
    ] {
        let sheet = file(path, true, false);
        assert_eq!(words(&sheet), ["Don't allow"], "{path}");
        let sheet = file(&format!("{path}/x"), false, false);
        assert!(
            !words(&sheet).iter().any(|words| words.starts_with("All")),
            "{path}"
        );
    }
    assert_eq!(file("~", true, false).head, "GIMP wants to look into Home.");
}

#[test]
fn a_folder_further_away_says_where_it_is() {
    let sheet = file("/run/media/ana/STICK/DCIM/1.jpg", false, false);
    assert_eq!(sheet.head, "GIMP wants to open 1.jpg in DCIM.");
    assert_eq!(
        sheet.exactly,
        Some(Exactly::Line("/run/media/ana/STICK/DCIM/1.jpg".into()))
    );
    let answer = sheet.answer("folder", &sheet.picks()).unwrap();
    assert_eq!(answer.wider.unwrap(), "/run/media/ana/STICK/DCIM");
    let sheet = file("/run/media/ana/STICK/1.jpg", false, false);
    assert_eq!(words(&sheet)[1], "All of STICK");
    let sheet = file("~/Pictures/Holiday 2026/sea.png", false, false);
    assert_eq!(sheet.head, "GIMP wants to open sea.png in “Holiday 2026”.");
    assert_eq!(words(&sheet)[1], "All of “Holiday 2026”");
    assert!(sheet.exactly.is_some());
}

#[test]
fn an_address_and_how_far_a_yes_goes() {
    let sheet = internet(Some("download.blender.org"), None);
    assert_eq!(sheet.head, "GIMP wants to use the internet.");
    assert_eq!(sheet.more, ["It is trying to reach download.blender.org."]);
    assert_eq!(
        reaches(&sheet),
        [
            ("Only this address", None),
            ("All of blender.org", Some("*.blender.org")),
            ("All of the internet", Some("*")),
        ]
    );
    let mut picks = sheet.picks();
    assert_eq!(sheet.answer("allow", &picks).unwrap().wider, None);
    picks.reach = 1;
    let answer = sheet.answer("allow", &picks).unwrap();
    assert_eq!(answer.wider.as_deref(), Some("*.blender.org"));
    let no = sheet.answer("deny", &picks).unwrap();
    assert_eq!((no.allow, no.wider), (false, None), "a no is never wider");

    for (name, ip) in [
        (Some("co.uk"), None),
        (Some("github.io"), None),
        (Some("printer.lan"), None),
        (None, Some("203.0.113.7")),
        (None, None),
    ] {
        assert_eq!(reaches(&internet(name, ip)).len(), 2, "{name:?}");
    }
    for site in ["blender.org", "ana.github.io"] {
        assert_eq!(
            reaches(&internet(Some(site), None))[1].0,
            format!("All of {site}")
        );
    }
    assert!(internet(None, Some("2001:db8::1")).more[0].contains("2001:db8::1"));
    assert!(internet(Some("xn--blnder-7of.org"), None).more[0].contains("xn--blnder-7of.org"));
}

#[test]
fn a_device_at_home() {
    let sheet = sheet(Request::Home {
        name: Some("printer.local".into()),
        ip: Some("192.168.1.20".parse().unwrap()),
        port: Some(631),
    });
    assert_eq!(sheet.head, "GIMP wants to use a device at home.");
    assert_eq!(
        sheet.more,
        ["It is trying to reach printer.local (192.168.1.20)."]
    );
    let all = Some("*");
    assert_eq!(
        reaches(&sheet),
        [("Only this device", None), ("All devices at home", all)]
    );
}

#[test]
fn a_program_says_where_it_is_from() {
    let program = |from, command: &str| {
        sheet(Request::Program {
            program: "ffmpeg".into(),
            from,
            command: command.into(),
        })
    };
    let own = program(From::App, "ffmpeg -i holiday.mp4 out.mp4");
    assert_eq!(own.head, "GIMP wants to start ffmpeg.");
    assert_eq!(
        own.more,
        ["It came with GIMP, and can reach only what GIMP can."]
    );
    assert!(matches!(&own.exactly, Some(Exactly::Whole(all)) if all.ends_with("out.mp4")));
    let other = program(From::YourApps, "ffmpeg");
    assert!(other.more[0].starts_with("It is one of your apps."));
    assert_eq!(other.exactly, None, "its name stands above already");
    let mut picks = own.picks();
    assert!(own.answer("allow", &picks).unwrap().once);
    picks.ticked = vec![Tick::Again];
    assert!(!own.answer("allow", &picks).unwrap().once);
}

#[test]
fn a_link_or_a_file_in_another_app() {
    let page = open("https://doma.example/docs?from=gimp");
    assert_eq!(page.head, "GIMP wants to open a page in Firefox.");
    assert_eq!(default(&page), "Don't open");
    assert_eq!(
        page.more,
        ["The address can carry words from GIMP to doma.example."]
    );
    let answer = page.answer("allow", &page.picks()).unwrap();
    assert!(answer.allow && answer.once);
    for trick in [
        "https://firefox.com@evil.example/",
        "https://firefox.com\\@evil.example",
        "HTTPS:/\\evil.example",
    ] {
        let more = &open(trick).more[0];
        let true_one = if trick.contains("\\@") {
            "firefox.com"
        } else {
            "evil.example"
        };
        assert!(
            more.ends_with(&format!("to {true_one}.")),
            "{trick}: {more}"
        );
    }
    assert_eq!(
        open("zoommtg://join?x=1").head,
        "GIMP wants to open a link in Firefox."
    );
    assert_eq!(
        open("mailto:ana@example.org").head,
        "GIMP wants to open a mail address in Firefox."
    );
    for path in ["~/Pictures/sea.png", "file:///home/ana/sea.png"] {
        let sheet = open(path);
        assert_eq!(sheet.head, "GIMP wants to open sea.png in Firefox.");
        assert_eq!(sheet.more, ["Firefox gets it from GIMP."]);
    }
}

#[test]
fn nobody_answered_is_a_no_for_this_time() {
    let answer = unanswered();
    assert!(!answer.allow && answer.once);
}
