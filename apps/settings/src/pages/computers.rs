//! Computers: their names, what is different on each, removing one, letting one in, and the recovery key.

use crate::desk::{Desk, Reach};
use crate::page::{Cx, Latest, Page};
use crate::service::{Fault, FaultKind};
use crate::view;
use crate::words;
use doma_bus::types::{Access, Asking, Computer, Exposed, Secrets};
use doma_profile::{Change, check_computer_name};
use doma_secrets::RecoveryKey;
use doma_toolkit::{Event, View, ViewCx, WindowSpec};
use serde_json::{Value, json};
use zeroize::Zeroizing;

/// The windows of this page.
pub const REMOVE: &str = "computers.remove";
pub const RECOVERY: &str = "computers.recovery";
pub const EXPOSED: &str = "computers.exposed";

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub this: bool,
    pub laptop: bool,
    /// `This one`, or when it was seen last.
    pub seen: String,
    /// What kind of computer it is.
    pub about: String,
}

/// The recovery key, step by step. The words are only ever in memory, and are wiped with it.
pub enum Recovery {
    /// What it is for. `replaces` if there is one already.
    Start {
        replaces: bool,
    },
    /// Being made.
    Making,
    /// To write down.
    Words {
        words: Zeroizing<String>,
    },
    /// Typed back, so that a mistake shows now and not when the key is needed.
    Repeat {
        words: Zeroizing<String>,
        typed: Zeroizing<String>,
        problem: Option<String>,
        busy: bool,
    },
    Done,
    /// This computer can't read the secrets yet, and the key lets it in.
    Use {
        typed: Zeroizing<String>,
        problem: Option<String>,
        busy: bool,
    },
}

impl std::fmt::Debug for Recovery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the words.
        f.write_str(match self {
            Recovery::Start { .. } => "Start",
            Recovery::Making => "Making",
            Recovery::Words { .. } => "Words",
            Recovery::Repeat { .. } => "Repeat",
            Recovery::Done => "Done",
            Recovery::Use { .. } => "Use",
        })
    }
}

pub enum Msg {
    Computers(u64, Result<Vec<Computer>, Fault>),
    Asking(u64, Result<Vec<Asking>, Fault>),
    Access(u64, Result<Access, Fault>),
    Secrets(u64, Result<Secrets, Fault>),
    Replaced(Result<(), Fault>),
    Renamed(String, Result<(), Fault>),
    Removed(String, Result<(), Fault>),
    Answered(Result<(), Fault>),
    /// The words of a new recovery key.
    Made(u64, Zeroizing<String>),
    /// What was typed is a key, or why not.
    Read(u64, Result<Zeroizing<String>, String>),
    Saved(u64, Result<(), Fault>),
}

pub struct Computers {
    /// `None` until the profile service has answered.
    details: Option<Vec<Computer>>,
    asking: Vec<Asking>,
    /// The computer whose question was just answered.
    answering: Option<String>,
    access: Option<Access>,
    secrets: Secrets,
    /// The list of what a removed computer could read is open.
    listing: bool,
    reads: Latest,
    selected: Option<String>,
    /// What is typed as the new name.
    name: Option<String>,
    renaming: bool,
    problem: Option<String>,
    /// **Remove from my computers…** was clicked, and the question is open.
    removing: Option<String>,
    /// This one was just removed.
    removed: Option<String>,
    recovery: Option<Recovery>,
    steps: Latest,
}

impl Computers {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Computers {
        Computers {
            details: None,
            asking: Vec::new(),
            answering: None,
            access: None,
            secrets: Secrets::default(),
            listing: false,
            reads: Latest::default(),
            selected: None,
            name: None,
            renaming: false,
            problem: None,
            removing: None,
            removed: None,
            recovery: None,
            steps: Latest::default(),
        }
    }

    fn read(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let asked = self.reads.next();
        let service = desk.service();
        let (computers, asking, access) = (service.computers(), service.asking(), service.access());
        cx.ask(async move { Msg::Computers(asked, computers.await) });
        cx.ask(async move { Msg::Asking(asked, asking.await) });
        cx.ask(async move { Msg::Access(asked, access.await) });
        let secrets = service.secrets();
        cx.ask(async move { Msg::Secrets(asked, secrets.await) });
    }

