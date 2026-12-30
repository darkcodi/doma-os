//! What the windows show.

use doma_toolkit::*;

use crate::{
    app::{APP, Asking, Doc, Finding, Msg, Notepad, Stage, TEXT, WHAT, WITH},
    format::ENCODINGS,
};

fn item(id: &str, words: &str) -> MenuItem {
    MenuItem::new(format!("notepad.{id}"), words)
}

impl Notepad {
    fn menus(&self, doc: &Doc) -> View {
        let ready = doc.stage == Stage::Ready;
        let writes = ready && !doc.fixed;
        let marked = !doc.paper.selected().is_empty();
        let recent = self.recent.iter().enumerate().map(|(at, file)| {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            item(&format!("recent.{at}"), &name)
        });
        let file = [
            item("new", "New").keys("Alt+N"),
            item("open", "Open").keys("Alt+O"),
            MenuItem::submenu("notepad.recent", "Recent files", recent)
                .disabled(self.recent.is_empty()),
            MenuItem::line(),
            item("save", "Save")
                .keys("Alt+S")
                .enabled(writes && !doc.saving),
            item("save-as", "Save as")
                .keys("Alt+Shift+S")
                .enabled(ready && !doc.saving && !doc.is_no_text()),
            MenuItem::line(),
            item("print", "Print…")
                .keys("Alt+P")
                .enabled(ready && !doc.is_no_text()),
            MenuItem::line(),
            item("close", "Close").keys("Alt+W"),
        ];
        let edit = [
            item("undo", "Undo")
                .keys("Alt+Z")
                .enabled(writes && doc.paper.can_undo()),
            item("redo", "Redo")
                .keys("Alt+Shift+Z")
                .enabled(writes && doc.paper.can_redo()),
            MenuItem::line(),
            item("cut", "Cut").keys("Alt+X").enabled(writes && marked),
            item("copy", "Copy").keys("Alt+C").enabled(marked),
            item("paste", "Paste").keys("Alt+V").enabled(writes),
            item("delete", "Delete").enabled(writes && marked),
            MenuItem::line(),
            item("find", "Find").keys("Alt+F").enabled(ready),
            item("find.next", "Find next")
                .keys("F3")
                .enabled(!doc.finding.what.is_empty()),
            item("replace", "Replace").keys("Alt+H").enabled(writes),
            item("go-to", "Go to line").keys("Alt+G").enabled(ready),
            MenuItem::line(),
            item("select-all", "Select all")
                .keys("Alt+A")
                .enabled(ready),
            item("date", "Insert date and time")
                .keys("F5")
                .enabled(writes),
        ];
        let own = self.settings;
        let read_as = ENCODINGS.iter().map(|(id, words)| {
            item(&format!("read-as.{id}"), words).chosen(doc.format.encoding == *id)
        });
        let view = [
            item("wrap", "Wrap long lines").checked(own.wrap),
            item("even", "Letters of one width").checked(own.even),
            MenuItem::line(),
            item("larger", "Larger letters")
                .keys("Alt+Plus")
                .disabled(own.is_largest()),
            item("smaller", "Smaller letters")
                .keys("Alt+-")
                .disabled(own.is_smallest()),
            item("usual-size", "Usual size").keys("Alt+0"),
            MenuItem::line(),
            // For a file that shows the wrong letters. With changes in it, there would be two texts.
            MenuItem::submenu("notepad.read-as", "Read again as", read_as)
                .disabled(doc.file.is_none() || doc.is_changed() || !ready),
            item("status-bar", "Status bar").checked(own.status),
        ];
        menu_bar([
            Menu::new("notepad.menu.file", "File", file),
            Menu::new("notepad.menu.edit", "Edit", edit),
            Menu::new("notepad.menu.view", "View", view),
            Menu::help("notepad"),
        ])
    }

    fn status(&self, doc: &Doc) -> View {
        let said = match doc.stage {
            Stage::Opening { .. } => "Opening the file",
            _ if doc.saving => "Saving",
            _ if doc.fixed => "Can only be read",
            _ if doc.is_changed() => "Not saved",
            _ if doc.guarded => "Write-protected",
            _ => "",
        };
        let (line, column) = doc.paper.place();
        status_bar([
            label("notepad.status", said),
            label("notepad.place", format!("Line {line}, column {column}")).width(140.0),
            label("notepad.ends", doc.format.ends.name()).width(66.0),
            label("notepad.encoding", doc.format.name()).width(112.0),
        ])
    }

    fn finder(&self, finding: &Finding) -> View {
        let nothing = finding.what.is_empty();
        let first = |id: &str, words: &str| {
            label(format!("notepad.find.{id}"), words)
                .width(78.0)
                .rigid()
        };
        let field = |id: &str, typed: &str, name: &str| {
            text_field(id, typed)
                .name(name)
                .min_width(70.0)
                .max_width(220.0)
                .grow()
        };
        let find = row([
            first("said", finding.said.as_deref().unwrap_or("Find:")),
            field(WHAT, &finding.what, "Find"),
            button("notepad.find.previous", "Previous").disabled(nothing),
            button("notepad.find.next", "Next").disabled(nothing),
            check_box("notepad.find.case", "Match case", finding.case).rigid(),
            column([]).grow(),
            button("notepad.find.close", "Close").on_escape(),
        ])
        .gap(6.0);
        let replace = finding.replaces.then(|| {
            row([
                first("with-said", "Replace with:"),
                field(WITH, &finding.with, "Replace with"),
                button("notepad.find.replace", "Replace").disabled(nothing),
                button("notepad.find.all", "Replace all").disabled(nothing),
                column([]).grow(),
            ])
            .gap(6.0)
        });
        column(std::iter::once(find).chain(replace))
            .gap(5.0)
            .paddings(5.0, 6.0, 5.0, 6.0)
            .rigid()
    }

