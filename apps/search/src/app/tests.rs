//! The window as a person uses it: with real keys and a real pointer, through layout and hit test.

use super::*;
use crate::fake::{self, FakeAround, Manner, Opened};
use doma_desktop::Done;
use doma_screens::protocol;
use doma_toolkit::{Harness, MouseButton};

type Window = Harness<Search<FakeAround>>;

fn closed() -> (Window, FakeAround) {
    let around = FakeAround::default();
    let own = around.clone();
    let mut app = Harness::new(APP, move |start: Start, cx: &mut Cx<Msg>| {
        Search::new(own.clone(), Notation::Point, &start, cx)
    });
    app.from_desktop(&windows());
    (app, around)
}

fn windows() -> ToProgram {
    let list = fake::windows().into_iter().map(|w| protocol::Window {
        id: w.id,
        app: w.app,
        title: w.title,
        bounds: protocol::Rect::default(),
        shadow: None,
        title_bar: protocol::Rect::default(),
        active: w.active,
        visible: true,
        pid: None,
        has_tree: false,
        parent: None,
        minimized: false,
        maximized: false,
        attention: false,
        silent: false,
        icon: None,
        display: None,
    });
    ToProgram::Windows {
        list: list.collect(),
    }
}

fn open() -> (Window, FakeAround) {
    let (mut app, around) = closed();
    around.ask(&mut app, Input::Toggle);
    (app, around)
}

#[test]
fn it_goes_on_with_what_was_typed_in_the_main_menu() {
    let (mut app, around) = closed();
    around.ask(
        &mut app,
        Input::Begin {
            typed: "b".into(),
            display: None,
        },
    );
    app.type_text("le");
    assert_eq!(app.node(ids::INPUT).value.as_deref(), Some("ble"));
}

#[test]
fn only_the_search_opened_from_start_uses_its_display() {
    let (mut app, around) = closed();
    let display = |app: &Window| {
        let doma_toolkit::Kind::Bar(bar) = &app.windows()[0].kind else {
            panic!("Search has to be a bar");
        };
        bar.display.clone()
    };
    let begin = || Input::Begin {
        typed: "b".into(),
        display: Some("Dock".into()),
    };
    around.ask(
        &mut app,
        Input::Displays(vec!["Panel".into(), "Dock".into()]),
    );
    around.ask(&mut app, begin());
    assert_eq!(display(&app).as_deref(), Some("Dock"));
    app.press("Escape");
    around.ask(&mut app, Input::Toggle);
    assert_eq!(display(&app), None);
    app.press("Escape");
    around.ask(&mut app, begin());
    around.ask(&mut app, Input::Displays(vec!["Panel".into()]));
    assert!(app.windows().is_empty());
    // A request that was already on its way mustn't wait for the missing display.
    around.ask(&mut app, begin());
    assert_eq!(display(&app), None);
}

fn told(app: &mut Window) -> Vec<ToCompositor> {
    std::mem::take(&mut app.told_desktop)
}

fn opened(app: &str, files: &[&str]) -> Vec<Opened> {
    vec![Opened {
        app: app.into(),
        files: files.iter().map(|f| (*f).into()).collect(),
    }]
}

/// Saves a picture for whoever wants to look: `DOMA_PICTURES=/some/folder`.
fn look(app: &mut Window, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let path = PathBuf::from(folder).join(format!("{name}.png"));
        app.save_picture(path).unwrap();
    }
}

fn rows(app: &Window) -> Vec<protocol::Node> {
    let mut rows = app.node(ids::RESULTS).children;
    rows.retain(|row| row.id.starts_with("search.result."));
    rows
}

fn names(app: &Window) -> Vec<String> {
    rows(app).into_iter().map(|row| row.name).collect()
}

fn chosen(app: &Window) -> usize {
    let rows = rows(app);
    let at: Vec<usize> = (0..rows.len()).filter(|at| rows[*at].selected).collect();
    assert_eq!(at.len(), 1, "one row is chosen");
    at[0]
}

