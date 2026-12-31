//! What the fields promise: typing, selecting, the clipboard, undo, passwords, numbers, shortcuts, long texts and diffs.

#[path = "gallery/writing.rs"]
mod writing;

use doma_toolkit::*;
use writing::{APP, LOUD, Writing, heard};

fn page() -> Harness<Writing> {
    let app = Harness::new(APP, |_, _| Writing::default());
    heard();
    app
}

/// The page with the keyboard in a field and the cursor at its end.
fn writing_in(id: &str) -> Harness<Writing> {
    let mut app = page();
    app.click(id);
    app.press("End");
    heard();
    app
}

fn text_of(app: &Harness<Writing>, id: &str) -> String {
    app.node(id).value.unwrap_or_default()
}

fn copied(app: &mut Harness<Writing>) -> String {
    std::mem::take(app.clipboard())
}

/// What a person sees doesn't depend on how the picture came to be.
#[track_caller]
fn is_drawn_well(app: &mut Harness<Writing>, window: &str) {
    let (pixels, worst) = app.repaint(window);
    assert!(worst <= 2, "{pixels} pixels weren't drawn again");
}

#[test]
fn letters_arrive_one_by_one() {
    let mut app = writing_in("writing.search");
    app.type_text("Blé");
    assert_eq!(text_of(&app, "writing.search"), "Blé");
    let told: Vec<_> = heard().into_iter().map(|(_, what)| what).collect();
    assert_eq!(
        told,
        ["B", "Bl", "Blé"].map(|text| What::Change(Value::Text(text.into())))
    );
    is_drawn_well(&mut app, "fields");
}

#[test]
fn a_field_that_asks_for_it_says_when_the_keyboard_goes_elsewhere() {
    use std::{cell::RefCell, rc::Rc};
    struct Form(Rc<RefCell<Vec<String>>>);
    impl App for Form {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            let window = |key: &str| WindowSpec::new(key, key, 300.0, 200.0).min_size(300.0, 200.0);
            vec![window("form"), window("other")]
        }
        fn view(&self, _: &str, _: &ViewCx) -> View {
            column([
                text_field("form.address", "x").tells_leave(),
                text_field("form.name", "y"),
                button("form.done", "Done"),
            ])
        }
        fn event(&mut self, event: Event, _: &mut Cx<()>) {
            if event.what == What::Leave {
                self.0.borrow_mut().push(event.id);
            }
        }
        fn message(&mut self, _: (), _: &mut Cx<()>) {}
        fn save(&self) -> serde_json::Value {
            serde_json::Value::Null
        }
    }
    let info = AppInfo {
        id: "form",
        name: "Form",
    };
    let left = Rc::new(RefCell::new(Vec::new()));
    let told = left.clone();
    let mut app = Harness::new(info, move |_, _| Form(told.clone()));
    app.activate_window("form");
    app.click("form.address");
    assert!(left.borrow().is_empty());
    app.press("Tab");
    assert_eq!(*left.borrow(), ["form.address"]);
    // The other field didn't ask.
    app.press("Tab");
    assert_eq!(left.borrow().len(), 1);
    app.click("form.address");
    app.activate_window("other");
    assert_eq!(left.borrow().len(), 2);
}

#[test]
fn the_app_has_the_last_word_about_the_text() {
    LOUD.set(true);
    let mut app = writing_in("writing.search");
    app.type_text("abc");
    assert_eq!(text_of(&app, "writing.search"), "ABC");
    app.press("Left");
    app.type_text("x");
    app.type_text("y");
    assert_eq!(text_of(&app, "writing.search"), "ABXYC");
    LOUD.set(false);
}

