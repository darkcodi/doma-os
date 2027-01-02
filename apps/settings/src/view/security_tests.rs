//! Clicks through Security Settings, and looks at the profile that comes out.

use super::tests::{Screen, room};
use crate::app::{APP, ControlPanel};
use crate::page::AnyPage;
use crate::pages::security::{PIECES, Piece, Security, Set};
use crate::pages::starts;
use crate::service::News;
use crate::testing::{Always, Fake, NOW};
use crate::words::Clock;
use doma_bus::types::{Pending, PendingState};
use doma_profile::{Difference, Setup};
use doma_toolkit::Harness;
use std::sync::Arc;

const PAGE: &str = "doma:settings/security";
const ROOT: &str = "settings.security.ask-for-root";
const DAYS: &str = "settings.security.days";
const DAYS_ON: &str = "settings.security.minimum-days";

impl Screen {
    fn setup(&self) -> Setup {
        self.fake.world().profile.setup(None).unwrap()
    }

    /// What **Your changes** says that is different since then.
    fn since(&self, before: &Setup) -> Vec<Difference> {
        doma_profile::differences(before, &self.setup())
    }

    fn days(&self) -> u16 {
        self.setup().packages.minimum_days
    }

    /// A change of this setting is there, and no system with it yet.
    fn waits(&mut self, difference: Difference) {
        let pending = Pending {
            difference,
            state: PendingState::Waiting,
            snapshot: None,
            error: None,
            log: None,
        };
        self.fake.world().status.pending = vec![pending];
        self.fake.tell(News::Status);
        self.app.wait();
    }
}

#[test]
fn it_shows_at_every_scale() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    assert_eq!(screen.app.active_window(), "security");
    screen.pictures("security");
    let before = screen.setup();
    screen.click(ROOT);
    let root = screen.since(&before).remove(0);
    screen.click(DAYS_ON);
    screen.waits(root);
    screen.pictures("security-off");
}

/// Also the pieces that somebody adds to the table later.
#[test]
fn each_box_changes_its_own_line_of_the_profile_and_nothing_else() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    let before = screen.setup();
    let boxes = |piece: &&Piece| !matches!(piece.set, Set::Elsewhere);
    for piece in PIECES.iter().filter(boxes) {
        assert_eq!(screen.app.node(&piece.id()).checked, Some(true));
        screen.click(&piece.id());
        assert_eq!(screen.app.node(&piece.id()).checked, Some(false));
        let said = screen.since(&before);
        assert_eq!(said.len(), 1, "{}: {said:?}", piece.key);
        assert_eq!(said[0].key, piece.key);
        if let Set::Switch(_) = piece.set {
            assert_eq!(said[0].text, format!("{}: off", piece.name));
        }
        screen.click(&piece.id());
        assert_eq!(screen.since(&before), [], "{}", piece.key);
    }
}

#[test]
fn each_line_says_when_a_change_counts() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    let counts = |place: &str| format!("settings.security.{place}.counts");
    for place in ["keys-in-pushes", "keys-in-files", "known-holes"] {
        assert_eq!(screen.name(&counts(place)), "Counts at once", "{place}");
    }
    for place in [
        "ask-for-root",
        "new-projects",
        "nothing-by-itself",
        "minimum-days",
    ] {
        assert_eq!(
            screen.name(&counts(place)),
            "Counts after an activation",
            "{place}"
        );
    }
    let before = screen.setup();
    screen.click(ROOT);
    let root = screen.since(&before).remove(0);
    // Doma's own window is the yes that a program from outside would have to wait for.
    assert!(root.sensitive);
    screen.waits(root);
    assert_eq!(screen.name(&counts("ask-for-root")), "Not active yet");
}

#[test]
fn the_days_count_when_somebody_is_done_typing() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    assert_eq!(screen.value(DAYS), "7");
    screen.fill(DAYS, "30");
    assert_eq!(screen.days(), 7);
    screen.press("Escape");
    assert_eq!((screen.value(DAYS).as_str(), screen.days()), ("7", 7));
    screen.fill(DAYS, "30");
    screen.press("Return");
    assert_eq!(screen.days(), 30);

    // The box keeps the number, so that a click brings it back.
    screen.click(DAYS_ON);
    assert_eq!(screen.days(), 0);
    assert!(screen.app.node(DAYS).disabled);
    assert_eq!(screen.value(DAYS), "30");
    screen.click(DAYS_ON);
    assert_eq!(screen.days(), 30);

    screen.fill(DAYS, "14");
    screen.click("settings.sheet.close");
    assert_eq!(screen.days(), 14);
    assert!(screen.app.has_quit());
}

