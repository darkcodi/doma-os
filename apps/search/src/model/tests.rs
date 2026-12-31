use super::*;
use crate::fake::{Desktop, Manner, NOW};
use crate::rank::Kind;

fn opened(app: &str, files: &[&str], name: &str) -> Effect {
    Effect::Open {
        app: app.into(),
        files: files.iter().map(|f| (*f).into()).collect(),
        name: name.into(),
    }
}

// ---- What it finds ----

#[test]
fn the_scene_of_the_mock() {
    let mut desktop = Desktop::new();
    desktop.search_for("bl");
    assert_eq!(
        desktop.rows(),
        [
            "Blender | Apps",
            "Blender | Open windows",
            "Bluetooth | Control Panel | Control Panel",
            "blueprints | Projects | Folders and files",
            "blocks.blend | Projects | Folders and files",
            "robot.blend | Projects/film | Folders and files",
        ]
    );
    assert_eq!(desktop.model.at(), 0);
    assert_eq!(desktop.model.verb(), "Open");
    let marks = &desktop.model.rows()[5].marks;
    assert_eq!(marks.first(), Some(&(6..8)));
    assert_eq!(marks.len(), 1);
}

#[test]
fn a_sum_comes_first_and_is_copied() {
    let mut desktop = Desktop::new();
    desktop.search_for("12*7");
    assert_eq!(desktop.rows(), ["84 | 12*7 = | Sums"]);
    assert_eq!(desktop.model.verb(), "Copy");
    desktop.press("Return");
    assert_eq!(desktop.done, [Effect::Copy("84".into())]);
    assert!(!desktop.model.is_open());
}

#[test]
fn before_anything_is_typed_there_are_apps() {
    let mut desktop = Desktop::new();
    desktop.press("Super");
    assert_eq!(
        desktop.rows(),
        [
            "Firefox | Apps",
            "Blender | Apps",
            "Doma Explorer | Apps",
            "Terminal | Apps",
            "Software | Apps",
            "Control Panel | Apps"
        ]
    );
    desktop.press("Return");
    assert_eq!(desktop.done, [opened("firefox", &[], "Firefox")]);
}

#[test]
fn every_kind_of_thing_opens_in_its_own_way() {
    let mut desktop = Desktop::new();
    for (typed, first, effect) in [
        (
            "harbor mus",
            "The Harbor Museum | Firefox | Open windows",
            Effect::ShowWindow(1),
        ),
        (
            "night",
            "Night light | Control Panel, Display Properties | Control Panel",
            opened(
                "settings",
                &["doma:settings/display/night-light"],
                "Control Panel",
            ),
        ),
        (
            "sketch",
            "sketches | Projects | Folders and files",
            opened("explorer", &["~/Projects/sketches"], "sketches"),
        ),
        (
            "budget",
            "budget.ods | Projects | Folders and files",
            opened("explorer", &["~/Projects/budget.ods"], "budget.ods"),
        ),
        ("hist", "History | Apps", opened("history", &[], "History")),
    ] {
        desktop.search_for(typed);
        assert_eq!(desktop.rows()[0], first, "{typed}");
        desktop.press("Return");
        assert_eq!(desktop.done.pop(), Some(effect), "{typed}");
    }
}

#[test]
fn a_tab_of_system_properties_is_found_by_what_it_is_for() {
    let mut desktop = Desktop::new();
    let row = "Startup and Recovery | System Properties | Control Panel";
    for typed in [
        "startup",
        "recovery",
        "boot",
        "earlier version",
        "startup and recovery",
    ] {
        desktop.search_for(typed);
        assert!(
            desktop.rows().iter().any(|shown| shown == row),
            "{typed}: {:?}",
            desktop.rows()
        );
    }
    desktop.search_for("startup and");
    desktop.press("Return");
    let effect = opened("about", &["doma:system/advanced"], "System Properties");
    assert_eq!(desktop.done, [effect]);
}

#[test]
fn mail_build_monitor_and_its_settings_open_at_the_right_place() {
    for (words, app, name, args) in [
        ("gmail", "mail", "Mail", vec![]),
        ("inbox", "mail", "Mail", vec![]),
        ("cargo", "builds", "Build Monitor", vec![]),
        ("build monitor", "builds", "Build Monitor", vec![]),
        (
            "build server",
            "builds",
            "Build Monitor",
            vec!["doma:builds/settings"],
        ),
        (
            "add remote build server",
            "builds",
            "Build Monitor",
            vec!["doma:builds/settings"],
        ),
    ] {
        let mut desktop = Desktop::new();
        desktop.search_for(words);
        desktop.press("Return");
        assert_eq!(desktop.done, [opened(app, &args, name)], "{words}");
    }
}

