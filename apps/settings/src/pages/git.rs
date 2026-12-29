//! Git: the address of the repository with everything in it, and the SSH key that opens it.

use crate::chooser::{Chooser, Listed, Wanted};
use crate::desk::Desk;
use crate::folders::Folders;
use crate::keys;
use crate::page::{Cx, Latest, Page};
use crate::service::{Fault, FaultKind};
use crate::view;
use crate::words;
use doma_bus::types::{GitAuthor, GitState, Repository};
use doma_changes::author;
use doma_profile::{Change, Computers};
use doma_toolkit::{Event, View, ViewCx, WindowSpec};
use serde_json::{Value, json};
use std::path::Path;

const KEY: &str = "git.private";

/// How a line is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Plain,
    Warning,
}

/// The state of the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyWords {
    /// `Made by Doma, 30 November`
    pub title: String,
    /// `SHA256:m3Yt…9wQa`
    pub print: String,
    /// All of it, for tests and screen readers.
    pub whole: Option<String>,
}

#[derive(Debug)]
pub enum Msg {
    Author(u64, Result<GitAuthor, Fault>),
    AuthorSaved(Result<(), Fault>),
    State(u64, Result<GitState, Fault>),
    Checked(u64, Result<Repository, Fault>),
    Saved(Result<(), Fault>),
    Key(Result<String, Fault>),
    Chosen(Result<(), Fault>),
    Listed(Listed),
}

/// One address and what is being done to it.
#[derive(Debug, Default)]
struct Address {
    /// What is typed. `None` as long as the field shows what is in the profile.
    typed: Option<String>,
    /// What the profile is getting right now.
    saving: Option<String>,
    /// Something else was typed meanwhile, and is saved after that.
    again: bool,
    problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Check {
    /// Nobody asked yet, or there is nothing to ask about.
    None,
    Asking,
    Done(Repository),
    /// The profile service couldn't find out.
    Failed(String),
}

pub struct Git {
    pub(crate) author: Option<GitAuthor>,
    pub(crate) editor: Option<author::Editor>,
    authors: Latest,
    folders: Folders,
    state: Option<GitState>,
    states: Latest,
    address: Address,
    check: Check,
    checks: Latest,
    /// The address that was checked.
    checked: Option<String>,
    copied: bool,
    chooser: Option<Chooser>,
    in_view: bool,
}

impl Git {
    pub fn new(folders: Folders) -> Git {
        Git {
            author: None,
            editor: None,
            authors: Latest::default(),
            folders,
            state: None,
            states: Latest::default(),
            address: Address::default(),
            check: Check::None,
            checks: Latest::default(),
            checked: None,
            copied: false,
            chooser: None,
            in_view: false,
        }
    }

    fn read_author(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let (asked, answer) = (self.authors.next(), desk.service().git_author());
        cx.ask(async move { Msg::Author(asked, answer.await) });
    }

    fn read(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let (asked, answer) = (self.states.next(), desk.service().git());
        cx.ask(async move { Msg::State(asked, answer.await) });
    }

    /// Finds out whether strangers can read the repository.
    fn check(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let address = saved(desk).map(str::to_owned);
        self.checked = address.clone();
        let asked = self.checks.next();
        self.check = match address {
            Some(address) => {
                let answer = desk.service().check_repository(address);
                cx.ask(async move { Msg::Checked(asked, answer.await) });
                Check::Asking
            }
            None => Check::None,
        };
    }

    /// What the field shows.
    pub fn address(&self, desk: &Desk) -> String {
        match &self.address.typed {
            Some(typed) => typed.clone(),
            None => saved(desk).unwrap_or_default().to_owned(),
        }
    }

    /// Something was typed. Nothing is saved yet.
    pub fn edit(&mut self, text: impl Into<String>, desk: &Desk) {
        let text = text.into();
        let same = saved(desk).unwrap_or_default() == text;
        let field = &mut self.address;
        field.typed = (!same).then_some(text);
        field.problem = None;
    }

    /// Something is typed that the profile doesn't have yet.
    fn is_unsaved(&self, desk: &Desk) -> bool {
        let saved = saved(desk).unwrap_or_default();
        self.address
            .typed
            .as_deref()
            .is_some_and(|typed| typed.trim() != saved)
    }