#[test]
fn keys_move_the_cursor_and_select() {
    let mut app = writing_in("writing.name");
    app.press("Home");
    app.press("Shift+Ctrl+Right");
    app.press("Ctrl+C");
    let first = copied(&mut app);
    assert!(
        "studio-notes.txt".starts_with(&first) && !first.is_empty(),
        "{first}"
    );
    app.press("End");
    app.press("Shift+Left");
    app.press("Shift+Left");
    app.press("Shift+Left");
    app.press("Shift+Left");
    app.press("Alt+X");
    assert_eq!(copied(&mut app), ".txt");
    assert_eq!(text_of(&app, "writing.name"), "studio-notes");
    app.press("Ctrl+Backspace");
    assert_eq!(text_of(&app, "writing.name"), "studio-");
    app.press("Home");
    app.press("Delete");
    app.press("Ctrl+V");
    assert_eq!(
        text_of(&app, "writing.name"),
        "tudio-",
        "the clipboard is empty"
    );
    *app.clipboard() = ".txt\n".into();
    app.press("Ctrl+V");
    assert_eq!(text_of(&app, "writing.name"), ".txttudio-");
    app.press("Ctrl+A");
    app.type_text("x");
    assert_eq!(text_of(&app, "writing.name"), "x");
}

#[test]
fn a_letter_made_of_several_parts_is_one_step() {
    let mut app = writing_in("writing.search");
    *app.clipboard() = "ae\u{301}👩‍🚀b".into();
    app.press("Ctrl+V");
    for _ in 0..4 {
        app.press("Left");
    }
    app.type_text("!");
    assert_eq!(text_of(&app, "writing.search"), "!ae\u{301}👩‍🚀b");
    app.press("Right");
    app.press("Delete");
    assert_eq!(text_of(&app, "writing.search"), "!a👩‍🚀b");
    app.press("Delete");
    assert_eq!(text_of(&app, "writing.search"), "!ab");
}

#[test]
fn undo_takes_back_words_and_redo_brings_them() {
    let mut app = writing_in("writing.search");
    app.type_text("one two");
    app.press("Backspace");
    app.press("Backspace");
    assert_eq!(text_of(&app, "writing.search"), "one t");
    app.press("Ctrl+Z");
    assert_eq!(text_of(&app, "writing.search"), "one two");
    app.press("Alt+Z");
    assert_eq!(text_of(&app, "writing.search"), "one ");
    app.press("Ctrl+Z");
    assert_eq!(text_of(&app, "writing.search"), "");
    app.press("Ctrl+Shift+Z");
    app.press("Ctrl+Y");
    assert_eq!(text_of(&app, "writing.search"), "one two");
    app.press("Shift+Home");
    app.press("Ctrl+X");
    app.press("Ctrl+Z");
    app.press("Ctrl+C");
    assert_eq!(
        copied(&mut app),
        "one two",
        "what was selected is selected again"
    );
}

#[test]
fn the_mouse_selects_letters_words_and_everything() {
    let mut app = page();
    app.point_at("writing.address", 0.0, 0.5);
    app.press_button(MouseButton::Left);
    app.point_at("writing.address", 0.3, 0.5);
    app.release_button(MouseButton::Left);
    app.press("Ctrl+C");
    let part = copied(&mut app);
    let whole = text_of(&app, "writing.address");
    assert!(
        whole.starts_with(&part) && part.len() > 4 && part.len() < whole.len(),
        "{part}"
    );
    is_drawn_well(&mut app, "fields");
    // After the button is let go, the pointer only passes by.
    app.point_at("writing.address", 0.6, 0.5);
    app.press("Ctrl+C");
    assert_eq!(copied(&mut app), part);

    app.double_click("writing.address");
    app.press("Ctrl+C");
    let word = copied(&mut app);
    assert!(
        !word.is_empty() && !word.contains('\n') && word.split(' ').count() <= 2,
        "{word:?}"
    );
}

#[test]
fn a_field_that_gets_the_keyboard_by_tab_is_selected_and_typed_over() {
    let mut app = page();
    app.click("writing.name");
    app.press("Tab");
    assert!(app.node("writing.password").focused);
    app.press("Tab");
    app.press("Tab");
    assert!(app.node("writing.address").focused);
    app.type_text("x");
    assert_eq!(text_of(&app, "writing.address"), "x");
}

#[test]
fn a_new_name_is_typed_over_without_its_ending() {
    let mut app = page();
    app.press("Tab");
    assert!(app.node("writing.name").focused);
    app.type_text("harbor");
    assert_eq!(text_of(&app, "writing.name"), "harbor.txt");
}

