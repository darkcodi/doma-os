//! What the window shows, and what its buttons and menus do.

use std::rc::Rc;

use doma_toolkit::*;

use crate::{
    address,
    app::{Asking, FIND, MAIN, Msg, Pasting, SCREEN, Script, TABS, Terminal},
    colors::Ground,
    feed::Call,
    find::Search,
    links::{self, Target},
    open::Wish,
    pane::{Did, Pane, Raster, cursor},
    risk::Risk,
    screen::Light,
    session::Session,
    settings::{KEPT, SIZES, Settings, Shape},
    shell::{Order, Room},
    who::Who,
    words,
};

/// The menu bar has the same for the tab in front.
fn edit(marked: bool) -> Vec<MenuItem> {
    vec![
        MenuItem::new("terminal.copy", "Copy")
            .keys("Ctrl+Shift+C")
            .enabled(marked),
        MenuItem::new("terminal.paste", "Paste").keys("Ctrl+Shift+V"),
        MenuItem::line(),
        MenuItem::new("terminal.select-all", "Select all").keys("Ctrl+Shift+A"),
        MenuItem::new("terminal.open-find", "Find").keys("Ctrl+Shift+F"),
    ]
}

impl Terminal {
    fn menus(&self) -> View {
        let several = self.tabs.len() > 1;
        let marked = self.tab().is_some_and(|tab| tab.has_marked());
        let size = SIZES.iter().position(|size| *size == self.settings.size);
        menu_bar([
            Menu::new(
                "terminal.menu.file",
                "File",
                [
                    MenuItem::new("terminal.new-tab", "New tab").keys("Ctrl+Shift+T"),
                    MenuItem::new("terminal.new-window", "New window").keys("Ctrl+Shift+N"),
                    MenuItem::line(),
                    MenuItem::new("terminal.close-tab", "Close tab").keys("Ctrl+Shift+W"),
                    MenuItem::new("terminal.close", "Close window").keys("Ctrl+Shift+Q"),
                ],
            ),
            Menu::new("terminal.menu.edit", "Edit", edit(marked)),
            Menu::new(
                "terminal.menu.view",
                "View",
                [
                    MenuItem::new("terminal.larger", "Larger letters")
                        .keys("Ctrl+Plus")
                        .enabled(size < Some(SIZES.len() - 1)),
                    MenuItem::new("terminal.smaller", "Smaller letters")
                        .keys("Ctrl+-")
                        .enabled(size > Some(0)),
                    MenuItem::new("terminal.usual-size", "Usual size").keys("Ctrl+0"),
                    MenuItem::line(),
                    MenuItem::new("terminal.next-tab", "Next tab")
                        .keys("Ctrl+Tab")
                        .enabled(several),
                    MenuItem::new("terminal.previous-tab", "Previous tab")
                        .keys("Ctrl+Shift+Tab")
                        .enabled(several),
                    MenuItem::line(),
                    MenuItem::new("terminal.settings", "Settings"),
                ],
            ),
            Menu::help("terminal"),
        ])
    }

