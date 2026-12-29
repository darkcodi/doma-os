//! A text of any size on a window: it behaves like a `text_area`, and stays quick.

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use doma_toolkit::*;
use proptest::prelude::*;

/// The same text as a `Paper`, or as a `text_area`.
struct Desk {
    paper: Option<Rc<Paper>>,
    text: String,
    wrap: bool,
    letters: Letters,
    news: Vec<String>,
}

impl App for Desk {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("main", "Desk", 300.0, 200.0)]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        let Some(own) = &self.paper else {
            return text_area("desk.text", self.text.as_str()).first_focus();
        };
        paper("desk.text", own, self.letters, self.wrap, cx).first_focus()
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        match event.what {
            What::Change(Value::Text(text)) => self.text = text,
            What::Custom(news) => self
                .news
                .push(news.as_str().unwrap_or_default().to_string()),
            What::Activate if event.id == "wrap" => self.wrap = !self.wrap,
            _ => {}
        }
    }
}

fn desk(text: &str, paper: Option<&Rc<Paper>>, wrap: bool) -> Harness<Desk> {
    let (text, paper) = (text.to_string(), paper.cloned());
    let info = AppInfo {
        id: "desk",
        name: "Desk",
    };
    Harness::unreviewed(info, move |_, _| Desk {
        paper: paper.clone(),
        text: text.clone(),
        wrap,
        // As in a field.
        letters: Letters {
            style: Type::Control,
            size: None,
        },
        news: Vec::new(),
    })
}

fn of(text: &str) -> (Rc<Paper>, Harness<Desk>) {
    let paper = Rc::new(Paper::new(text));
    let app = desk("", Some(&paper), true);
    (paper, app)
}

fn all(paper: &Paper) -> String {
    paper.parts().concat()
}

/// Where the cursor is on the screen.
fn caret(app: &Harness<Desk>) -> Rect {
    app.input_method().expect("it has the keyboard").cursor
}

#[test]
fn typing_undo_and_places() {
    let (paper, mut app) = of("eggs\nmilk");
    let first = paper.state();
    app.type_text("6 ");
    app.press("Tab");
    assert_eq!(all(&paper), "6 \teggs\nmilk", "a tab is a letter");
    assert_eq!(paper.place(), (1, 4));
    assert_ne!(paper.state(), first);
    app.press("Ctrl+Z");
    assert_eq!((all(&paper), paper.state()), ("eggs\nmilk".into(), first));
    app.press("Ctrl+Y");
    assert_eq!(all(&paper), "6 \teggs\nmilk");
    app.press("Ctrl+End");
    app.press("Shift+Home");
    assert_eq!(
        (paper.selected_text().as_str(), paper.place()),
        ("milk", (2, 1))
    );
    app.press("Ctrl+X");
    assert_eq!((app.clipboard().as_str(), paper.lines()), ("milk", 2));
}

#[test]
fn words_are_found_from_the_cursor_on_and_replaced_at_once() {
    let (paper, mut app) = of(&"a red fence\nand a Red door\n".repeat(2000));
    assert!(paper.find("red", false, true));
    assert_eq!(paper.selected(), 2..5);
    assert!(paper.find("red", false, false), "from the end");
    app.settle();
    assert_eq!(paper.place().0, 4000);
    assert!(paper.has_selected("RED", false) && !paper.has_selected("RED", true));
    assert!(!paper.find("green", false, true));
    assert_eq!(paper.replace_all("red", "green", false), 4000);
    assert!(all(&paper).starts_with("a green fence\nand a green door\n"));
    assert_eq!(paper.replace_all("red", "", false), 0);
    paper.undo();
    assert!(all(&paper).starts_with("a red fence\nand a Red door\n"));
    assert!(!paper.can_undo());
}

#[test]
fn an_input_method_writes_at_the_cursor() {
    let (paper, mut app) = of("ab");
    app.press("Right");
    let unfinished = |text: &str| Input::Preedit {
        text: text.into(),
        cursor: None,
    };
    let before = caret(&app);
    app.write(&unfinished("かな"));
    assert_eq!(all(&paper), "ab", "nothing is final yet");
    assert!(caret(&app).x > before.x + 10, "the cursor is behind it");
    app.write(&unfinished(""));
    app.write(&Input::Commit {
        text: "仮名".into(),
        delete_before: 0,
        delete_after: 0,
    });
    assert_eq!(all(&paper), "a仮名b");
    let area = app.input_method().unwrap();
    assert_eq!((area.around.as_str(), area.at), ("a仮名b", 7));
}

/// What shows doesn't jump while the heights above it become known.
#[test]
fn scrolling_through_guesses_moves_as_far_as_the_wheel() {
    let line = "Some words that are long enough for three or four rows in this narrow window, because they go on and on. ";
    let text: String = (0..3000)
        .map(|at| format!("{at} {}\n", line.repeat(at % 4)))
        .collect();
    let (paper, mut app) = of(&text);
    app.press("Ctrl+End");
    // The control says where the cursor is with the next key.
    app.press("Shift+End");
    let bottom = caret(&app);
    assert!(
        bottom.y > 100 && bottom.bottom() <= 200,
        "the end shows: {bottom:?}"
    );
    paper.go_to_line(1500);
    app.press("Right");
    app.press("Left");
    for _ in 0..40 {
        let before = caret(&app);
        app.scroll("desk.text", -48.0);
        app.press("Shift+Right");
        app.press("Shift+Left");
        let after = caret(&app);
        if after.bottom() > 190 {
            break;
        }
        assert_eq!(after.y, before.y + 48);
    }
    app.press("Ctrl+Home");
    assert_eq!(paper.place(), (1, 1));
    assert!(caret(&app).y < 10);
}