#[test]
fn another_window_doesnt_change_what_is_selected() {
    let mut app = writing_in("writing.name");
    app.press("Home");
    app.press("Shift+Right");
    app.activate_window("diff");
    app.activate_window("fields");
    app.press("Ctrl+C");
    assert_eq!(copied(&mut app), "s");
}

#[test]
fn return_and_esc_reach_the_app() {
    let mut app = writing_in("writing.name");
    app.press("Return");
    app.press("Esc");
    let field = "writing.name".to_string();
    assert_eq!(
        heard(),
        [(field.clone(), What::Submit), (field, What::Cancel)]
    );
}

#[test]
fn a_password_stays_where_it_is() {
    let mut app = writing_in("writing.password");
    assert_eq!(text_of(&app, "writing.password"), "");
    app.type_text("Grün");
    let told = heard().pop().map(|(_, what)| what);
    assert_eq!(told, Some(What::Change(Value::Text("Grün".into()))));
    assert_eq!(text_of(&app, "writing.password"), "hidden");
    let tree = format!("{:?}{:?}", app.tree(), app.accesskit("fields"));
    assert!(!tree.contains("Grün"));
    app.press("Ctrl+A");
    app.press("Ctrl+C");
    app.press("Ctrl+X");
    assert_eq!(copied(&mut app), "");
    app.press("End");
    app.press("Backspace");
    app.press("Left");
    app.press("Backspace");
    let told = heard().pop().map(|(_, what)| what);
    assert_eq!(told, Some(What::Change(Value::Text("Gü".into()))));
    app.press("Ctrl+Z");
    assert!(heard().is_empty(), "no list of steps holds a password");
    is_drawn_well(&mut app, "fields");
}

/// **Show** beside a password makes it a usual field with the same ID. The dots before were three times as long as the letters.
#[test]
fn a_password_can_be_shown_while_somebody_types_it() {
    struct Form {
        text: String,
        shows: bool,
    }
    impl App for Form {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            vec![WindowSpec::new("form", "form", 300.0, 200.0).min_size(300.0, 200.0)]
        }
        fn view(&self, _: &str, _: &ViewCx) -> View {
            let field = match self.shows {
                true => text_field("form.password", self.text.as_str()),
                false => password_field("form.password", self.text.as_str()),
            };
            column([field.name("Password"), button("form.show", "Show")])
        }
        fn event(&mut self, event: Event, _: &mut Cx<()>) {
            match (event.id.as_str(), event.what) {
                ("form.password", What::Change(Value::Text(text))) => self.text = text,
                ("form.show", What::Activate) => self.shows = !self.shows,
                _ => {}
            }
        }
    }
    let info = AppInfo {
        id: "form",
        name: "Form",
    };
    let mut app = Harness::new(info, |_, _| Form {
        text: String::new(),
        shows: false,
    });
    app.click("form.password");
    app.type_text("half a horse");
    for value in ["half a horse", "hidden", "half a horse"] {
        app.click("form.show");
        assert_eq!(app.node("form.password").value.as_deref(), Some(value));
    }
    app.click("form.password");
    app.press("End");
    app.type_text("!");
    assert_eq!(
        app.node("form.password").value.as_deref(),
        Some("half a horse!")
    );
}

#[test]
fn the_menu_of_a_field_works_on_its_text() {
    let mut app = writing_in("writing.name");
    app.press("Ctrl+A");
    app.right_click("writing.name");
    let names: Vec<String> = app.open_menu().into_iter().map(|item| item.text).collect();
    assert_eq!(
        names,
        ["Undo", "", "Cut", "Copy", "Paste", "", "Select all"]
    );
    app.click("text.cut");
    assert_eq!(copied(&mut app), "studio-notes.txt");
    assert_eq!(text_of(&app, "writing.name"), "");
    *app.clipboard() = "new".into();
    app.right_click("writing.name");
    app.click("text.paste");
    assert_eq!(text_of(&app, "writing.name"), "new");
    assert!(
        heard().iter().all(|(id, _)| id == "writing.name"),
        "the app only hears about the text"
    );
}

