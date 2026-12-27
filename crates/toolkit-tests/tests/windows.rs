//! Windows, menus, input and scale in Doma's compositor.

mod stage;

use doma_compositor::seat::RIGHT;
use doma_desktop::{Client, ClientEvent, ToCompositor, ToProgram};
use stage::Stage;

const ALT: u32 = 56;
const TAB: u32 = 15;
const K: u32 = 37;
const N: u32 = 49;
const ESC: u32 = 1;
const RETURN: u32 = 28;
const DOWN: u32 = 108;
const F10: u32 = 68;

#[test]
fn a_window_opens_in_its_size_and_looks_as_in_the_harness() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    let (.., width, height) = stage.place("Sample").expect("the window is open");
    assert_eq!((width, height), (400, 300));

    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("harness.png");
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_doma-toolkit-tests"))
        .arg(&file)
        .status()
        .unwrap();
    assert!(status.success());
    let expected = image::open(&file).unwrap().to_rgba8();
    let shown = stage.picture_of("Sample");
    assert_eq!((shown.width, shown.height), expected.dimensions());
    let most = shown
        .pixels
        .iter()
        .zip(expected.as_raw())
        .map(|(a, b)| a.abs_diff(*b))
        .max();
    assert!(most <= Some(3), "the pictures differ by {most:?}");
    drop(app);
}

#[test]
fn a_click_and_a_key_reach_the_app_and_change_the_picture() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.click("sample.add");
    app.click("sample.add");
    assert_eq!(app.node("sample.clicks").name, "2");
    app.press(&[ALT, K]);
    let (.., width, height) = stage.place("Sure?").expect("the question is open");
    assert_eq!(width, 260);
    assert!((60..200).contains(&height), "{height}");
    app.press(&[ESC]);
    assert_eq!(stage.place("Sure?"), None);
    assert!(app.repaint("main").largest_difference <= 2);
}

#[test]
fn a_menu_opens_below_its_title_and_does_what_it_says() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.click("sample.menu.file");
    assert_eq!(app.node("sample.menu.file").expanded, Some(true));
    let title = app.node("sample.menu.file").bounds;
    let item = app.node("sample.second-window").bounds;
    assert!(item.y >= title.y + title.height && item.x < title.x + 20.0);
    app.click("sample.second-window");
    assert!(!app.has("sample.second-window"), "the menu is closed");
    assert!(stage.place("Second").is_some());
    // The new window has the keyboard. A click gives it back to the first one, and the shortcut works there.
    stage.put("Second", 750, 500);
    app.click("sample.add");
    app.press(&[ALT, N]);
    assert_eq!(stage.place("Second"), None);
}

#[test]
fn a_menu_works_with_keys_alone_and_goes_away_with_escape() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.press(&[F10]);
    assert!(app.has("sample.ask"));
    app.press(&[ESC]);
    assert!(!app.has("sample.ask"));
    app.press(&[F10]);
    app.press(&[DOWN]);
    app.press(&[RETURN]);
    assert!(stage.place("Second").is_some());
}

#[test]
fn a_tap_on_alt_goes_to_the_menus_and_a_switch_of_windows_does_not() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.press(&[ALT]);
    assert!(app.has("sample.ask"));
    app.press(&[ALT]);
    assert!(!app.has("sample.ask"));
    // The compositor keeps Tab for itself. With one window, the same one has the keyboard afterwards.
    app.press(&[ALT, TAB]);
    assert!(!app.has("sample.ask"));
}

#[test]
fn a_right_click_selects_and_opens_the_menu_of_the_row() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.click_with("sample.row.3", RIGHT);
    assert!(app.node("sample.row.3").selected);
    assert!(app.has("sample.choose"));
    app.click("sample.choose");
    assert_eq!(app.node("sample.chosen").name, "sample.choose sample.row.3");
}

#[test]
fn a_menu_opened_by_name_needs_no_click_and_a_click_elsewhere_closes_it() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.ask(|request| ToProgram::Invoke {
        request,
        window: "main".into(),
        id: "sample.row.2".into(),
        action: "show-context-menu".into(),
        value: None,
    })
    .unwrap();
    app.sync();
    assert!(app.has("sample.choose"));
    app.click("sample.add");
    assert!(!app.has("sample.choose"));
    assert_eq!(
        app.node("sample.clicks").name,
        "0",
        "that click only closed"
    );
}