#[test]
fn a_tap_opens_it_and_one_can_type_at_once() {
    let (mut app, around) = open();
    assert!(app.node(ids::INPUT).focused);
    look(&mut app, "empty");
    app.type_text("bl");
    assert_eq!(app.node(ids::INPUT).value.as_deref(), Some("bl"));
    assert_eq!(
        names(&app),
        [
            "Blender",
            "Blender",
            "Bluetooth",
            "blueprints",
            "blocks.blend",
            "robot.blend"
        ]
    );
    look(&mut app, "bl");
    app.set_scale(2.0);
    look(&mut app, "bl-2x");
    app.set_scale(1.0);
    assert!(app.repaint(ids::SEARCH).1 <= 2);

    around.ask(&mut app, Input::Toggle);
    assert!(app.windows().is_empty());
    assert!(!app.has_quit());
}

#[test]
fn the_keyboard_does_everything() {
    let (mut app, around) = open();
    app.type_text("bl");
    app.press("Down");
    app.press("Down");
    assert_eq!(chosen(&app), 2);
    app.press("Up");
    assert_eq!(chosen(&app), 1);
    app.press("Up");
    app.press("Up");
    assert_eq!(chosen(&app), 5);
    look(&mut app, "last");
    app.press("Return");
    assert!(app.windows().is_empty());
    let robot = "~/Projects/film/robot.blend";
    assert_eq!(around.opened(), opened("explorer", &[robot]));

    around.ask(&mut app, Input::Toggle);
    app.press("Escape");
    assert!(app.windows().is_empty());
}

#[test]
fn a_click_opens() {
    let (mut app, around) = open();
    app.type_text("bl");
    app.click(&ids::result(2));
    assert!(app.windows().is_empty());
    assert_eq!(
        around.opened(),
        opened("settings", &["doma:settings/bluetooth"])
    );
}

#[test]
fn a_click_elsewhere_closes_it() {
    let (mut app, around) = open();
    app.type_text("bl");
    app.leave_window(ids::SEARCH);
    assert!(app.windows().is_empty());
    assert_eq!(around.opened(), []);
}

#[test]
fn a_resting_pointer_chooses_nothing() {
    let (mut app, _) = open();
    // It happens to be where the third row will be.
    app.move_to(300.0, 208.0);
    app.type_text("bl");
    assert_eq!(chosen(&app), 0);
    app.move_to(300.0, 209.0);
    assert_eq!(chosen(&app), 2);
    // Typing goes on, whatever the pointer did.
    app.type_text("u");
    assert_eq!(app.node(ids::INPUT).value.as_deref(), Some("blu"));
    assert_eq!(chosen(&app), 0);
}

#[test]
fn pressing_a_row_and_changing_ones_mind() {
    let (mut app, _) = open();
    app.type_text("bl");
    app.hover(&ids::result(1));
    app.press_button(MouseButton::Left);
    app.move_to(300.0, 500.0);
    app.release_button(MouseButton::Left);
    assert_eq!(app.windows().len(), 1);
    assert!(app.node(ids::INPUT).focused);
}

#[test]
fn a_sum_goes_to_the_clipboard() {
    let (mut app, _) = open();
    app.type_text("12*7");
    assert_eq!(names(&app), ["84"]);
    assert_eq!(app.node(&ids::result(0)).value.as_deref(), Some("sum"));
    look(&mut app, "sum");
    app.press("Return");
    assert_eq!(app.clipboard(), "84");
}

#[test]
fn windows_and_commands_go_through_the_compositor() {
    let (mut app, around) = open();
    app.type_text("harbor mus");
    told(&mut app);
    app.press("Return");
    let show = ToCompositor::Window {
        id: 1,
        action: WindowAction::Activate,
    };
    assert!(told(&mut app).contains(&show));

    let mut home = windows();
    if let ToProgram::Windows { list } = &mut home {
        list.iter_mut().for_each(|w| w.active = w.id == 2);
    }
    app.from_desktop(&home);
    told(&mut app);
    around.ask(&mut app, Input::Toggle);
    let asked = told(&mut app).into_iter().find_map(|line| match line {
        ToCompositor::Commands { request, id: 2 } => Some(request),
        _ => None,
    });
    let list = Commands {
        list: vec![doma_desktop::Command {
            id: "explorer.new-folder".into(),
            name: "New folder".into(),
            menu: "File".into(),
            keys: Some("Alt+N".into()),
        }],
    };
    let answer = Done::new(asked.expect("Search asks for the commands"), Ok(list));
    app.from_desktop(&ToProgram::Done(answer));
    app.type_text("new f");
    assert_eq!(names(&app), ["New folder"]);
    look(&mut app, "command");
    app.press("Return");
    let run = ToCompositor::RunCommand {
        id: 2,
        command: "explorer.new-folder".into(),
    };
    assert!(told(&mut app).contains(&run));
}

