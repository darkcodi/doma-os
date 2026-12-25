//! Parts of the desktop: a bar with a menu, a field in the middle of the display, and a lock screen.

use doma_toolkit::*;

pub const PART: AppInfo = AppInfo {
    id: "part",
    name: "Part",
};

/// What it shows, from the command line.
#[derive(PartialEq)]
enum Shows {
    Bar,
    /// On the second display, which may not be there yet.
    Second,
    Search,
    Lock,
}

pub struct Desk {
    shows: Shows,
    rows: usize,
    typed: String,
}

impl Desk {
    pub fn new(start: Start, _: &mut Cx<()>) -> Desk {
        Desk {
            shows: match start.args.first().map(String::as_str) {
                Some("second") => Shows::Second,
                Some("search") => Shows::Search,
                Some("lock") => Shows::Lock,
                _ => Shows::Bar,
            },
            rows: 2,
            typed: String::new(),
        }
    }
}

impl App for Desk {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        match self.shows {
            Shows::Bar | Shows::Second => {
                let second = self.shows == Shows::Second;
                let bar = Bar {
                    display: second.then(|| "HEADLESS-2".into()),
                    name: "deskbar".into(),
                    sides: [true, true, false, false],
                    margins: [Len::Px(4.0), Len::Px(6.0), Len::Auto, Len::Auto],
                    keeps_free: 60.0,
                    ..Bar::default()
                };
                vec![WindowSpec::bar("bar", bar, Extent::FitHeight(164.0))]
            }
            // As Search: in the middle, a part of the height from the top, and it has the keyboard at once.
            Shows::Search => {
                let bar = Bar {
                    name: "search".into(),
                    layer: Layer::Overlay,
                    sides: [true, false, false, false],
                    margins: [Len::Part(0.17), Len::Auto, Len::Auto, Len::Auto],
                    keyboard: BarKeyboard::Exclusive,
                    ..Bar::default()
                };
                vec![WindowSpec::bar("search", bar, Extent::Fit)]
            }
            // The secret is "ok".
            Shows::Lock if self.typed.ends_with("ok") => Vec::new(),
            Shows::Lock => vec![WindowSpec {
                kind: Kind::Lock,
                ..WindowSpec::new("lock", "Lock", 0.0, 0.0)
            }],
        }
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        let typed = || label("part.typed", self.typed.as_str());
        match self.shows {
            Shows::Bar | Shows::Second => column([
                button("part.more", "More").with_menu(),
                button("part.menu", "Menu").with_menu(),
            ])
            .children((0..self.rows).map(|at| text(format!("Row {at}")).height(20.0)))
            .surface(Part::Deskbar),
            Shows::Search => column([typed()]).surface(Part::Search).size(300.0, 60.0),
            Shows::Lock => column([
                label("part.where", format!("{:?}", cx.window_size())),
                typed(),
            ])
            .surface(Part::Sunk),
        }
    }

    fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
        vec![
            MenuItem::new("part.fewer", "One row"),
            MenuItem::new("part.many", "Five rows"),
        ]
    }

    fn event(&mut self, event: Event, cx: &mut Cx<()>) {
        match (event.id.as_str(), event.what) {
            ("part.more", What::Activate) => self.rows += 1,
            ("part.menu", What::Activate) => cx.open_menu("bar", "part.menu"),
            ("part.fewer", What::Activate) => self.rows = 1,
            ("part.many", What::Activate) => self.rows = 5,
            ("", What::Cancel) => cx.quit(),
            // Keys that no control wanted.
            ("", What::Key(press)) => self.typed.extend(press.text),
            _ => {}
        }
    }
}
