//! What happened, or could, as tables.

use super::*;

const WEB: &str = handler::WEB;
const HTTP: &str = "x-scheme-handler/http";
const CLAUDE: &str = "x-scheme-handler/claude";

fn app(name: &str, kinds: &[&str]) -> App {
    App {
        name: name.into(),
        kinds: kinds.iter().map(|kind| kind.to_string()).collect(),
        ..App::default()
    }
}

fn list(lines: &[(&str, &str)]) -> List {
    let lines = lines.iter().map(|(kind, apps)| {
        let apps = apps.split(';').map(str::to_owned).collect();
        (kind.to_string(), apps)
    });
    List {
        chosen: lines.collect(),
        ..List::default()
    }
}

/// A computer with Firefox, Doma's own apps, and what `/etc/xdg` says about browsers.
struct Computer {
    now: Look,
    state: State,
    writes: u32,
}

impl Computer {
    fn new() -> Computer {
        let own = |name: &str, kinds: &[&str]| App {
            own: true,
            ..app(name, kinds)
        };
        let apps = [
            ("firefox", app("Firefox", &[WEB, HTTP, "text/html"])),
            ("notepad", own("Notepad", &["text/plain"])),
            ("viewer", own("Picture Viewer", &["image/png", "image/gif"])),
        ];
        let system = list(&[(WEB, "librewolf;firefox"), (HTTP, "librewolf;firefox")]);
        let now = Look {
            apps: apps.map(|(id, app)| (id.to_owned(), app)).into(),
            lists: vec![List::default(), List::default(), system],
            ..Look::default()
        };
        Computer {
            now,
            state: State::default(),
            writes: 0,
        }
    }

    /// The same after the first look.
    fn begun() -> Computer {
        let mut computer = Computer::new();
        assert_eq!(computer.look(), []);
        computer
    }

    fn install(&mut self, id: &str, app: App) {
        self.now.apps.insert(id.into(), app);
    }

    /// As `xdg-settings` and `xdg-mime` do it.
    fn write(&mut self, kind: &str, app: &str) {
        self.now.lists[1]
            .chosen
            .insert(kind.into(), vec![app.into()]);
        self.writes += 1;
        self.now.stamp = self.writes.to_string();
    }

    /// The state comes from its file each time, and Doma's list goes into its own.
    fn look(&mut self) -> Vec<Question> {
        let text = serde_json::to_string(&self.state).unwrap();
        self.state = serde_json::from_str(&text).unwrap();
        let questions = self.state.look(&self.now);
        self.now.lists[0] = self.state.list(&self.now);
        questions
    }

    /// The only question, as the app and its kinds with who has each.
    fn asked(&mut self) -> (String, Vec<(String, String)>) {
        let mut all = self.look();
        assert_eq!(all.len(), 1, "{all:?}");
        let question = all.remove(0);
        let kinds = question.kinds.into_iter();
        let kinds = kinds.map(|(kind, now)| (kind, now.unwrap_or_else(|| "nobody".into())));
        (question.app, kinds.collect())
    }

    fn answer(&mut self, yes: bool, quiet: bool) {
        let question = self.look().remove(0);
        if yes {
            let kinds = question.kinds.iter();
            let lines = kinds.map(|(kind, _)| (kind.clone(), question.app.clone()));
            self.now.profile.extend(lines);
        }
        self.state.answered(&question, &self.now, quiet);
        self.look();
    }

    fn opens(&self, kind: &str) -> &str {
        let list = &self.now.lists[0];
        let there = |app: &&String| self.now.apps.contains_key(*app);
        let app = list
            .chosen
            .get(kind)
            .and_then(|apps| apps.iter().find(there));
        app.map_or("nobody", |app| app)
    }

    fn removed(&self, kind: &str) -> Vec<String> {
        self.now.lists[0]
            .removed
            .get(kind)
            .cloned()
            .unwrap_or_default()
    }
}

fn pairs(kinds: &[(&str, &str)]) -> Vec<(String, String)> {
    let kinds = kinds.iter();
    kinds
        .map(|(kind, now)| (kind.to_string(), now.to_string()))
        .collect()
}

