//! Only the fields for the selected source are on screen. A list of folders or versions
//! temporarily occupies the changes pane and returns to it without opening a second form.

use super::{AppCx, Kind, Msg, Source, editor::version_name, service::send};
use doma_about::{
    chooser::{self, Chooser, Step},
    service::{entries, expand},
    ui,
    words::short_revision,
};
use doma_bus::types::{BuildAt, BuildsAt};
use doma_profile::{At, Origin};
use doma_toolkit::{
    Align, Choice, Event, List, Part, Selection, Value, View, ViewCx, What, button, column,
    drop_down, label, row, spacer, text_field,
};

const VERSIONS: &str = "updates.versions.list";

impl Source {
    pub fn fields(&self, enabled: bool, _cx: &ViewCx) -> View {
        let editor = &self.editor;
        let enabled = enabled && self.can_edit();
        let choices =
            Kind::ALL.map(|(_, label, id)| Choice::new(label).id(format!("updates.origin.{id}")));
        let selected = Kind::ALL
            .iter()
            .position(|(kind, _, _)| *kind == editor.kind);
        let mut fields = vec![
            drop_down("updates.origin", selected, choices)
                .width(122.0)
                .name("Source")
                .enabled(enabled)
                .rigid(),
        ];
        if editor.kind == Kind::Folder {
            fields.push(
                text_field("updates.folder", editor.folder.as_str())
                    .name("Folder")
                    .hint("Folder on this computer")
                    .enabled(enabled)
                    .grow(),
            );
            fields.push(button("updates.browse", "Browse…").enabled(enabled));
        } else {
            if editor.kind.fork() {
                fields.push(
                    text_field("updates.repository", editor.repository.as_str())
                        .name("Repository")
                        .hint("owner/name")
                        .width(100.0)
                        .min_width(70.0)
                        .tells_leave()
                        .enabled(enabled)
                        .grow(),
                );
            }
            if editor.kind.branch() {
                let mut names = editor.branches(&self.offers);
                let mut selected = names.iter().position(|name| name == editor.branch_name());
                if let Some(pin) = &editor.pin
                    && let Origin::Repository {
                        at: At::Commit(hash),
                        ..
                    } = Origin::of(pin)
                {
                    names.insert(0, format!("Pinned at {}", short_revision(&hash)));
                    selected = Some(0);
                }
                let branch = drop_down("updates.branch", selected, names)
                    .name("Branch")
                    .enabled(enabled);
                fields.push(branch.width(105.0).min_width(80.0).grow());
            }
            if let Some(build) = editor.pin.as_deref().filter(|_| !editor.kind.branch()) {
                let title = match Origin::of(build) {
                    Origin::Repository {
                        at: At::Commit(hash),
                        ..
                    } => format!("Pinned at {}", short_revision(&hash)),
                    _ => doma_about::model::build_words(build),
                };
                fields.push(label("updates.pinned", title).tooltip(build).grow());
            } else if editor.kind == Kind::Releases {
                let current = self.running.as_deref().filter(|s| editor.describes(s));
                fields.push(current.map_or_else(spacer, |version| {
                    label(
                        "updates.current-version",
                        format!("Current version  {version}"),
                    )
                    .grow()
                }));
            }
            fields.push(
                button("updates.versions", "Other versions…").enabled(enabled && editor.valid()),
            );
        }
        row(fields).gap(7.0).align(Align::Center)
    }

    fn versions(&self) -> impl Iterator<Item = &BuildAt> {
        self.offers.releases.iter().chain(&self.offers.commits)
    }

    pub fn contents(&self, cx: &ViewCx) -> Option<View> {
        if let Some(chooser) = &self.chooser {
            return Some(ui::chooser_view(chooser, cx));
        }
        if !self.versions {
            return None;
        }
        let versions = self.versions().collect::<Vec<_>>();
        let list = if self.looking {
            ui::empty("Looking for versions…")
        } else if let Some(error) = &self.error {
            ui::empty(error)
        } else if versions.is_empty() {
            ui::empty("There are no other versions to choose from.")
        } else {
            let selection = self.chosen.map(Selection::one).unwrap_or_default();
            List::new(VERSIONS, versions.len())
                .name("Other versions")
                .selection(&selection)
                .show(cx, |at| {
                    label(format!("updates.version.{at}"), version_name(versions[at]))
                })
        };
        let take = button("updates.versions.choose", "Choose")
            .on_return()
            .enabled(self.chosen.is_some());
        let cancel = button("updates.versions.cancel", "Cancel").on_escape();
        Some(
            column([
                list.surface(Part::Sunk).grow(),
                row([spacer(), take, cancel]).gap(6.0),
            ])
            .gap(6.0),
        )
    }

    fn browse(&mut self, cx: &mut AppCx) {
        let Some(chooser) = &self.chooser else { return };
        self.generation += 1;
        let ticket = self.generation;
        let path = chooser.folder.clone();
        if self.desktop {
            cx.work(move || {
                crate::Msg::Source(Box::new(Msg::Entries(ticket, entries(&expand(&path)))))
            });
        }
    }

