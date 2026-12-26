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
    /// A second one below the first, which moves when the first one grows, and looks the same.
    Two,
    Search,
    Lock,
    /// A bar at the lower edge, with a popup above it.
    Low,
    /// A bar that comes to the front with a third row, and goes back with the second button.
    Rises,
    /// A bar that passes keys on, as a preview does.
    Keys,
}

pub struct Desk {
    shows: Shows,
    rows: usize,
    typed: String,
    open: bool,
}

/// Writes down the places of all keys, and when they are let go.
#[derive(Debug, Clone, PartialEq)]
struct Passes;

impl Control for Passes {
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let line = match input {
            Input::Focus => {
                cx.all_keys(true);
                return true;
            }
            Input::Key(press) => format!(
                "+{}{}",
                press.code.unwrap_or(0),
                if press.mods.ctrl && press.mods.alt {
                    " out"
                } else {
                    ""
                }
            ),
            Input::KeyUp(code) => format!("-{code}"),
            _ => return false,
        };
        cx.tell(What::Custom(line.into()));
        true
    }

    fn focusable(&self) -> bool {
        true
    }
}

impl Desk {
    pub fn new(start: Start, _: &mut Cx<()>) -> Desk {
        Desk {
            shows: match start.args.first().map(String::as_str) {
                Some("second") => Shows::Second,
                Some("two") => Shows::Two,
                Some("search") => Shows::Search,
                Some("lock") => Shows::Lock,
                Some("rises") => Shows::Rises,
                Some("low") => Shows::Low,
                Some("keys") => Shows::Keys,
                _ => Shows::Bar,
            },
            rows: 2,
            typed: String::new(),
            open: false,
        }
    }
}

impl App for Desk {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        match self.shows {
            Shows::Bar | Shows::Second | Shows::Rises => {
                let second = self.shows == Shows::Second;
                let bar = Bar {
                    display: second.then(|| "HEADLESS-2".into()),
                    name: "taskbar".into(),
                    layer: match self.shows == Shows::Rises && self.rows > 2 {
                        true => Layer::Overlay,
                        false => Layer::Top,
                    },
                    sides: [true, true, false, false],
                    margins: [Len::Px(4.0), Len::Px(6.0), Len::Auto, Len::Auto],
                    keeps_free: 60.0,
                    ..Bar::default()
                };
                vec![WindowSpec::bar("bar", bar, Extent::FitHeight(164.0))]
            }
            Shows::Low => {
                let bar = Bar {
                    name: "taskbar".into(),
                    sides: [false, true, true, false],
                    margins: [Len::Auto, Len::Px(6.0), Len::Px(4.0), Len::Auto],
                    ..Bar::default()
                };
                let mut windows = vec![WindowSpec::bar("bar", bar, Extent::FitHeight(164.0))];
                if self.open {
                    windows.push(WindowSpec::popup(
                        "popup",
                        "bar",
                        "part.open",
                        Extent::FitHeight(120.0),
                    ));
                }
                windows
            }
            Shows::Keys => {
                let bar = Bar {
                    name: "keys".into(),
                    sides: [true, false, false, false],
                    keyboard: BarKeyboard::Exclusive,
                    ..Bar::default()
                };
                vec![WindowSpec::bar("keys", bar, Extent::Fixed(400.0, 100.0))]
            }
            Shows::Two => {
                let bar = |key: &str, top: f32| {
                    let bar = Bar {
                        name: key.into(),
                        sides: [true, true, false, false],
                        margins: [Len::Px(top), Len::Px(6.0), Len::Auto, Len::Auto],
                        ..Bar::default()
                    };
                    WindowSpec::bar(key, bar, Extent::FitHeight(164.0))
                };
                vec![
                    bar("bar", 4.0),
                    bar("below", 200.0 + 20.0 * self.rows as f32),
                ]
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
                ..WindowSpec::new("lock", "Lock", 0.0, 0.0).min_size(0.0, 0.0)
            }],
        }
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let typed = || label("part.typed", self.typed.as_str());
        match self.shows {
            Shows::Two if window == "below" => {
                column([text("Below").height(20.0)]).surface(Part::Taskbar)
            }
            Shows::Low if window == "popup" => column([button("part.more", "More")])
                .children((0..self.rows).map(|at| text(format!("Row {at}")).height(20.0)))
                .surface(Part::Menu),
            Shows::Low => column([button("part.open", "Open")]).surface(Part::Taskbar),
            Shows::Keys => column([
                typed(),
                View::of("part.keys", Kit::Document, Passes)
                    .grow()
                    .first_focus(),
            ])
            .surface(Part::Taskbar),
            Shows::Bar | Shows::Second | Shows::Rises | Shows::Two => column([
                button("part.more", "More").with_menu(),
                button("part.menu", "Menu").with_menu(),
            ])
            .children((0..self.rows).map(|at| text(format!("Row {at}")).height(20.0)))
            .surface(Part::Taskbar),
            Shows::Search => column([typed()]).surface(Part::Window).size(300.0, 60.0),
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
            ("part.menu", What::Activate) if self.shows == Shows::Rises => self.rows = 2,
            ("part.menu", What::Activate) => cx.open_menu("bar", "part.menu"),
            ("part.open", What::Activate) => self.open = true,
            ("part.keys", What::Custom(line)) => {
                self.typed = format!("{} {}", self.typed, line.as_str().unwrap_or("?"));
            }
            ("part.fewer", What::Activate) => self.rows = 1,
            ("part.many", What::Activate) => self.rows = 5,
            ("", What::Cancel) => cx.quit(),
            // Keys that no control wanted.
            ("", What::Key(press)) => self.typed.extend(press.text),
            _ => {}
        }
    }
}
