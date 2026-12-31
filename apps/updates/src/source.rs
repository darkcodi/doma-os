//! The source editor in Doma Update. A preview never changes the profile. Both the build and
//! its activation name the snapshot that was reviewed, even if the branch has moved meanwhile.

mod editor;
mod fields;
mod service;

use crate::model::Model;
use doma_about::ask::{Entry, Failure};
use doma_about::chooser::Chooser;
use doma_about::words::plain;
use doma_bus::types::{BuildsAt, FolderPreview, Job, JobState, Opened, SourcePreparation, Sources};
use doma_software::service::{Ask, Reply, Told};
use doma_toolkit::Cx;
use editor::{Editor, Kind};
use service::send;

type Result<T> = std::result::Result<T, String>;
type AppCx<'a> = Cx<'a, crate::Msg>;
type Review = (Opened, Option<FolderPreview>, Option<BuildsAt>);

/// All reads carry the generation of the fields they were started for. A late reply can't put
/// yesterday's branch or a different folder behind **Use this source**.
pub enum Msg {
    Current(u64, Result<(Sources, SourcePreparation)>),
    Folder(u64, Result<FolderPreview>),
    Checked(u64, Result<Review>),
    Catalog(u64, Result<BuildsAt>),
    Entries(u64, std::result::Result<Vec<Entry>, Failure>),
    Started(Result<String>),
    Job(String, Result<Job>),
    Stopped(String, Result<()>),
}

#[derive(Default)]
pub struct Presentation {
    pub folder: Option<FolderPreview>,
    pub folder_selected: bool,
    pub editing: bool,
    pub checking: bool,
    pub can_check: bool,
    pub can_edit: bool,
    pub title: String,
    pub under: String,
    pub warning: Option<String>,
    pub action: Option<(&'static str, &'static str)>,
    pub can_act: bool,
    pub cancel: bool,
    pub job: Option<Job>,
    pub changes: Vec<String>,
}

#[derive(Default)]
pub struct Source {
    desktop: bool,
    /// The profile may already name a prepared source that isn't running yet.
    rejoining: bool,
    running: Option<String>,
    editor: Editor,
    generation: u64,
    folder: Option<FolderPreview>,
    offers: BuildsAt,
    versions: bool,
    chosen: Option<usize>,
    chooser: Option<Chooser>,
    looking: bool,
    checking: bool,
    reviewed: Option<Opened>,
    error: Option<String>,
    /// Preparation replaces a reviewed snapshot with the snapshot to activate.
    prepared: Option<String>,
    starting: bool,
    following: Option<String>,
    job: Option<Job>,
    stopping: bool,
}

impl Source {
    pub fn desktop() -> Self {
        Self {
            desktop: true,
            ..Self::default()
        }
    }

    /// A folder with an answer supplied by a test, without the session bus.
    pub fn with_preview(folder: String, preview: FolderPreview) -> Self {
        Self {
            editor: Editor::of(&folder),
            running: Some(folder),
            folder: Some(preview),
            ..Self::default()
        }
    }

    fn busy(&self) -> bool {
        self.starting || self.following.is_some()
    }

    fn can_edit(&self) -> bool {
        !self.rejoining
            && !self.busy()
            && self.prepared.is_none()
            && self.chooser.is_none()
            && !self.versions
    }

    pub(crate) fn can_look_automatically(&self) -> bool {
        !self.rejoining && !self.editing()
    }

    pub fn editing(&self) -> bool {
        self.busy()
            || self.prepared.is_some()
            || self.chooser.is_some()
            || self.versions
            || self.reviewed.is_some()
            || self.checking
            || self.error.is_some()
            || self
                .running
                .as_ref()
                .is_some_and(|build| !self.editor.describes(build))
    }

    fn changed(&mut self) {
        self.generation += 1;
        self.reviewed = None;
        self.error = None;
        self.checking = false;
        self.looking = false;
        self.folder = None;
        self.chooser = None;
        self.versions = false;
        self.chosen = None;
    }

    fn reset(&mut self) {
        self.changed();
        self.editor = self.running.as_deref().map(Editor::of).unwrap_or_default();
        self.offers = BuildsAt::default();
    }

    /// The source of the running system can differ from what the shared profile says.
    fn refresh(&mut self, cx: &mut AppCx) {
        if self.desktop {
            self.rejoining = true;
            let ticket = self.generation;
            send(
                cx,
                async move { Msg::Current(ticket, service::current().await) },
            );
        }
    }

    // The folder can change between preparation and activation. Show the build that will run.
    fn comparison_target(&self) -> &str {
        self.prepared.as_deref().unwrap_or(&self.editor.folder)
    }

    fn compare(&self, cx: &mut AppCx) {
        if self.desktop && self.editor.kind == Kind::Folder {
            let ticket = self.generation;
            let path = self.comparison_target().to_owned();
            send(cx, async move {
                Msg::Folder(ticket, service::folder(&path).await)
            });
        }
    }