#[test]
fn a_text_that_is_only_shown_can_be_copied_and_not_changed() {
    let mut app = page();
    app.click("writing.fixed");
    app.type_text("x");
    app.press("Backspace");
    *app.clipboard() = "y".into();
    app.press("Ctrl+V");
    app.press("Ctrl+A");
    app.press("Ctrl+C");
    assert_eq!(copied(&mut app), "SHA256:m3Yt9wQa");
    assert!(
        heard()
            .iter()
            .all(|(_, what)| !matches!(what, What::Change(_)))
    );
    let refusal = app
        .invoke("fields", "writing.off", "set-value", Some("x"))
        .unwrap_err();
    assert_eq!(refusal.code, "disabled");
    assert!(
        app.invoke("fields", "writing.fixed", "set-value", Some("x"))
            .is_err()
    );
}

#[test]
fn tests_can_set_a_text_at_once() {
    let mut app = page();
    app.invoke("fields", "writing.name", "set-value", Some("Projects"))
        .unwrap();
    assert_eq!(text_of(&app, "writing.name"), "Projects");
    assert_eq!(
        app.node("writing.name.problem").name,
        "There is one by that name already."
    );
    is_drawn_well(&mut app, "fields");
}

#[test]
fn a_combination_is_recorded_and_does_nothing_else() {
    let mut app = writing_in("writing.keys");
    assert!(app.wants_all_keys());
    app.press("Super+E");
    assert_eq!(text_of(&app, "writing.keys"), "Super+E");
    app.press("Ctrl+Shift+Page Up");
    app.press("Ctrl+A");
    app.press("F5");
    let told: Vec<_> = heard().into_iter().map(|(_, what)| what).collect();
    assert_eq!(
        told,
        ["Super+E", "Ctrl+Shift+Page_Up", "Ctrl+A", "F5"].map(|keys| What::Custom(keys.into()))
    );
    // Letters are typed as in any field.
    app.press("Backspace");
    app.type_text("6");
    assert_eq!(text_of(&app, "writing.keys"), "F6");
    app.press("Tab");
    assert!(!app.wants_all_keys(), "the desktop has its keys back");
}

#[test]
fn a_number_is_typed_or_stepped_and_stays_in_its_range() {
    let mut app = writing_in("writing.days");
    let numbers = || -> Vec<f64> {
        heard()
            .into_iter()
            .filter_map(|(_, what)| match what {
                What::Change(Value::Number(number)) => Some(number),
                _ => None,
            })
            .collect()
    };
    app.press("Up");
    app.press("Page Up");
    app.press("Down");
    assert_eq!(numbers(), [8.0, 18.0, 17.0]);
    app.press("Ctrl+A");
    app.type_text("4x00");
    assert_eq!(
        numbers(),
        [4.0, 40.0, 17.0],
        "400 is too much, and x is no digit"
    );
    is_drawn_well(&mut app, "fields");
    app.press("Tab");
    assert_eq!(text_of(&app, "writing.days"), "17");
    assert!(
        app.invoke("fields", "writing.days", "set-value", Some("0"))
            .is_err()
    );
    app.invoke("fields", "writing.days", "set-value", Some("30"))
        .unwrap();
    assert_eq!(text_of(&app, "writing.days"), "30");
}

#[test]
fn a_text_of_many_lines_is_written_and_follows_the_cursor() {
    let mut app = writing_in("writing.notes");
    app.press("Ctrl+End");
    for line in 0..30 {
        app.type_text(&format!("line {line}\n"));
    }
    assert!(text_of(&app, "writing.notes").ends_with("line 29\n"));
    is_drawn_well(&mut app, "fields");
    app.press("Up");
    app.press("Shift+End");
    app.press("Ctrl+C");
    assert_eq!(copied(&mut app), "line 29");
    app.press("Home");
    app.press("Shift+Page Up");
    app.press("Ctrl+C");
    assert!(copied(&mut app).lines().count() > 3);
    app.press("Ctrl+Home");
    app.press("Down");
    app.press("Down");
    app.press("Shift+Right");
    app.press("Ctrl+C");
    assert_eq!(copied(&mut app), "O");
    is_drawn_well(&mut app, "fields");
}