/// It came with all of this in its desktop file, and the web went to it.
#[test]
fn chatgpt_doesnt_take_the_web_from_firefox() {
    for yes in [false, true] {
        let mut computer = Computer::begun();
        let chatgpt = app("ChatGPT", &[WEB, HTTP, "x-scheme-handler/chatgpt"]);
        computer.install("chatgpt", chatgpt);
        let (app, kinds) = computer.asked();
        assert_eq!(app, "chatgpt");
        let expected = pairs(&[
            (WEB, "Firefox"),
            (HTTP, "Firefox"),
            ("x-scheme-handler/chatgpt", "nobody"),
        ]);
        assert_eq!(kinds, expected);
        // While the window is open, too.
        assert_eq!(computer.opens(WEB), "firefox");
        assert_eq!(computer.removed("x-scheme-handler/chatgpt"), ["chatgpt"]);
        computer.answer(yes, false);
        let (web, own) = if yes {
            ("chatgpt", "chatgpt")
        } else {
            ("firefox", "nobody")
        };
        assert_eq!(computer.opens(WEB), web);
        assert_eq!(computer.opens("x-scheme-handler/chatgpt"), own);
        assert_eq!(computer.look(), [], "once is enough");
        // At its start it also sets itself.
        computer.write(WEB, "chatgpt");
        if yes {
            assert_eq!(computer.look(), []);
        } else {
            assert_eq!(computer.asked().1, pairs(&[(WEB, "Firefox")]));
            assert_eq!(computer.opens(WEB), "firefox");
        }
    }
}

#[test]
fn what_is_so_at_the_first_look_stays_and_nobody_is_asked() {
    let mut computer = Computer::new();
    computer.install("chatgpt", app("ChatGPT", &[WEB]));
    computer.install("gimp", app("GIMP", &["image/png", "image/x-xcf"]));
    computer.install("odd", app("Odd", &[]));
    computer.write(WEB, "chatgpt");
    computer.write("text/x-odd", "odd");
    assert_eq!(computer.look(), []);
    for (kind, app) in [
        (WEB, "chatgpt"),
        (HTTP, "firefox"),
        ("image/png", "viewer"),
        ("image/x-xcf", "gimp"),
        ("text/plain", "notepad"),
        // Somebody has chosen one that doesn't say it can.
        ("text/x-odd", "odd"),
    ] {
        assert_eq!(computer.opens(kind), app, "{kind}");
    }
    assert_eq!(computer.look(), []);
    // With a damaged state, a no from before still counts.
    computer.install("claude", app("Claude", &[CLAUDE]));
    computer.answer(false, false);
    computer.write(CLAUDE, "claude");
    computer.state = State::default();
    assert_eq!(computer.look(), []);
    assert_eq!(computer.opens(CLAUDE), "nobody");
    assert_eq!(computer.opens(WEB), "chatgpt");
}

#[test]
fn claude_adds_a_link_of_its_own() {
    let mut computer = Computer::begun();
    let helper = App {
        hidden: true,
        ..app("Claude Code URL Handler", &[CLAUDE, "text/x-claude"])
    };
    computer.install("claude-code-url-handler", helper);
    computer.write(CLAUDE, "claude-code-url-handler");
    // It is a helper, so its files are nobody's business.
    assert_eq!(computer.asked().1, pairs(&[(CLAUDE, "nobody")]));
    computer.answer(false, false);
    assert_eq!(computer.opens(CLAUDE), "nobody");
    assert_eq!(computer.removed(CLAUDE), ["claude-code-url-handler"]);
    assert_eq!(computer.look(), []);
    // It writes the same line once more.
    computer.write(CLAUDE, "claude-code-url-handler");
    assert_eq!(computer.asked().1, pairs(&[(CLAUDE, "nobody")]));
    computer.answer(false, true);
    computer.write(CLAUDE, "claude-code-url-handler");
    assert_eq!(computer.look(), [], "never again");
    assert_eq!(computer.opens(CLAUDE), "nobody");
}