    fn catalog(&mut self, cx: &mut AppCx) {
        if !self.desktop || self.editor.address().is_none() || self.editor.kind == Kind::Folder {
            return;
        }
        let ticket = self.generation;
        let editor = self.editor.clone();
        self.looking = true;
        send(cx, async move {
            Msg::Catalog(ticket, service::catalog(&editor).await)
        });
    }

    /// Returns false for a routine check, which also goes to the update model.
    fn check(&mut self, cx: &mut AppCx) -> bool {
        if !self.editing() {
            self.generation += 1;
            self.compare(cx);
            return false;
        }
        if self.can_edit() && !self.checking && self.editor.valid() {
            self.changed();
            self.checking = true;
            if self.desktop {
                let ticket = self.generation;
                let editor = self.editor.clone();
                send(cx, async move {
                    Msg::Checked(ticket, service::check(editor).await)
                });
            }
        }
        true
    }

    fn start(&mut self, activate: bool, cx: &mut AppCx) {
        if self.busy() {
            return;
        }
        let snapshot = if activate {
            self.prepared.clone()
        } else if self.can_edit() {
            self.reviewed.as_ref().map(|opened| opened.snapshot.clone())
        } else {
            None
        };
        if let Some(snapshot) = snapshot {
            self.error = None;
            self.generation += 1;
            self.starting = true;
            if self.desktop {
                send(cx, async move {
                    Msg::Started(service::start(snapshot, activate).await)
                });
            }
        }
    }

    fn follow(&mut self, id: String, cx: &mut AppCx) {
        self.following = Some(id.clone());
        if self.desktop {
            send(cx, async move {
                let job = service::job(&id).await;
                Msg::Job(id, job)
            });
        }
    }

    fn resumed(&mut self, running: String, prepared: SourcePreparation) {
        self.running = Some(running);
        self.reset();
        self.prepared = prepared.snapshot;
        if let Some(build) = prepared.build {
            self.editor = Editor::of(&build);
            if matches!(self.editor.kind, Kind::Releases | Kind::ForkReleases) {
                self.editor.pin = Some(build);
            }
        }
    }

    /// Called after the service has subscribed to changes, so preparing in another window
    /// or closing this one while a build runs doesn't lose the final job notification.
    pub(crate) fn told(&mut self, told: &Told, model: &mut Model, cx: &mut AppCx) {
        match told {
            Told::Ready => self.refresh(cx),
            Told::Gone(_) => {
                self.generation += 1;
                self.finished();
                self.checking = false;
                self.looking = false;
            }
            Told::Answer {
                ask: Ask::State,
                reply: Ok(Reply::State(state)),
            } if self.running.is_none() => {
                let build = state.setup.build.clone();
                self.editor = Editor::of(&build);
                self.running = Some(build);
            }
            Told::JobChanged(job) if self.following.as_ref() == Some(&job.id) => {
                self.moved((**job).clone(), model, cx);
            }
            Told::JobChanged(job)
                if !self.editing()
                    && job.state == JobState::Done
                    && matches!(
                        job.kind.as_str(),
                        "update" | "install-updates" | "activate" | "prepare-source"
                    ) =>
            {
                self.refresh(cx);
            }
            _ => {}
        }
    }

    fn finished(&mut self) {
        self.starting = false;
        self.following = None;
        self.job = None;
        self.stopping = false;
    }

    fn moved(&mut self, job: Job, model: &mut Model, cx: &mut AppCx) {
        match job.state {
            JobState::Running | JobState::Waiting => {
                self.job = Some(job);
                return;
            }
            JobState::Failed => {
                self.error = Some(job.error.unwrap_or(job.text));
            }
            JobState::Cancelled => self.error = Some("The job was stopped.".into()),
            JobState::Done if job.kind == "prepare-source" => {
                let snapshot = job
                    .result
                    .as_ref()
                    .and_then(|result| result.get("snapshot"));
                self.prepared = snapshot.and_then(|v| v.as_str()).map(str::to_owned);
                if self.prepared.is_none() {
                    self.error =
                        Some("Doma could not find the prepared version. Check again.".into());
                } else {
                    self.generation += 1;
                    self.compare(cx);
                }
            }
            JobState::Done => {
                model.source_activated(&job);
                self.prepared = None;
                self.reset();
                self.refresh(cx);
            }
        }
        self.finished();
    }