    /// The names show as soon as anybody knows them. The rest follows.
    pub fn rows(&self, desk: &Desk) -> Vec<Row> {
        let details = self.details.as_deref().unwrap_or_default();
        let here = desk.here();
        let names = desk.computers().iter().map(String::as_str);
        // The name of a single computer isn't in the profile.
        let alone = here.filter(|_| desk.computers().is_empty());
        names
            .chain(alone)
            .map(|name| {
                let known = details.iter().find(|c| c.name == name);
                let this = here == Some(name);
                let seen = known.and_then(|c| words::when(c.seen.as_deref()?, &desk.now()));
                Row {
                    name: name.into(),
                    this,
                    laptop: known.is_some_and(|c| c.laptop),
                    seen: match seen {
                        _ if this => "This one".into(),
                        Some(when) => format!("Seen {when}"),
                        None => String::new(),
                    },
                    about: known.map(|c| c.about.clone()).unwrap_or_default(),
                }
            })
            .collect()
    }

    /// The computer that the box below the list is about.
    pub fn selected<'a>(&'a self, desk: &'a Desk) -> Option<&'a str> {
        let there = |name: &&str| desk.computers().iter().any(|c| c == name);
        self.selected.as_deref().filter(there).or(desk.here())
    }

    pub fn select(&mut self, name: &str) {
        if self.selected.as_deref() != Some(name) {
            self.selected = Some(name.into());
            self.name = None;
            self.problem = None;
        }
    }

    pub fn is_this(&self, desk: &Desk) -> bool {
        self.selected(desk) == desk.here()
    }

    /// What is different on the selected one, a line each.
    pub fn different(&self, desk: &Desk) -> Vec<String> {
        let Some(selected) = self.selected(desk) else {
            return Vec::new();
        };
        let Some(details) = &self.details else {
            return Vec::new();
        };
        let found = details.iter().find(|c| c.name == selected);
        match found {
            Some(computer) if !computer.different.is_empty() => computer.different.clone(),
            _ => vec!["Nothing".into()],
        }
    }

    /// What the field shows.
    pub fn name(&self, desk: &Desk) -> String {
        match &self.name {
            Some(name) => name.clone(),
            None => self.selected(desk).unwrap_or_default().to_owned(),
        }
    }

    pub fn edit_name(&mut self, name: impl Into<String>, desk: &Desk) {
        let name = name.into();
        self.name = (Some(name.as_str()) != self.selected(desk)).then_some(name);
        self.problem = None;
    }

    /// Why the new name can't be used.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Whether there is a new name.
    pub fn can_rename(&self, desk: &Desk) -> bool {
        !self.renaming
            && desk.setup().is_some()
            && self
                .name
                .as_deref()
                .is_some_and(|name| !name.trim().is_empty())
    }

    /// Takes the new name. If there is none yet, the field gets the keyboard for it.
    pub fn rename(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if !self.can_rename(desk) {
            if !self.renaming {
                cx.focus("settings.computer.name");
            }
            return;
        }
        let (Some(from), Some(to)) = (self.selected(desk).map(str::to_owned), &self.name) else {
            return;
        };
        let to = to.trim().to_owned();
        if let Err(problem) = check_computer_name(&to) {
            self.problem = Some(problem.message);
        } else if desk.computers().contains(&to) {
            self.problem = Some(format!("You have a computer called {to} already."));
        } else {
            self.renaming = true;
            let change = Change::RenameComputer {
                from,
                to: to.clone(),
            };
            cx.apply_then(vec![change], move |result| Msg::Renamed(to.clone(), result));
        }
    }

    /// **Get changes from my other computers by itself**. `None` if there are no others.
    pub fn gets_by_itself(&self, desk: &Desk) -> Option<bool> {
        if !desk.several() || !self.is_this(desk) {
            return None;
        }
        Some(desk.setup().is_some_and(|setup| setup.changes.automatic))
    }

    pub fn toggle_by_itself(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if let Some(on) = self.gets_by_itself(desk).filter(|_| desk.setup().is_some()) {
            // Every computer decides this for itself.
            cx.apply(vec![Change::Set {
                key: "changes.automatic".into(),
                value: (!on).into(),
                computers: desk.reach(Reach::Here),
            }]);
        }
    }