#[test]
fn a_diff_is_readable_and_can_be_copied() {
    let mut app = page();
    app.activate_window("diff");
    let shown = text_of(&app, "writing.diff");
    assert!(shown.starts_with("profile.toml\n  schema = 1\n"), "{shown}");
    assert!(shown.contains("\n+ blender = {}\n"));
    assert!(shown.contains("\n  ...\n"));
    assert!(shown.contains("\ncomputers/thinkpad.toml   (new file)\n+ [displays.eDP-1]\n"));
    assert!(!shown.contains("index ") && !shown.contains("No newline"));
    app.click("writing.diff");
    app.press("Ctrl+A");
    app.press("Ctrl+C");
    assert_eq!(copied(&mut app), shown);
    is_drawn_well(&mut app, "diff");
}

#[test]
fn a_long_text_costs_no_more_than_what_shows_of_it() {
    let mut app = page();
    app.activate_window("log");
    app.click("writing.log");
    let before = app.counts().texts;
    app.press("Ctrl+End");
    assert!(app.counts().texts - before < 100);
    app.press("Shift+Home");
    app.press("Ctrl+C");
    assert_eq!(copied(&mut app), " 4999 a line of the log");
    is_drawn_well(&mut app, "log");
}

#[test]
fn an_input_method_shows_what_it_has_until_it_is_finished() {
    let unfinished = |text: &str| Input::Preedit {
        text: text.into(),
        cursor: Some((text.len(), text.len())),
    };
    let mut app = writing_in("writing.name");
    app.press("Home");
    app.press("Shift+Right");
    app.write(&unfinished("に"));
    app.write(&unfinished("にほん"));
    assert_eq!(
        text_of(&app, "writing.name"),
        "tudio-notes.txt",
        "it isn't part of the text yet"
    );
    is_drawn_well(&mut app, "fields");
    app.write(&Input::Commit {
        text: "日本".into(),
        delete_before: 0,
        delete_after: 0,
    });
    assert_eq!(text_of(&app, "writing.name"), "日本tudio-notes.txt");
    app.write(&unfinished("x"));
    app.press("Tab");
    assert_eq!(text_of(&app, "writing.name"), "日本tudio-notes.txt");
    is_drawn_well(&mut app, "fields");
}

#[test]
fn every_scale_shows_the_same() {
    for scale in [1.25, 1.5, 2.0] {
        let mut app = writing_in("writing.name");
        app.set_scale(scale);
        app.press("Shift+Home");
        app.type_text("Bl");
        assert_eq!(text_of(&app, "writing.name"), "Bl");
        app.click("writing.notes");
        app.press("Ctrl+End");
        app.type_text("x\ny");
        is_drawn_well(&mut app, "fields");
        is_drawn_well(&mut app, "diff");
    }
}

/// Writes pictures for a look beside the design: `DOMA_PICTURES=folder cargo test -p doma-toolkit --test writing`.
#[test]
fn pictures() {
    let Some(folder) = std::env::var_os("DOMA_PICTURES").map(std::path::PathBuf::from) else {
        return;
    };
    for scale in [1.0, 2.0] {
        let mut app = page();
        app.set_scale(scale);
        app.click("writing.name");
        app.press("Home");
        app.press("Shift+Ctrl+Right");
        app.invoke("fields", "writing.password", "set-value", Some("amber"))
            .unwrap();
        for window in ["fields", "diff", "log"] {
            let picture = app.picture_of(window);
            write_png(&picture, folder.join(format!("{window}@{scale}.png"))).unwrap();
        }
    }
}

/// A window with whatever a test needs in it.
struct Paper {
    text: String,
    number: f64,
    /// The form is there until somebody saves it or gives up.
    form: bool,
    show: fn(&Paper) -> View,
}

impl App for Paper {
    type Msg = ();
    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("paper", "Paper", 300.0, 200.0).min_size(300.0, 200.0)]
    }
    fn view(&self, _: &str, _: &ViewCx) -> View {
        (self.show)(self)
    }
    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        match event.what {
            What::Change(Value::Text(text)) => self.text = text,
            What::Change(Value::Number(number)) => self.number = number,
            What::Cancel => self.form = false,
            What::Activate if event.id == "paper.save" => self.form = false,
            _ => {}
        }
    }
}