    pub(crate) fn message(&mut self, msg: Msg, model: &mut Model, cx: &mut AppCx) {
        match msg {
            Msg::Current(ticket, result) if ticket == self.generation => {
                self.rejoining = false;
                let Ok((running, prepared)) = result else {
                    return;
                };
                let job = prepared.job.clone();
                self.resumed(running.build, prepared);
                self.compare(cx);
                if let Some(job) = job {
                    self.follow(job, cx);
                }
            }
            Msg::Folder(ticket, preview) if ticket == self.generation => {
                // The regular update model reports check failures. Never retain stale counts.
                self.folder = preview.ok();
            }
            Msg::Checked(ticket, result) if ticket == self.generation && self.checking => {
                self.checking = false;
                match result {
                    Ok((review, preview, offers)) => {
                        self.reviewed = Some(review);
                        self.folder = preview;
                        if let Some(offers) = offers {
                            self.offers = offers;
                        }
                    }
                    Err(reason) => self.error = Some(reason),
                }
            }
            Msg::Catalog(ticket, result) if ticket == self.generation => {
                self.looking = false;
                match result {
                    Ok(offers) => self.offers = offers,
                    Err(reason) if self.versions => self.error = Some(reason),
                    Err(_) => {} // A typed branch can still be checked directly.
                }
            }
            Msg::Entries(ticket, result) if ticket == self.generation => {
                if let Some(chooser) = &mut self.chooser {
                    chooser.seen(result);
                }
            }
            Msg::Started(result) if self.starting => {
                self.starting = false;
                match result {
                    Ok(job) => self.follow(job, cx),
                    Err(reason) => self.error = Some(reason),
                }
            }
            Msg::Job(id, result) if self.following.as_ref() == Some(&id) => match result {
                Ok(job) => self.moved(job, model, cx),
                Err(reason) => {
                    self.finished();
                    self.error = Some(reason);
                }
            },
            Msg::Stopped(id, Err(reason)) if self.following.as_ref() == Some(&id) => {
                self.stopping = false;
                self.error = Some(reason);
            }
            _ => {}
        }
    }

    pub fn presentation(&self) -> Presentation {
        let mut p = Presentation {
            folder: self.folder.clone(),
            folder_selected: self.editor.kind == Kind::Folder,
            can_edit: self.can_edit(),
            can_check: self.can_edit()
                && !self.checking
                && (!self.editing() || self.editor.valid()),
            editing: self.editing(),
            checking: self.checking,
            job: self.job.clone(),
            ..Presentation::default()
        };
        if !p.editing {
            return p;
        }
        if let Some(opened) = &self.reviewed {
            p.changes = opened
                .differences
                .iter()
                .filter(|difference| !p.folder_selected || difference.key != "build")
                .map(|difference| plain(&difference.text))
                .collect();
        }
        if self.chooser.is_some() || self.versions {
            p.title = if self.versions {
                "Other versions"
            } else {
                "Choose a folder"
            }
            .into();
            p.under = if self.versions {
                "Choose a release or pin a commit."
            } else {
                "Select the folder with Doma’s source."
            }
            .into();
        } else if self.busy() {
            p.title = if self.prepared.is_some() {
                "Activating Doma"
            } else {
                "Preparing Doma"
            }
            .into();
            p.under = if self.stopping {
                "Stopping…"
            } else {
                if self.prepared.is_some() {
                    "Your windows stay open while Doma switches versions."
                } else {
                    "You can activate the new version when the build finishes."
                }
            }
            .into();
            if self.prepared.is_none() {
                p.action = Some(("updates.stop", "Stop"));
                p.can_act = !self.stopping && self.following.is_some();
            }
        } else if self.prepared.is_some() {
            p.title = "Ready to activate".into();
            p.under = "Doma will switch to the version built from this source.".into();
            p.action = Some(("updates.source.activate", "Activate"));
            p.can_act = true;
        } else {
            p.title = if self.checking {
                "Checking this source"
            } else if self.reviewed.is_none() {
                "Choose an update source"
            } else if p.folder_selected {
                "Update from this folder"
            } else {
                "Update from this source"
            }
            .into();
            p.cancel = true;
            p.action = Some(("updates.source.use", "Use this source"));
            p.can_act = self.reviewed.is_some();
            p.under = if !self.editor.valid() && p.folder_selected {
                "Type the full path to the folder or choose Browse.".into()
            } else if !self.editor.valid() {
                "Type the repository as owner/name or as an address.".into()
            } else if self.reviewed.is_none() {
                "Check now shows what would change. Nothing is installed yet.".into()
            } else {
                format!(
                    "Your current source is {}.",
                    self.running
                        .as_deref()
                        .map(doma_about::model::build_words)
                        .unwrap_or_default()
                )
            };
            if let Some(review) = &self.reviewed
                && !review.official_build
            {
                p.warning = Some(
                    if p.folder_selected {
                        "This folder’s code will run with full rights on this computer."
                    } else if review.unchecked.is_some() {
                        "Doma couldn’t verify this release. Its code will run with full rights."
                    } else {
                        "This source’s code will run with full rights on this computer."
                    }
                    .into(),
                );
            }
        }
        if let Some(reason) = &self.error
            && !self.versions
        {
            p.under = plain(reason);
            if !self.busy() && self.prepared.is_none() {
                p.title = "Doma couldn’t use this source".into();
                if self.reviewed.is_none() {
                    p.action = Some(("updates.source.retry", "Try again"));
                    p.can_act = p.can_check;
                }
            }
        }
        p
    }
}

#[cfg(test)]
mod tests;