#[test]
fn monitor_opens_displays_and_still_finds_build_monitor() {
    let mut desktop = Desktop::new();
    desktop.search_for("Monitor");
    let rows = desktop.rows();
    assert_eq!(
        rows[0],
        "Displays | Control Panel, Display Properties | Control Panel"
    );
    assert!(rows.iter().any(|row| row == "Build Monitor | Apps"));
    desktop.press("Return");
    assert_eq!(
        desktop.done,
        [opened(
            "settings",
            &["doma:settings/display/settings"],
            "Control Panel"
        )]
    );
}

#[test]
fn an_app_that_isnt_installed_is_never_mentioned() {
    let mut desktop = Desktop::new();
    for typed in ["inkscape", "inksc", "vlc", "libreoffice", "vector drawing"] {
        desktop.search_for(typed);
        assert_eq!(desktop.rows(), [] as [&str; 0], "{typed}");
    }
    // Also not while one that was chosen in Software is still being built.
    desktop.tell(Input::Profile {
        keep: Vec::new(),
        apps: vec!["gimp".into()],
        index: true,
    });
    desktop.search_for("gimp");
    assert_eq!(desktop.rows(), [] as [&str; 0]);
    // Software is an app, and whoever wants a new one finds it.
    for typed in ["software", "install", "programs", "store"] {
        desktop.search_for(typed);
        let rows = desktop.rows();
        assert!(
            rows.iter().any(|row| row == "Software | Apps"),
            "{typed}: {rows:?}"
        );
    }
}

#[test]
fn the_keyboard_and_the_language_are_found_by_what_people_call_them() {
    let mut desktop = Desktop::new();
    for (words, page) in [
        ("keyboard", "Keyboard Properties"),
        ("input locale", "Keyboard Properties"),
        ("caps lock", "Keyboard Properties"),
        ("repeat", "Keyboard Properties"),
        ("layout", "Keyboard Properties"),
        ("language", "Regional Options"),
        ("region", "Regional Options"),
        ("regional and language options", "Regional Options"),
    ] {
        desktop.search_for(words);
        let rows = desktop.rows();
        let found = rows.iter().take(3).any(|row| row.contains(page));
        assert!(found, "{words}: {rows:?}");
    }
}

#[test]
fn the_menus_of_the_app_in_front_are_searched() {
    let mut desktop = Desktop::new();
    desktop.search_for("new f");
    assert_eq!(
        desktop.rows(),
        [] as [&str; 0],
        "Blender has no menus to offer"
    );

    let mut home = crate::fake::windows()[1].clone();
    home.active = true;
    desktop.tell(Input::WindowChanged(home));
    desktop.search_for("new f");
    assert_eq!(
        desktop.rows(),
        ["New folder | Doma Explorer, File | Commands"]
    );
    desktop.search_for("prop");
    let rows = [
        "System Properties | Apps",
        "Display Properties | Control Panel | Control Panel",
        "Mouse Properties | Control Panel | Control Panel",
        "Keyboard Properties | Control Panel | Control Panel",
        "Properties | Doma Explorer, File | Commands",
    ];
    assert_eq!(desktop.rows(), rows);
    desktop.press("Down");
    desktop.press("Down");
    desktop.press("Down");
    desktop.press("Down");
    desktop.press("Return");
    let run = Effect::RunCommand {
        window: 2,
        command: "explorer.get-info".into(),
    };
    assert_eq!(desktop.done, [run]);
}

#[test]
fn the_app_in_front_stays_that_while_search_has_the_keyboard() {
    let mut desktop = Desktop::new();
    let mut home = crate::fake::windows()[1].clone();
    home.active = true;
    desktop.tell(Input::WindowChanged(home.clone()));
    desktop.press("Super");
    home.active = false;
    desktop.tell(Input::WindowChanged(home));
    // Closed and opened again, before the compositor has said that Home is active again.
    desktop.press("Super");
    desktop.search_for("new f");
    assert_eq!(
        desktop.rows(),
        ["New folder | Doma Explorer, File | Commands"]
    );

    desktop.tell(Input::WindowClosed(2));
    desktop.search_for("new f");
    assert_eq!(desktop.rows(), [] as [&str; 0]);
}