    /// Whether **Remove from my computers…** can be used. Not on the computer that the owner sits at.
    pub fn can_remove(&self, desk: &Desk) -> bool {
        desk.setup().is_some() && self.selected(desk).is_some() && !self.is_this(desk)
    }

    pub fn ask_to_remove(&mut self, desk: &Desk) {
        if self.can_remove(desk) {
            self.removing = self.selected(desk).map(str::to_owned);
        }
    }

    /// The computer that the open question is about.
    pub fn removing(&self) -> Option<&str> {
        self.removing.as_deref()
    }

    pub fn dont_remove(&mut self) {
        self.removing = None;
    }

    pub fn remove(&mut self, cx: &mut Cx<Msg>) {
        let Some(name) = self.removing.take() else {
            return;
        };
        self.removed = None;
        let change = Change::RemoveComputer {
            computer: name.clone(),
        };
        cx.apply_then(vec![change], move |result| {
            Msg::Removed(name.clone(), result)
        });
    }

    /// What the owner should know after removing one.
    pub fn note(&self) -> Option<String> {
        // Its passwords are listed by name already.
        let listed = |name: &&String| self.secrets.exposed.iter().any(|e| e.computer == **name);
        self.removed.as_ref().filter(|name| !listed(name)).map(|name| {
            format!(
                "{name} is removed. If it was lost or stolen, change your passwords too, because it could already read them."
            )
        })
    }

    /// What isn't right with the secrets. Nothing while this computer waits to be let in, because the page says so.
    pub fn notices(&self) -> &[String] {
        match self.waiting_with() {
            Some(_) => &[],
            None => &self.secrets.notices,
        }
    }

    /// The first removed computer whose passwords the owner may have to change.
    pub fn exposed(&self) -> Option<&Exposed> {
        self.secrets.exposed.first()
    }

    pub fn list_exposed(&mut self, open: bool) {
        self.listing = open && self.exposed().is_some();
    }

    /// The one whose passwords are listed in a window.
    pub fn listing(&self) -> Option<&Exposed> {
        self.exposed().filter(|_| self.listing)
    }

    /// **I have changed them**: this computer isn't mentioned again.
    pub fn replaced(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(computer) = self.listing().map(|one| one.computer.clone()) else {
            return;
        };
        self.listing = false;
        let answer = desk.service().secrets_replaced(computer);
        cx.ask(async move { Msg::Replaced(answer.await) });
    }

    /// The first computer that wants to read the secrets.
    pub fn question(&self) -> Option<&Asking> {
        self.asking.first()
    }

    /// Whether the answer to it is on its way.
    pub fn is_answering(&self) -> bool {
        self.answering.is_some()
    }

    pub fn answer(&mut self, allow: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        if self.is_answering() {
            return;
        }
        let Some(asking) = self.question().cloned() else {
            return;
        };
        self.answering = Some(asking.computer.clone());
        let (service, computer, code) = (desk.service(), asking.computer, asking.code);
        let answer = match allow {
            true => service.allow(computer, code),
            false => service.decline(computer, code),
        };
        cx.ask(async move { Msg::Answered(answer.await) });
    }

    /// This computer waits to be let in by another one: the code to compare. `None` once it can read everything.
    pub fn waiting_with(&self) -> Option<&str> {
        match &self.access {
            Some(Access::Asking { code }) => Some(code),
            _ => None,
        }
    }

    /// **Recovery key…**
    pub fn open_recovery(&mut self) {
        self.recovery = match &self.access {
            None => None,
            Some(Access::NotSetUp) => Some(Recovery::Start { replaces: false }),
            Some(Access::Allowed) => Some(Recovery::Start { replaces: true }),
            Some(Access::Asking { .. } | Access::NotAllowed) => Some(Recovery::Use {
                typed: Zeroizing::default(),
                problem: None,
                busy: false,
            }),
        };
    }

    /// Whether **Recovery key…** can be used. Not before it is clear what it would do.
    pub fn can_open_recovery(&self) -> bool {
        self.access.is_some()
    }

    pub fn recovery(&self) -> Option<&Recovery> {
        self.recovery.as_ref()
    }