    fn screen(&self, tab: &Rc<Session>, cx: &ViewCx) -> View {
        let look = cx.look();
        let size = CellSize::new(self.settings.size.into(), look, cx.scale());
        let [above, beside] = look.size.terminal.inset.map(|inset| cx.px(inset));
        let raster = Raster {
            size,
            left: beside,
            top: above,
        };
        // Before the first picture, nobody knows how large it is.
        cx.room(SCREEN);
        let place = cx.scroll_place(SCREEN);
        let port = place.map_or(Size::new(80 * size.wide, 24 * size.high), |(_, port)| port);
        let room = Room {
            columns: ((port.width - 2 * beside) / size.wide).max(0) as usize,
            rows: ((port.height - 2 * above) / size.high).max(0) as usize,
            cell: (size.wide as u16, size.high as u16),
        };
        let leads = tab
            .link
            .borrow()
            .as_ref()
            .and_then(|link| match &link.target {
                Target::Address(address) => Some(links::shown(address)),
                Target::File(file) => Some(file.to_string_lossy().into_owned()),
                Target::Perhaps(_) => None,
            });
        let opens = self.ctrl && leads.is_some();
        let light = Light {
            front: self.active,
            lit: self.lit,
        };
        let seen = tab.look(room, place.map(|(at, _)| at.y), &self.palette, light, opens);
        cx.knows_part(SCREEN, seen.at..seen.at + port.height);
        // Below the last row is as much as belongs to no whole one.
        let rest = port.height - above - room.rows as i32 * size.high;
        let total = above + seen.total as i32 * size.high + rest;
        let ink = seen.shown.ink;
        let over = seen
            .shown
            .cursor
            .into_iter()
            .flat_map(|(row, column, shape)| {
                let (x, y) = (
                    column as i32 * size.wide,
                    (row as i32 - seen.first as i32) * size.high,
                );
                let cell = Rect::new(x, y, size.wide, size.high);
                cursor(shape, cell, cx.px(1.0))
                    .into_iter()
                    .map(move |part| (part, ink))
            });
        let cells = Cells {
            rows: seen.rows.clone(),
            size,
            left: beside,
            ground: seen.shown.ground,
            over: over.collect(),
        };
        let high = cells.height() as f32 / cx.scale();
        let pane = Pane {
            tab: tab.clone(),
            rows: seen.rows,
            shown: seen.shown,
            raster,
            total: seen.total,
            opens,
            ours: self.ours.clone(),
            is_root: matches!(tab.who(), Who::Root(_)),
        };
        let mut view = View::of(SCREEN, Kit::Terminal, pane)
            .name(tab.name())
            .surface(Part::Sunk)
            .padding(2.0)
            .child(
                View::of("", Kit::GenericContainer, cells)
                    .height(high)
                    .rigid(),
            )
            .min_height(0.0)
            .first_focus()
            .with_menu()
            .grow();
        if let (Some(leads), Some((row, column, count))) = (leads, seen.link) {
            let part = Rect::new(
                beside + column as i32 * size.wide,
                above + row as i32 * size.high,
                count as i32 * size.wide,
                size.high,
            );
            let words = format!("{}\nCtrl+click opens it", words::plain(&leads, 300));
            view = view.tooltip_of(part, words);
        }
        view.scroll = Some(Scroll {
            down: true,
            part: Some(Virtual {
                start: above + seen.first as i32 * size.high,
                total,
            }),
            to: Some(seen.at),
            line: Some(size.high),
            ..Scroll::default()
        });
        view
    }

    fn finder(&self, search: &Search) -> View {
        let nothing = !search.text.is_empty() && search.now.is_none();
        row([
            label(
                "terminal.find.said",
                if nothing { "Not found:" } else { "Find:" },
            )
            .width(66.0)
            .rigid(),
            text_field(FIND, search.text.as_str())
                .name("Find")
                .max_width(260.0)
                .grow(),
            button("terminal.find.older", "Previous").disabled(search.now.is_none()),
            button("terminal.find.newer", "Next").disabled(search.now.is_none()),
            column([]).grow(),
            button("terminal.find.close", "Close").on_escape(),
        ])
        .gap(6.0)
        .paddings(5.0, 6.0, 5.0, 6.0)
        .rigid()
    }

    fn main(&self, cx: &ViewCx) -> View {
        let Some(tab) = self.tab() else {
            return column([self.menus()]);
        };
        let screen = self.screen(tab, cx);
        let content = if self.tabs.len() > 1 {
            let names = self.tabs.iter().map(|tab| OpenTab {
                id: format!("terminal.tab.{}", tab.number),
                text: tab.name(),
                marked: tab.rang.get(),
                sign: sign_of(&tab.who()),
            });
            open_tabs(TABS, self.front, names, screen).margins(4.0, 0.0, 0.0, 0.0)
        } else {
            screen
        };
        let content = match self.left_out {
            0 => content,
            count => with_sign(content, left_out(count)),
        };
        let mut menus = self.menus();
        // One tab alone has no name but in the title.
        if let Some(sign) = sign_of(&tab.who()).filter(|_| self.tabs.len() == 1) {
            let own = sign.beside_menus("terminal.who", tab.name());
            menus = row([menus.grow(), own]).align(Align::Start);
        }
        let search = tab.search.borrow();
        let finder = search.as_ref().map(|search| self.finder(search));
        column([menus, content].into_iter().chain(finder))
    }