#[test]
fn other_words_and_slips_lead_there_too() {
    let mut desktop = Desktop::new();
    let mut first = |typed: &str| {
        desktop.search_for(typed);
        desktop.rows().first().cloned().unwrap_or_default()
    };
    assert_eq!(first("browser"), "Firefox | Apps");
    // Under both of its names.
    for typed in ["explorer", "exp", "doma ex"] {
        assert_eq!(first(typed), "Doma Explorer | Apps", "{typed}");
    }
    // Each tab of Display Properties, under the names that people know it by.
    for (typed, name) in [
        ("monitor", "Displays"),
        ("displays", "Displays"),
        ("background", "Wallpaper"),
        ("appearance", "Appearance"),
        ("screen saver", "Screen saver"),
        ("lock screen", "Lock screen"),
        ("night light", "Night light"),
    ] {
        let expected = format!("{name} | Control Panel, Display Properties | Control Panel");
        assert_eq!(first(typed), expected, "{typed}");
    }
    for typed in ["stay awake", "presentation", "caffeine", "don't sleep"] {
        let expected = "Stay awake | Control Panel, Power Options | Control Panel";
        assert_eq!(first(typed), expected, "{typed}");
    }
    assert_eq!(first("blendr"), "Blender | Apps");
    assert_eq!(first("commit"), "Your changes | Apps");
    // What people type who don't know what the window is called.
    let mut leads_to = |typed: &str, window: &str| {
        desktop.search_for(typed);
        let rows = desktop.rows();
        assert!(rows.iter().any(|row| row.contains(window)), "{typed}");
    };
    for typed in ["screensaver", "slideshow", "auto lock"] {
        leads_to(typed, "Display Properties");
    }
    for typed in [
        "close lid",
        "screen off",
        "turn off screen",
        "screen timeout",
        "battery saver",
        "power saver",
        "save power",
        "power plan",
        "power scheme",
        "power mode",
        "performance",
        "balanced",
        "charge",
        "charging",
        "charge limit",
        "stop charging",
        "low battery",
        "brightness",
        "dim",
    ] {
        leads_to(typed, "Power Options");
    }
    let mut first = |typed: &str| {
        desktop.search_for(typed);
        desktop.rows().first().cloned().unwrap_or_default()
    };
    assert_eq!(
        first("projects blue"),
        "blueprints | Projects | Folders and files"
    );
}

#[test]
fn what_is_temporary_is_marked() {
    let mut desktop = Desktop::new();
    let mut temporary = |typed: &str| {
        desktop.search_for(typed);
        desktop.model.rows()[0].temporary
    };
    assert!(temporary("ideas"));
    assert!(temporary("shopping"));
    assert!(temporary("scratch"));
    assert!(!temporary("projects"));
    assert!(!temporary("storyboard"));
}

#[test]
fn folders_have_the_icons_that_explorer_gives_them() {
    let mut desktop = Desktop::new();
    let mut icon = |typed: &str| {
        desktop.search_for(typed);
        desktop.model.rows()[0].picture.clone()
    };
    assert_eq!(icon("projects"), Picture::look("projects"));
    assert_eq!(icon("sketch"), Picture::look("folder"));
}

#[test]
fn without_the_profile_nothing_is_called_temporary() {
    let mut desktop = Desktop::with(Model::new(None, Notation::Point));
    desktop.search_for("shopping");
    assert!(!desktop.model.rows()[0].temporary);
}

#[test]
fn a_window_whose_app_nobody_knows_has_a_name() {
    let mut desktop = Desktop::new();
    desktop.tell(Input::Windows(vec![Window {
        id: 9,
        app: "org.example.sculptor".into(),
        title: " \n ".into(),
        active: true,
        dialog: false,
    }]));
    desktop.search_for("sculp");
    assert_eq!(desktop.rows()[0], "Sculptor | Open windows");
}

#[test]
fn there_are_never_more_rows_than_fit() {
    let mut desktop = Desktop::new();
    for n in 0..200 {
        desktop.files.push((format!("~/robot-{n}"), false));
    }
    desktop.search_for("robot");
    // Two lines are for the first, one is for the heading.
    assert_eq!(desktop.rows().len(), LINES - 2);
    // Very long text finds nothing, and does no harm.
    desktop.tell(Input::Type("ü".repeat(100_000)));
    assert_eq!(desktop.model.status(), Status::Nothing);
}

