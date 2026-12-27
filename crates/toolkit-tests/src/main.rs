//! An app with one of everything that needs a compositor to be tested. Not part of Doma.

mod part;

use std::time::Duration;

use doma_toolkit::*;
use serde_json::{Value, json};

const APP: AppInfo = AppInfo {
    id: "sample",
    name: "Sample",
};

struct Sample {
    clicks: u32,
    selection: Selection,
    chosen: String,
    pasted: String,
    working: bool,
    asking: bool,
    second: bool,
    extra: u32,
}

enum Msg {
    Worked,
}

impl Sample {
    fn new(start: Start, _: &mut Cx<Msg>) -> Sample {
        let saved = start.saved.unwrap_or_default();
        Sample {
            clicks: saved["clicks"].as_u64().unwrap_or(0) as u32,
            selection: Selection::one(0),
            chosen: String::new(),
            pasted: String::new(),
            working: false,
            asking: false,
            second: false,
            extra: 0,
        }
    }
}

const ROWS: usize = 10_000;

impl App for Sample {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let mut windows = vec![WindowSpec::new("main", "Sample", 400.0, 300.0)];
        if self.asking {
            windows.push(WindowSpec::dialog("ask", "Sure?", "main", 260.0));
        }
        if self.second {
            windows.push(WindowSpec::new("second", "Second", 200.0, 120.0));
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            "ask" => column([
                paragraph("Something happens, and it takes more than one line to say what."),
                row([
                    spacer(),
                    button("sample.no", "No").on_escape(),
                    button("sample.yes", "Yes").on_return(),
                ])
                .gap(9.0),
            ])
            .gap(12.0)
            .padding(14.0),
            "second" => column([label("sample.second", "Second")]).padding(10.0),
            _ => column([
                menu_bar([
                    Menu::new(
                        "sample.menu.file",
                        "File",
                        [
                            MenuItem::new("sample.ask", "Ask…").keys("Alt+K"),
                            MenuItem::new("sample.second-window", "Second window").keys("Alt+N"),
                            MenuItem::submenu(
                                "sample.more",
                                "More",
                                [
                                    MenuItem::new("sample.more.one", "One"),
                                    MenuItem::new("sample.more.two", "Two"),
                                ],
                            ),
                        ],
                    ),
                    Menu::new(
                        "sample.menu.window",
                        "Window",
                        [
                            MenuItem::new("sample.maximize", "Maximize")
                                .does(WindowAction::Maximize),
                            MenuItem::new("sample.minimize", "Minimize")
                                .keys("Alt+M")
                                .does(WindowAction::Minimize),
                        ],
                    ),
                ]),
                row([
                    button("sample.add", "Add"),
                    label("sample.clicks", self.clicks.to_string()).grow(),
                    button("sample.work", "Work").disabled(self.working),
                    button("sample.copy", "Copy"),
                    button("sample.paste", "Paste"),
                ])
                .gap(9.0)
                .padding(8.0),
                label("sample.chosen", self.chosen.as_str())
                    .value(self.pasted.as_str())
                    .paddings(0.0, 8.0, 4.0, 8.0),
                List::new("sample.list", ROWS)
                    .selection(&self.selection)
                    .carries()
                    .accepts(&["text/plain"])
                    .show(cx, |at| {
                        row([
                            text(format!("Row {at}")).grow(),
                            text(at.to_string()).soft(),
                        ])
                        .paddings(0.0, 8.0, 0.0, 8.0)
                        .id(format!("sample.row.{at}"))
                        .name(format!("Row {at}"))
                        .with_menu()
                    })
                    .surface(Part::Sunk),
            ])
            .children((0..self.extra).map(|at| text(at.to_string()))),
        }
    }

    fn menu(&self, _: &str, id: &str) -> Vec<MenuItem> {
        match id.strip_prefix("sample.row.") {
            Some(row) => vec![
                MenuItem::heading(format!("Row {row}")),
                MenuItem::new("sample.choose", "Choose"),
                MenuItem::new("sample.nothing", "Nothing").disabled(true),
            ],
            None => Vec::new(),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), event.what) {
            ("sample.add", What::Activate) => self.clicks += 1,
            ("sample.ask", What::Activate) => self.asking = true,
            ("sample.yes" | "sample.no", What::Activate) => self.asking = false,
            ("sample.second-window", What::Activate) => self.second = !self.second,
            ("sample.work", What::Activate) => {
                self.working = true;
                cx.work(|| {
                    std::thread::sleep(Duration::from_millis(300));
                    Msg::Worked
                });
            }
            ("sample.copy", What::Activate) => cx.copy(format!("clicks: {}", self.clicks)),
            ("sample.paste", What::Activate) => cx.paste(event.window, "sample.chosen"),
            ("sample.chosen", What::Paste(text)) => self.pasted = text,
            ("sample.list", What::Select(selection)) => self.selection = selection,
            ("sample.list", What::PickUp) => {
                let row = format!("Row {}", self.selection.single().unwrap_or(0));
                let carried = Carried::new("text/plain", &row).icon("text");
                cx.carry(carried.words(row));
            }
            ("sample.list", What::Drop(dropped)) => self.chosen = dropped.text(),
            ("sample.choose" | "sample.more.one" | "sample.more.two", What::Activate) => {
                self.chosen = format!("{} {}", event.id, event.target).trim().to_string();
            }
            ("", What::Close) if event.window == "main" => cx.quit(),
            ("", What::Close) if event.window == "second" => self.second = false,
            ("", What::Close) => self.asking = false,
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, _: &mut Cx<Msg>) {
        match message {
            Msg::Worked => self.working = false,
        }
    }

    fn row_of(&self, _: &str, _: &str, name: &str) -> Option<usize> {
        name.strip_prefix("Row ")?.parse().ok()
    }

    fn outlives_desktop(&self) -> bool {
        std::env::var_os("SAMPLE_STAYS").is_some()
    }

    fn save(&self) -> Value {
        json!({ "clicks": self.clicks, "from-another-version": [1, 2, 3] })
    }
}

fn main() -> std::process::ExitCode {
    if let Some(path) = std::env::args()
        .nth(1)
        .filter(|path| path.ends_with(".png"))
    {
        // The same window without a compositor, to compare the two. It gets smaller than anybody could use it.
        let mut app = Harness::unreviewed(APP, Sample::new);
        app.save_picture(path).expect("a picture");
        return std::process::ExitCode::SUCCESS;
    }
    if std::env::args().len() > 1 {
        return run(part::PART, part::Desk::new);
    }
    run(APP, Sample::new)
}