    pub fn close_recovery(&mut self) {
        self.recovery = None;
        self.steps.forget();
    }

    /// The button that goes on: make the key, go on to typing it back, save it, or use it.
    pub fn next(&mut self, cx: &mut Cx<Msg>) {
        let step = self.steps.next();
        match self.recovery.take() {
            Some(Recovery::Start { .. }) => {
                self.recovery = Some(Recovery::Making);
                cx.block(move || Msg::Made(step, RecoveryKey::generate().words()));
            }
            Some(Recovery::Words { words }) => {
                self.recovery = Some(Recovery::Repeat {
                    words,
                    typed: Zeroizing::default(),
                    problem: None,
                    busy: false,
                });
                cx.focus_in(RECOVERY, "settings.recovery.typed");
            }
            Some(Recovery::Repeat {
                words,
                typed,
                busy: false,
                ..
            }) => {
                let (right, given) = (words.clone(), typed.clone());
                self.recovery = Some(Recovery::Repeat {
                    words,
                    typed,
                    problem: None,
                    busy: true,
                });
                cx.block(move || {
                    let read = read(&given).and_then(|words| match *words == *right {
                        true => Ok(words),
                        false => Err("These are the words of another key.".into()),
                    });
                    Msg::Read(step, read)
                });
            }
            Some(Recovery::Use {
                typed, busy: false, ..
            }) => {
                let given = typed.clone();
                self.recovery = Some(Recovery::Use {
                    typed,
                    problem: None,
                    busy: true,
                });
                cx.block(move || Msg::Read(step, read(&given)));
            }
            Some(Recovery::Done) | None => {}
            waiting => self.recovery = waiting,
        }
    }

    /// Back to the words, to look at them once more.
    pub fn back(&mut self) {
        self.recovery = match self.recovery.take() {
            Some(Recovery::Repeat {
                words, busy: false, ..
            }) => Some(Recovery::Words { words }),
            other => other,
        };
    }

    /// The words are being typed.
    pub fn type_words(&mut self, text: Zeroizing<String>) {
        if let Some(
            Recovery::Repeat {
                typed,
                problem,
                busy: false,
                ..
            }
            | Recovery::Use {
                typed,
                problem,
                busy: false,
            },
        ) = &mut self.recovery
        {
            *typed = text;
            *problem = None;
        }
    }

    /// What was typed is a key. The profile service gets it.
    fn hand_over(&mut self, words: Zeroizing<String>, desk: &Desk, cx: &mut Cx<Msg>) {
        let step = self.steps.next();
        let answer = match &self.recovery {
            Some(Recovery::Repeat { .. }) => desk.service().set_recovery_key(words),
            Some(Recovery::Use { .. }) => desk.service().recover(words),
            _ => return,
        };
        cx.ask(async move { Msg::Saved(step, answer.await) });
    }

    fn recovery_failed(&mut self, why: String) {
        if let Some(Recovery::Repeat { problem, busy, .. } | Recovery::Use { problem, busy, .. }) =
            &mut self.recovery
        {
            *problem = Some(why);
            *busy = false;
        }
    }
}

/// Reads typed words as a key, and returns them in their usual form.
fn read(typed: &str) -> Result<Zeroizing<String>, String> {
    RecoveryKey::parse(typed)
        .map(|key| key.words())
        .map_err(|error| error.to_string())
}