#[test]
fn nothing_and_not_yet_look_different() {
    let (mut app, around) = open();
    around.set_looking();
    app.type_text("zebra");
    assert_eq!(app.node(ids::STATUS).value.as_deref(), Some("looking"));
    look(&mut app, "looking");
    app.press("Ctrl+A");
    app.type_text("blue");
    assert_eq!(app.node(ids::HINT).name, "Still looking through your files");

    let (mut app, _) = open();
    app.type_text("zebra");
    assert_eq!(app.node(ids::STATUS).value.as_deref(), Some("nothing"));
    assert_eq!(app.node(ids::STATUS).name, "Nothing found");
    look(&mut app, "nothing");
}

#[test]
fn the_window_keeps_its_height_while_files_are_on_their_way() {
    let (mut app, around) = open();
    around.set_manner(Manner::Late);
    app.type_text("storyboar");
    let height = app.size_of(ids::SEARCH).1;
    around.answer();
    app.settle();
    assert_eq!(names(&app), ["storyboard.pdf"]);
    assert_eq!(app.size_of(ids::SEARCH).1, height);
}

#[test]
fn very_long_names_stay_in_the_window() {
    let (mut app, around) = open();
    let long = "a-very-long-name-".repeat(12);
    let mut list = fake::installed();
    list[0].name = format!("Blender {long}");
    around.tell(Input::Apps(list));
    app.settle();
    app.type_text("blend");
    let row = app.node(&ids::result(0));
    let size = app.size_of(ids::SEARCH);
    assert_eq!(size.0, 420.0);
    let right = row.children.iter().map(|c| c.bounds.x + c.bounds.width);
    assert!(right.fold(0.0, f64::max) <= 420.0);
    look(&mut app, "long-name");
    app.type_text(&"x".repeat(200));
    look(&mut app, "long");
    assert_eq!(app.size_of(ids::SEARCH).0, 420.0);
}

#[test]
fn what_doesnt_open_is_told() {
    let (mut app, around) = open();
    around.break_app("blender");
    app.type_text("blen");
    app.press("Return");
    app.wait();
    assert_eq!(around.notified()[0].0, "Blender didn't open");
}

#[test]
fn it_goes_on_after_a_restart() {
    let (mut app, _) = open();
    app.type_text("bl");
    app.restart();
    app.from_desktop(&windows());
    assert_eq!(app.node(ids::INPUT).value.as_deref(), Some("bl"));
    assert_eq!(names(&app).len(), 6);
    app.type_text("u");
    assert_eq!(names(&app)[0], "Bluetooth");
}

#[test]
fn a_locked_session_shows_nothing() {
    let (mut app, around) = open();
    app.from_desktop(&ToProgram::Lock {
        state: LockState::Covered,
    });
    assert!(app.windows().is_empty());
    around.ask(&mut app, Input::Toggle);
    assert!(app.windows().is_empty());
}

#[test]
fn nothing_happens_at_rest() {
    let (mut app, _) = open();
    app.type_text("bl");
    let before = app.counts();
    app.pass(std::time::Duration::from_secs(60));
    let after = app.counts();
    assert_eq!((before.frames, before.views), (after.frames, after.views));
}

#[test]
fn a_file_leads_to_its_folder() {
    let (mut app, around) = open();
    app.type_text("bl");
    let file = (0..names(&app).len())
        .find(|row| app.node(&ids::result(*row)).value.as_deref() == Some("file"))
        .expect("a file fits");
    app.right_click(&ids::result(file));
    let menu: Vec<String> = app.open_menu().into_iter().map(|item| item.text).collect();
    assert_eq!(menu, ["Open", "Open its folder"]);
    look(&mut app, "file-menu");
    app.click(&ids::its_folder(file));
    assert!(app.windows().is_empty());
    let opened = around.opened().pop().unwrap();
    assert_eq!(opened.app, "explorer");
    let files = opened.files;
    assert!(files[0].starts_with("doma:explorer/show/~/"), "{files:?}");
    // An app has no folder that anybody wants to see.
    around.ask(&mut app, Input::Toggle);
    app.type_text("blender");
    let first = app.node(&ids::result(0)).value;
    assert_eq!(first.as_deref(), Some("app"));
    app.right_click(&ids::result(0));
    assert!(app.open_menu().is_empty());
}