#[test]
fn gimp_asks_for_every_picture_and_its_update_for_none() {
    let mut computer = Computer::begun();
    computer.install(
        "gimp",
        app("GIMP", &["image/png", "image/gif", "image/x-xcf"]),
    );
    let expected = [
        ("image/gif", "Picture Viewer"),
        ("image/png", "Picture Viewer"),
        ("image/x-xcf", "nobody"),
    ];
    assert_eq!(computer.asked().1, pairs(&expected));
    // Only one of them is ticked.
    let question = computer.look().remove(0);
    computer
        .now
        .profile
        .insert("image/x-xcf".into(), "gimp".into());
    computer.state.answered(&question, &computer.now, false);
    assert_eq!(computer.look(), []);
    let opens = |computer: &Computer| {
        ["image/png", "image/x-xcf"].map(|kind| computer.opens(kind).to_owned())
    };
    assert_eq!(opens(&computer), ["viewer", "gimp"]);

    let more = [
        "image/png",
        "image/gif",
        "image/x-xcf",
        "image/jxl",
        "x-scheme-handler/gimp",
    ];
    computer.install("gimp", app("GIMP", &more[..4]));
    assert_eq!(computer.look(), []);
    assert_eq!(computer.opens("image/jxl"), "nobody");
    // But a link that nobody had.
    computer.install("gimp", app("GIMP", &more));
    assert_eq!(
        computer.asked().1,
        pairs(&[("x-scheme-handler/gimp", "nobody")])
    );
}

#[test]
fn an_app_that_goes_makes_room_and_asks_when_it_comes_back() {
    let mut computer = Computer::begun();
    let chromium = app("Chromium", &[WEB, HTTP]);
    computer.install("chromium", chromium);
    computer.answer(false, false);
    computer.install("zen", app("Zen", &[WEB]));
    computer.write(WEB, "zen");
    computer.answer(false, false);
    let firefox = computer.now.apps.remove("firefox").unwrap();
    // What is written in `mimeapps.list` got a no.
    assert_eq!(computer.look(), []);
    assert_eq!(computer.opens(WEB), "chromium");
    assert_eq!(computer.opens(HTTP), "chromium");
    computer.install("firefox", firefox);
    assert_eq!(computer.asked().0, "firefox");
    assert_eq!(computer.opens(HTTP), "chromium");
    // One that has never opened anything comes and goes without a word, as between two versions.
    computer.answer(true, false);
    let zen = computer.now.apps.remove("zen").unwrap();
    assert_eq!(computer.look(), []);
    computer.install("zen", zen);
    assert_eq!(computer.look(), []);
    // The profile keeps its line, for when the app is back.
    let firefox = computer.now.apps.remove("firefox").unwrap();
    assert_eq!(computer.look(), []);
    assert_eq!(computer.now.lists[0].chosen[HTTP], ["firefox", "chromium"]);
    computer.install("firefox", firefox);
    assert_eq!(computer.look(), []);
    assert_eq!(computer.opens(HTTP), "firefox");
}

#[test]
fn nobody_is_asked_about_doma_or_the_setup_of_a_new_computer() {
    let mut computer = Computer::new();
    computer.now.setup = BTreeMap::from([("krita".into(), None), ("ripgrep".into(), None)]);
    assert_eq!(computer.look(), []);
    computer.install(
        "org.kde.krita",
        app("Krita", &["image/x-krita", "image/png"]),
    );
    computer
        .now
        .setup
        .insert("krita".into(), Some("org.kde.krita".into()));
    let paint = App {
        own: true,
        ..app("Paint", &["image/bmp", "image/png"])
    };
    computer.install("paint", paint);
    computer.write("image/png", "paint");
    assert_eq!(computer.look(), []);
    for (kind, app) in [
        ("image/x-krita", "org.kde.krita"),
        ("image/bmp", "paint"),
        ("image/png", "viewer"),
    ] {
        assert_eq!(computer.opens(kind), app, "{kind}");
    }
    // An editor asks about a kind that Notepad opens although it doesn't say so.
    computer.install("code", app("Code", &["text/x-zig", "application/json"]));
    let expected = [("application/json", "Notepad"), ("text/x-zig", "Notepad")];
    assert_eq!(computer.asked().1, pairs(&expected));
    computer.answer(false, false);
    assert_eq!(computer.opens("text/x-zig"), "notepad");
}