    fn question(&self, asking: &Asking) -> View {
        match asking {
            Asking::Close(which, programs) => {
                let runs = match programs.as_slice() {
                    [one] => format!("“{one}” is still running."),
                    more => format!(
                        "{} programs are still running: {}.",
                        more.len(),
                        listed(more)
                    ),
                };
                let (question, button_says) = match which {
                    Some(_) => ("Close this tab?", "Close tab"),
                    None => ("Close this window?", "Close window"),
                };
                let ends = if programs.len() == 1 {
                    "It ends"
                } else {
                    "They end"
                };
                let more = format!("{runs} {ends}, and what isn’t saved in there is lost.");
                alert(
                    "terminal.asks-close",
                    "warn",
                    question,
                    more,
                    [
                        button("terminal.asks-close.cancel", "Cancel").on_escape(),
                        button("terminal.asks-close.confirm", button_says).on_return(),
                    ],
                )
            }
            Asking::Paste(own) => paste_question(own),
        }
    }

    fn settings_view(&self) -> View {
        let own = &self.settings;
        let ground = |id: &str, words: &str, ground| {
            radio(
                format!("terminal.settings.{id}"),
                words,
                own.ground == ground,
            )
        };
        let lines = |count: u32| {
            let text = count.to_string();
            let (front, back) = text.split_at(text.len() - 3);
            format!("{front},{back}")
        };
        column([
            form([
                line(
                    "Colors:",
                    radios(
                        "terminal.settings.colors",
                        "Colors",
                        [
                            ground("white", "Black on white", Ground::White),
                            ground("black", "Light on black", Ground::Black),
                        ],
                    ),
                ),
                line(
                    "Size of letters:",
                    drop_down(
                        "terminal.settings.size",
                        SIZES.iter().position(|size| *size == own.size),
                        SIZES.map(|size| size.to_string()),
                    ),
                ),
                line(
                    "Cursor:",
                    drop_down(
                        "terminal.settings.cursor",
                        Shape::ALL
                            .iter()
                            .position(|(shape, _)| *shape == own.cursor),
                        Shape::ALL.map(|(_, name)| name),
                    ),
                ),
                line(
                    "",
                    check_box("terminal.settings.blinks", "The cursor blinks", own.blinks),
                ),
                line(
                    "Pasting:",
                    check_box(
                        "terminal.settings.checks-paste",
                        "Ask when it is risky",
                        own.checks_paste,
                    )
                    .tooltip("Asks before something from the internet runs,\nand leaves out letters that nobody can see"),
                ),
                line(
                    "Lines to keep:",
                    drop_down(
                        "terminal.settings.kept",
                        KEPT.iter().position(|kept| *kept == own.kept),
                        KEPT.map(lines),
                    ),
                ),
                line(
                    "",
                    check_box(
                        "terminal.settings.marks",
                        "Mark root and other computers",
                        own.marks,
                    ),
                ),
            ])
            .label_width(Track::Fit),
            buttons([button("terminal.settings.close", "Close")
                .on_return()
                .on_escape()]),
        ])
        .gap(14.0)
        .padding(14.0)
    }

    fn change_setting(&mut self, id: &str, value: Value) {
        let own = self.settings;
        let new = match (id.strip_prefix("terminal.settings.").unwrap_or(id), value) {
            ("white", _) => Settings {
                ground: Ground::White,
                ..own
            },
            ("black", _) => Settings {
                ground: Ground::Black,
                ..own
            },
            ("size", Value::Choice(at)) => Settings {
                size: SIZES[at.min(SIZES.len() - 1)],
                ..own
            },
            ("cursor", Value::Choice(at)) => Settings {
                cursor: Shape::ALL[at.min(2)].0,
                ..own
            },
            ("kept", Value::Choice(at)) => Settings {
                kept: KEPT[at.min(KEPT.len() - 1)],
                ..own
            },
            ("blinks", Value::Bool(on)) => Settings { blinks: on, ..own },
            ("checks-paste", Value::Bool(on)) => Settings {
                checks_paste: on,
                ..own
            },
            ("marks", Value::Bool(on)) => Settings { marks: on, ..own },
            _ => own,
        };
        self.set(new);
    }