    fn main(&self, doc: &Doc, cx: &ViewCx) -> View {
        let own = self.settings;
        let text = paper(TEXT, &doc.paper, own.letters(), own.wrap, cx)
            .name(doc.name())
            .first_focus();
        let finder = doc.finding.shown.then(|| self.finder(&doc.finding));
        let status = own.status.then(|| self.status(doc));
        column(
            [self.menus(doc), text]
                .into_iter()
                .chain(finder)
                .chain(status),
        )
    }

    fn question(&self, doc: &Doc, asking: &Asking) -> View {
        let name = doc.name();
        let choice = |id: &str, words: &str| button(format!("notepad.asks.{id}"), words);
        let cancel = || choice("cancel", "Cancel").on_escape();
        let ask = |question: String, more: &str, foot: Vec<View>| {
            alert("notepad.asks", "warn", question, more, foot)
        };
        match asking {
            Asking::Close => ask(
                format!("Save the changes to “{name}”?"),
                "",
                vec![
                    choice("save", "Save").on_return(),
                    choice("lose", "Don’t save"),
                    cancel(),
                ],
            ),
            Asking::Changed => ask(
                format!("Another program has changed “{name}”."),
                "You have changed it here, too. If it is read again, your own changes are lost.",
                vec![
                    choice("read-again", "Read again"),
                    choice("cancel", "Keep mine").on_return().on_escape(),
                ],
            ),
            Asking::Overwrite => ask(
                format!("Another program has changed “{name}” since you opened it."),
                "If you save your text now, those changes are lost.",
                vec![
                    choice("anyway", "Save anyway"),
                    choice("elsewhere", "Save as"),
                    cancel().on_return(),
                ],
            ),
            Asking::Letter(letter) => ask(
                format!("“{letter}” can’t be written in this encoding."),
                &format!(
                    "“{name}” is in {}, which doesn’t have all the letters of your text. Unicode has every letter.",
                    doc.format.name()
                ),
                vec![choice("unicode", "Save as Unicode").on_return(), cancel()],
            ),
            Asking::NotText => ask(
                format!("“{name}” isn’t a text."),
                "Notepad can show what is in it, but you can’t change it here.",
                vec![choice("show", "Show"), cancel().on_return()],
            ),
            Asking::CantSave(why) => ask(
                format!("“{name}” can’t be saved."),
                &format!("{why} What was in the file before is still there."),
                vec![choice("elsewhere", "Save as").on_return(), cancel()],
            ),
            Asking::Trouble(what, why) => alert(
                "notepad.asks",
                "error",
                what.as_str(),
                why.as_str(),
                [choice("cancel", "OK").on_return().on_escape()],
            ),
            Asking::GoTo(at) => {
                let field = number_field("notepad.asks.line", *at, 1.0..=doc.paper.lines() as f64)
                    .first_focus();
                column([
                    form([line("Line:", field)]).label_width(Track::Fit),
                    buttons([choice("go", "Go").on_return(), cancel()]),
                ])
                .gap(14.0)
                .padding(14.0)
            }
        }
    }
}

impl App for Notepad {
    type Msg = Msg;
    const PREFERENCES: &'static str = "notepad";

    fn preferences(&self) -> serde_json::Value {
        serde_json::json!(self.settings)
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        self.settings = cx.preferences_as();
    }

    fn windows(&self) -> Vec<WindowSpec> {
        let mut windows = Vec::new();
        let [width, height] = Look::built_in().size.open.notepad;
        for doc in &self.docs {
            let shows = doc.stage != Stage::Asking;
            if shows {
                windows.push(
                    WindowSpec::new(
                        doc.key(),
                        format!("{} - {}", doc.name(), APP.name),
                        width,
                        height,
                    )
                    .icon("editor")
                    .min_size(510.0, 200.0),
                );
            }
            let parent = if shows { doc.key() } else { String::new() };
            match &doc.asking {
                Some(Asking::GoTo(_)) => windows.push(WindowSpec::dialog(
                    doc.asks_key(),
                    "Go to line",
                    parent,
                    240.0,
                )),
                Some(_) => windows.push(WindowSpec::alert(doc.asks_key(), APP.name, parent)),
                None => {}
            }
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match self.doc(window) {
            Some(doc) if doc.key() == window => self.main(doc, cx),
            Some(Doc {
                asking: Some(asking),
                ..
            }) => self.question(self.doc(window).expect("it was just there"), asking),
            _ => View::new(),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        self.happened(event, cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        self.heard(message, cx);
    }

    fn called(&mut self, files: Vec<String>, cx: &mut Cx<Msg>) {
        self.asked(files, cx);
    }

    fn not_yet(&self, window: &str) -> bool {
        self.doc(window)
            .is_some_and(|doc| doc.stage == Stage::Opening { hidden: true })
    }

    fn save(&self) -> serde_json::Value {
        self.saved_state()
    }
}