#[test]
fn a_flood_and_odd_names_stay_within_limits() {
    for (kind, fits) in [
        (WEB, true),
        ("image/svg+xml", true),
        ("application/vnd.ms-excel", true),
        ("image/*", false),
        ("image/X-Odd", false),
        ("image/png\"]\nx", false),
        ("a=b/c", false),
        ("[x]/y", false),
        ("nothing", false),
        ("/", false),
        ("a/b/c", false),
        ("x-scheme-handler/a;b", false),
        ("x-scheme-handler/ä", false),
        (&format!("a/{}", "b".repeat(260)), false),
    ] {
        assert_eq!(is_file_kind(kind), fits, "{kind}");
    }
    let mut computer = Computer::begun();
    let kinds: Vec<String> = (0..5000)
        .map(|at| format!("application/x-{at:04}"))
        .collect();
    let mut kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
    kinds.push(WEB);
    computer.install("flood", app("Firefox", &kinds));
    computer.now.lists[1]
        .chosen
        .insert("odd\u{202e}kind".into(), vec!["flood".into()]);
    computer.now.stamp = "1".into();
    let question = computer.look().remove(0);
    assert_eq!((question.kinds.len(), question.more), (MOST, 4801));
    assert_eq!(
        question.kinds[0],
        (WEB.into(), Some("Firefox (firefox)".into()))
    );
    assert_eq!(question.name, "Firefox (flood)", "it isn't the real one");
    computer.state.answered(&question, &computer.now, false);
    assert_eq!(computer.look(), []);
    // Also what was not in the window.
    assert_eq!(computer.opens("application/x-4999"), "nobody");
    assert_eq!(computer.removed("application/x-4999"), ["flood"]);
    assert!(
        !computer.now.lists[0]
            .removed
            .contains_key("odd\u{202e}kind")
    );
}

#[test]
fn two_apps_at_once_are_two_questions_and_a_line_of_somebody_else_asks_for_nobody() {
    let mut computer = Computer::begun();
    computer.install("chromium", app("Chromium", &[WEB]));
    computer.install("zen", app("Zen", &[WEB]));
    computer.write(WEB, "zen");
    let apps: Vec<String> = computer.look().into_iter().map(|one| one.app).collect();
    assert_eq!(apps, ["chromium", "zen"]);
    computer.answer(false, false);
    assert_eq!(computer.asked().0, "zen");
    computer.answer(false, false);
    // The old line about Zen is still in there.
    computer.write("text/plain", "notepad");
    assert_eq!(computer.look(), []);
    // One that isn't there, or that can't.
    computer.write(HTTP, "gone");
    computer.write("image/gif", "zen");
    assert_eq!(computer.look(), []);
    // Two writers between two looks.
    computer.write(WEB, "chromium");
    computer.write("text/html", "gone");
    assert_eq!(
        computer.asked(),
        ("chromium".into(), pairs(&[(WEB, "Firefox")]))
    );
}

/// As Default Programs does it: a choice, another one, and **No choice of my own**.
#[test]
fn what_somebody_chooses_by_hand_asks_nothing_and_can_be_taken_back() {
    let mut computer = Computer::begun();
    computer.install("lantern", app("Lantern", &[WEB, HTTP]));
    // Before the window has an answer.
    let choose = |computer: &mut Computer, app: &str| {
        for kind in [WEB, HTTP, "text/html"] {
            computer.now.profile.insert(kind.into(), app.into());
        }
    };
    assert_eq!(computer.asked().0, "lantern");
    choose(&mut computer, "lantern");
    assert_eq!(computer.look(), []);
    assert_eq!(computer.opens(WEB), "lantern");
    choose(&mut computer, "firefox");
    assert_eq!(computer.look(), []);
    choose(&mut computer, "lantern");
    assert_eq!(computer.look(), []);
    computer.now.profile.clear();
    assert_eq!(computer.look(), []);
    assert_eq!(computer.opens(WEB), "firefox");
    // Nobody had this one before.
    computer.install("claude", app("Claude", &[CLAUDE]));
    computer.answer(true, false);
    computer.now.profile.clear();
    assert_eq!(computer.look(), []);
    assert_eq!(computer.opens(CLAUDE), "claude");

    // A computer that had a choice already before Doma asked about anything.
    let mut computer = Computer::new();
    computer.install("lantern", app("Lantern", &[WEB]));
    computer.now.profile.insert(WEB.into(), "lantern".into());
    computer.now.lists[0] = list(&[(WEB, "lantern")]);
    assert_eq!(computer.look(), []);
    assert_eq!(computer.opens(WEB), "lantern");
    computer.now.profile.clear();
    assert_eq!(computer.look(), []);
    assert_eq!(computer.opens(WEB), "firefox");
}