// ---- Opening and closing ----

#[test]
fn a_tap_opens_and_another_one_closes() {
    let mut desktop = Desktop::new();
    desktop.press("Super");
    assert!(desktop.model.is_open());
    desktop.type_text("bl");
    desktop.press("Super");
    assert!(!desktop.model.is_open());
    desktop.press("Super");
    assert_eq!(desktop.model.typed(), "", "it starts empty each time");
    desktop.press("Escape");
    assert!(!desktop.model.is_open());
    desktop.press("Escape");
    assert_eq!(desktop.done, []);
}

#[test]
fn a_locked_session_has_no_search() {
    let mut desktop = Desktop::new();
    desktop.search_for("bl");
    desktop.tell(Input::Locked(true));
    assert!(!desktop.model.is_open());
    desktop.press("Super");
    assert!(!desktop.model.is_open());
    desktop.tell(Input::Locked(false));
    desktop.press("Super");
    assert!(desktop.model.is_open());
}

#[test]
fn nothing_happens_while_it_is_closed() {
    let mut desktop = Desktop::new();
    for input in [
        Input::Choose(None),
        Input::Choose(Some(3)),
        Input::Move(1),
        Input::Point(0),
        Input::Type("bl".into()),
    ] {
        desktop.tell(input);
    }
    assert!(!desktop.model.is_open());
    assert_eq!(desktop.model.typed(), "");
    assert_eq!(desktop.done, []);
}

// ---- Choosing ----

#[test]
fn the_arrows_go_around() {
    let mut desktop = Desktop::new();
    desktop.search_for("bl");
    desktop.press("Up");
    assert_eq!(desktop.model.at(), 5);
    desktop.press("Down");
    desktop.press("Down");
    desktop.press("Down");
    assert_eq!(desktop.model.at(), 2);
    desktop.press("Return");
    assert_eq!(
        desktop.done,
        [opened(
            "settings",
            &["doma:settings/bluetooth"],
            "Control Panel"
        )]
    );
}

#[test]
fn the_pointer_chooses_what_it_is_over() {
    let mut desktop = Desktop::new();
    desktop.search_for("bl");
    desktop.tell(Input::Point(3));
    assert_eq!(desktop.model.at(), 3);
    desktop.tell(Input::Point(99));
    assert_eq!(desktop.model.at(), 3);
    desktop.tell(Input::Choose(Some(1)));
    assert_eq!(desktop.done, [Effect::ShowWindow(7)]);
}

#[test]
fn another_letter_starts_at_the_top_again() {
    let mut desktop = Desktop::new();
    desktop.search_for("bl");
    desktop.press("Down");
    desktop.type_text("o");
    assert_eq!(desktop.model.at(), 0);
}

#[test]
fn it_learns() {
    let mut desktop = Desktop::new();
    for _ in 0..2 {
        desktop.search_for("bl");
        let at = desktop.rows().iter().position(|r| r.starts_with("blocks"));
        desktop.tell(Input::Choose(at));
    }
    desktop.search_for("bl");
    assert_eq!(
        desktop.rows()[0],
        "blocks.blend | Projects | Folders and files"
    );
    assert_eq!(desktop.rows()[1], "Blender | Apps");

    // And what is opened most is there before anything is typed.
    desktop.search_for("settings");
    desktop.press("Return");
    desktop.search_for("");
    assert_eq!(desktop.rows()[0], "Control Panel | Apps");
}

// ---- Others are slow, refuse or vanish ----

#[test]
fn calc_leads_to_the_calculator() {
    let mut desktop = Desktop::new();
    desktop.search_for("calc");
    assert_eq!(desktop.rows()[0], "Calculator | Apps");
    desktop.press("Return");
    assert_eq!(desktop.done, [opened("calculator", &[], "Calculator")]);
}

#[test]
fn people_find_the_terminal_by_the_names_it_has_elsewhere() {
    let mut desktop = Desktop::new();
    for words in ["terminal", "console", "command prompt", "cmd", "shell"] {
        desktop.search_for(words);
        assert_eq!(desktop.rows()[0], "Terminal | Apps", "{words}");
    }
    desktop.press("Return");
    assert_eq!(desktop.done, [opened("terminal", &[], "Terminal")]);
}