fn paper(text: &str, show: fn(&Paper) -> View) -> Harness<Paper> {
    let text = text.to_string();
    let info = AppInfo {
        id: "paper",
        name: "Paper",
    };
    Harness::new(info, move |_, _| Paper {
        text: text.clone(),
        number: 30.0,
        form: true,
        show,
    })
}

fn lines(paper: &Paper) -> View {
    text_area("paper.text", paper.text.as_str())
}

fn line(paper: &Paper) -> View {
    column([
        text_field("paper.text", paper.text.as_str()),
        button("paper.other", "Other"),
    ])
}

fn log(paper: &Paper) -> View {
    column([
        long_text("paper.text", paper.text.as_str()),
        button("paper.other", "Other"),
    ])
}

fn number(paper: &Paper) -> View {
    number_field("paper.number", paper.number, 1.0..=365.0)
}

fn copy(app: &mut Harness<Paper>) -> String {
    app.press("Ctrl+C");
    std::mem::take(app.clipboard())
}

/// What stands in a field, whatever the app has.
fn written(app: &mut Harness<Paper>) -> String {
    app.press("Ctrl+A");
    copy(app)
}

fn value(app: &Harness<Paper>, id: &str) -> String {
    app.node(id).value.unwrap_or_default()
}

#[test]
fn a_field_that_is_gone_gives_the_keys_back() {
    let form = |paper: &Paper| {
        if !paper.form {
            return label("paper.done", "Done");
        }
        column([
            keys_field("paper.keys", paper.text.as_str()),
            button("paper.save", "Save").on_return(),
        ])
    };
    for end in ["Esc", "Return"] {
        let mut app = paper("Super+B", form);
        app.click("paper.keys");
        assert!(app.wants_all_keys() && app.input_method().is_some());
        app.press(end);
        assert!(app.has("paper.done"));
        assert!(
            !app.wants_all_keys(),
            "after {end}, the desktop has no keys"
        );
        assert_eq!(app.input_method(), None, "after {end}");
    }
}

#[test]
fn a_click_finishes_a_word_of_an_input_method_where_it_is() {
    let word = Input::Preedit {
        text: "にほん".into(),
        cursor: Some((9, 9)),
    };
    for (show, text) in [
        (lines as fn(&Paper) -> View, "one\ntwo\nthree"),
        (line, "Hello world"),
    ] {
        let mut app = paper(text, show);
        app.click("paper.text");
        app.press("Ctrl+End");
        app.write(&word);
        let bounds = app.node("paper.text").bounds;
        app.move_to(bounds.x + 3.0, bounds.y + 10.0);
        app.press_button(MouseButton::Left);
        assert_eq!(value(&app, "paper.text"), format!("{text}にほん"));
        // The next word begins while the button is still held.
        app.write(&word);
        app.move_to(bounds.x + 50.0, bounds.y + 10.0);
        app.release_button(MouseButton::Left);
        app.write(&Input::Commit {
            text: "日本".into(),
            delete_before: 0,
            delete_after: 0,
        });
        assert_eq!(value(&app, "paper.text"), format!("日本{text}にほん"));
    }
}

#[test]
fn a_double_click_selects_the_word_under_the_pointer() {
    let mut app = paper("alpha beta", line);
    let cursor = |app: &Harness<Paper>| app.input_method().unwrap().cursor;
    app.click("paper.text");
    app.press("Home");
    let from = cursor(&app);
    for _ in 0.."alpha".len() {
        app.press("Right");
    }
    let to = cursor(&app).x;
    assert!(to > from.x + 20);
    for x in from.x..to {
        app.click("paper.other");
        app.move_to(f64::from(x), f64::from(from.y + from.height / 2));
        for _ in 0..2 {
            app.press_button(MouseButton::Left);
            app.release_button(MouseButton::Left);
        }
        assert_eq!(copy(&mut app), "alpha", "at pixel {}", x - from.x);
    }
}

