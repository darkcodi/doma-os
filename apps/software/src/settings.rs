//! A draft in Software Settings belongs to its window, never to a saved session.
//! Adding a repository changes only the draft until OK in its parent window.

use crate::{Msg, view::MAIN};
use doma_debian::Sources;
use doma_toolkit::{
    Align, Cx, Event, List, Look, Paint, Part, Selection, Value, View, ViewCx, What, WindowSpec,
    button, buttons, check_box, column, form, group, label, line, paragraph, row, text, text_field,
};

const SETTINGS: &str = "software.settings";
const ADD: &str = "software.repository";
const LIST: &str = "sources.extra";
const FIELDS: [(&str, &str); 5] = [
    ("repository.address", "Address"),
    ("repository.suite", "Suite"),
    ("repository.component", "Component"),
    ("repository.key", "Signing key"),
    ("repository.hash", "Key SHA-256"),
];

pub struct Settings {
    pub sources: Sources,
    selected: Option<usize>,
    adding: Option<[String; 5]>,
    error: Option<String>,
}

pub enum Done {
    Editing,
    Save,
    Cancel,
}

impl Settings {
    pub fn new(sources: Sources) -> Self {
        Self {
            selected: (!sources.extra.is_empty()).then_some(0),
            sources,
            adding: None,
            error: None,
        }
    }

    pub fn windows(&self, windows: &mut Vec<WindowSpec>) {
        let width = Look::built_in().size.software.settings;
        windows.push(WindowSpec::dialog(
            SETTINGS,
            "Software Settings",
            MAIN,
            width,
        ));
        if self.adding.is_some() {
            windows.push(WindowSpec::dialog(ADD, "Add Repository", SETTINGS, width));
        }
    }

    pub fn view(&self, window: &str, cx: &ViewCx) -> Option<View> {
        let size = &cx.look().size.software;
        if window == ADD {
            let fields = self.adding.as_ref()?;
            let inputs = FIELDS
                .iter()
                .zip(fields)
                .enumerate()
                .map(|(n, ((id, name), value))| {
                    line(
                        *name,
                        text_field(*id, value.as_str())
                            .grow()
                            .when(n == 0, View::first_focus),
                    )
                });
            let problem = self
                .error
                .as_deref()
                .map(|error| label("repository.error", error).wrapped().ink(Paint::No));
            let foot = buttons([
                button("repository.add", "Add")
                    .on_return()
                    .enabled(fields.iter().all(|s| !s.trim().is_empty())),
                button("repository.cancel", "Cancel").on_escape(),
            ]);
            let body = [
                paragraph("Use the address, signing key and checksum from the maker."),
                form(inputs).line_gap(size.form_gap),
            ];
            return Some(
                column(body.into_iter().chain(problem).chain([foot]))
                    .gap(size.form_padding)
                    .padding(size.detail_gap),
            );
        }
        if window != SETTINGS {
            return None;
        }

        let discover = column([
            check_box(
                "sources.extrepo",
                "Find apps in repositories listed by Debian (extrepo)",
                self.sources.extrepo,
            ),
            paragraph("When you search, Software also looks for apps on their makers’ websites.")
                .margins(0., 0., 0., size.check_indent),
        ])
        .gap(cx.look().size.unit);
        let extra = &self.sources.extra;
        let repos = List::new(LIST, extra.len())
            .name("Repositories you added")
            .selection(&Selection::maybe(self.selected))
            .show(cx, |at| {
                let name = extra[at]
                    .split_whitespace()
                    .take(3)
                    .collect::<Vec<_>>()
                    .join("   ");
                text(name.as_str())
                    .tooltip(name)
                    .id(format!("sources.extra.{at}"))
            })
            .bar_when_needed()
            .surface(Part::Sunk)
            .height(size.repositories)
            .grow();
        let actions = column([
            button("sources.add", "Add…"),
            button("sources.remove", "Remove").enabled(self.selected.is_some()),
        ])
        .gap(size.form_gap)
        .align(Align::Stretch)
        .rigid();
        let added = column([
            text("Repositories you added:"),
            row([repos, actions])
                .gap(size.form_padding)
                .align(Align::Start),
        ])
        .gap(size.form_gap);
        let sources = group(
            "sources",
            "Debian packages",
            [column([discover, added]).gap(size.between)],
        );
        Some(
            column([
                sources,
                buttons([
                    button("sources.ok", "OK").on_return(),
                    button("sources.cancel", "Cancel").on_escape(),
                ]),
            ])
            .gap(size.settings_padding)
            .padding(size.settings_padding),
        )
    }

    pub fn event(&mut self, event: &Event, cx: &mut Cx<Msg>) -> Option<Done> {
        if event.window == ADD {
            self.edit(event, cx);
            return Some(Done::Editing);
        }
        if event.window != SETTINGS {
            return None;
        }
        match (event.id.as_str(), &event.what) {
            ("sources.extrepo", What::Change(Value::Bool(on))) => self.sources.extrepo = *on,
            (LIST, What::Select(selection)) => self.selected = selection.lead,
            ("sources.add", What::Activate) => {
                self.adding = Some([
                    String::new(),
                    "stable".into(),
                    "main".into(),
                    String::new(),
                    String::new(),
                ]);
                self.error = None;
            }
            ("sources.remove", What::Activate) => {
                if let Some(at) = self
                    .selected
                    .take()
                    .filter(|at| *at < self.sources.extra.len())
                {
                    self.sources.extra.remove(at);
                    self.selected = self
                        .sources
                        .extra
                        .len()
                        .checked_sub(1)
                        .map(|last| at.min(last));
                }
            }
            ("sources.ok", What::Activate) => return Some(Done::Save),
            ("sources.cancel", What::Activate) | (_, What::Cancel | What::Close) => {
                return Some(Done::Cancel);
            }
            _ => {}
        }
        Some(Done::Editing)
    }

    fn edit(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        let Some(fields) = &mut self.adding else {
            return;
        };
        match (event.id.as_str(), &event.what) {
            (id, What::Change(Value::Text(value))) => {
                if let Some(at) = FIELDS.iter().position(|(key, _)| *key == id) {
                    fields[at] = value.clone();
                    self.error = None;
                }
            }
            ("repository.cancel", What::Activate) | (_, What::Cancel | What::Close) => {
                self.adding = None
            }
            ("repository.add", What::Activate) | (_, What::Submit) => {
                let fields = fields.each_ref().map(|s| s.trim());
                if fields.iter().any(|s| s.is_empty()) {
                    return;
                }
                if fields.iter().any(|s| s.contains(char::is_whitespace)) {
                    self.error = Some("Remove the spaces within each field.".into());
                    return;
                }
                if self.sources.extra.iter().any(|line| {
                    line.split_whitespace()
                        .take(3)
                        .eq(fields[..3].iter().copied())
                }) {
                    self.error = Some("That repository is already in the list.".into());
                    return;
                }
                let at = self.sources.extra.len();
                self.sources.extra.push(fields.join(" "));
                if let Err(error) = self.sources.validate() {
                    self.sources.extra.pop();
                    self.error = Some(error.to_string());
                    return;
                }
                self.adding = None;
                self.selected = Some(at);
                cx.reveal(SETTINGS, LIST, at);
            }
            _ => {}
        }
    }
}