    /// The person comes back to the window, maybe from the Git host's page with its settings. What was wrong there may be
    /// right now.
    pub fn look_again(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let wrong = match &self.check {
            Check::None | Check::Asking => false,
            Check::Done(repository) => !repository.reachable || repository.open_to_strangers,
            Check::Failed(_) => true,
        };
        if wrong && desk.setup().is_some() {
            self.check(desk, cx);
        }
    }

    /// `Return` in the field, or the keyboard goes somewhere else.
    pub fn commit(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let now = saved(desk).unwrap_or_default().to_owned();
        let field = &mut self.address;
        if desk.setup().is_none() {
            return;
        }
        if field.saving.is_some() {
            field.again = true;
            return;
        }
        let Some(typed) = field.typed.as_deref().map(str::trim) else {
            return;
        };
        if typed == now {
            field.typed = None;
            return;
        }
        let change = if typed.is_empty() {
            Change::Unset {
                key: KEY.into(),
                computers: Computers::All,
            }
        } else {
            Change::Set {
                key: KEY.into(),
                value: typed.into(),
                computers: Computers::All,
            }
        };
        field.saving = Some(typed.to_owned());
        cx.apply_then(vec![change], Msg::Saved);
    }

    /// `Esc` in the field: what was there before.
    pub fn undo(&mut self) {
        let field = &mut self.address;
        field.typed = None;
        field.problem = None;
    }

    /// Whether what is typed can't be used.
    pub fn has_problem(&self) -> bool {
        self.address.problem.is_some()
    }

    /// The line below an address that says when it was used last.
    pub fn last(&self, desk: &Desk) -> Option<String> {
        saved(desk)?;
        let state = self.state.as_ref()?;
        Some(match &state.pushed {
            Some(pushed) => format!(
                "Last push: {}, “{}”",
                words::when(&pushed.time, &desk.now())?,
                pushed.message.lines().next().unwrap_or_default()
            ),
            None => "Nothing pushed yet".into(),
        })
    }

    /// The line that says how things stand.
    pub fn standing(&self, desk: &Desk) -> Option<(Tone, String)> {
        if let Some(problem) = &self.address.problem {
            return Some((Tone::Warning, problem.clone()));
        }
        desk.setup()?;
        if self.is_unsaved(desk) {
            let words = "Not saved yet. Press Return to save it.";
            return Some((Tone::Plain, words.into()));
        }
        if saved(desk).is_none() {
            let words = "An empty, private repository. Push brings everything there.";
            return Some((Tone::Plain, words.into()));
        }
        let (tone, words) = match &self.check {
            Check::None => return None,
            Check::Asking => (Tone::Plain, "Checking who can read it"),
            Check::Failed(problem) => (Tone::Warning, problem.as_str()),
            Check::Done(repository) if repository.open_to_strangers => (
                Tone::Warning,
                "Strangers can read it. Make it private at your Git host before you push.",
            ),
            Check::Done(repository) if repository.reachable && repository.unsure => (
                Tone::Plain,
                "It opens with your key. Doma couldn't find out whether strangers can read it.",
            ),
            Check::Done(repository) if repository.reachable => {
                (Tone::Good, "Only you can read it. Checked today.")
            }
            Check::Done(repository) => (
                Tone::Warning,
                repository
                    .error
                    .as_deref()
                    .unwrap_or("It can't be reached right now."),
            ),
        };
        Some((tone, words.to_owned()))
    }

    /// Whether strangers can read the repository. The value that tests wait for.
    pub fn readers(&self) -> &'static str {
        match &self.check {
            Check::None => "unknown",
            Check::Asking => "checking",
            Check::Done(repository) if repository.open_to_strangers => "strangers",
            Check::Done(repository) if repository.reachable && repository.unsure => "unknown",
            Check::Done(repository) if repository.reachable => "only-you",
            Check::Done(_) | Check::Failed(_) => "unreachable",
        }
    }