impl Page for Computers {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "computers"
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.read(desk, cx);
    }

    fn hide(&mut self) {
        self.close_recovery();
        self.removing = None;
        self.removed = None;
        self.listing = false;
        self.reads.forget();
    }

    fn desk_changed(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.read(desk, cx);
    }

    fn message(&mut self, message: Msg, desk: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Computers(asked, Ok(computers)) if self.reads.is(asked) => {
                self.details = Some(computers)
            }
            Msg::Asking(asked, Ok(asking)) if self.reads.is(asked) => self.asking = asking,
            Msg::Access(asked, Ok(access)) if self.reads.is(asked) => self.access = Some(access),
            Msg::Secrets(asked, Ok(secrets)) if self.reads.is(asked) => {
                self.secrets = secrets;
                self.listing &= self.exposed().is_some();
            }
            Msg::Computers(..) | Msg::Asking(..) | Msg::Access(..) | Msg::Secrets(..) => {}
            Msg::Replaced(result) => {
                if let Err(fault) = result {
                    cx.report(fault);
                }
                self.read(desk, cx);
            }
            Msg::Renamed(to, result) => {
                self.renaming = false;
                match result {
                    Ok(()) => {
                        self.name = None;
                        self.selected = Some(to);
                    }
                    Err(fault) if fault.kind == FaultKind::Declined => {}
                    Err(fault) => self.problem = Some(fault.text),
                }
            }
            Msg::Removed(name, Ok(())) => {
                self.removed = Some(name);
                self.selected = None;
            }
            Msg::Removed(_, Err(fault)) => {
                if fault.kind != FaultKind::Declined {
                    cx.report(fault);
                }
            }
            Msg::Answered(result) => {
                self.answering = None;
                if let Err(fault) = result {
                    cx.report(fault);
                }
                self.read(desk, cx);
            }
            Msg::Made(step, words) => {
                if self.steps.is(step) && matches!(self.recovery, Some(Recovery::Making)) {
                    self.recovery = Some(Recovery::Words { words });
                }
            }
            Msg::Read(step, result) if self.steps.is(step) => match result {
                Ok(words) => self.hand_over(words, desk, cx),
                Err(why) => self.recovery_failed(why),
            },
            Msg::Saved(step, result) if self.steps.is(step) => match result {
                Ok(()) => {
                    self.recovery = Some(Recovery::Done);
                    self.read(desk, cx);
                }
                Err(fault) => self.recovery_failed(fault.text),
            },
            Msg::Read(..) | Msg::Saved(..) => {}
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        ["name", "auto-get", "recovery-key", "remove"]
            .contains(&place)
            .then(|| format!("settings.computer.{place}"))
    }

    fn save(&self) -> Value {
        json!({ "selected": self.selected, "name": self.name })
    }

    fn restore(&mut self, saved: &Value) {
        self.selected = saved["selected"].as_str().map(str::to_owned);
        self.name = saved["name"].as_str().map(str::to_owned);
    }

    fn takes_back(&self, id: &str, _: &Desk) -> bool {
        id == view::computers::NAME && self.name.is_some()
    }

    fn view(&self, desk: &Desk, cx: &ViewCx) -> View {
        view::computers::view(self, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::computers::event(self, event, desk, cx)
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::computers::windows(self)
    }

    fn window_view(&self, window: &str, _: &Desk, _: &ViewCx) -> View {
        view::computers::window_view(self, window)
    }

    fn row_of(&self, list: &str, name: &str, desk: &Desk) -> Option<usize> {
        view::computers::row_of(self, list, name, desk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::News;
    use crate::testing::{Bench, Fake, PROFILE};

    fn bench_with(fake: Fake) -> Bench {
        let mut bench = Bench::new(fake, vec![Box::new(Computers::new())]);
        bench.settle();
        bench
    }

    fn bench() -> Bench {
        bench_with(Fake::new())
    }

    fn page(bench: &Bench) -> &Computers {
        bench.page::<Computers>()
    }

    fn act(bench: &mut Bench, run: impl FnOnce(&mut Computers, &Desk, &mut Cx<Msg>)) {
        bench.on::<Computers>(run);
        bench.settle();
    }

    #[test]
    fn lists_the_computers_and_what_is_different() {
        let mut bench = bench();
        let desk = bench.frame.desk();
        let rows = page(&bench).rows(desk);
        assert_eq!(
            rows.iter()
                .map(|r| (&*r.name, &*r.seen, &*r.about, r.laptop))
                .collect::<Vec<_>>(),
            [
                ("desktop", "This one", "Studio tower", false),
                ("thinkpad", "Seen yesterday 22:31", "Laptop", true),
            ]
        );
        assert_eq!(page(&bench).selected(desk), Some("desktop"));
        assert_eq!(page(&bench).different(desk), ["Two displays, 1 left of 2"]);
        act(&mut bench, |page, _, _| page.select("thinkpad"));
        let desk = bench.frame.desk();
        assert_eq!(page(&bench).different(desk), ["One display, at 125%"]);
        assert_eq!(page(&bench).name(desk), "thinkpad");
    }

    #[test]
    fn names_show_before_the_details() {
        let fake = Fake::new();
        fake.hold("computers");
        let bench = bench_with(fake);
        let desk = bench.frame.desk();
        let rows = page(&bench).rows(desk);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].seen, "This one");
        assert_eq!(rows[1].seen, "");
        assert!(page(&bench).different(desk).is_empty());
    }

    #[test]
    fn renames_a_computer() {
        let mut bench = bench();
        let can = |bench: &Bench| page(bench).can_rename(bench.frame.desk());
        assert!(!can(&bench));
        act(&mut bench, |page, desk, _| page.edit_name("studio", desk));
        assert!(can(&bench));
        act(&mut bench, |page, desk, cx| page.rename(desk, cx));
        let desk = bench.frame.desk();
        assert_eq!(desk.here(), Some("studio"));
        assert_eq!(page(&bench).selected(desk), Some("studio"));
        assert_eq!(page(&bench).rows(desk)[0].name, "studio");
        assert!(!can(&bench));
        // The name is also the one in the network, so it goes through a build.
        assert_eq!(bench.fake.sent("build").len(), 1);
    }

    #[test]
    fn a_name_that_cant_be_used_says_why() {
        let mut bench = bench();
        for (name, says) in [
            ("My Laptop", "small letters"),
            ("thinkpad", "already"),
            ("-", "small letters"),
        ] {
            act(&mut bench, |page, desk, cx| {
                page.edit_name(name, desk);
                page.rename(desk, cx);
            });
            let problem = page(&bench).problem().unwrap().to_owned();
            assert!(problem.contains(says), "{name}: {problem}");
            assert_eq!(page(&bench).name(bench.frame.desk()), name);
        }
        assert!(bench.fake.sent("apply").is_empty());
        // Refused by the service: shown at the same place.
        bench.fake.refuse("apply", "The profile can't be saved.");
        act(&mut bench, |page, desk, cx| {
            page.edit_name("studio", desk);
            page.rename(desk, cx);
        });
        assert_eq!(page(&bench).problem(), Some("The profile can't be saved."));
        assert!(bench.frame.desk().trouble().is_none());
    }

    #[test]
    fn removes_another_computer_after_a_question() {
        let mut bench = bench();
        let can = |bench: &Bench| page(bench).can_remove(bench.frame.desk());
        assert!(!can(&bench), "not the one that the owner sits at");
        act(&mut bench, |page, desk, _| page.ask_to_remove(desk));
        assert_eq!(page(&bench).removing(), None);
        act(&mut bench, |page, desk, _| {
            page.select("thinkpad");
            page.ask_to_remove(desk);
        });
        assert_eq!(page(&bench).removing(), Some("thinkpad"));
        act(&mut bench, |page, _, _| page.dont_remove());
        assert!(bench.fake.sent("apply").is_empty());
        act(&mut bench, |page, desk, cx| {
            page.ask_to_remove(desk);
            page.remove(cx);
        });
        bench.fake.tell(News::Status);
        bench.settle();
        let desk = bench.frame.desk();
        assert_eq!(page(&bench).rows(desk).len(), 1);
        assert_eq!(page(&bench).selected(desk), Some("desktop"));
        assert!(
            page(&bench)
                .note()
                .unwrap()
                .starts_with("thinkpad is removed.")
        );
        // Now there is only one, and nothing asks where a setting belongs.
        assert!(!desk.several());
        assert_eq!(page(&bench).gets_by_itself(desk), None);
    }

    #[test]
    fn names_what_a_removed_computer_could_read() {
        let fake = Fake::new();
        fake.world().secrets = Secrets {
            notices: vec!["This computer can't open ~/.netrc yet.".into()],
            exposed: vec![Exposed {
                computer: "nas".into(),
                secrets: vec!["wifi-home".into(), "~/.aws/credentials".into()],
            }],
        };
        let mut bench = bench_with(fake);
        assert_eq!(page(&bench).notices().len(), 1);
        assert_eq!(page(&bench).exposed().unwrap().secrets.len(), 2);
        act(&mut bench, |page, desk, cx| {
            page.replaced(desk, cx);
            page.list_exposed(true);
        });
        assert!(
            bench.fake.sent("secrets_replaced").is_empty(),
            "not before they were seen"
        );
        act(&mut bench, |page, desk, cx| page.replaced(desk, cx));
        assert_eq!(bench.fake.sent("secrets_replaced"), ["nas"]);
        bench.settle();
        assert!(page(&bench).exposed().is_none());
    }

    #[test]
    fn a_computer_that_cant_be_removed_stays() {
        let mut bench = bench();
        bench
            .fake
            .refuse("apply", "Another program keeps changing the profile.");
        act(&mut bench, |page, desk, cx| {
            page.select("thinkpad");
            page.ask_to_remove(desk);
            page.remove(cx);
        });
        assert_eq!(page(&bench).rows(bench.frame.desk()).len(), 2);
        assert!(bench.frame.desk().trouble().is_some());
        assert_eq!(page(&bench).note(), None);
    }

    #[test]
    fn getting_changes_by_itself_is_for_this_computer() {
        let mut bench = bench();
        let on = |bench: &Bench| page(bench).gets_by_itself(bench.frame.desk());
        assert_eq!(on(&bench), Some(false));
        act(&mut bench, |page, desk, cx| page.toggle_by_itself(desk, cx));
        assert_eq!(on(&bench), Some(true));
        assert!(
            bench
                .fake
                .file("hosts/desktop/doma.toml")
                .contains("automatic = true")
        );
        assert!(!bench.fake.file("doma.toml").contains("automatic"));
        // The choice isn't there for another computer.
        act(&mut bench, |page, _, _| page.select("thinkpad"));
        assert_eq!(on(&bench), None);
    }

    #[test]
    fn a_single_computer_is_listed_too() {
        let fake = Fake::with(PROFILE, &["desktop"]);
        fake.world().status.computers.clear();
        let bench = bench_with(fake);
        let desk = bench.frame.desk();
        let rows = page(&bench).rows(desk);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].this);
        assert_eq!(page(&bench).gets_by_itself(desk), None);
        assert!(!page(&bench).can_remove(desk));
    }

    fn asking() -> Asking {
        Asking {
            computer: "tablet".into(),
            code: "4821 0937 5512".into(),
        }
    }

    #[test]
    fn lets_a_computer_in_or_turns_it_away() {
        let fake = Fake::new();
        fake.world().asking = vec![asking()];
        let mut bench = bench_with(fake);
        assert_eq!(page(&bench).question(), Some(&asking()));
        bench.fake.hold("allow");
        act(&mut bench, |page, desk, cx| page.answer(true, desk, cx));
        assert!(page(&bench).is_answering());
        // A second click while the first is on its way does nothing.
        act(&mut bench, |page, desk, cx| page.answer(false, desk, cx));
        bench.fake.release("allow");
        bench.settle();
        assert_eq!(bench.fake.sent("allow"), ["tablet 4821 0937 5512"]);
        assert!(bench.fake.sent("decline").is_empty());
        assert_eq!(page(&bench).question(), None);

        bench.fake.world().asking = vec![asking()];
        bench.fake.world().status.unpushed.push("x".into());
        bench.fake.tell(News::Status);
        bench.settle();
        act(&mut bench, |page, desk, cx| page.answer(false, desk, cx));
        assert_eq!(bench.fake.sent("decline").len(), 1);
        assert_eq!(page(&bench).question(), None);
    }

    fn words(bench: &Bench) -> String {
        match page(bench).recovery() {
            Some(Recovery::Words { words }) => words.to_string(),
            other => panic!("no words: {other:?}"),
        }
    }

    fn typed(text: &str) -> Zeroizing<String> {
        Zeroizing::new(text.into())
    }

    #[test]
    fn a_new_recovery_key_has_to_be_typed_back() {
        let mut bench = bench();
        act(&mut bench, |page, _, _| page.open_recovery());
        assert!(matches!(
            page(&bench).recovery(),
            Some(Recovery::Start { replaces: true })
        ));
        act(&mut bench, |page, _, cx| page.next(cx));
        let right = words(&bench);
        assert_eq!(right.split(' ').count(), 24);
        assert!(bench.fake.sent("set_recovery_key").is_empty());

        act(&mut bench, |page, _, cx| page.next(cx));
        assert_eq!(bench.focused.as_deref(), Some("settings.recovery.typed"));
        let problem = |bench: &Bench| match page(bench).recovery() {
            Some(Recovery::Repeat { problem, busy, .. }) => {
                assert!(!busy);
                problem.clone()
            }
            other => panic!("not typing: {other:?}"),
        };
        act(&mut bench, |page, _, cx| {
            page.type_words(typed("one two"));
            page.next(cx);
        });
        assert!(problem(&bench).is_some());
        let other = RecoveryKey::generate().words();
        act(&mut bench, |page, _, cx| {
            page.type_words(other);
            page.next(cx);
        });
        assert_eq!(
            problem(&bench).unwrap(),
            "These are the words of another key."
        );
        // One more look, and then the right ones, in capitals.
        act(&mut bench, |page, _, _| page.back());
        assert_eq!(words(&bench), right);
        act(&mut bench, |page, _, cx| page.next(cx));
        act(&mut bench, |page, _, cx| {
            page.type_words(typed(&right.to_uppercase()));
            page.next(cx);
        });
        assert!(matches!(page(&bench).recovery(), Some(Recovery::Done)));
        assert_eq!(
            bench.fake.sent("set_recovery_key"),
            std::slice::from_ref(&right)
        );
        // It is nowhere in what gets saved or logged.
        assert!(!bench.frame.save().to_string().contains(&right));
    }

    #[test]
    fn a_key_that_cant_be_saved_can_be_tried_again() {
        let fake = Fake::new();
        fake.world().access = Access::NotSetUp;
        let mut bench = bench_with(fake);
        act(&mut bench, |page, _, _| page.open_recovery());
        assert!(matches!(
            page(&bench).recovery(),
            Some(Recovery::Start { replaces: false })
        ));
        act(&mut bench, |page, _, cx| page.next(cx));
        let right = words(&bench);
        act(&mut bench, |page, _, cx| page.next(cx));
        bench
            .fake
            .refuse("set_recovery_key", "There is no space left.");
        act(&mut bench, |page, _, cx| {
            page.type_words(typed(&right));
            page.next(cx);
        });
        assert!(matches!(
            page(&bench).recovery(),
            Some(Recovery::Repeat { problem: Some(p), busy: false, .. }) if p == "There is no space left."
        ));
        act(&mut bench, |page, _, cx| page.next(cx));
        assert!(matches!(page(&bench).recovery(), Some(Recovery::Done)));
    }

    #[test]
    fn closing_throws_the_words_away() {
        let mut bench = bench();
        act(&mut bench, |page, _, _| page.open_recovery());
        bench.on::<Computers>(|page, _, cx| page.next(cx));
        bench.on::<Computers>(|page, _, _| page.close_recovery());
        bench.settle();
        assert!(page(&bench).recovery().is_none());
    }

    #[test]
    fn a_new_computer_waits_or_uses_the_recovery_key() {
        let fake = Fake::new();
        fake.world().access = Access::Asking {
            code: "4821 0937 5512".into(),
        };
        let mut bench = bench_with(fake);
        assert_eq!(page(&bench).waiting_with(), Some("4821 0937 5512"));
        act(&mut bench, |page, _, _| page.open_recovery());
        let key = RecoveryKey::generate().words();
        act(&mut bench, |page, _, cx| {
            page.type_words(typed("nonsense"));
            page.next(cx);
        });
        assert!(matches!(
            page(&bench).recovery(),
            Some(Recovery::Use {
                problem: Some(_),
                busy: false,
                ..
            })
        ));
        assert!(bench.fake.sent("recover").is_empty());
        act(&mut bench, |page, _, cx| {
            page.type_words(key.clone());
            page.next(cx);
        });
        assert!(matches!(page(&bench).recovery(), Some(Recovery::Done)));
        assert_eq!(bench.fake.sent("recover"), std::slice::from_ref(&*key));
        assert_eq!(page(&bench).waiting_with(), None);
    }

    #[test]
    fn nothing_is_offered_before_it_is_clear_what_it_does() {
        let fake = Fake::new();
        fake.hold("access");
        let mut bench = bench_with(fake);
        assert!(!page(&bench).can_open_recovery());
        act(&mut bench, |page, _, _| page.open_recovery());
        assert!(page(&bench).recovery().is_none());
    }
}