#[test]
fn apps_and_settings_wait_for_nobody() {
    let mut desktop = Desktop::new();
    desktop.manner = Manner::Silent;
    desktop.search_for("bl");
    assert_eq!(
        desktop.rows(),
        [
            "Blender | Apps",
            "Blender | Open windows",
            "Bluetooth | Control Panel | Control Panel"
        ]
    );
    desktop.press("Return");
    assert_eq!(desktop.done, [opened("blender", &[], "Blender")]);
}

#[test]
fn late_answers_to_earlier_text_dont_count() {
    let mut desktop = Desktop::new();
    desktop.manner = Manner::Late;
    desktop.search_for("bl");
    // The commands, and the answer for "b".
    assert!(desktop.answer() && desktop.answer());
    assert_eq!(desktop.rows().len(), 3);
    assert!(desktop.answer());
    assert_eq!(desktop.rows().len(), 6);
    assert!(!desktop.answer());
}

#[test]
fn rows_dont_flicker_while_typing() {
    let mut desktop = Desktop::new();
    desktop.search_for("bl");
    desktop.manner = Manner::Late;
    desktop.type_text("u");
    // The files for "bl" that still fit are there before the answer for "blu".
    assert_eq!(
        desktop.rows()[1],
        "blueprints | Projects | Folders and files"
    );
}

#[test]
fn the_chosen_row_stays_when_files_join() {
    let mut desktop = Desktop::new();
    desktop.files.push(("~/bluetooth".into(), false));
    desktop.manner = Manner::Late;
    desktop.search_for("bluet");
    desktop.press("Down");
    desktop.press("Up");
    while desktop.answer() {}
    let chosen = &desktop.model.rows()[desktop.model.at()];
    assert_eq!(chosen.name, "Bluetooth");
}

#[test]
fn return_can_be_faster_than_the_files() {
    let mut desktop = Desktop::new();
    desktop.manner = Manner::Late;
    desktop.search_for("storyb");
    assert_eq!(desktop.model.status(), Status::Waiting);
    desktop.press("Return");
    assert!(desktop.model.is_open());
    while desktop.answer() {}
    let path = "~/Projects/film/storyboard.pdf";
    assert_eq!(
        desktop.done,
        [opened("explorer", &[path], "storyboard.pdf")]
    );
    assert!(!desktop.model.is_open());
}

#[test]
fn a_guess_waits_for_the_files_but_not_forever() {
    // "story" is in History, too. But nobody who types it means that.
    let mut desktop = Desktop::new();
    desktop.manner = Manner::Late;
    desktop.search_for("story");
    assert_eq!(desktop.rows(), ["History | Apps"]);
    desktop.press("Return");
    assert!(desktop.model.is_open());
    while desktop.answer() {}
    let path = "~/Projects/film/storyboard.pdf";
    assert_eq!(
        desktop.done.pop(),
        Some(opened("explorer", &[path], "storyboard.pdf"))
    );

    desktop.manner = Manner::Silent;
    desktop.search_for("story");
    desktop.press("Return");
    desktop.press("Return");
    assert_eq!(desktop.done, [opened("history", &[], "History")]);
}

#[test]
fn an_early_return_opens_nothing_once_the_text_is_another_one() {
    let mut desktop = Desktop::new();
    desktop.manner = Manner::Late;
    desktop.search_for("story");
    desktop.press("Return");
    desktop.type_text("b");
    while desktop.answer() {}
    assert_eq!(desktop.done, []);
    assert!(desktop.model.is_open());
}

#[test]
fn files_can_be_left_alone() {
    let mut desktop = Desktop::new();
    let switch = |index| Input::Profile {
        keep: crate::fake::keep(),
        apps: Vec::new(),
        index,
    };
    desktop.search_for("bl");
    desktop.tell(switch(false));
    assert_eq!(desktop.done.pop(), Some(Effect::Index(false)));
    assert_eq!(desktop.rows().len(), 3);
    desktop.type_text("ocks");
    assert_eq!(desktop.model.status(), Status::Nothing);
    desktop.tell(switch(true));
    assert_eq!(desktop.done.pop(), Some(Effect::Index(true)));
    assert_eq!(
        desktop.rows(),
        ["blocks.blend | Projects | Folders and files"]
    );
}