#[test]
fn a_link_opens_the_window_of_a_piece() {
    let mut screen = Screen::at(Fake::new(), PAGE);
    screen.click("settings.security.keys-in-files.open");
    screen.click("settings.security.known-holes.open");
    assert_eq!(screen.opened(), ["loose-keys ", "known-holes "]);
    screen.click("settings.security.nothing-by-itself.open");
    assert_eq!(screen.app.active_window(), "starts");
    // Its switch is in there, because it isn't in `doma.toml`.
    let mut screen = Screen::at(Fake::new(), PAGE);
    assert!(!screen.app.has("settings.security.protected-files"));
    screen.click("settings.security.protected-files.open");
    assert_eq!(screen.app.active_window(), "protected-files");
}

/// Protected files has its switch in a file of its own, which only its window changes.
#[test]
fn a_piece_with_its_switch_elsewhere_has_no_box_but_the_way_there() {
    const LINE: &[Piece] = &[Piece {
        key: "starts",
        name: "Something else",
        about: "It has its own window.",
        set: Set::Elsewhere,
        opens: Some("starts"),
    }];
    let mut app = Harness::new(APP, |mut start, cx| {
        start.args = vec![PAGE.into()];
        let starts = starts::Starts::new(Arc::new(starts::fake::Fake::as_after_a_start()));
        let pages: Vec<Box<dyn AnyPage>> = vec![
            Box::new(Security::with(LINE, Arc::new(Always::default()))),
            Box::new(starts),
        ];
        let service = Arc::new(Fake::new());
        ControlPanel::new(service, Clock::fixed(NOW), pages, start, cx)
    });
    app.wait();
    assert!(!app.has("settings.security.starts"));
    assert!(!app.has("settings.security.starts.counts"));
    app.click("settings.security.starts.open");
    app.wait();
    assert_eq!(app.active_window(), "starts");
}

/// `back-control-panel.png` of the choice of 1 January 2027.
#[test]
fn programs_that_dont_have_to_ask_have_a_line_as_long_as_there_are_some() {
    const ALWAYS: &str = "settings.security.always";
    let grant = |id, name: &str, at: &str| doma_guard::Grant {
        id,
        always: true,
        at: at.into(),
        by: doma_guard::By {
            name: name.into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let (guard, fake) = (Always::default(), Fake::new());
    let (own, service) = (guard.clone(), fake.clone());
    let mut app = Harness::new(APP, move |mut start, cx| {
        start.args = vec![PAGE.into()];
        let page = Security::new(Arc::new(own.clone()));
        let pages: Vec<Box<dyn AnyPage>> = vec![Box::new(page)];
        ControlPanel::new(
            Arc::new(service.clone()),
            Clock::fixed(NOW),
            pages,
            start,
            cx,
        )
    });
    app.wait();
    assert!(!app.has(ALWAYS));
    let claude = || grant(1, "Claude Code", "GitHub");
    let server = "build-machine-7.internal.shop-and-sons.example.org";
    let lists = [
        (
            vec![claude()],
            "Claude Code may always use a key at GitHub.",
        ),
        (
            vec![claude(), grant(2, "Claude Code", "GitHub")],
            "Claude Code may always use keys at GitHub.",
        ),
        (
            vec![claude(), grant(2, "Codex", server)],
            "Claude Code and Codex may always use keys at 2 places.",
        ),
        (
            vec![grant(1, "Claude Code", server)],
            "Claude Code may always use a key at build-machine-7.internal.shop-and-sons.example.org.",
        ),
        (
            vec![claude()],
            "Claude Code may always use a key at GitHub.",
        ),
    ];
    for (list, words) in lists {
        guard.is(list);
        app.wait();
        assert_eq!(app.node(ALWAYS).name, words);
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            app.set_scale(scale);
            let (_, height) = app.size_of("security");
            assert!(height <= room(scale), "{height} at {scale}");
        }
    }
    app.click("settings.security.always.open");
    app.wait();
    assert_eq!(fake.sent("open"), ["keys --page=allowed"]);
    guard.is(Vec::new());
    app.wait();
    assert!(!app.has(ALWAYS));
}