/// The first three letters that a long text shows.
fn first_letters(app: &mut Harness<Paper>) -> String {
    // Or two of these clicks would be a double-click.
    app.click("paper.other");
    let bounds = app.node("paper.text").bounds;
    app.move_to(bounds.x + 3.0, bounds.y + 14.0);
    app.press_button(MouseButton::Left);
    app.release_button(MouseButton::Left);
    for _ in 0..3 {
        app.press("Shift+Right");
    }
    copy(app)
}

#[test]
fn keys_scroll_a_text_that_is_only_read() {
    let text: Vec<String> = (0..500)
        .map(|at| format!("{at:03}{}", ".".repeat(90)))
        .collect();
    let text = text.join("\n");
    let line = |app: &mut Harness<Paper>| {
        let letters = first_letters(app);
        letters.parse::<u32>().expect(&letters)
    };
    let mut app = paper(&text, log);
    app.press("Tab");
    assert!(app.node("paper.text").focused);
    app.press("Down");
    let down = line(&mut app);
    assert!((1..6).contains(&down), "{down}");
    // Nor does a click change what the keys do.
    app.press("Page Down");
    let page = line(&mut app);
    assert!((down + 4..down + 30).contains(&page), "{page}");
    app.press("Up");
    assert!(line(&mut app) < page);
    app.press("End");
    assert!(line(&mut app) > 480);
    app.press("Home");
    assert_eq!(line(&mut app), 0);
    app.press("Right");
    assert!(!first_letters(&mut app).starts_with("000"));
    app.press("Left");
    assert_eq!(line(&mut app), 0);
    // With `Shift` they select, from the beginning if nobody clicked.
    let mut app = paper(&text, log);
    app.press("Tab");
    app.press("Shift+Down");
    assert_eq!(
        copy(&mut app),
        format!("{}\n", text.lines().next().unwrap())
    );
}

#[test]
fn a_number_that_isnt_allowed_is_marked_and_changes_nothing() {
    let mut app = paper("", number);
    let warns = |app: &mut Harness<Paper>| {
        let warn = Look::built_in().color(Paint::Warn);
        let picture = app.picture_of("paper");
        picture
            .pixels
            .iter()
            .any(|pixel| pixel[..3] == [warn.r, warn.g, warn.b])
    };
    let has = |app: &Harness<Paper>| value(app, "paper.number");
    app.click("paper.number");
    app.press("Ctrl+A");
    app.type_text("40");
    assert_eq!(has(&app), "40");
    assert!(!warns(&mut app));
    app.type_text("0");
    assert_eq!(has(&app), "30", "the number from before is back");
    assert_eq!(written(&mut app), "400");
    app.press("End");
    assert!(warns(&mut app));
    app.press("Down");
    assert_eq!((has(&app), written(&mut app)), ("29".into(), "29".into()));
    app.press("Backspace");
    app.press("Up");
    assert_eq!((has(&app), written(&mut app)), ("30".into(), "30".into()));
    app.type_text("500");
    app.press("Up");
    assert_eq!(written(&mut app), "31");
    app.press("Ctrl+Z");
    app.press("Ctrl+Z");
    assert_eq!(has(&app), "30", "a step can be taken back");
}

#[test]
fn steps_of_a_tenth_stay_tenths() {
    let mut app = paper("", |paper| {
        number_field("paper.number", paper.number, -1.0..=40.0).step(0.1)
    });
    app.click("paper.number");
    for wanted in ["30.1", "30.2", "30.3", "30.4", "30.5", "30.6", "30.7"] {
        app.press("Up");
        assert_eq!(value(&app, "paper.number"), wanted);
    }
}