    fn open_find(&mut self, cx: &mut Cx<Msg>) {
        if let Some(tab) = self.tab() {
            // What is selected is often what somebody looks for.
            let marked = tab
                .marked()
                .filter(|text| !text.contains('\r') && !text.contains('\n') && text.len() < 200);
            if tab.search.borrow().is_none() {
                tab.search.replace(Some(Search::new()));
            }
            if let Some(marked) = marked {
                tab.search_for(&marked);
            }
            cx.focus(MAIN, FIND);
        }
    }

    fn close_find(&mut self, cx: &mut Cx<Msg>) {
        if let Some(tab) = self.tab() {
            tab.search.replace(None);
        }
        cx.focus(MAIN, SCREEN);
    }

    fn command(&mut self, id: &str, cx: &mut Cx<Msg>) {
        let count = self.tabs.len().max(1);
        match id {
            "terminal.new-tab" => {
                let folder = self
                    .tab()
                    .and_then(|tab| tab.folder())
                    .or_else(|| self.folder.clone());
                self.open(
                    &Order {
                        command: Vec::new(),
                        folder,
                    },
                    cx,
                );
            }
            "terminal.new-window" => {
                let folder = self
                    .tab()
                    .and_then(|tab| tab.folder())
                    .or_else(|| self.folder.clone());
                self.ask(Wish::Window(folder), cx);
            }
            "terminal.close-tab" => self.close(self.front, cx),
            "terminal.close" => self.close_all(),
            "terminal.copy" => {
                if let Some(text) = self.tab().and_then(|tab| tab.marked()) {
                    cx.copy(text);
                }
            }
            "terminal.paste" if self.png_only => {
                if let Some(tab) = self.tab() {
                    cx.paste_as_for(
                        MAIN,
                        SCREEN,
                        &["image/png"],
                        tab.number.to_string(),
                        crate::picture::MOST,
                    );
                }
            }
            "terminal.paste" => cx.paste(MAIN, SCREEN),
            "terminal.select-all" => {
                if let Some(tab) = self.tab() {
                    tab.mark_all();
                    cx.offer_marked(tab.marked().unwrap_or_default());
                }
            }
            "terminal.open-find" => self.open_find(cx),
            "terminal.find.older" | "terminal.find.newer" => {
                if let Some(tab) = self.tab() {
                    tab.search_on(id == "terminal.find.older");
                }
            }
            "terminal.find.close" => self.close_find(cx),
            "terminal.larger" => self.set(self.settings.zoomed(1)),
            "terminal.smaller" => self.set(self.settings.zoomed(-1)),
            "terminal.usual-size" => self.set(self.settings.usual_size()),
            "terminal.next-tab" => self.go((self.front + 1) % count, cx),
            "terminal.previous-tab" => self.go((self.front + count - 1) % count, cx),
            "terminal.settings" => self.setting = true,
            "terminal.settings.close" => self.setting = false,
            "terminal.about" => self.ask(Wish::About, cx),
            "terminal.open-link" => self.follow_link(cx),
            "terminal.copy-link" => {
                let link = self.tab().and_then(|tab| tab.link.borrow().clone());
                if let Some(Target::Address(address)) = link.map(|link| link.target) {
                    cx.copy(address);
                }
            }
            "terminal.trouble.close" => self.trouble = None,
            "terminal.asks-close.cancel" | "terminal.asks-paste.cancel" => self.asking = None,
            "terminal.asks-close.confirm" => match self.asking.take() {
                Some(Asking::Close(Some(number), _)) => self.drop_tab(number, cx),
                Some(Asking::Close(None, _)) => self.tabs.clear(),
                other => self.asking = other,
            },
            "terminal.asks-paste.open" => self.open_script(cx),
            "terminal.asks-paste.confirm" => {
                if let Some(Asking::Paste(own)) = self.asking.take() {
                    if let Some(at) = self.place(own.tab) {
                        self.tabs[at].paste(&own.text);
                    }
                    self.typed(cx);
                }
            }
            _ => {}
        }
    }
}

/// How many lines of a paste show. Whoever pastes more knows what it is.
const MOST_LINES: usize = 8;

fn left_out(count: usize) -> String {
    match count {
        1 => "1 hidden character was left out.".into(),
        count => format!("{count} hidden characters were left out."),
    }
}

