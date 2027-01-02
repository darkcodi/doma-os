//! Security Settings: one line for each piece of Doma that protects, with the box that turns it off. What a piece finds and what
//! somebody has allowed is in the window of the piece.

use super::switches;
use crate::desk::Desk;
use crate::page::Watch;
use crate::page::{Cx, Page, Wish};
use crate::panel::{self, Opens};
use crate::view;
use doma_guard::{Grant, Guard};
use doma_keys::window::{Page as KeysPage, Place};
use doma_profile::{Activation, Change, Packages, Security as Switches, activation_of};
use doma_toolkit::{Event, View, ViewCx};
use futures_util::StreamExt;
use serde_json::Value;
use std::collections::BTreeSet;
use std::pin::Pin;
use std::sync::Arc;

type Answer<T> = Pin<Box<dyn Future<Output = T> + Send>>;
/// Hears that the list is another one.
pub type Tell = Arc<dyn Fn() + Send + Sync>;

/// Who says what programs may do without a question.
pub trait Allowed: Send + Sync + 'static {
    /// Only what has no end. `None` if nobody knows.
    fn always(&self) -> Answer<Option<Vec<Grant>>>;
    /// Tells of changes for as long as it runs.
    fn watch(&self, tell: Tell) -> Answer<()>;
}

/// The guard of this computer.
#[derive(Debug, Clone, Copy, Default)]
pub struct Bus;

impl Allowed for Bus {
    fn always(&self) -> Answer<Option<Vec<Grant>>> {
        Box::pin(async {
            let read = async { Guard::system().await?.allowed().await };
            let read = read.await;
            let read = read.inspect_err(|error| tracing::warn!("The guard: {error}"));
            let mut all = read.ok()?;
            all.retain(|grant| grant.always);
            Some(all)
        })
    }

    fn watch(&self, tell: Tell) -> Answer<()> {
        Box::pin(async move {
            let Ok(guard) = Guard::system().await else {
                return;
            };
            let Ok(mut changes) = guard.proxy().receive_guard_changed().await else {
                return;
            };
            while changes.next().await.is_some() {
                tell();
            }
        })
    }
}

pub enum Msg {
    Changed,
    Always(Option<Vec<Grant>>),
}

/// Where a piece is turned off.
#[derive(Debug, Clone, Copy)]
pub enum Set {
    /// A box, for a switch under `[security]`.
    Switch(fn(&Switches) -> bool),
    /// A box and a number of days. The profile has only the number, and 0 is off.
    Days,
    /// In a window of its own, because the switch isn't in `doma.toml`. The line has no box then, and only leads there.
    Elsewhere,
}

/// One line.
#[derive(Debug, Clone, Copy)]
pub struct Piece {
    /// The setting in the profile. What is behind the dot is its place on the page.
    pub key: &'static str,
    /// The same words as in **Your changes** (`crates/profile/src/words.rs`).
    pub name: &'static str,
    /// What it does, in one sentence.
    pub about: &'static str,
    pub set: Set,
    /// The window with more about it, by its key in Control Panel.
    pub opens: Option<&'static str>,
}

const fn piece(
    key: &'static str,
    name: &'static str,
    about: &'static str,
    set: Set,
    opens: Option<&'static str>,
) -> Piece {
    Piece {
        key,
        name,
        about,
        set,
        opens,
    }
}