#[test]
fn tabs_are_room_up_to_the_next_stop() {
    let picture = |text: &str| paper(text, log).picture_of("paper").pixels;
    assert!(picture("\tx") == picture("        x"), "a tab isn't drawn");
    assert!(picture("make:\tx") == picture("make:   x"));
    let mut app = paper("i\tx\nin\tx", lines);
    app.click("paper.text");
    let mut places = Vec::new();
    app.press("Ctrl+Home");
    for keys in ["Right", "Down"] {
        app.press(keys);
        app.press("End");
        app.press("Left");
        places.push(app.input_method().unwrap().cursor.x);
        app.press("Home");
    }
    assert_eq!(places[0], places[1], "{places:?}");
    let mut app = paper("", line);
    app.click("paper.text");
    *app.clipboard() = "one\ttwo\n".into();
    app.press("Ctrl+V");
    assert_eq!(value(&app, "paper.text"), "one two");
}

#[test]
fn what_was_pasted_can_be_taken_back() {
    let mut app = writing_in("writing.search");
    app.type_text("Some words");
    app.press("Shift+Ctrl+Left");
    app.press("Ctrl+C");
    app.press("End");
    app.press("Ctrl+V");
    assert_eq!(text_of(&app, "writing.search"), "Some wordswords");
    app.press("Ctrl+Z");
    assert_eq!(text_of(&app, "writing.search"), "Some words");
}

#[test]
fn a_button_held_outside_goes_on_selecting() {
    let text: Vec<String> = (0..300).map(|at| at.to_string()).collect();
    let mut app = paper(&text.join("\n"), log);
    let seconds = std::time::Duration::from_secs;
    app.point_at("paper.text", 0.5, 0.1);
    app.press_button(MouseButton::Left);
    let bounds = app.node("paper.text").bounds;
    let below = bounds.y + bounds.height + 1.0;
    app.move_to(bounds.x + 50.0, below);
    app.pass(seconds(3));
    let some = copy(&mut app).lines().count();
    assert!(some > 40, "only {some} lines");
    app.pass(seconds(30));
    assert!(copy(&mut app).ends_with("\n299"));
    // At the end nothing is left to do.
    let frames = app.counts().frames;
    app.pass(seconds(10));
    assert_eq!(app.counts().frames, frames);
    app.release_button(MouseButton::Left);

    let long = "many words ".repeat(30);
    let mut app = paper(&long, line);
    app.point_at("paper.text", 0.0, 0.5);
    app.press_button(MouseButton::Left);
    let bounds = app.node("paper.text").bounds;
    app.move_to(bounds.x + bounds.width + 1.0, bounds.y + 5.0);
    app.pass(seconds(30));
    app.release_button(MouseButton::Left);
    assert_eq!(copy(&mut app), long);
}

#[test]
fn a_click_in_an_address_selects_all_of_it_and_the_next_one_puts_the_cursor() {
    struct Places(String);
    impl App for Places {
        type Msg = ();
        fn windows(&self) -> Vec<WindowSpec> {
            vec![WindowSpec::new("main", "Places", 400.0, 100.0).min_size(400.0, 100.0)]
        }
        fn view(&self, _: &str, _: &ViewCx) -> View {
            column([
                address_bar("address", "home", self.0.as_str()),
                button("other", "Other"),
            ])
        }
        fn event(&mut self, event: Event, _: &mut Cx<()>) {
            match event.what {
                What::Change(Value::Text(text)) => self.0 = text,
                What::Submit => self.0.make_ascii_uppercase(),
                _ => {}
            }
        }
    }
    let mut app = Harness::new(APP, |_, _| Places("/home/ana".into()));
    app.click("address");
    app.type_text("/tmp");
    assert_eq!(app.node("address").value.as_deref(), Some("/tmp"));
    app.click("other");
    app.click("address");
    app.click("address");
    app.press("End");
    app.type_text("/x");
    assert_eq!(app.node("address").value.as_deref(), Some("/tmp/x"));

    // It still has the keyboard after going there. The next address takes the place of this one, with a click or without.
    for (goes, click) in [("/x", true), ("/y", false), ("/Z", true), ("/a", false)] {
        app.press("Return");
        if click {
            app.click("address");
        }
        app.type_text(goes);
        assert_eq!(app.node("address").value.as_deref(), Some(goes));
    }
    // A click while somebody types puts the cursor.
    app.click("address");
    app.press("End");
    app.type_text("b");
    assert_eq!(app.node("address").value.as_deref(), Some("/ab"));
}