    fn pick_folder(&mut self, event: &Event, cx: &mut AppCx) -> bool {
        let Some(chooser) = &mut self.chooser else {
            return false;
        };
        let act = if matches!(event.what, What::Cancel) {
            chooser::Act::Cancel
        } else if matches!(event.what, What::Close) {
            return false;
        } else if let Some(act) = ui::chooser_event(chooser, &event.id, &event.what) {
            act
        } else {
            return false;
        };
        match chooser.act(act) {
            Step::Stay => {}
            Step::Look => self.browse(cx),
            Step::Chosen(paths) => {
                self.changed();
                if let Some(path) = paths.into_iter().next() {
                    self.editor.folder = path;
                    self.check(cx);
                }
            }
            Step::Cancelled => self.chooser = None,
        }
        true
    }

    fn pick_version(&mut self, event: &Event, cx: &mut AppCx) -> bool {
        match (event.id.as_str(), &event.what) {
            ("updates.versions.cancel", What::Activate) | (_, What::Cancel) => {
                self.generation += 1;
                self.versions = false;
                self.error = None;
                self.looking = false;
            }
            (VERSIONS, What::Select(selection)) => self.chosen = selection.lead,
            (VERSIONS, What::Open(_)) | ("updates.versions.choose", What::Activate) => {
                let at = if let What::Open(at) = event.what {
                    Some(at)
                } else {
                    self.chosen
                };
                let build = at
                    .and_then(|at| self.versions().nth(at))
                    .map(|offer| offer.build.clone());
                if let Some(build) = build {
                    self.changed();
                    let branch = self.editor.branch.clone();
                    self.editor = super::Editor::of(&build);
                    if self.editor.kind.branch() {
                        self.editor.branch = branch;
                    }
                    self.editor.pin = Some(build);
                    self.check(cx);
                }
            }
            _ => return false,
        }
        true
    }

    pub fn event(&mut self, event: &Event, cx: &mut AppCx) -> bool {
        if self.chooser.is_some() {
            return self.pick_folder(event, cx);
        }
        if self.versions {
            return self.pick_version(event, cx);
        }
        match (event.id.as_str(), &event.what) {
            ("updates.stop", What::Activate) if self.busy() => {
                if let Some(id) = self.following.clone()
                    && !self.stopping
                    && self.prepared.is_none()
                {
                    self.stopping = true;
                    if self.desktop {
                        send(cx, async move {
                            let stopped = super::service::cancel(id.clone()).await;
                            Msg::Stopped(id, stopped)
                        });
                    }
                }
            }
            ("updates.source.activate", What::Activate) => self.start(true, cx),
            _ if !self.can_edit() => return false,
            ("updates.origin", What::Change(Value::Choice(at))) => {
                if let Some(&(kind, _, _)) = Kind::ALL.get(*at) {
                    self.changed();
                    if kind.fork() != self.editor.kind.fork() {
                        self.editor.branch.clear();
                        self.offers = BuildsAt::default();
                    }
                    self.editor.kind = kind;
                    self.editor.pin = None;
                    if kind.branch() {
                        self.catalog(cx);
                    }
                    if !self.editing() {
                        self.compare(cx);
                    }
                }
            }
            ("updates.repository", What::Change(Value::Text(address))) => {
                self.changed();
                self.editor.repository.clone_from(address);
                self.editor.pin = None;
                self.editor.branch.clear();
                self.offers = BuildsAt::default();
            }
            ("updates.repository", What::Leave) if self.editor.kind.branch() => self.catalog(cx),
            ("updates.branch", What::Change(Value::Choice(at))) => {
                let names = self.editor.branches(&self.offers);
                let offset = usize::from(self.editor.pin.is_some());
                if let Some(branch) = at.checked_sub(offset).and_then(|at| names.get(at)) {
                    self.changed();
                    self.editor.branch.clone_from(branch);
                    self.editor.pin = None;
                }
            }
            ("updates.folder", What::Change(Value::Text(path))) => {
                self.changed();
                self.editor.folder.clone_from(path);
            }
            ("updates.browse", What::Activate) => {
                let path = if self.editor.valid() {
                    &self.editor.folder
                } else {
                    "~"
                };
                let what = chooser::What::There {
                    files: false,
                    folders: true,
                    many: false,
                };
                self.chooser = Some(Chooser::new("Choose a folder", "Choose", what, path));
                self.checking = false;
                self.browse(cx);
            }
            ("updates.versions", What::Activate) => {
                self.generation += 1;
                self.checking = false;
                self.versions = true;
                self.chosen = None;
                self.error = None;
                self.catalog(cx);
            }
            ("updates.source.cancel", What::Activate) | (_, What::Cancel) if self.editing() => {
                self.reset();
                self.compare(cx);
            }
            ("updates.folder" | "updates.repository", What::Submit)
            | ("updates.check" | "updates.look-again" | "updates.source.retry", What::Activate) => {
                return self.check(cx);
            }
            ("updates.source.use", What::Activate) => self.start(false, cx),
            _ => return false,
        }
        true
    }
}