/// Something that happened, in the lower right corner until the next key. Nothing in the program moves for it.
fn with_sign(content: View, words: String) -> View {
    let sign = row([text(words).id("terminal.left-out")])
        .surface(Part::Tip)
        .paddings(1.0, 6.0, 1.0, 6.0);
    stack([content, sign.pinned(Len::Auto, Len::Auto, 20.0, 4.0)]).grow()
}

/// Several lines of a paste, and the middle of it only if there is room.
fn pasted_lines(text: &str) -> View {
    let lines: Vec<&str> = text.trim_end_matches('\n').lines().collect();
    let shown = |line: &&str| self::text(words::short(line, 60)).text(Type::Mono);
    let mut views: Vec<View> = lines.iter().take(MOST_LINES).map(shown).collect();
    if lines.len() > MOST_LINES {
        // The last one is what runs in the end.
        views.truncate(MOST_LINES - 2);
        views.push(self::text("…"));
        views.extend(lines.last().map(shown));
    }
    column(views).padding(6.0).surface(Part::Sunk).clip()
}

fn paste_question(own: &Pasting) -> View {
    let hidden =
        (own.hidden > 0).then(|| paragraph(left_out(own.hidden)).id("terminal.asks-paste.hidden"));
    if let Some(risk) = &own.risk {
        return risky_paste(own, risk, hidden);
    }
    let count = own.text.trim_end_matches('\n').lines().count();
    let question = match count {
        1 => "Paste this line?".to_string(),
        count => format!("Paste {count} lines?"),
    };
    let more =
        paragraph("The program in this tab takes every line for a command, and runs it at once.")
            .id("terminal.asks-paste.more")
            .margins(8.0, 0.0, 8.0, 0.0);
    let words = [
        paragraph(question.as_str()).id("terminal.asks-paste.question"),
        more,
        pasted_lines(&own.text),
    ];
    let hidden = hidden.map(|words| words.margins(8.0, 0.0, 0.0, 0.0));
    dialog(
        "warn",
        words.into_iter().chain(hidden),
        [
            button("terminal.asks-paste.cancel", "Cancel").on_escape(),
            button("terminal.asks-paste.confirm", "Paste").on_return(),
        ],
    )
    .id("terminal.asks-paste")
    .name(question)
    .role(Kit::AlertDialog)
}

/// Before a paste that runs something which it doesn't show.
fn risky_paste(own: &Pasting, risk: &Risk, hidden: Option<View>) -> View {
    let question = match risk.from.is_empty() {
        true => "This runs something without showing it to you.",
        false => "This runs a program from the internet without showing it to you.",
    };
    let mut words = vec![
        paragraph(question)
            .id("terminal.asks-paste.question")
            .strong(),
    ];
    let command = risk.command.trim_end();
    words.push(
        match command.contains('\n') {
            true => pasted_lines(command),
            false => {
                let command = words::short(command, 300);
                paragraph(words::breakable(&command)).name(command)
            }
        }
        .id("terminal.asks-paste.command"),
    );

    let hosts: Vec<Option<address::Host>> = risk
        .from
        .iter()
        .map(|own| address::host(own.host()))
        .collect();
    let mut facts = Vec::new();
    if let Some(decoded) = &risk.decoded {
        let decoded = words::short(decoded, 300);
        let view = paragraph(words::breakable(&decoded)).name(decoded);
        facts.push((text("Decoded:"), view.id("terminal.asks-paste.decoded")));
    }
    for (at, host) in hosts.iter().take(3).enumerate() {
        let view = match host {
            Some(host) => rich("", host.marked()).wrapped(),
            None => paragraph("An address that this doesn’t say."),
        };
        let what = if at == 0 { "From:" } else { "" };
        facts.push((
            text(what),
            view.id(format!("terminal.asks-paste.from.{at}")),
        ));
    }
    if !facts.is_empty() {
        let cells = facts
            .into_iter()
            .flat_map(|(what, is)| [what.align_self(Align::Start), is]);
        let columns = [Track::Fit, Track::Share(1.0, 0.0.into())];
        words.push(grid(columns, cells).gap(12.0).line_gap(5.0));
    }
    let warning = hosts.iter().flatten().find_map(address::Host::warning);
    words.extend(warning.map(|warning| {
        paragraph(warning)
            .id("terminal.asks-paste.warning")
            .strong()
    }));
    words.extend(hidden);
    let all = own.text.trim().lines().count();
    if all > command.lines().count() {
        words.push(
            paragraph(format!("There are {all} lines in this paste."))
                .id("terminal.asks-paste.lines"),
        );
    }
    let said = match &own.script {
        Script::Closed => None,
        Script::Loading => Some("Loading the script. Nothing runs.".to_string()),
        Script::Open => Some("The script is open in Notepad. Nothing has run.".to_string()),
        Script::Failed(why) => Some(format!("The script can’t be opened. {why}")),
    };
    words.extend(said.map(|said| paragraph(said).id("terminal.asks-paste.said")));

    let can_open = risk.decoded.is_some() || risk.from.iter().any(|own| own.whole().is_some());
    let open = can_open.then(|| {
        button("terminal.asks-paste.open", "Open the script")
            .on_return()
            .disabled(own.script == Script::Loading)
    });
    let cancel = button("terminal.asks-paste.cancel", "Cancel").on_escape();
    let rest = [
        button("terminal.asks-paste.confirm", "Paste"),
        cancel.when(!can_open, View::on_return),
    ];
    let mut view = dialog(
        "terminal",
        [column(words).gap(9.0)],
        open.into_iter().chain(rest),
    )
    .id("terminal.asks-paste")
    .name(question)
    .role(Kit::AlertDialog);
    view.sound = Some("question");
    view
}