#[test]
fn a_part_that_is_selected_from_outside_comes_into_view() {
    let long = format!(
        "{}\n{}needle",
        "short\n".repeat(500),
        "wide words ".repeat(60)
    );
    let paper = Rc::new(Paper::new(&long));
    for wrap in [true, false] {
        let mut app = desk("", Some(&paper), wrap);
        paper.select(0..0);
        app.settle();
        assert!(paper.find("needle", true, true));
        app.settle();
        app.press("Shift+Left");
        app.press("Shift+Right");
        let caret = caret(&app);
        assert!(
            (0..300).contains(&caret.x) && (0..200).contains(&caret.y),
            "{wrap}: {caret:?}"
        );
    }
}

/// Keys that a person may press, with the text and the cursor after each of them.
const KEYS: [&str; 26] = [
    "Left",
    "Right",
    "Up",
    "Down",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Ctrl+Left",
    "Ctrl+Right",
    "Ctrl+Home",
    "Ctrl+End",
    "Shift+Left",
    "Shift+Right",
    "Shift+Up",
    "Shift+Down",
    "Shift+End",
    "Backspace",
    "Delete",
    "Ctrl+Backspace",
    "Return",
    "Ctrl+Z",
    "Ctrl+Y",
    "Ctrl+X",
    "Ctrl+V",
    "a",
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn it_is_a_text_area_for_whoever_writes(
        text in "([a-e ]{0,30}|שלום עולם |ありがとう|e\u{301}\u{1f468}\u{200d}\u{1f469}|\n){0,24}",
        keys in prop::collection::vec(0..KEYS.len(), 1..60),
    ) {
        let paper = Rc::new(Paper::new(&text));
        let mut one = desk("", Some(&paper), true);
        let mut other = desk(&text, None, true);
        one.press("Ctrl+Home");
        other.press("Ctrl+Home");
        for key in keys {
            one.press(KEYS[key]);
            other.press(KEYS[key]);
            prop_assert_eq!(one.node("desk.text").value, other.node("desk.text").value, "after {}", KEYS[key]);
            prop_assert_eq!(caret(&one), caret(&other), "after {}", KEYS[key]);
        }
    }
}

/// Times that are far above what it takes, and far below what a copy of the whole text would.
#[test]
fn a_letter_in_a_large_text_takes_no_longer_than_in_a_small_one() {
    let text =
        "2026-12-27 09:42:11 a line of a log with some words in it, as long as most lines are\n"
            .repeat(120_000);
    let long = "all in one line ".repeat(130_000);
    for text in [text, long] {
        let (paper, mut app) = of(&text);
        paper.select(text.len() / 2..text.len() / 2);
        app.settle();
        app.type_text("a");
        let start = Instant::now();
        app.type_text("bcdefghijk");
        let each = start.elapsed() / 10;
        assert!(each < Duration::from_millis(100), "{each:?} for a letter");
        assert_eq!(paper.len(), text.len() + 11);
    }
}

/// `cargo test --release -p doma-toolkit --test paper -- --ignored --nocapture`
#[test]
#[ignore = "only measures"]
fn how_long_it_takes() {
    let words =
        "2026-12-27 09:42:11 a line of a log with some words in it, as long as most lines are\n";
    for (name, text) in [
        ("1 MB", words.repeat(1_000_000 / words.len())),
        ("50 MB", words.repeat(50_000_000 / words.len())),
        ("100 MB", words.repeat(100_000_000 / words.len())),
        (
            "a line of 5 MB",
            words.replace('\n', " ").repeat(5_000_000 / words.len()),
        ),
    ] {
        let mut times = Vec::new();
        let mut took =
            |what: &str, start: Instant| times.push(format!("{what} {:.1?}", start.elapsed()));
        let start = Instant::now();
        let paper = Rc::new(Paper::new(&text));
        took("made in", start);
        for wrap in [true, false] {
            let start = Instant::now();
            let mut app = desk("", Some(&paper), wrap);
            took("shown", start);
            app.type_text("a");
            let start = Instant::now();
            app.type_text("b");
            took("letter", start);
            let start = Instant::now();
            app.press("PageDown");
            took("page", start);
            let start = Instant::now();
            app.press("Ctrl+End");
            took("end", start);
            let start = Instant::now();
            app.resize("main", 400.0, 200.0);
            took("resized", start);
        }
        let start = Instant::now();
        paper.find("is nowhere", false, true);
        took("not found", start);
        println!("{name}: {}", times.join(", "));
    }
}

fn dark(picture: &Picture, x: u32, y: u32) -> bool {
    let at = (y * picture.width + x) as usize * 4;
    picture.bytes()[at] < 128
}

#[test]
fn short_words_from_right_to_left_show_at_the_right() {
    let ink = |text: &str| {
        let paper = Rc::new(Paper::new(text));
        let picture = desk("", Some(&paper), true).picture();
        let mut ink = Vec::new();
        for y in 5..20 {
            ink.extend((5..275).filter(|x| dark(&picture, *x, y)));
        }
        ink
    };
    for text in ["שלום", "سلام"] {
        let ink = ink(text);
        assert!(
            !ink.is_empty() && ink.iter().all(|x| *x > 150),
            "{text}: {ink:?}"
        );
    }
    assert!(ink("abc").iter().all(|x| *x < 60));
}

#[test]
fn word_left_at_a_change_of_direction() {
    let (paper, mut app) = of("א a א a א a א a עולםa");
    app.resize("main", 85.0, 200.0);
    app.press("Ctrl+End");
    // At this wrap the two affinities before the final 'a' lead back to each other.
    app.press("Ctrl+Shift+Left");
    assert_eq!(paper.selected_text(), "עולםa");
}