/// All of them, in the order of the window. A new one is one line here. When it counts comes from the schema.
pub const PIECES: &[Piece] = &[
    piece(
        "protected-files",
        "Protected files",
        "Only the programs that you allow can open your keys.",
        Set::Elsewhere,
        Some("protected-files"),
    ),
    piece(
        "security.doma-keys",
        "Use Doma Keys in Firefox, SSH, Git and gh",
        "They get passwords and keys from there, and only with your yes.",
        Set::Switch(|on| on.doma_keys),
        Some("keys"),
    ),
    piece(
        "security.ask-for-root",
        "Ask before a program becomes root",
        "A program that wants to change the system waits for your click.",
        Set::Switch(|on| on.ask_for_root),
        None,
    ),
    piece(
        "security.new-projects",
        "Ask before a new project starts something",
        "Doma shows what a folder of somebody else would run.",
        Set::Switch(|on| on.new_projects),
        None,
    ),
    piece(
        "security.default-apps",
        "Ask before an app takes over links or files",
        "Nothing changes before you have answered.",
        Set::Switch(|on| on.default_apps),
        Some("default-apps"),
    ),
    piece(
        "security.keys-in-pushes",
        "Ask before a push with a key in it",
        "Doma looks through each push for keys and passwords.",
        Set::Switch(|on| on.keys_in_pushes),
        None,
    ),
    piece(
        "security.nothing-by-itself",
        "Put away what starts by itself",
        "What you haven't allowed in your home folder doesn't start.",
        Set::Switch(|on| on.nothing_by_itself),
        Some("starts"),
    ),
    piece(
        "security.keys-in-files",
        "Look for keys in your files",
        "Once a day, for keys and passwords that every program can read.",
        Set::Switch(|on| on.keys_in_files),
        Some("loose-keys"),
    ),
    piece(
        "security.known-holes",
        "Look for known holes in packages",
        "Once a day, in the packages that your projects use.",
        Set::Switch(|on| on.known_holes),
        Some("known-holes"),
    ),
    piece(
        "packages.minimum-days",
        "Leave out packages that are too new",
        "Cargo and others don't take versions younger than",
        Set::Days,
        None,
    ),
];

/// The most days that the profile takes.
pub const MOST_DAYS: u16 = 365;

impl Piece {
    /// Its place on the page: `ask-for-root` in `doma:settings/security/ask-for-root`.
    pub fn place(&self) -> &'static str {
        self.key.rsplit('.').next().unwrap_or(self.key)
    }

    pub fn id(&self) -> String {
        format!("settings.security.{}", self.place())
    }

    /// Where a change of it stands, or when one would count.
    pub fn counts(&self, desk: &Desk) -> Option<&'static str> {
        switches::note(desk, self.key).or_else(|| {
            Some(match activation_of(self.key)? {
                Activation::Immediate | Activation::Live => "Counts at once",
                Activation::Rebuild => "Counts after an activation",
                Activation::Reboot => "Counts after a restart",
            })
        })
    }
}

pub struct Security {
    pieces: &'static [Piece],
    guard: Arc<dyn Allowed>,
    watch: Option<Watch>,
    /// What programs may do without a question and without an end.
    always: Vec<Grant>,
    /// What stands in the field while somebody types there.
    typed: Option<u16>,
    /// The days that come back when the box is ticked again.
    before: Option<u16>,
}

impl Security {
    pub fn new(guard: Arc<dyn Allowed>) -> Security {
        Security::with(PIECES, guard)
    }

    pub fn with(pieces: &'static [Piece], guard: Arc<dyn Allowed>) -> Security {
        Security {
            pieces,
            guard,
            watch: None,
            always: Vec::new(),
            typed: None,
            before: None,
        }
    }