    pub fn key_words(&self, desk: &Desk) -> Option<KeyWords> {
        let state = self.state.as_ref()?;
        let Some(key) = &state.key else {
            return Some(KeyWords {
                title: "Doma makes one for you".into(),
                print: "When you copy it, or push for the first time".into(),
                whole: None,
            });
        };
        let title = if key.made_by_doma {
            let made = key.made.as_deref();
            match made.and_then(|time| words::day(time, &desk.now())) {
                Some(day) => format!("Made by Doma, {day}"),
                None => "Made by Doma".into(),
            }
        } else {
            key.path.clone()
        };
        let whole = keys::fingerprint(&key.public);
        let print = whole.as_deref().map(keys::short).unwrap_or_default();
        Some(KeyWords {
            title,
            print,
            whole,
        })
    }

    /// Whether the key was put on the clipboard a moment ago.
    pub fn is_copied(&self) -> bool {
        self.copied
    }

    /// **Copy**: the public half, for the settings of a Git host. Makes the key if there is none yet.
    pub fn copy(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        match self.state.as_ref().and_then(|state| state.key.as_ref()) {
            Some(key) if !key.public.is_empty() => {
                cx.copy(key.public.trim_end());
                self.copied = true;
            }
            _ => {
                let answer = desk.service().git_key();
                cx.ask(async move { Msg::Key(answer.await) });
            }
        }
    }

    /// Whether the key is one that the owner chose, so that there is a way back.
    pub fn has_other_key(&self) -> bool {
        let key = self.state.as_ref().and_then(|state| state.key.as_ref());
        key.is_some_and(|key| !key.made_by_doma)
    }