#[test]
fn a_row_far_away_can_be_found_by_name() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    assert!(!app.has("sample.row.7777"));
    app.ask(|request| ToProgram::Invoke {
        request,
        window: "main".into(),
        id: "sample.list".into(),
        action: "scroll-into-view".into(),
        value: Some("Row 7777".into()),
    })
    .unwrap();
    app.sync();
    app.click("sample.row.7777");
    assert!(app.node("sample.row.7777").selected);
    assert!(app.repaint("main").largest_difference <= 2);
}

#[test]
fn text_goes_from_one_program_to_another() {
    let stage = Stage::new("1000x700");
    let app = stage.start();
    app.click("sample.add");
    app.click("sample.copy");
    app.click("sample.paste");
    app.idle();
    assert_eq!(
        app.node("sample.chosen").value.as_deref(),
        Some("clicks: 1")
    );
}

#[test]
fn a_window_is_sharp_at_every_scale() {
    for (display, scale) in [("1500x1050*1.5", 1.5), ("2000x1400*2", 2.0)] {
        let stage = Stage::new(display);
        let app = stage.start();
        let shown = stage.picture_of("Sample");
        let expected = (400.0 * scale, 300.0 * scale);
        assert_eq!((f64::from(shown.width), f64::from(shown.height)), expected);
        app.click("sample.add");
        assert_eq!(app.node("sample.clicks").name, "1");
        assert!(app.repaint("main").largest_difference <= 2);
    }
}

/// The menu "Window" with the real `desktop.sock`, asked for its commands and told to run them as Search does.
#[test]
fn search_finds_and_uses_the_commands_of_a_window() {
    let stage = Stage::with_its_own_desktop("1000x700");
    let _app = stage.spawn("sample", "main", &[]);
    stage.until("the window has the keyboard", |state| {
        state.windows.wm.windows().any(|info| info.active)
    });
    let id = stage.call(|state| {
        let own = state.windows.wm.windows().next();
        own.map(|info| info.id.0).expect("the window")
    });

    let path = stage.call(|state| state.desktop.path().map(std::path::Path::to_owned));
    let mut search = Client::connect_to(&path.expect("a socket"), "search", "test").unwrap();
    search.send(&ToCompositor::Commands { request: 1, id });
    let list = loop {
        stage::readable(&search);
        let answer = search.dispatch().into_iter().find_map(|event| match event {
            ClientEvent::Line(ToProgram::Done(done)) => Some(done.into_result()),
            _ => None,
        });
        if let Some(answer) = answer {
            break answer.unwrap()["list"].clone();
        }
    };
    let find = |id: &str| {
        let list = list.as_array().unwrap();
        list.iter().find(|command| command["id"] == id).cloned()
    };
    let minimize = find("sample.minimize").expect("the command");
    assert_eq!(
        (&minimize["menu"], &minimize["keys"]),
        (&"Window".into(), &"Alt+M".into())
    );
    assert!(find("sample.more.two").is_some());

    let run = |search: &mut Client, command: &str| {
        search.send(&ToCompositor::RunCommand {
            id,
            command: command.into(),
        });
    };
    run(&mut search, "sample.maximize");
    stage.until("it is maximized", |state| {
        state.windows.wm.windows().any(|info| info.maximized)
    });
    run(&mut search, "sample.minimize");
    stage.until("it is minimized", |state| {
        state.windows.wm.windows().any(|info| info.minimized)
    });
}

#[test]
fn an_app_can_go_on_with_the_next_desktop() {
    let (first, second) = (Stage::new("1000x700"), Stage::new("1000x700"));
    let folder = tempfile::tempdir().expect("a folder");
    let link = folder.path().join("run");
    let app = first.start_through(&link);
    app.click("sample.add");
    app.click("sample.add");
    let program = app.pid();
    let (.., width, height) = first.place("Sample").expect("it shows");
    first.resize("Sample", width + 60, height + 40);
    app.sync();
    let child = app.leave();
    second.stand_at(&link);
    drop(first);

    let app = second.take_over(child);
    assert_eq!(app.pid(), program);
    assert_eq!(app.node("sample.clicks").name, "2");
    let place = second.place("Sample").expect("it shows on the next one");
    assert_eq!((place.2, place.3), (width + 60, height + 40));
    app.click("sample.add");
    app.press(&[ALT, K]);
    assert_eq!(app.node("sample.clicks").name, "3");
    assert!(second.place("Sure?").is_some());
    assert!(app.repaint("main").largest_difference <= 2);
}