/// The mark of a tab. Its shape says it, too, for whoever can't tell the colors apart.
fn sign_of(who: &Who) -> Option<TabSign> {
    match who {
        Who::Person => None,
        Who::Root(_) => Some(TabSign {
            glyph: "terminal-root",
            paint: Paint::Root,
            says: "This runs as root, who may change everything on this computer.".into(),
        }),
        Who::Away(computer) => Some(TabSign {
            glyph: "terminal-away",
            paint: Paint::Away,
            says: format!("What you type goes to another computer: {computer}"),
        }),
    }
}

fn listed(programs: &[String]) -> String {
    const MOST: usize = 4;
    let (last, front) = programs.split_last().expect("there are several");
    if programs.len() > MOST {
        return format!(
            "{} and {} more",
            programs[..MOST - 1].join(", "),
            programs.len() + 1 - MOST
        );
    }
    format!("{} and {last}", front.join(", "))
}

impl App for Terminal {
    type Msg = Msg;
    const PREFERENCES: &'static str = "terminal";

    fn preferences(&self) -> serde_json::Value {
        serde_json::json!(self.settings)
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let settings = cx.preferences_as::<Settings>().checked();
        if self.settings != settings {
            self.set(settings);
            self.wake_cursor(cx);
        }
    }

    fn windows(&self) -> Vec<WindowSpec> {
        let mut windows = Vec::new();
        let sizes = &Look::built_in().size.message;
        if let Some(tab) = self.tab() {
            let title = format!("{} - Terminal", tab.name());
            // Room for 80 columns and 24 rows, at any scale.
            windows.push(
                WindowSpec::new(MAIN, title, 672.0, 454.0)
                    .icon("terminal")
                    .min_size(400.0, 160.0),
            );
        }
        if self.setting && !self.tabs.is_empty() {
            windows.push(WindowSpec::dialog(
                "settings",
                "Terminal settings",
                MAIN,
                340.0,
            ));
        }
        if let Some(asking) = &self.asking {
            let title = match asking {
                Asking::Close(Some(_), _) => "Close tab",
                Asking::Close(None, _) => "Close window",
                Asking::Paste(own) if own.risk.is_some() => "Terminal",
                Asking::Paste(..) => "Paste",
            };
            let width = match asking {
                // As in the approved picture.
                Asking::Paste(own) if own.risk.is_some() => 430.0,
                _ => sizes.width + 60.0,
            };
            windows.push(WindowSpec::dialog("asks", title, MAIN, width));
        }
        if self.trouble.is_some() {
            windows.push(WindowSpec::alert("trouble", "Terminal", MAIN));
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match (window, &self.asking) {
            (MAIN, _) => self.main(cx),
            ("settings", _) => self.settings_view(),
            ("asks", Some(asking)) => self.question(asking),
            ("trouble", _) => {
                let words = self.trouble.clone().unwrap_or_default();
                alert(
                    "terminal.trouble",
                    "error",
                    words,
                    "",
                    [button("terminal.trouble.close", "OK")
                        .on_return()
                        .on_escape()],
                )
            }
            _ => View::new(),
        }
    }

    fn menu(&self, _: &str, id: &str) -> Vec<MenuItem> {
        let Some(tab) = self.tab().filter(|_| id == SCREEN) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        let link = tab.link.borrow();
        match link.as_ref().map(|link| &link.target) {
            Some(Target::Address(_)) => items.extend([
                MenuItem::new("terminal.open-link", "Open address"),
                MenuItem::new("terminal.copy-link", "Copy address"),
                MenuItem::line(),
            ]),
            Some(Target::File(_)) => {
                items.extend([
                    MenuItem::new("terminal.open-link", "Open file"),
                    MenuItem::line(),
                ]);
            }
            _ => {}
        }
        items.extend(edit(tab.has_marked()));
        items
    }

    fn clipboard(&mut self, holds: Holds, _: &mut Cx<Msg>) {
        self.png_only = holds.png_only;
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let before = self.settings;
        match (event.id.as_str(), event.what) {
            ("", What::Close) => match event.window.as_str() {
                MAIN => self.close_all(),
                "settings" => self.setting = false,
                "asks" => self.asking = None,
                _ => self.trouble = None,
            },
            (SCREEN, What::Custom(did)) => {
                if let Ok(did) = serde_json::from_value::<Did>(did) {
                    self.event_of_screen(did, cx);
                }
            }
            (SCREEN, What::Paste(text)) => self.paste(text, cx),
            (SCREEN, What::PasteAs { data, .. }) => {
                if let Ok(number) = event.target.parse()
                    && self.place(number).is_some()
                    && let Some(folder) = self.runtime.clone()
                {
                    cx.work(move || {
                        Msg::Picture(number, crate::picture::save(&folder, &data).ok())
                    });
                }
            }
            (TABS, What::Change(Value::Choice(at))) => self.go(at, cx),
            (TABS, What::Part(at)) => self.close(at, cx),
            (TABS, What::Move { from, to }) if from.max(to) < self.tabs.len() => {
                let tab = self.tabs.remove(from);
                self.tabs.insert(to, tab);
                self.front = to;
            }
            (FIND, What::Change(Value::Text(text))) => {
                if let Some(tab) = self.tab() {
                    tab.search_for(&text);
                }
            }
            // Return goes on to the one before, as most of what somebody looks for is further up.
            (FIND, What::Submit) => self.command(
                if event.mods.shift {
                    "terminal.find.newer"
                } else {
                    "terminal.find.older"
                },
                cx,
            ),
            (id, What::Change(value)) => self.change_setting(id, value),
            (id, What::Activate) => {
                let id = id.to_string();
                self.command(&id, cx);
            }
            _ => {}
        }
        if self.settings != before {
            cx.preferences_changed();
            self.wake_cursor(cx);
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Picture(number, path) => {
                if let Some(text) = path
                    && let Some(at) = self.place(number)
                {
                    self.tabs[at].paste(&text);
                    if at == self.front {
                        self.typed(cx);
                    }
                }
            }
            Msg::Call(number, call) => self.called(number, call, cx),
            Msg::Listen(number) => {
                let tab = self.place(number).map(|at| &self.tabs[at]);
                if tab.is_some_and(|tab| tab.listen()) {
                    self.called(number, Call::News, cx);
                }
            }
            Msg::LookInside(number) => {
                self.looking.retain(|own| *own != number);
                self.look_inside(number, 0, cx);
            }
            Msg::LookAgain(number, waited) => self.look_again(number, waited, cx),
            Msg::Blink => self.blink(cx),
            Msg::IsFile { tab, word, file } => self.found_file(tab, &word, file),
            Msg::Ask(wish) => self.ask(wish, cx),
            Msg::Read(number, wish) => self.read_script(number, wish, cx),
            Msg::Script(number, opened) => self.opened_script(number, opened),
            Msg::Trouble(Some(trouble)) => self.trouble = Some(trouble),
            Msg::Trouble(None) => {}
        }
    }

    /// The programs in the tabs would end with it.
    fn outlives_desktop(&self) -> bool {
        true
    }
}