    pub fn pieces(&self) -> &'static [Piece] {
        self.pieces
    }

    /// Who doesn't have to ask, in one sentence. `None` if there is nobody, and then there is no line either.
    pub fn without_a_question(&self) -> Option<String> {
        let first = self.always.first()?;
        let different = |of: fn(&Grant) -> &str| {
            let all = self.always.iter().map(of);
            all.collect::<BTreeSet<&str>>().into_iter().collect()
        };
        let programs: Vec<&str> = different(|one| &one.by.name);
        let places: Vec<&str> = different(|one| &one.at);
        let who = match programs[..] {
            [_] => first.by.in_a_sentence(),
            [one, other] => format!("{one} and {other}"),
            _ => format!("{} programs", programs.len()),
        };
        let keys = match self.always.len() {
            1 => "a key",
            _ => "keys",
        };
        Some(match places[..] {
            [""] => format!("{who} may always use {keys}."),
            [place] => format!("{who} may always use {keys} at {place}."),
            _ => format!("{who} may always use {keys} at {} places.", places.len()),
        })
    }

    /// To **Allowed now** in Doma Keys, where somebody takes it back.
    pub fn open_allowed(&self, cx: &mut Cx<Msg>) {
        cx.open("keys", Place::page(KeysPage::Allowed).arguments());
    }

    fn read(&self, cx: &mut Cx<Msg>) {
        let read = self.guard.always();
        cx.ask(async { Msg::Always(read.await) });
    }

    /// `None` if nobody knows, or if the line has no box.
    pub fn is_on(&self, piece: &Piece, desk: &Desk) -> Option<bool> {
        let setup = desk.setup()?;
        match piece.set {
            Set::Switch(on) => Some(on(&setup.security)),
            Set::Days => Some(setup.packages.minimum_days > 0),
            Set::Elsewhere => None,
        }
    }

    pub fn turn(&mut self, piece: &Piece, on: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        match piece.set {
            Set::Switch(_) => set(piece.key, on.into(), desk, cx),
            Set::Days => {
                let days = self.days(desk);
                self.typed = None;
                self.before = Some(days);
                set(piece.key, if on { days } else { 0 }.into(), desk, cx);
            }
            Set::Elsewhere => {}
        }
    }

    /// The number in the field, also while it doesn't count.
    pub fn days(&self, desk: &Desk) -> u16 {
        let now = desk.setup().map(|setup| setup.packages.minimum_days);
        let now = now.filter(|days| *days > 0);
        let usual = || Packages::default().minimum_days;
        self.typed.or(now).or(self.before).unwrap_or_else(usual)
    }

    /// Doesn't count before somebody is done with it: whoever types 30 has typed 3 first, and that is fewer days than before.
    pub fn type_days(&mut self, days: u16) {
        self.typed = Some(days.clamp(1, MOST_DAYS));
    }

    pub fn finish(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let now = desk.setup().map(|setup| setup.packages.minimum_days);
        let days = self.typed.take().filter(|days| Some(*days) != now);
        let piece = self.pieces.iter().find(|p| matches!(p.set, Set::Days));
        if let (Some(piece), Some(days)) = (piece, days) {
            set(piece.key, days.into(), desk, cx);
        }
    }

    pub fn undo(&mut self) {
        self.typed = None;
    }

    /// The window that has more about it.
    pub fn open(&self, piece: &Piece, cx: &mut Cx<Msg>) {
        match piece.opens.and_then(panel::item_of).map(|item| item.opens) {
            Some(Opens::App(app)) => cx.open(app, Vec::new()),
            Some(Opens::Page(page)) => cx.wish(Wish::Go(format!("doma:settings/{page}"))),
            _ => {}
        }
    }
}

fn set(key: &str, value: Value, desk: &Desk, cx: &mut Cx<Msg>) {
    cx.apply(vec![Change::Set {
        key: key.into(),
        value,
        computers: desk.this_computer(),
    }]);
}

impl Page for Security {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "security"
    }

    fn show(&mut self, _: &Desk, cx: &mut Cx<Msg>) {
        let guard = self.guard.clone();
        let watch =
            cx.watch(move |sender| guard.watch(Arc::new(move || sender.send(Msg::Changed))));
        self.watch = Some(watch);
        self.read(cx);
    }

    fn leave(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.finish(desk, cx);
    }

    fn hide(&mut self) {
        self.typed = None;
        self.watch = None;
    }

    fn message(&mut self, message: Msg, _: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Changed => self.read(cx),
            // Nobody knows, so what was there stays there.
            Msg::Always(None) => {}
            Msg::Always(Some(always)) => self.always = always,
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        let mut pieces = self.pieces.iter();
        Some(pieces.find(|piece| piece.place() == place)?.id())
    }

    fn takes_back(&self, id: &str, _: &Desk) -> bool {
        id == view::security::DAYS && self.typed.is_some()
    }

    fn view(&self, desk: &Desk, _: &ViewCx) -> View {
        view::security::view(self, desk)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::security::event(self, event, desk, cx);
    }
}