    /// **Choose another…**
    pub fn open_chooser(&mut self, cx: &mut Cx<Msg>) {
        let folder = self.folders.home.join(".ssh");
        self.chooser = Some(Chooser::new(Wanted::Key, folder, cx, Msg::Listed));
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    pub fn chooser(&self) -> Option<&Chooser> {
        self.chooser.as_ref()
    }

    pub fn chooser_mut(&mut self) -> Option<&mut Chooser> {
        self.chooser.as_mut()
    }

    pub fn close_chooser(&mut self) {
        self.chooser = None;
    }

    pub fn up(&mut self, cx: &mut Cx<Msg>) {
        if let Some(chooser) = &mut self.chooser {
            chooser.up(cx, Msg::Listed);
        }
    }

    /// Opens a folder of the chooser, or takes a key.
    pub fn pick(&mut self, path: &Path, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(chooser) = &mut self.chooser else {
            return;
        };
        if let Some(file) = chooser.choose(path, cx, Msg::Listed) {
            self.use_key(self.folders.short(&file), desk, cx);
        }
    }

    /// Back to the key that Doma made.
    pub fn use_domas_key(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.use_key(String::new(), desk, cx);
    }

    fn use_key(&mut self, path: String, desk: &Desk, cx: &mut Cx<Msg>) {
        self.chooser = None;
        self.copied = false;
        let answer = desk.service().choose_git_key(path);
        cx.ask(async move { Msg::Chosen(answer.await) });
    }
}

fn saved(desk: &Desk) -> Option<&str> {
    desk.setup()?.git.private.as_deref()
}

impl Page for Git {
    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        &["General", "Automatic changes"]
    }

    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        if tab == 0 {
            self.view(desk, cx)
        } else {
            view::git::automatic(desk)
        }
    }

    type Msg = Msg;

    fn key(&self) -> &'static str {
        "git"
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.read_author(desk, cx);
        self.in_view = true;
        self.read(desk, cx);
        if desk.setup().is_some() {
            self.check(desk, cx);
        }
    }

    fn leave(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.commit(desk, cx);
    }

    fn hide(&mut self) {
        self.editor = None;
        self.in_view = false;
        self.copied = false;
        self.chooser = None;
    }

    fn desk_changed(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        // A push changes what is known about the last one.
        self.read(desk, cx);
        // An address that was just typed is only asked about once it is in the profile.
        if desk.setup().is_some()
            && self.address.saving.is_none()
            && self.checked.as_deref() != saved(desk)
        {
            self.check(desk, cx);
        }
    }

    fn message(&mut self, message: Msg, desk: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Author(asked, result) if self.authors.is(asked) => {
                self.author = result.ok();
            }
            Msg::Author(..) => {}
            Msg::AuthorSaved(Ok(())) => {
                self.editor = None;
                self.read_author(desk, cx);
            }
            Msg::AuthorSaved(Err(fault)) => {
                if let Some(editor) = &mut self.editor {
                    editor.failed(fault.text);
                } else {
                    cx.report(fault);
                }
            }
            Msg::State(asked, Ok(state)) if self.states.is(asked) => self.state = Some(state),
            Msg::State(..) => {}
            Msg::Checked(asked, answer) if self.checks.is(asked) => {
                self.check = match answer {
                    Ok(repository) => Check::Done(repository),
                    Err(fault) => Check::Failed(fault.text),
                }
            }
            Msg::Checked(..) => {}
            Msg::Saved(result) => {
                let field = &mut self.address;
                let sent = field.saving.take();
                let again = std::mem::take(&mut field.again);
                match result {
                    Ok(()) => {
                        // Whoever types on in the meantime keeps that.
                        if field.typed.as_deref().map(str::trim) == sent.as_deref() {
                            field.typed = None;
                        } else if again {
                            self.commit(desk, cx);
                        }
                        self.desk_changed(desk, cx);
                    }
                    Err(fault) if fault.kind == FaultKind::Declined => field.typed = None,
                    // What was typed stays, so that a typo is quickly mended.
                    Err(fault) => {
                        field.problem = Some(fault.text.clone());
                        // On another page, nobody sees the field.
                        if !self.in_view {
                            let text = format!("The address in Git isn't saved. {}", fault.text);
                            cx.report(Fault { text, ..fault });
                        }
                    }
                }
            }
            Msg::Key(Ok(public)) => {
                cx.copy(public.trim_end());
                self.copied = true;
                self.read(desk, cx);
                // There may have been none before, and the page said so.
                self.look_again(desk, cx);
            }
            Msg::Chosen(Ok(())) => {
                self.read(desk, cx);
                // With another key, the answer can be another one.
                self.check(desk, cx);
            }
            Msg::Key(Err(fault)) | Msg::Chosen(Err(fault)) => cx.report(fault),
            Msg::Listed(listed) => {
                if let Some(chooser) = &mut self.chooser {
                    chooser.listed(listed);
                }
            }
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        ["private", "choose-key", "copy-key"]
            .contains(&place)
            .then(|| format!("settings.git.{place}"))
    }

    fn save(&self) -> Value {
        json!({ "private": self.address.typed })
    }

    fn restore(&mut self, saved: &Value) {
        self.address.typed = saved["private"].as_str().map(str::to_owned);
    }

    fn takes_back(&self, id: &str, _: &Desk) -> bool {
        id == view::git::ADDRESS && self.address.typed.is_some()
    }

    fn view(&self, desk: &Desk, cx: &ViewCx) -> View {
        view::git::view(self, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        if event.window == author::WINDOW {
            if let Some(editor) = &mut self.editor {
                match editor.event(event) {
                    Some(author::Done::Cancel) => self.editor = None,
                    Some(author::Done::Save(value)) => {
                        let answer = desk.service().set_git_author(value);
                        cx.ask(async move { Msg::AuthorSaved(answer.await) });
                    }
                    None => {}
                }
            }
            return;
        }
        if event.what == doma_toolkit::What::Active(true) {
            self.read_author(desk, cx);
        }
        view::git::event(self, event, desk, cx)
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::git::windows(self)
    }

    fn window_view(&self, _: &str, _: &Desk, cx: &ViewCx) -> View {
        view::git::window_view(self, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::News;
    use crate::testing::{Bench, Fake, PROFILE, PUBLIC_KEY};
    use doma_bus::types::Pushed;
    use std::fs;
    use tempfile::TempDir;

    fn bench(fake: Fake) -> (Bench, TempDir) {
        let home = tempfile::tempdir().unwrap();
        let ssh = home.path().join(".ssh");
        fs::create_dir(&ssh).unwrap();
        fs::write(
            ssh.join("id_studio"),
            "-----BEGIN OPENSSH PRIVATE KEY-----\n",
        )
        .unwrap();
        fs::write(ssh.join("id_studio.pub"), PUBLIC_KEY).unwrap();
        let folders = Folders {
            home: home.path().into(),
            profile: fake.world().profile.root().into(),
        };
        let mut bench = Bench::new(fake, vec![Box::new(Git::new(folders))]);
        bench.settle();
        (bench, home)
    }

    fn is_open(bench: &Bench) -> bool {
        bench.frame.shown().any(|page| page == "git")
    }

    fn page(bench: &Bench) -> &Git {
        bench.page::<Git>()
    }

    fn standing(bench: &Bench) -> (Tone, String) {
        page(bench).standing(bench.frame.desk()).unwrap()
    }

    fn address(bench: &Bench) -> String {
        page(bench).address(bench.frame.desk())
    }

    fn enter(bench: &mut Bench, text: &str) {
        bench.on::<Git>(|page, desk, _| page.edit(text, desk));
        bench.on::<Git>(|page, desk, cx| page.commit(desk, cx));
    }

    fn open_to_strangers() -> Repository {
        Repository {
            reachable: true,
            open_to_strangers: true,
            unsure: false,
            error: None,
        }
    }

    #[test]
    fn shows_what_is_known() {
        let (bench, _home) = bench(Fake::new());
        assert_eq!(address(&bench), "git@codeberg.org:studio/doma-profile.git");
        let desk = bench.frame.desk();
        assert_eq!(
            page(&bench).last(desk).unwrap(),
            "Last push: today 09:14, “Warmer evenings”"
        );
        assert_eq!(
            standing(&bench),
            (Tone::Good, "Only you can read it. Checked today.".into())
        );
        let key = page(&bench).key_words(desk).unwrap();
        assert_eq!(key.title, "Made by Doma, 30 November");
        assert!(key.print.starts_with("SHA256:") && key.print.contains('…'));
        assert!(!page(&bench).has_other_key());
    }

    #[test]
    fn warns_when_strangers_can_read_it() {
        let fake = Fake::new();
        fake.world().repositories.insert(
            "git@codeberg.org:studio/doma-profile.git".into(),
            open_to_strangers(),
        );
        fake.hold("check_repository");
        let (mut bench, _home) = bench(fake);
        assert_eq!(page(&bench).readers(), "checking");
        assert_eq!(
            standing(&bench),
            (Tone::Plain, "Checking who can read it".into())
        );
        bench.fake.release("check_repository");
        bench.settle();
        let (tone, words) = standing(&bench);
        assert_eq!(tone, Tone::Warning);
        assert!(words.starts_with("Strangers can read it."));
        assert_eq!(page(&bench).readers(), "strangers");
    }

    #[test]
    fn a_new_address_is_saved_and_checked() {
        let (mut bench, _home) = bench(Fake::new());
        bench
            .fake
            .world()
            .repositories
            .insert("https://example.org/open.git".into(), open_to_strangers());
        enter(&mut bench, " https://example.org/open.git ");
        bench.settle();
        assert_eq!(address(&bench), "https://example.org/open.git");
        assert!(
            bench
                .fake
                .file("doma.toml")
                .contains("private = \"https://example.org/open.git\"")
        );
        assert_eq!(page(&bench).readers(), "strangers");
        let checks = bench.fake.sent("check_repository");
        assert_eq!(checks.last().unwrap(), "https://example.org/open.git");
        assert_eq!(checks.len(), 2);
        // The same address again asks nobody.
        enter(&mut bench, "https://example.org/open.git");
        bench.settle();
        assert_eq!(bench.fake.sent("apply").len(), 1);
    }

    #[test]
    fn a_wrong_address_stays_in_the_field_with_the_reason() {
        let (mut bench, _home) = bench(Fake::new());
        enter(&mut bench, "codeberg");
        bench.settle();
        assert_eq!(address(&bench), "codeberg");
        let (tone, words) = standing(&bench);
        assert_eq!(tone, Tone::Warning);
        assert!(words.contains("codeberg"), "{words}");
        // Shown there, and not once more for the whole window.
        assert!(bench.frame.desk().trouble().is_none());
        assert_eq!(bench.fake.sent("check_repository").len(), 1);
        bench.on::<Git>(|page, _, _| page.undo());
        assert_eq!(address(&bench), "git@codeberg.org:studio/doma-profile.git");
        assert_eq!(standing(&bench).0, Tone::Good);
    }

    #[test]
    fn an_empty_field_removes_the_address() {
        let (mut bench, _home) = bench(Fake::new());
        enter(&mut bench, "");
        bench.settle();
        assert!(!bench.fake.file("doma.toml").contains("private"));
        assert!(
            standing(&bench)
                .1
                .starts_with("An empty, private repository")
        );
        assert_eq!(page(&bench).last(bench.frame.desk()), None);
        assert_eq!(page(&bench).readers(), "unknown");
    }

    #[test]
    fn a_host_that_cant_be_reached_says_so() {
        let fake = Fake::new();
        let private = "git@codeberg.org:studio/doma-profile.git";
        fake.world().repositories.insert(
            private.into(),
            Repository {
                reachable: false,
                open_to_strangers: false,
                unsure: false,
                error: Some("Your repository can't be reached: no route to host.".into()),
            },
        );
        let (bench, _home) = bench(fake);
        assert_eq!(
            standing(&bench),
            (
                Tone::Warning,
                "Your repository can't be reached: no route to host.".into()
            )
        );
    }

    #[test]
    fn what_nobody_could_find_out_is_no_reassurance() {
        let fake = Fake::new();
        let private = "git@codeberg.org:studio/doma-profile.git";
        fake.world().repositories.insert(
            private.into(),
            Repository {
                reachable: true,
                open_to_strangers: false,
                unsure: true,
                error: None,
            },
        );
        let (bench, _home) = bench(fake);
        let (tone, words) = standing(&bench);
        assert_eq!(tone, Tone::Plain);
        assert!(words.contains("couldn't find out"), "{words}");
        assert_eq!(page(&bench).readers(), "unknown");
    }

    #[test]
    fn a_late_answer_about_the_old_address_doesnt_count() {
        let fake = Fake::new();
        fake.world().repositories.insert(
            "git@codeberg.org:studio/doma-profile.git".into(),
            open_to_strangers(),
        );
        fake.hold("check_repository");
        let (mut bench, _home) = bench(fake);
        enter(&mut bench, "https://example.org/closed.git");
        bench.settle();
        bench.fake.release("check_repository");
        bench.settle();
        assert_eq!(page(&bench).readers(), "only-you");
    }

    #[test]
    fn a_push_elsewhere_shows_up() {
        let (mut bench, _home) = bench(Fake::new());
        bench.fake.world().git.pushed = Some(Pushed {
            time: "2026-12-24T14:05:00+01:00".into(),
            message: "Set up my animation studio\n\nMore words".into(),
        });
        bench.fake.world().status.unpushed = vec!["x".into()];
        bench.fake.tell(News::Status);
        bench.settle();
        assert_eq!(
            page(&bench).last(bench.frame.desk()).unwrap(),
            "Last push: today 14:05, “Set up my animation studio”"
        );
    }

    #[test]
    fn copies_the_public_half() {
        let (mut bench, _home) = bench(Fake::new());
        bench.on::<Git>(|page, desk, cx| page.copy(desk, cx));
        assert_eq!(bench.copied, [PUBLIC_KEY]);
        assert!(page(&bench).is_copied());
        assert!(bench.fake.sent("git_key").is_empty());
    }

    #[test]
    fn copy_makes_the_key_if_there_is_none() {
        let fake = Fake::new();
        fake.world().git = GitState::default();
        let (mut bench, _home) = bench(fake);
        let desk = bench.frame.desk();
        assert_eq!(
            page(&bench).key_words(desk).unwrap().title,
            "Doma makes one for you"
        );
        assert_eq!(page(&bench).last(desk).unwrap(), "Nothing pushed yet");
        bench.on::<Git>(|page, desk, cx| page.copy(desk, cx));
        assert!(!page(&bench).is_copied());
        bench.settle();
        assert_eq!(bench.copied, [PUBLIC_KEY]);
        let words = page(&bench).key_words(bench.frame.desk()).unwrap();
        assert_eq!(words.title, "Made by Doma, today");
    }

    #[test]
    fn another_key_and_back() {
        let (mut bench, home) = bench(Fake::new());
        bench.on::<Git>(|page, _, cx| page.open_chooser(cx));
        bench.settle();
        let entries = page(&bench).chooser().unwrap().entries().to_vec();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].path, home.path().join(".ssh/id_studio"));
        bench.on::<Git>(|page, desk, cx| page.pick(&entries[0].path, desk, cx));
        bench.settle();
        assert_eq!(bench.fake.sent("choose_git_key"), ["~/.ssh/id_studio"]);
        let words = page(&bench).key_words(bench.frame.desk()).unwrap();
        assert_eq!(words.title, "~/.ssh/id_studio");
        assert!(page(&bench).has_other_key());
        assert_eq!(bench.fake.sent("check_repository").len(), 2);
        bench.on::<Git>(|page, desk, cx| page.use_domas_key(desk, cx));
        bench.settle();
        assert!(!page(&bench).has_other_key());
    }

    #[test]
    fn a_key_that_cant_be_used_says_why() {
        let (mut bench, home) = bench(Fake::new());
        bench.fake.refuse(
            "choose_git_key",
            "~/.ssh/id_studio has a password. Doma can't use it.",
        );
        bench.on::<Git>(|page, _, cx| page.open_chooser(cx));
        bench.settle();
        let key = home.path().join(".ssh/id_studio");
        bench.on::<Git>(|page, desk, cx| page.pick(&key, desk, cx));
        bench.settle();
        assert!(
            bench
                .frame
                .desk()
                .trouble()
                .unwrap()
                .text
                .contains("has a password")
        );
        assert!(!page(&bench).has_other_key());
    }

    #[test]
    fn an_empty_profile_says_what_to_do() {
        let profile = &PROFILE[..PROFILE.find("[git]").unwrap()];
        let (bench, _home) = bench(Fake::with(profile, &["desktop"]));
        assert_eq!(address(&bench), "");
        assert!(standing(&bench).1.contains("private repository"));
        assert!(bench.fake.sent("check_repository").is_empty());
    }

    const NEW: &str = "git@codeberg.org:studio/two.git";

    #[test]
    fn an_address_says_that_it_isnt_saved_until_it_is() {
        let (mut bench, _home) = bench(Fake::new());
        bench.on::<Git>(|page, desk, _| page.edit(NEW, desk));
        assert_eq!(
            standing(&bench),
            (
                Tone::Plain,
                "Not saved yet. Press Return to save it.".into()
            )
        );
        bench.on::<Git>(|page, desk, cx| page.commit(desk, cx));
        bench.settle();
        assert_eq!(standing(&bench).0, Tone::Good);
        assert_eq!(bench.fake.sent("check_repository").last().unwrap(), NEW);
    }

    #[test]
    fn closing_saves_what_was_typed() {
        let (mut bench, _home) = bench(Fake::new());
        bench.fake.hold("apply");
        bench.on::<Git>(|page, desk, _| page.edit(NEW, desk));
        bench.act(|frame, cx| frame.close_wanted("git", cx));
        bench.settle();
        // The window waits until it is written.
        assert!(is_open(&bench));
        bench.fake.release("apply");
        bench.settle();
        assert!(bench.fake.file("doma.toml").contains(NEW));
        assert!(!is_open(&bench));
    }

    #[test]
    fn what_is_typed_while_another_address_is_saved_stays_and_is_saved_next() {
        let (mut bench, _home) = bench(Fake::new());
        bench.fake.hold("apply");
        bench.on::<Git>(|page, desk, _| page.edit(NEW, desk));
        bench.on::<Git>(|page, desk, cx| page.commit(desk, cx));
        let other = "git@example.org:ana/other.git";
        bench.on::<Git>(|page, desk, _| page.edit(other, desk));
        bench.fake.release("apply");
        bench.settle();
        assert!(bench.fake.file("doma.toml").contains(NEW));
        assert_eq!(address(&bench), other);

        bench.fake.hold("apply");
        bench.on::<Git>(|page, desk, cx| page.commit(desk, cx));
        bench.on::<Git>(|page, desk, _| page.edit(NEW, desk));
        bench.on::<Git>(|page, desk, cx| page.commit(desk, cx));
        bench.fake.release("apply");
        bench.settle();
        assert!(bench.fake.file("doma.toml").contains(NEW));
        assert_eq!(address(&bench), NEW);
    }

    #[test]
    fn a_window_with_an_address_that_cant_be_saved_stays_open_once() {
        let (mut bench, _home) = bench(Fake::new());
        bench.fake.refuse("apply", "\"codeberg\" isn't an address.");
        bench.on::<Git>(|page, desk, _| page.edit("codeberg", desk));
        bench.act(|frame, cx| frame.close_wanted("git", cx));
        bench.settle();
        assert!(is_open(&bench));
        assert_eq!(standing(&bench).0, Tone::Warning);
        // Nobody has to mend it. A profile service that says nothing doesn't keep the window either.
        bench.fake.hold("apply");
        bench.act(|frame, cx| frame.close_wanted("git", cx));
        bench.settle();
        assert!(is_open(&bench));
        bench.act(|frame, cx| frame.close_wanted("git", cx));
        assert!(!is_open(&bench));
    }

    #[test]
    fn a_refusal_after_closing_in_a_hurry_shows_in_another_window() {
        let (bench, _home) = bench(Fake::new());
        let pages: Vec<Box<dyn crate::page::AnyPage>> = vec![
            Box::new(Git::new(page(&bench).folders.clone())),
            Box::new(crate::pages::shortcuts::Shortcuts::new()),
        ];
        let mut bench = Bench::new(Fake::new(), pages);
        bench.settle();
        bench.fake.hold("apply");
        bench.fake.refuse("apply", "\"codeberg\" isn't an address.");
        bench.on::<Git>(|page, desk, _| page.edit("codeberg", desk));
        bench.act(|frame, cx| {
            frame.show("shortcuts", cx);
            frame.close_wanted("git", cx);
            frame.close_wanted("git", cx);
        });
        assert!(!is_open(&bench));
        bench.fake.release("apply");
        bench.settle();
        assert_eq!(
            bench.frame.desk().trouble().unwrap().text,
            "The address in Git isn't saved. \"codeberg\" isn't an address."
        );
    }

    #[test]
    fn what_was_wrong_is_looked_at_again_after_copying_the_key_and_coming_back() {
        let private = "git@codeberg.org:studio/doma-profile.git";
        let fake = Fake::new();
        fake.world().git.key = None;
        let answer = |error: Option<&str>| Repository {
            reachable: error.is_none(),
            open_to_strangers: false,
            unsure: false,
            error: error.map(str::to_owned),
        };
        let set = |fake: &Fake, error: Option<&str>| {
            let answer = answer(error);
            fake.world().repositories.insert(private.into(), answer);
        };
        set(&fake, Some("Your Git host doesn't know this computer yet."));
        let (mut bench, _home) = bench(fake);
        set(
            &bench.fake,
            Some("Add this computer's SSH key to your account there."),
        );
        bench.on::<Git>(|page, desk, cx| page.copy(desk, cx));
        bench.settle();
        assert!(standing(&bench).1.starts_with("Add this"));
        // The owner adds it in the browser and comes back.
        set(&bench.fake, None);
        bench.on::<Git>(|page, desk, cx| page.look_again(desk, cx));
        bench.settle();
        assert_eq!(standing(&bench).0, Tone::Good);
        // Nobody asks again about what is right.
        let asked = bench.fake.sent("check_repository").len();
        bench.on::<Git>(|page, desk, cx| page.look_again(desk, cx));
        bench.settle();
        assert_eq!(bench.fake.sent("check_repository").len(), asked);
    }

    #[test]
    fn a_half_typed_address_outlives_a_restart() {
        let (mut bench, home) = bench(Fake::new());
        bench.on::<Git>(|page, desk, _| page.edit("https://exam", desk));
        let saved = bench.frame.save();
        let fake = Fake::new();
        let folders = page(&bench).folders.clone();
        let mut again = Bench::start(fake, vec![Box::new(Git::new(folders))], Some(&saved), &[]);
        again.settle();
        assert_eq!(address(&again), "https://exam");
        drop(home);
    }
}