#[test]
fn it_says_when_it_hasnt_seen_everything_yet() {
    let mut desktop = Desktop::new();
    desktop.complete = false;
    desktop.search_for("zebra");
    assert_eq!(desktop.model.status(), Status::Looking);
    desktop.complete = true;
    desktop.search_for("zebra");
    assert_eq!(desktop.model.status(), Status::Nothing);
    // Nothing to open is no reason to go away.
    desktop.press("Return");
    assert!(desktop.model.is_open());
}

#[test]
fn a_window_can_close_while_it_is_found() {
    let mut desktop = Desktop::new();
    desktop.search_for("bl");
    desktop.press("Down");
    desktop.tell(Input::WindowClosed(7));
    assert_eq!(
        desktop.rows()[1],
        "Bluetooth | Control Panel | Control Panel"
    );
    assert_eq!(desktop.model.at(), 0);
    // The app in front is gone, and its commands with it.
    desktop.tell(Input::Commands {
        request: 1,
        commands: crate::fake::files_commands(),
    });
    desktop.tell(Input::Type("new folder".into()));
    assert_eq!(desktop.rows(), [] as [&str; 0]);
}

#[test]
fn what_doesnt_open_is_said() {
    let mut desktop = Desktop::new();
    desktop.tell(Input::Failed {
        name: "Blender".into(),
        why: "\"blender\" isn't installed, so it can't be opened.".into(),
    });
    let tell = Effect::Tell {
        title: "Blender didn't open".into(),
        text: "\"blender\" isn't installed, so it can't be opened.".into(),
    };
    assert_eq!(desktop.done, [tell]);
}

#[test]
fn an_empty_desktop_is_enough() {
    // Nothing has answered yet: no apps, no windows, no profile.
    let mut model = Model::new(None, Notation::Point);
    model.handle(Input::Toggle, NOW);
    let names: Vec<&str> = model.rows().iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        ["Doma Explorer", "Terminal", "Software", "Control Panel"]
    );
    model.handle(Input::Type("wall".into()), NOW);
    assert_eq!(model.rows()[0].kind, Kind::Setting);
}

// ---- State ----

#[test]
fn it_goes_on_where_it_was() {
    let mut desktop = Desktop::new();
    desktop.search_for("blo");
    desktop.press("Return");
    desktop.search_for("bl");
    let saved = desktop.model.save();

    let mut again = Desktop::with(Model::new(Some(&saved), Notation::Point));
    let effects = again.model.begin(NOW);
    again.take(effects);
    again.furnish();
    assert!(again.model.is_open());
    assert_eq!(again.model.typed(), "bl");
    assert_eq!(again.rows(), desktop.rows());
    assert_eq!(again.model.save(), saved);
}

#[test]
fn it_doesnt_open_by_itself_the_next_day() {
    let mut desktop = Desktop::new();
    desktop.search_for("bl");
    let mut model = Model::new(Some(&desktop.model.save()), Notation::Point);
    assert_eq!(model.begin(NOW + 86_400), []);
    assert!(!model.is_open());
    assert_eq!(model.typed(), "");
}

#[test]
fn a_file_from_another_version_does_no_harm() {
    for saved in [
        serde_json::json!(null),
        serde_json::json!([1, 2]),
        serde_json::json!({"open": 5, "learned": {"a": 1}, "new": true}),
    ] {
        let model = Model::new(Some(&saved), Notation::Point);
        assert!(!model.is_open());
    }
}

#[test]
fn the_names_in_doma_keys_are_there_only_while_it_is_open() {
    let keys = |names: &[&str]| {
        let entry = |name: &&str| Entry {
            name: (*name).into(),
            about: "sam".into(),
            picture: "browser",
            words: vec!["--page=items".into(), format!("--entry={name}")],
        };
        Input::Entries(names.iter().map(entry).collect())
    };
    let mut desktop = Desktop::new();
    desktop.search_for("bank");
    desktop.tell(keys(&["Bank", "Library"]));
    assert_eq!(desktop.rows(), ["Bank | sam | Doma Keys"]);
    desktop.press("Return");
    assert_eq!(
        desktop.done,
        [opened(
            "keys",
            &["--page=items", "--entry=Bank"],
            "Doma Keys"
        )]
    );
    // Which one was chosen isn't on the disk.
    assert!(!desktop.model.save().to_string().contains("Bank"));
    // One that comes too late, after it was closed.
    desktop.tell(keys(&["Bank"]));
    desktop.search_for("bank");
    assert!(desktop.rows().is_empty());
}
