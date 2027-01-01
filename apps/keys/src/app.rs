//! What the window knows and does.
//!
//! It hears from the service what happens (`follow`), and asks it for everything that shows. Each answer comes back as an [`Own`]. While
//! Doma Keys isn't open, nothing of it is here any more.

use crate::editor::{self, Editor, Save, Wish};
use crate::log;
use crate::look_at::{self, Around, Does, Line};
use crate::one_password;
use crate::outside::{Guarded, Here, Outside};
use crate::page;
use crate::part::{self, Msg, OtherApp, Part, Stays};
use crate::profile;
use crate::rows::{self, Where};
use crate::unlock;
use crate::values::{MINUTE, Values, Which};
use crate::view::{self, Closed, MAIN};
use doma_desktop::{LockState, ToCompositor, ToProgram, Topic};
use doma_guard::{Entry, Grant, clean};
use doma_keys::one_password::{Now, OnePassword, Standing, Wish as Asks1Password};
use doma_keys::window::{Page, Place};
use doma_keys::{
    About, Details, Digits, Event as News, Hint, Id, Kind, Reason, Refusal, Reply, Request, Row,
    Secret, State, Status, Travel, Used, field, is_secret, label,
};
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "keys",
    name: "Doma Keys",
};

/// So many dots stand for every secret, however long it is.
pub const SECRET: usize = 17;
/// The window opens with what is in it, and without if that takes longer.
const PATIENCE: Duration = Duration::from_secs(2);
const SECOND: Duration = Duration::from_secs(1);
/// What somebody types is kept once they have stopped for so long.
const PAUSE: Duration = Duration::from_secs(3);

/// `1 item`, `17 items`
pub fn pieces(count: usize, one: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {one}s"),
    }
}

/// Everything that the list and the lower half show.
pub struct Read {
    rows: Vec<Row>,
    /// `None` if nobody wants to see them, or while they are closed.
    apps: Option<Vec<Row>>,
    /// The entries are there also without them.
    hints: Result<Vec<Hint>, Refusal>,
    details: Option<Details>,
    /// As it was before this, if 1Password has nothing to do with it.
    one_password: OnePassword,
    /// The mark of the 24 words, once they are typed.
    paper: Option<String>,
}

/// What the main window has asked for, and what it wakes itself up for.
pub enum Own {
    /// Nobody answers at the socket.
    Gone,
    /// Somebody answers again, and nobody has heard what happened in between.
    Back,
    /// The service has forgotten what was half typed.
    Quit,
    /// The number is that of the opening it was asked in.
    Read(u64, Result<Box<Read>, Refusal>),
    Details(Id, Result<Box<Details>, Refusal>),
    OnePassword(Result<Box<OnePassword>, Refusal>),
    /// Whether the profile has a recovery key, and which one.
    Profile(Result<profile::Own, String>),
    /// The same, for the editor.
    ToEdit(Result<Box<Details>, Refusal>),
    Value {
        which: Which,
        why: Reason,
        /// `Password of GitHub`
        what: String,
        value: Result<Secret, Refusal>,
    },
    Digits {
        id: Id,
        copied: bool,
        digits: Result<Digits, Refusal>,
    },
    /// The minute of a value is over.
    Over(u64),
    Tick(u64),
    Late,
    GuardChanged,
    ReadGuard,
    Guard(Result<Guarded, String>),
    TakenBack(Result<(), String>),
    Opened(&'static str, Result<(), String>),
    /// Something was done, or this is what wasn't.
    Did(&'static str, Result<(), Refusal>),
    Editor {
        id: Id,
        number: u32,
        value: Result<Secret, Refusal>,
    },
    Saved(Result<Option<(Id, bool)>, Refusal>),
    /// A new SSH key is there, and what belongs to it isn't.
    HalfMade(Id, Refusal),
    KeepDraft(u64),
    /// Whether what is half typed is sealed now.
    KeptDraft(Result<(), Refusal>),
    Draft(Result<Secret, Refusal>),
}

/// Asks the service, and says how its answer comes back.
pub(crate) fn own(
    cx: &mut Cx<Msg>,
    request: Request,
    then: impl FnOnce(Result<Reply, Refusal>) -> Own + Send + 'static,
) {
    let socket = part::socket();
    cx.work(move || Msg::Own(then(part::with_client(socket, |keys| keys.ask(&request)))));
}

/// Something that somebody has to know.
pub struct Trouble {
    pub what: String,
    pub why: String,
}

/// What can't be undone, or what would be lost, is asked once.
pub enum Sure {
    Erase(Vec<Id>, String),
    Forget(Id, String),
    /// `true`: the window wants to close.
    Unsaved {
        title: String,
        quits: bool,
    },
    /// Another entry has the same origin.
    Replace(String),
    /// Many lines of **To look at**, and how they are called there.
    Ignore(Vec<Hint>, String),
}

impl Sure {
    /// The question, what it means, and the button for yes.
    pub fn words(&self) -> (String, String, &'static str) {
        match self {
            Sure::Erase(_, what) => (
                format!("Delete {what} for good?"),
                "Nobody can bring it back, on none of your computers.".into(),
                "Delete",
            ),
            Sure::Forget(_, title) => (
                format!("Forget all earlier values of “{title}”?"),
                "Nobody can bring them back. What counts now stays.".into(),
                "Forget",
            ),
            Sure::Unsaved { title, .. } => (
                format!("Save the changes to “{title}”?"),
                String::new(),
                "Save",
            ),
            Sure::Replace(title) => (
                format!("Replace what is there for “{title}”?"),
                "Doma Keys has an entry for the same program already, with another value. That one stays under Earlier values.".into(),
                "Replace",
            ),
            Sure::Ignore(_, what) => (
                "Ignore all of this?".into(),
                format!("{what}. The line goes, and nobody can bring it back."),
                "Ignore",
            ),
        }
    }
}

pub struct ColumnsOf {
    pub items: Columns,
    pub deleted: Columns,
    pub log: Columns,
    pub allowed: Columns,
    pub look_at: Columns,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Saved {
    place: String,
    tab: usize,
    shows_apps: bool,
    folded: bool,
    side: Option<f32>,
    below: Option<f32>,
    below_log: Option<f32>,
    items: serde_json::Value,
    log: serde_json::Value,
}

pub struct Keys {
    outside: Box<dyn Outside>,
    /// `None` until the service has said it.
    pub(crate) status: Option<Status>,
    /// How things are with 1Password. Off, if nobody wants that.
    pub(crate) one_password: OnePassword,
    /// Nobody answers.
    is_gone: bool,
    is_late: bool,
    /// The screen is locked. Doma Keys itself can stay open then, and still nothing shows.
    is_covered: bool,
    /// Why nothing can be read, although it is open.
    pub(crate) unread: Option<String>,
    /// The service doesn't take this for the window of Doma Keys.
    refused: Option<Refusal>,
    is_following: bool,
    /// Which opening this is. What was asked for in an earlier one is worth nothing.
    opening: u64,
    is_reading: bool,
    reads_again: bool,
    has_read: bool,
    has_looked: bool,

    pub(crate) rows: Vec<Row>,
    apps: Vec<Row>,
    pub(crate) apps_closed: bool,
    before: rows::Before,
    pub(crate) guarded: Option<Guarded>,
    /// Why the log and **Allowed now** can't be read. What was read before that is old.
    pub(crate) guard_problem: Option<String>,
    /// Those that still count.
    pub(crate) allowed: Vec<Grant>,
    is_reading_guard: bool,
    reads_guard_again: bool,

    pub(crate) place: Where,
    pub(crate) find: String,
    /// Only these, and what the strip above them says.
    pub(crate) only: Option<(String, BTreeSet<Id>)>,
    pub(crate) shows_apps: bool,
    pub(crate) unfolds: bool,
    pub(crate) columns: ColumnsOf,
    /// The entries of the list, in its order.
    pub(crate) list: Vec<usize>,
    pub(crate) selection: Selection,
    marked: Vec<Id>,
    lead: Option<Id>,
    /// This one is chosen as soon as it is there.
    wants: Option<Id>,
    /// The list goes to this row.
    reveals: Option<usize>,
    pub(crate) details: Option<Details>,
    pub(crate) tab: usize,
    pub(crate) used_at: Option<usize>,
    pub(crate) earlier_at: Option<usize>,
    pub(crate) values: Values,
    /// Why there is no one-time code.
    pub(crate) code_problem: Option<String>,
    ticks: u64,
    is_shown: bool,

    pub(crate) log_rows: Vec<usize>,
    pub(crate) log_at: Option<usize>,
    /// Only what somebody has clicked. Before that, the newest line is marked.
    log_chosen: Option<Entry>,
    grant_chosen: Option<u64>,
    /// What the service has found.
    hints: Vec<Hint>,
    /// `None` until the profile service has said it.
    profile: Option<profile::Own>,
    /// The mark of the 24 words that open the entries.
    paper: Option<String>,
    pub(crate) look_lines: Vec<Line>,
    /// Why nobody can say what there is to look at.
    pub(crate) look_problem: Option<String>,
    pub(crate) look_rows: Vec<usize>,
    pub(crate) look_at: Option<usize>,
    look_chosen: Option<Line>,

    pub(crate) side: f32,
    below: f32,
    below_log: f32,

    pub(crate) editor: Option<Editor>,
    /// Goes up with each change in the editor.
    typed: u64,
    parts: Vec<Box<dyn Part>>,
    trouble: Option<Trouble>,
    sure: Option<Sure>,
    /// Where somebody wants to go once it is open.
    wanted: Option<Place>,
    /// Firefox has opened it for the password, and nobody has done anything else in it. So it goes again, and Firefox is in front.
    only_unlocks: bool,
    /// The window closes as soon as this is saved.
    quits: bool,
    /// The entry whose details are on their way.
    asked: Option<Id>,
    /// What was half typed before it was locked.
    draft: Option<Secret>,
    /// It was saved while Doma Keys was locked, so what the service has kept of it is old.
    draft_is_old: bool,
    /// When the next permission ends, and that somebody looks then.
    ends: Option<jiff::Timestamp>,
}

/// Tells the window what happens in the service, for as long as there is one. It never asks again and again: the socket is there also while
/// the service starts, and whoever connects waits at it.
fn follow(cx: &mut Cx<Msg>) {
    /// So many times in a row it may end at once.
    const QUICK: u32 = 6;
    let (sender, socket) = (cx.sender(), part::socket());
    let follow = move || {
        let (mut quick, mut is_back) = (0, false);
        while quick < QUICK {
            let began = std::time::Instant::now();
            let events = part::connect(socket.clone()).and_then(doma_keys::Client::watch);
            for event in events.into_iter().flatten() {
                sender.send(Msg::Happened(event));
                if std::mem::take(&mut is_back) {
                    sender.send(Msg::Own(Own::Back));
                }
            }
            is_back = true;
            quick = if began.elapsed() > 10 * SECOND {
                0
            } else {
                quick + 1
            };
            std::thread::sleep(Duration::from_millis(50 << quick));
        }
        sender.send(Msg::Own(Own::Gone));
    };
    if let Err(error) = std::thread::Builder::new()
        .name("follow".into())
        .spawn(follow)
    {
        tracing::error!("Nothing is heard from Doma Keys: {error}");
    }
}

fn expect_none(answer: Result<Reply, Refusal>) -> Result<(), Refusal> {
    answer.map(drop)
}

impl Keys {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Keys {
        Keys::with(Here, start, cx)
    }

    /// With another guard, for tests.
    pub fn with(outside: impl Outside, start: Start, cx: &mut Cx<Msg>) -> Keys {
        let saved: Saved = start.saved_as();
        let sizes = &Look::built_in().size.keys;
        let mut app = Keys {
            outside: Box::new(outside),
            status: None,
            one_password: OnePassword::default(),
            is_gone: false,
            is_late: false,
            is_covered: false,
            unread: None,
            refused: None,
            is_following: true,
            opening: 0,
            is_reading: false,
            reads_again: false,
            has_read: false,
            has_looked: false,
            rows: Vec::new(),
            apps: Vec::new(),
            apps_closed: false,
            before: rows::Before::new(),
            guarded: None,
            guard_problem: None,
            allowed: Vec::new(),
            is_reading_guard: false,
            reads_guard_again: false,
            place: place_of(&saved.place, saved.shows_apps),
            find: String::new(),
            only: None,
            shows_apps: saved.shows_apps,
            unfolds: !saved.folded,
            columns: ColumnsOf {
                items: view::columns().restored(&saved.items),
                deleted: view::deleted_columns(),
                log: log::columns().restored(&saved.log),
                allowed: log::allowed_columns(),
                look_at: view::look_at_columns(),
            },
            list: Vec::new(),
            selection: Selection::none(),
            marked: Vec::new(),
            lead: None,
            wants: None,
            reveals: None,
            details: None,
            tab: saved.tab.min(page::TABS.len() - 1),
            used_at: None,
            earlier_at: None,
            values: Values::default(),
            code_problem: None,
            ticks: 0,
            is_shown: true,
            log_rows: Vec::new(),
            log_at: None,
            log_chosen: None,
            grant_chosen: None,
            hints: Vec::new(),
            profile: None,
            paper: None,
            look_lines: Vec::new(),
            look_problem: None,
            look_rows: Vec::new(),
            look_at: None,
            look_chosen: None,
            side: within(saved.side, sizes.side, sizes.side_range),
            below: within(saved.below, sizes.below, sizes.below_range),
            below_log: within(saved.below_log, sizes.below_log, sizes.below_range),
            editor: None,
            typed: 0,
            parts: Vec::new(),
            trouble: None,
            sure: None,
            wanted: None,
            only_unlocks: false,
            quits: false,
            asked: None,
            draft: None,
            draft_is_old: false,
            ends: None,
        };
        // The screen can be locked while Doma Keys stays open, if the owner wants that. What was copied goes in any case.
        cx.desktop(ToCompositor::Watch {
            what: vec![Topic::Lock],
        });
        cx.after(PATIENCE, Msg::Own(Own::Late));
        follow(cx);
        app.outside.follow_guard(cx);
        if !start.args.is_empty() {
            let place = Place::of(&start.args);
            app.only_unlocks = place.page == Page::Unlock;
            app.go(place, cx);
        }
        app
    }

    // --- What the view asks --------------------------------------------------------------------------------------------------

    pub(crate) fn is_open(&self) -> bool {
        self.refused.is_none() && self.status.as_ref().is_some_and(Status::is_open)
    }

    /// Whether something secret may show or be copied. An answer can come after the screen was locked.
    fn may_show(&self) -> bool {
        self.is_open() && !self.is_covered
    }

    pub(crate) fn why_closed(&self) -> Option<Closed> {
        if self.is_open() && self.unread.is_some() {
            return Some((
                "warning",
                "Your entries can't be read",
                "They are still there. If this stays, close this window and open it again.",
                Some("keys.refresh"),
            ));
        }
        let has_problem = |status: &Status| !status.problem.is_empty();
        if self.refused.is_some() && self.status.as_ref().is_some_and(has_problem) {
            return Some((
                "warning",
                "Doma can't tell who opens this window",
                "So it shows nothing. Your entries are still there.",
                Some("keys.refresh"),
            ));
        }
        if self.refused.is_some() {
            return Some((
                "info",
                "Open Doma Keys from the Start menu",
                "Only then Doma can be sure that nobody else looks in. Started in another way, this window shows nothing.",
                None,
            ));
        }
        match &self.status {
            Some(status) if !self.is_gone => Some(view::why_closed(status.state)),
            _ if self.is_gone => Some((
                "warning",
                "Doma Keys doesn't answer",
                "Its service isn't running. Restart the computer if this stays. Nothing is lost.",
                Some("keys.refresh"),
            )),
            _ => None,
        }
    }

    /// The entries that the list shows some of.
    fn source(&self) -> &[Row] {
        match self.place {
            Where::Apps => &self.apps,
            _ => &self.rows,
        }
    }

    pub(crate) fn row_at(&self, at: usize) -> Option<&Row> {
        self.source().get(*self.list.get(at)?)
    }

    /// The entry that menus and tools are about. There is none in the log and in the other lists.
    pub(crate) fn chosen(&self) -> Option<&Row> {
        if !self.place.has_entries() || self.selection.len() > 1 {
            return None;
        }
        self.row_at(self.selection.lead?)
    }

    pub(crate) fn marked_rows(&self) -> Vec<&Row> {
        if !self.place.has_entries() {
            return Vec::new();
        }
        self.selection
            .rows()
            .filter_map(|at| self.row_at(at))
            .collect()
    }

    pub(crate) fn can_edit(&self, row: &Row) -> bool {
        row.deleted.is_none() && !matches!(row.kind, Kind::App | Kind::Other(_))
    }

    /// The page of a website. Nothing else than that is ever opened, because an entry can come from a file of a stranger.
    pub(crate) fn address(&self, site: &str) -> Option<String> {
        let site = site.trim();
        if site.is_empty()
            || site
                .chars()
                .any(|one| one.is_control() || one.is_whitespace())
        {
            return None;
        }
        match site.split_once("://") {
            Some((scheme, rest)) => {
                let is_web = ["http", "https"]
                    .iter()
                    .any(|web| scheme.eq_ignore_ascii_case(web));
                (is_web && !rest.is_empty()).then(|| site.to_owned())
            }
            None => {
                (site.contains('.') && !site.starts_with('-')).then(|| format!("https://{site}"))
            }
        }
    }

    pub(crate) fn site_of(&self, row: &Row) -> Option<String> {
        let sites = row.websites.iter().filter(|_| row.kind == Kind::Login);
        sites.filter_map(|site| self.address(site)).next()
    }

    pub(crate) fn log(&self) -> &[Entry] {
        self.guarded.as_ref().map_or(&[], |guarded| &guarded.log)
    }

    pub(crate) fn log_line(&self) -> Option<&Entry> {
        self.log().get(*self.log_rows.get(self.log_at?)?)
    }

    pub(crate) fn grant_at(&self) -> Option<usize> {
        let mut allowed = self.allowed.iter();
        allowed.position(|grant| Some(grant.id) == self.grant_chosen)
    }

    pub(crate) fn grant(&self) -> Option<&Grant> {
        self.allowed.get(self.grant_at()?)
    }

    pub(crate) fn look_line(&self) -> Option<&Line> {
        self.look_lines.get(*self.look_rows.get(self.look_at?)?)
    }

    /// What the words about the 24 words depend on.
    pub(crate) fn around(&self) -> Around {
        let mut there = self.rows.iter().filter(|row| row.deleted.is_none());
        Around {
            is_at_1password: there.any(|row| !row.vault.is_empty()),
            has_paper: self.profile.as_ref().map(|own| own.mark.is_some()),
        }
    }

    /// Whether an entry would be lost with this computer. The phone has the others.
    pub(crate) fn has_something_only_here(&self) -> bool {
        let mut there = self.rows.iter().filter(|row| row.deleted.is_none());
        there.any(|row| row.vault.is_empty())
    }

    /// The lines of **To look at**, after something about them is known anew.
    fn lists_hints(&mut self) {
        let mut hints = self.hints.clone();
        let own = self.profile.as_ref().filter(|own| !own.is_closed);
        if let (Some(profile), Some(keys)) = (own.and_then(|own| own.mark.as_ref()), &self.paper)
            && profile != keys
        {
            let (profile, keys) = (profile.clone(), keys.clone());
            hints.push(Hint {
                id: None,
                about: About::TwoPapers { profile, keys },
            });
        }
        self.look_lines = look_at::lines(&hints, self.around());
    }

    pub(crate) fn is_finding(&self) -> bool {
        !self.find.trim().is_empty()
    }

    /// The number at the left.
    pub(crate) fn count(&self, place: &Where) -> usize {
        match place {
            Where::Allowed => self.allowed.len(),
            // The picture has none there, and it would be a large one.
            Where::Log => 0,
            Where::ToLookAt => self.look_lines.len(),
            Where::Apps => self.apps.iter().filter(|row| place.has(row)).count(),
            _ => self.rows.iter().filter(|row| place.has(row)).count(),
        }
    }

    pub(crate) fn status_words(&self) -> String {
        // Nobody knows how many there are.
        if !self.has_read || self.place == Where::Allowed && self.guarded.is_none() {
            return String::new();
        }
        match self.place {
            Where::Log => log::status(self),
            Where::Allowed => pieces(self.allowed.len(), "permission"),
            Where::ToLookAt => match self.look_lines.len() {
                0 => String::new(),
                count => pieces(count, "thing") + " to look at",
            },
            _ => view::count_words(self),
        }
    }

    /// Everything that shows was read since it is open. Before that, nobody may say that there is nothing.
    pub(crate) fn has_read(&self) -> bool {
        self.has_read
    }

    /// The list has nothing that could be chosen.
    pub(crate) fn is_empty(&self) -> bool {
        match self.place {
            Where::Log => self.log_rows.is_empty(),
            Where::Allowed => self.allowed.is_empty(),
            Where::ToLookAt => self.look_rows.is_empty(),
            _ => self.list.is_empty(),
        }
    }

    /// How wide the tree is. **Passwords of apps** needs a little more.
    pub(crate) fn side(&self) -> f32 {
        match self.shows_apps {
            true => self.side.max(Look::built_in().size.keys.side_apps),
            false => self.side,
        }
    }

    /// How high the lower half is. The sentence about a line of the log needs less room than an entry.
    pub(crate) fn below(&self) -> f32 {
        match self.place {
            // An advice of two lines, and its buttons.
            Where::ToLookAt => self.below_log.max(Look::built_in().size.keys.below_look),
            Where::Log | Where::Allowed => self.below_log,
            _ => self.below,
        }
    }

    // --- Asking the service ---------------------------------------------------------------------------------------------------

    /// Reads everything that shows, once at a time.
    fn read(&mut self, cx: &mut Cx<Msg>) {
        if !self.is_open() {
            return;
        }
        if self.is_reading {
            self.reads_again = true;
            return;
        }
        self.is_reading = true;
        let (opening, id, apps) = (self.opening, self.lead.clone(), self.shows_apps);
        let has_1password = self.has_1password();
        let travel = self.status.as_ref().map(|status| &status.travel);
        let has_words = matches!(
            travel,
            Some(Travel::OnlyHere { .. } | Travel::Together { .. })
        );
        let socket = part::socket();
        cx.work(move || {
            let read = part::with_client(socket, |keys| {
                let mut read = Box::new(Read {
                    rows: keys.rows()?,
                    apps: None,
                    hints: match keys.hints() {
                        // The rest isn't there either.
                        Err(why @ (Refusal::Locked | Refusal::NotThere)) => return Err(why),
                        hints => hints,
                    },
                    details: None,
                    one_password: OnePassword::default(),
                    paper: None,
                });
                if has_words && let Ok(Reply::AtHost(at)) = keys.ask(&Request::AtHost) {
                    let mark = at.paper.map(|paper| paper.mark);
                    read.paper = mark.filter(|mark| !mark.is_empty());
                }
                let state = Request::OnePassword(Asks1Password::State);
                if has_1password && let Ok(Reply::OnePassword(state)) = keys.ask(&state) {
                    read.one_password = *state;
                }
                // They stay closed for a moment longer after a sign-in, and the rest shows meanwhile.
                if apps && let Ok(Reply::Rows(rows)) = keys.ask(&Request::Rows { apps: true }) {
                    read.apps = Some(rows);
                }
                // It may have gone meanwhile, and then it isn't in the list either.
                read.details = id.and_then(|id| keys.details(&id).ok());
                Ok(read)
            });
            Msg::Own(Own::Read(opening, read))
        });
    }

    fn has_come(&mut self, opening: u64, read: Result<Box<Read>, Refusal>, cx: &mut Cx<Msg>) {
        self.is_reading = false;
        if opening != self.opening || !self.is_open() {
            // Something of an earlier opening. It must not show any more.
            return self.read(cx);
        }
        match read {
            Ok(read) => {
                let Read {
                    rows,
                    apps,
                    hints,
                    details,
                    one_password,
                    paper,
                } = *read;
                self.one_password = one_password;
                self.unread = None;
                self.apps_closed = self.shows_apps && apps.is_none();
                let apps = apps.unwrap_or_default();
                self.remember_places(rows.iter().chain(&apps));
                (self.rows, self.apps) = (rows, apps);
                self.paper = paper;
                (self.hints, self.look_problem) = match hints {
                    Ok(hints) => (hints, None),
                    Err(why) => (Vec::new(), Some(why.to_string())),
                };
                self.lists_hints();
                if let Some(details) = details.filter(|new| Some(&new.row.id) == self.lead.as_ref())
                {
                    self.take_details(details);
                }
                self.has_read = true;
                if let Some(place) = self.wanted.take() {
                    self.go(place, cx);
                }
            }
            Err(Refusal::NotForYou) => self.refused = Some(Refusal::NotForYou),
            // Its state says so in a moment.
            Err(Refusal::Locked | Refusal::NotThere) => {}
            Err(why) if self.has_read => self.say("Your entries can't be read.", &why),
            Err(why) => self.unread = Some(why.to_string()),
        }
        if std::mem::take(&mut self.reads_again) {
            self.read(cx);
        }
    }

    /// A value that shows is that of the moment when somebody clicked. If the other computer has sent a new one, it goes.
    fn take_details(&mut self, new: Details) {
        if let Some(old) = &self.details
            && old.row.id == new.row.id
        {
            for field in &old.fields {
                let now = new.fields.iter().find(|other| other.name == field.name);
                if now.is_none_or(|now| now.since != field.since) {
                    self.values.hide(&view::current(&old.row, &field.name));
                }
            }
        }
        self.details = Some(new);
    }

    fn read_guard(&mut self, cx: &mut Cx<Msg>) {
        if !self.is_open() || !self.is_shown || self.is_reading_guard {
            self.reads_guard_again = true;
            return;
        }
        self.is_reading_guard = true;
        self.outside.read_guard(cx);
    }

    /// Does this to entries. `what` is what somebody hears if it doesn't work.
    fn act(&mut self, what: &'static str, request: Request, cx: &mut Cx<Msg>) {
        own(cx, request, move |answer| {
            Own::Did(what, expect_none(answer))
        });
    }

    /// Several questions, one after the other, where the later ones need an answer first.
    fn act_with(
        &mut self,
        what: &'static str,
        cx: &mut Cx<Msg>,
        work: impl FnOnce(&mut doma_keys::Client) -> Result<(), Refusal> + Send + 'static,
    ) {
        let socket = part::socket();
        cx.work(move || Msg::Own(Own::Did(what, part::with_client(socket, work))));
    }

    fn say(&mut self, what: &str, why: &Refusal) {
        // The whole window says that already.
        if *why != Refusal::Locked {
            self.trouble = Some(Trouble {
                what: what.into(),
                why: why.to_string(),
            });
        }
    }

    // --- Open and closed ------------------------------------------------------------------------------------------------------

    fn has_1password(&self) -> bool {
        let standing = self.status.as_ref().map(|status| status.one_password);
        standing.is_some_and(|standing| standing != Standing::Off)
    }

    fn hear(&mut self, status: Status, cx: &mut Cx<Msg>) {
        let was_open = self.is_open();
        let was_closed = self.status.is_some() && !was_open;
        let before = self.status.as_ref().map(|status| status.one_password);
        self.is_gone = false;
        self.status = Some(status);
        if was_open && self.is_open() && before != self.status.as_ref().map(|new| new.one_password)
        {
            // What is being read may be from before, and would take the place of the new state.
            self.reads_again |= self.is_reading;
            match self.has_1password() {
                true => own(cx, Request::OnePassword(Asks1Password::State), |answer| {
                    Own::OnePassword(match answer {
                        Ok(Reply::OnePassword(state)) => Ok(state),
                        Ok(_) => Err(Refusal::NotKnown),
                        Err(why) => Err(why),
                    })
                }),
                false => self.one_password = OnePassword::default(),
            }
        }
        match (was_open, self.is_open()) {
            (false, true) => {
                if self.only_unlocks && was_closed {
                    return cx.quit();
                }
                self.opening += 1;
                self.read(cx);
                self.read_guard(cx);
                self.outside.read_profile(cx);
                match (std::mem::take(&mut self.draft_is_old), self.quits) {
                    (true, true) => self.quit_without_draft(cx),
                    (true, false) => self.drop_draft(cx),
                    _ => own(cx, Request::Draft, |answer| {
                        Own::Draft(match answer {
                            Ok(Reply::Secret(draft)) => Ok(draft),
                            Ok(_) => Err(Refusal::NotKnown),
                            Err(why) => Err(why),
                        })
                    }),
                }
                if !self.has_looked {
                    self.has_looked = true;
                    own(cx, Request::Look, |_| Own::Did("", Ok(())));
                }
            }
            (true, false) => self.close_up(),
            _ => {}
        }
        if !self.is_open()
            && let Some(place) = self.wanted.take_if(|place| place.page == Page::Unlock)
        {
            self.go(place, cx);
        }
    }

    /// It is locked. From now on, this program knows nothing any more.
    fn close_up(&mut self) {
        self.opening += 1;
        self.values.forget();
        for rows in [&mut self.rows, &mut self.apps] {
            rows.clear();
        }
        self.look_lines.clear();
        self.hints.clear();
        self.paper = None;
        (self.look_problem, self.unread, self.guard_problem) = (None, None, None);
        self.before.clear();
        self.one_password = OnePassword::default();
        self.has_read = false;
        self.guarded = None;
        self.allowed.clear();
        self.details = None;
        (self.log_chosen, self.look_chosen, self.only) = (None, None, None);
        // The service has it by now, see [`News::Closing`].
        self.editor = None;
        self.draft = None;
        // The address of a website can be in there.
        self.trouble = None;
        self.find.clear();
        self.sure = None;
        self.parts.retain_mut(|part| part.locked() == Stays::Open);
    }

    /// Hands over what is half typed.
    fn keep_draft(&mut self, cx: &mut Cx<Msg>) {
        let draft = self.editor.as_ref().and_then(Editor::draft);
        own(cx, Request::KeepDraft { draft }, |answer| {
            Own::KeptDraft(expect_none(answer))
        });
    }

    /// What was half typed is saved or thrown away.
    fn drop_draft(&mut self, cx: &mut Cx<Msg>) {
        self.editor = None;
        self.typed += 1;
        self.keep_draft(cx);
    }

    /// Ends once the service has forgotten it. Otherwise what somebody threw away would lie there, and come back the next time.
    fn quit_without_draft(&mut self, cx: &mut Cx<Msg>) {
        self.editor = None;
        self.typed += 1;
        own(cx, Request::KeepDraft { draft: None }, |_| Own::Quit);
        cx.after(PATIENCE, Msg::Own(Own::Quit));
    }

    /// Something in the editor is different, so it has to be kept.
    fn has_typed(&mut self, cx: &mut Cx<Msg>) {
        self.typed += 1;
        cx.after(PAUSE, Msg::Own(Own::KeepDraft(self.typed)));
    }

    // --- Where the window is --------------------------------------------------------------------------------------------------

    fn go(&mut self, place: Place, cx: &mut Cx<Msg>) {
        let is_part = !matches!(
            place.page,
            Page::Items | Page::Allowed | Page::Log | Page::ToLookAt | Page::Deleted
        );
        if !(self.is_open() && self.has_read || place.page == Page::Unlock && self.status.is_some())
        {
            self.wanted = Some(place);
            return;
        }
        if is_part {
            // It has opened meanwhile.
            let state = self.status.as_ref().map(|status| status.state);
            let part = match (place.page, state) {
                (Page::Unlock, Some(State::Open)) => return,
                (Page::Unlock, Some(state)) => unlock::with(state),
                (page, _) => part::open(page),
            };
            self.open_part(part, cx);
            return;
        }
        let to = match place.page {
            Page::Allowed => Where::Allowed,
            Page::Log => Where::Log,
            Page::ToLookAt => Where::ToLookAt,
            Page::Deleted => Where::Deleted,
            _ => Where::All,
        };
        match place.entry {
            Some(id) => self.show_entry(id, None),
            None => self.turn_to(to),
        }
        cx.raise(MAIN);
    }

    fn turn_to(&mut self, place: Where) {
        self.only = None;
        self.find.clear();
        if self.place != place {
            self.place = place;
            self.marked.clear();
            self.before.clear();
            self.log_chosen = None;
        }
    }

    /// What was used in this window keeps its place in the list, until somebody goes elsewhere or sorts anew. See [`rows::arranged`].
    fn remember_places<'a>(&mut self, new: impl Iterator<Item = &'a Row>) {
        let old = self.rows.iter().chain(&self.apps);
        let old: HashMap<&Id, &Option<Used>> = old.map(|row| (&row.id, &row.used)).collect();
        for row in new {
            let is_mine = row.used.as_ref().is_some_and(|used| used.by == "You");
            if let Some(used) = old.get(&row.id)
                && is_mine
                && **used != row.used
                && !self.before.contains_key(&row.id)
            {
                self.before.insert(row.id.clone(), (*used).clone());
            }
        }
    }

    fn show_entry(&mut self, id: Id, tab: Option<usize>) {
        let row = self.rows.iter().find(|row| row.id == id);
        let is_deleted = row.is_some_and(|row| row.deleted.is_some());
        let fits = row.is_some_and(|row| self.place.has(row));
        if !fits || !self.place.has_entries() || self.is_finding() || self.only.is_some() {
            self.turn_to(if is_deleted {
                Where::Deleted
            } else {
                Where::All
            });
        }
        if let Some(tab) = tab {
            self.tab = tab;
        }
        self.wants = Some(id);
    }

    fn open_part(&mut self, part: Option<Box<dyn Part>>, cx: &mut Cx<Msg>) {
        let Some(part) = part else {
            self.trouble = Some(Trouble {
                what: "This window isn't there yet.".into(),
                why: "It comes with a newer Doma.".into(),
            });
            return;
        };
        match self.parts.iter().any(|open| open.key() == part.key()) {
            true => cx.raise(part.key()),
            false => {
                let mut part = part;
                part.opened(cx);
                self.parts.push(part);
            }
        }
    }

    /// Opens a window that a test has made.
    #[cfg(test)]
    pub(crate) fn has_part(&mut self, part: Box<dyn Part>, cx: &mut Cx<Msg>) {
        self.open_part(Some(part), cx);
    }

    /// Works out what every list shows, and keeps what is chosen in there.
    fn arrange(&mut self) {
        let columns = match self.place {
            Where::Deleted => &self.columns.deleted,
            _ => &self.columns.items,
        };
        let (place, find, only) = (&self.place, self.find.trim(), &self.only);
        let fits = |row: &Row| {
            let is_meant = only.as_ref().is_none_or(|(_, ids)| ids.contains(&row.id));
            place.has(row) && is_meant && rows::fits(row, find)
        };
        self.list = rows::arranged(self.source(), &self.before, fits, columns);
        let at_of = |id: &Id| {
            let mut list = self.list.iter();
            list.position(|at| self.source()[*at].id == *id)
        };
        if let Some(at) = self.wants.as_ref().and_then(at_of) {
            self.marked = self.wants.take().into_iter().collect();
            self.selection = Selection::one(at);
            self.reveals = Some(at);
        } else {
            let marked: Vec<usize> = self.marked.iter().filter_map(at_of).collect();
            let lead = self
                .lead
                .as_ref()
                .and_then(at_of)
                .filter(|at| marked.contains(at));
            let mut selection = Selection::none();
            for at in marked.iter().filter(|at| Some(**at) != lead).chain(&lead) {
                selection = selection.toggled(*at);
            }
            if selection.is_empty() && !self.list.is_empty() {
                // Whatever was at this place has gone, so it is the one that has moved up.
                let near = self.selection.lead.unwrap_or(0).min(self.list.len() - 1);
                selection = Selection::one(near);
            }
            self.selection = selection;
        }
        let ids = self.selection.rows().filter_map(|at| self.row_at(at));
        let ids: Vec<Id> = ids.map(|row| row.id.clone()).collect();
        self.marked = ids;
        self.lead = self
            .selection
            .lead
            .and_then(|at| self.row_at(at))
            .map(|row| row.id.clone());

        let find = self.find.trim();
        let log = self.log();
        let has = |line: &Entry| {
            let by = line.by.words();
            rows::has_words(
                &[&by, &line.program, &line.what, &line.used, &line.folder],
                find,
            )
        };
        let mut log_rows: Vec<usize> = (0..log.len()).filter(|at| has(&log[*at])).collect();
        let sort = self.columns.log.sort();
        let is_old_first = sort.is_some_and(|(_, backwards)| !backwards);
        if is_old_first {
            log_rows.reverse();
        }
        let chosen = log_rows
            .iter()
            .position(|at| Some(&log[*at]) == self.log_chosen.as_ref());
        let newest = match is_old_first {
            true => log_rows.len().checked_sub(1),
            false => (!log_rows.is_empty()).then_some(0),
        };
        self.log_at = chosen.or(newest);
        self.log_rows = log_rows;

        if self.grant_at().is_none() {
            self.grant_chosen = self.allowed.first().map(|grant| grant.id);
        }

        let lines = &self.look_lines;
        let texts = |line: &Line| [line.entries(&self.rows), line.advice()];
        let has = |line: &Line| {
            let texts = texts(line);
            rows::has_words(&[&texts[0], &texts[1]], find)
        };
        let look_rows: Vec<usize> = (0..lines.len()).filter(|at| has(&lines[*at])).collect();
        let is_chosen = |at: &usize| {
            self.look_chosen
                .as_ref()
                .is_some_and(|line| line.is_like(&lines[*at]))
        };
        let near = self
            .look_at
            .unwrap_or(0)
            .min(look_rows.len().saturating_sub(1));
        let chosen = look_rows.iter().position(is_chosen);
        self.look_at = chosen.or((!look_rows.is_empty()).then_some(near));
        self.look_rows = look_rows;
        self.look_chosen = self.look_line().cloned();
        if let Some(editor) = &mut self.editor {
            editor.goes_to = one_password::words::where_new_goes(&self.one_password);
        }
    }

    /// After every change: the lists, and what the lower half needs.
    fn settle(&mut self, cx: &mut Cx<Msg>) {
        self.arrange();
        if !self.is_open() || !self.has_read {
            return;
        }
        if let Some(at) = self.reveals.take() {
            cx.reveal(MAIN, view::ITEMS, at);
        }
        let shown = self.details.as_ref().map(|details| &details.row.id);
        match &self.lead {
            Some(id)
                if self.place.has_entries()
                    && shown != Some(id)
                    && self.asked.as_ref() != Some(id) =>
            {
                let id = id.clone();
                self.asked = Some(id.clone());
                self.values.hide_all();
                self.code_problem = None;
                (self.used_at, self.earlier_at) = (None, None);
                let ask = Request::Details { id: id.clone() };
                // Asked for once: the list stays at this one meanwhile.
                if self
                    .details
                    .as_ref()
                    .is_some_and(|old| !self.rows.iter().any(|row| row.id == old.row.id))
                {
                    self.details = None;
                }
                own(cx, ask, move |answer| {
                    Own::Details(
                        id,
                        match answer {
                            Ok(Reply::Details(details)) => Ok(details),
                            Ok(_) => Err(Refusal::NotKnown),
                            Err(why) => Err(why),
                        },
                    )
                });
            }
            None if self.place.has_entries() => self.details = None,
            Some(id) if shown == Some(id) => self.asked = None,
            _ => {}
        }
        self.follow_code(cx);
    }

    /// The entry whose one-time code somebody sees right now.
    fn code_wanted(&self) -> Option<&Row> {
        let row = &self.details.as_ref()?.row;
        let is_seen = self.may_show()
            && self.is_shown
            && self.place.has_entries()
            && self.tab == page::GENERAL
            && self.selection.len() == 1;
        (is_seen && row.has_code && row.deleted.is_none()).then_some(row)
    }

    fn follow_code(&mut self, cx: &mut Cx<Msg>) {
        let now = cx.now().timestamp();
        let Some(id) = self.code_wanted().map(|row| row.id.clone()) else {
            self.values.code = None;
            return;
        };
        let code = self.values.code.as_ref();
        if code.is_some_and(|code| code.id == id && code.left(now) > 0)
            || self.code_problem.is_some()
        {
            return;
        }
        // Until the answer is there, this one counts as asked.
        self.code_problem = Some(String::new());
        self.ask_digits(id, false, cx);
    }

    fn ask_digits(&mut self, id: Id, copied: bool, cx: &mut Cx<Msg>) {
        let ask = Request::Digits {
            id: id.clone(),
            copied,
        };
        own(cx, ask, move |answer| Own::Digits {
            id,
            copied,
            digits: match answer {
                Ok(Reply::Digits(digits)) => Ok(digits),
                Ok(_) => Err(Refusal::NotKnown),
                Err(why) => Err(why),
            },
        });
    }

    // --- What somebody does -----------------------------------------------------------------------------------------------------

    fn ask_value(&mut self, which: Which, why: Reason, cx: &mut Cx<Msg>) {
        let ask = Request::Show {
            id: which.id.clone(),
            field: which.field.clone(),
            since: which.since,
            why,
        };
        let details = self.details.as_ref().map(|details| &details.row);
        let title = details
            .into_iter()
            .chain(self.source())
            .find(|row| row.id == which.id);
        let title = title.map(|row| clean(&row.title, 60)).unwrap_or_default();
        let what = format!("{} of {title}", clean(label(&which.field), 40));
        own(cx, ask, move |answer| Own::Value {
            which,
            why,
            what,
            value: match answer {
                Ok(Reply::Secret(value)) => Ok(value),
                Ok(_) => Err(Refusal::NotKnown),
                Err(why) => Err(why),
            },
        });
    }

    /// **Show**, and **Hide** if it does.
    fn turn(&mut self, which: Which, cx: &mut Cx<Msg>) {
        match self.values.shown(&which).is_some() {
            true => self.values.hide(&which),
            false => self.ask_value(which, Reason::Show, cx),
        }
    }

    /// `what` is what it is, for people. The clipboard has it for as long as [`Values`](crate::values::Values) do.
    fn copy_secret(&mut self, what: String, secret: Secret, cx: &mut Cx<Msg>) {
        let (text, number) = self.values.copy(what, secret);
        cx.copy_private(&text);
        cx.after(MINUTE, Msg::Own(Own::Over(number)));
    }

    /// Something secret is on the clipboard for a minute. Everything else is there as after every other **Copy**.
    fn copy_field(&mut self, row: &Row, name: &str, cx: &mut Cx<Msg>) {
        if name == field::CODE {
            return self.ask_digits(row.id.clone(), true, cx);
        }
        if is_secret(&row.kind, name) {
            return self.ask_value(view::current(row, name), Reason::Copy, cx);
        }
        let text = match name {
            field::USER => Some(row.user.clone()),
            field::PUBLIC_KEY => Some(row.public_key.clone()),
            _ => self
                .details
                .as_ref()
                .filter(|details| details.row.id == row.id)
                .and_then(|details| details.fields.iter().find(|field| field.name == name))
                .and_then(|field| field.value.clone()),
        };
        if let Some(text) = text {
            // What was copied before is over.
            self.values.forget_copied();
            cx.copy(text);
        }
    }

    fn change(&mut self, id: Id, name: &str, value: Option<&str>, cx: &mut Cx<Msg>) {
        let fields = vec![(name.to_owned(), value.map(Secret::new))];
        self.act("This wasn't changed.", Request::Change { id, fields }, cx);
    }

    fn begin(&mut self, editor: Editor, cx: &mut Cx<Msg>) {
        match &self.editor {
            Some(_) => cx.raise(editor::WINDOW),
            None => self.editor = Some(editor),
        }
    }

    fn edit(&mut self, cx: &mut Cx<Msg>) {
        let can = self.chosen().is_some_and(|row| self.can_edit(row));
        let details = self.details.as_ref().filter(|_| can);
        // The lower half is one step behind the list for a moment.
        let details = details.filter(|details| Some(&details.row.id) == self.lead.as_ref());
        if let Some(details) = details.cloned() {
            let editor = Editor::of(&details, cx);
            self.begin(editor, cx);
        }
    }

    fn save(&mut self, cx: &mut Cx<Msg>) {
        let Some(save) = self.editor.as_mut().and_then(Editor::save) else {
            self.quits = false;
            if let Some(field) = self.editor.as_ref().and_then(Editor::wrong_field) {
                cx.focus(editor::WINDOW, field);
            }
            return;
        };
        let socket = part::socket();
        cx.work(move || {
            let kept = |reply: Reply| match reply {
                Reply::Kept(kept) => Ok(Some((kept.id, kept.is_new))),
                _ => Err(Refusal::NotKnown),
            };
            // The key is made, and what belongs to it comes in a second step.
            let mut half = None;
            let saved = part::with_client(socket, |keys| match save {
                Save::Nothing => Ok(None),
                Save::New(entry, replaces) => kept(keys.ask(&Request::Keep { entry, replaces })?),
                Save::Make(title, fields) => {
                    let made = kept(keys.ask(&Request::MakeSshKey { title })?)?;
                    if let Some((id, _)) = made.clone().filter(|_| !fields.is_empty()) {
                        half = Some(id.clone());
                        keys.ask(&Request::Change { id, fields })?;
                    }
                    Ok(made)
                }
                Save::Change(id, fields) => {
                    keys.ask(&Request::Change {
                        id: id.clone(),
                        fields,
                    })?;
                    Ok(Some((id, false)))
                }
            });
            Msg::Own(match (saved, half) {
                (Err(why), Some(id)) => Own::HalfMade(id, why),
                (saved, _) => Own::Saved(saved),
            })
        });
    }

    fn saved(&mut self, saved: Result<Option<(Id, bool)>, Refusal>, cx: &mut Cx<Msg>) {
        let was_new = self.editor.as_ref().is_some_and(|it| it.id().is_none());
        match saved {
            // Its draft was sealed a moment before the lock, and nobody can take it out now. It would come back, and be saved twice.
            Ok(_) if !self.is_open() => self.draft_is_old = true,
            Ok(saved) => {
                if self.quits {
                    return self.quit_without_draft(cx);
                }
                self.drop_draft(cx);
                if let Some((id, is_new)) = saved {
                    // It isn't in the list yet, and may not fit what is typed under **Find**. A new one can also have joined another one
                    // from the same place.
                    if was_new {
                        self.turn_to(Where::All);
                    }
                    // What is at 1Password isn't lost with this computer.
                    let mut only_here = self
                        .rows
                        .iter()
                        .filter(|row| row.deleted.is_none() && row.vault.is_empty());
                    // From the second one on, the yellow line says it.
                    if is_new && only_here.all(|row| row.id == id) {
                        self.lead_to_the_words(cx);
                    }
                    self.wants = Some(id);
                }
            }
            Err(Refusal::OtherValue(_)) => {
                if let Some(editor) = &mut self.editor {
                    editor.saving = false;
                    self.sure = Some(Sure::Replace(editor.name()));
                }
            }
            Err(why) => {
                self.quits = false;
                if let Some(editor) = &mut self.editor {
                    editor.refused(&why);
                }
            }
        }
    }

    /// Until the 24 words are typed, one forgotten password would lose what somebody has just put in.
    fn lead_to_the_words(&mut self, cx: &mut Cx<Msg>) {
        let travel = self.status.as_ref().map(|status| &status.travel);
        if travel == Some(&Travel::NoWords)
            && let Some(words) = crate::words::open()
        {
            self.open_part(Some(words), cx);
        }
    }

    fn cancel_editor(&mut self, cx: &mut Cx<Msg>) {
        match &self.editor {
            Some(editor) if editor.is_changed() => {
                self.sure = Some(Sure::Unsaved {
                    title: editor.name(),
                    quits: false,
                });
            }
            Some(_) => self.drop_draft(cx),
            None => {}
        }
    }

    fn close(&mut self, cx: &mut Cx<Msg>) {
        match &self.editor {
            Some(editor) if editor.is_changed() => {
                self.sure = Some(Sure::Unsaved {
                    title: editor.name(),
                    quits: true,
                });
            }
            Some(_) => self.quit_without_draft(cx),
            None => cx.quit(),
        }
    }

    fn delete(&mut self, cx: &mut Cx<Msg>) {
        let rows = self.marked_rows();
        let rows = rows
            .iter()
            .filter(|row| row.kind != Kind::App && row.deleted.is_none());
        let ids: Vec<Id> = rows.map(|row| row.id.clone()).collect();
        if !ids.is_empty() {
            self.act("This wasn't deleted.", Request::Delete { ids }, cx);
        }
    }

    fn erase(&mut self, all: bool) {
        let rows: Vec<&Row> = match all {
            true => self
                .rows
                .iter()
                .filter(|row| row.deleted.is_some())
                .collect(),
            false => self.marked_rows(),
        };
        let what = match &rows[..] {
            [] => return,
            [one] => format!("“{}”", clean(&one.title, 60)),
            rows => format!("these {} items", rows.len()),
        };
        let ids = rows.iter().map(|row| row.id.clone()).collect();
        self.sure = Some(Sure::Erase(ids, what));
    }

    fn answered(&mut self, yes: bool, cx: &mut Cx<Msg>) {
        match self.sure.take() {
            Some(Sure::Erase(ids, _)) if yes => {
                self.act("This wasn't deleted.", Request::Erase { ids }, cx);
            }
            Some(Sure::Forget(id, _)) if yes => {
                self.act(
                    "The earlier values are still there.",
                    Request::ForgetEarlier { id },
                    cx,
                );
            }
            Some(Sure::Unsaved { quits, .. }) => {
                self.quits = quits && yes;
                match (yes, quits) {
                    (true, _) => self.save(cx),
                    (false, true) => self.quit_without_draft(cx),
                    (false, false) => self.drop_draft(cx),
                }
            }
            Some(Sure::Replace(_)) if yes => {
                if let Some(editor) = &mut self.editor {
                    editor.replaces = true;
                }
                self.save(cx);
            }
            Some(Sure::Ignore(hints, _)) if yes => self.ignore(hints, cx),
            _ => self.quits = false,
        }
    }

    fn ignore(&mut self, hints: Vec<Hint>, cx: &mut Cx<Msg>) {
        self.act("This is still there.", Request::Ignore { hints }, cx);
    }

    fn look(&mut self, does: Does, cx: &mut Cx<Msg>) {
        let Some(line) = self.look_line().cloned() else {
            return;
        };
        let id = line.id().cloned();
        match (does, id) {
            (Does::ShowEntry, Some(id)) => self.show_entry(id, Some(page::GENERAL)),
            (Does::ShowEntry, None) => {
                let (what, ids) = (line.what(&self.rows, cx.now()), line.ids());
                self.turn_to(Where::All);
                self.only = Some((format!("{what}."), ids));
            }
            (Does::EarlierValues, Some(id)) => self.show_entry(id, Some(page::EARLIER)),
            (Does::Edit, Some(id)) => {
                let socket = part::socket();
                // Its window opens at once, wherever the list is.
                cx.work(move || {
                    let details = part::with_client(socket, |keys| keys.details(&id));
                    Msg::Own(Own::ToEdit(details.map(Box::new)))
                });
            }
            (Does::Words, _) => self.open_part(crate::words::open(), cx),
            (Does::Computers, _) => self.open_part(part::open(Page::Computers), cx),
            (Does::OldPassword, _) => self.open_part(unlock::old(), cx),
            (Does::OnePassword, _) => self.open_part(part::open(Page::OnePassword), cx),
            (Does::Git, _) => self.outside.start(OtherApp::Git, cx),
            (Does::TookIt, Some(id)) => {
                self.act_with("The new password wasn't taken over.", cx, move |keys| {
                    let new = keys.show(&id, field::NEW_PASSWORD, Reason::Edit)?;
                    let fields = vec![
                        (field::PASSWORD.to_owned(), Some(new)),
                        (field::NEW_PASSWORD.to_owned(), None),
                    ];
                    keys.ask(&Request::Change { id, fields }).map(drop)
                });
            }
            (Does::DidNot, Some(id)) => {
                self.act_with("The new password is still there.", cx, move |keys| {
                    let details = keys.details(&id)?;
                    let has = |name: &str| {
                        let mut fields = details.fields.iter();
                        fields.any(|field| field.name == name && !field.is_gone)
                    };
                    // Doma had made the whole login for it.
                    let request = match has(field::PASSWORD) || !details.row.passkeys.is_empty() {
                        true => Request::Change {
                            id,
                            fields: vec![(field::NEW_PASSWORD.to_owned(), None)],
                        },
                        false => Request::Delete { ids: vec![id] },
                    };
                    keys.ask(&request).map(drop)
                });
            }
            (Does::WasLost, _) => {
                if let Some(About::TookAPlace(name)) = line.hints.first().map(|hint| &hint.about) {
                    let name = name.clone();
                    self.act("Nothing has changed.", Request::WasLost { name }, cx);
                }
            }
            // It can be hundreds of passwords that somebody wants to change.
            (Does::Ignore, _) if line.hints.len() > 1 => {
                let what = line.what(&self.rows, cx.now());
                self.sure = Some(Sure::Ignore(line.hints, what));
            }
            (Does::Ignore, _) => self.ignore(line.hints, cx),
            _ => {}
        }
    }

    fn take_back(&mut self, grants: Vec<u64>, cx: &mut Cx<Msg>) {
        if !grants.is_empty() {
            self.outside.take_back(grants, cx);
        }
    }

    /// The page **Earlier values**.
    fn earlier(&mut self, id: &str, cx: &mut Cx<Msg>) {
        let Some(details) = &self.details else { return };
        let row = &details.row;
        let mut old = page::old_values(details);
        let at = self.earlier_at.filter(|at| *at < old.len()).unwrap_or(0);
        if id == "keys.earlier.forget" {
            self.sure = Some(Sure::Forget(row.id.clone(), clean(&row.title, 60)));
            return;
        }
        if old.is_empty() {
            return;
        }
        let which = old.swap_remove(at).which;
        match id {
            "keys.earlier.show" => self.turn(which, cx),
            "keys.earlier.copy" => self.ask_value(which, Reason::Copy, cx),
            "keys.earlier.use" => {
                self.act_with("The earlier value wasn't taken over.", cx, move |keys| {
                    let ask = Request::Show {
                        id: which.id.clone(),
                        field: which.field.clone(),
                        since: which.since,
                        why: Reason::Edit,
                    };
                    let Reply::Secret(value) = keys.ask(&ask)? else {
                        return Err(Refusal::NotKnown);
                    };
                    let fields = vec![(which.field, Some(value))];
                    keys.ask(&Request::Change {
                        id: which.id,
                        fields,
                    })
                    .map(drop)
                });
            }
            _ => {}
        }
    }

    fn main_event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let id = event.id.as_str();
        self.only_unlocks &= id.is_empty();
        match (id, event.what) {
            ("", What::Close) | ("keys.close", What::Activate) => self.close(cx),
            ("", What::Shown(shown)) => {
                self.is_shown = shown;
                if shown && self.reads_guard_again {
                    self.read_guard(cx);
                }
            }
            ("", What::Active(true)) if self.is_gone => self.try_again(cx),
            // Control Panel can have made another recovery key meanwhile.
            ("", What::Active(true)) if self.is_open() => self.outside.read_profile(cx),
            (view::FIND, What::Change(Value::Text(text))) => self.find = text,
            (view::FIND, What::Cancel) => {
                self.find.clear();
                cx.focus(MAIN, self.list_id());
            }
            (view::FIND, What::Submit) => cx.focus(MAIN, self.list_id()),
            (view::PLACES, What::Select(selection)) => {
                let (places, _) = view::all_places(self);
                let place = selection.lead.and_then(|at| places.get(at).cloned());
                if let Some(place) = place {
                    self.turn_to(place);
                }
            }
            (view::PLACES, What::Expand { open, .. }) => {
                self.unfolds = open;
                if !open && matches!(self.place, Where::Kind(_) | Where::Others) {
                    self.turn_to(Where::All);
                }
            }
            (view::ITEMS, What::Select(selection)) => {
                let ids = selection.rows().filter_map(|at| self.row_at(at));
                self.marked = ids.map(|row| row.id.clone()).collect();
                let lead = selection.lead.and_then(|at| self.row_at(at));
                self.lead = lead.map(|row| row.id.clone());
                self.selection = selection;
            }
            (view::ITEMS, What::Columns(columns)) => match self.place {
                Where::Deleted => self.columns.deleted = columns,
                _ => {
                    self.columns.items = columns;
                    self.before.clear();
                }
            },
            (view::ITEMS, What::Typed(typed)) => {
                let name = |at: usize| self.row_at(at).map_or("", |row| row.title.as_str());
                let picked = typed.pick(&self.selection, self.list.len(), name);
                if let Some(id) = picked
                    .and_then(|to| self.row_at(to.lead?))
                    .map(|row| row.id.clone())
                {
                    self.wants = Some(id);
                    if let Some(at) = self.selection.lead {
                        cx.reveal(MAIN, view::ITEMS, at);
                    }
                }
            }
            (view::ITEMS, What::Open(_)) => self.edit(cx),
            (log::LOG, What::Select(selection)) => {
                let line = selection
                    .lead
                    .and_then(|at| self.log().get(*self.log_rows.get(at)?));
                self.log_chosen = line.cloned();
            }
            (log::LOG, What::Columns(columns)) => self.columns.log = columns,
            (log::LOG, What::Open(_)) | (log::ENTRY, What::Activate) => {
                let row = self
                    .log_line()
                    .and_then(|line| log::row_of(&line.item, &self.rows));
                if let Some(id) = row.map(|row| row.id.clone()) {
                    self.show_entry(id, None);
                }
            }
            (log::ALLOWED, What::Select(selection)) => {
                let grant = selection.lead.and_then(|at| self.allowed.get(at));
                self.grant_chosen = grant.map(|grant| grant.id);
            }
            (log::ALLOWED, What::Columns(columns)) => self.columns.allowed = columns,
            (view::LOOK_AT, What::Select(selection)) => {
                self.look_at = selection.lead;
                self.look_chosen = self.look_line().cloned();
            }
            (view::LOOK_AT, What::Columns(columns)) => self.columns.look_at = columns,
            (view::LOOK_AT, What::Open(_)) => {
                let first = self
                    .look_line()
                    .and_then(|line| line.does().into_iter().next());
                if let Some(does) = first.filter(|does| *does != Does::Ignore) {
                    self.look(does, cx);
                }
            }
            (view::USED, What::Select(selection)) => self.used_at = selection.lead,
            (view::USED, What::Open(at)) => {
                let row = self.details.as_ref().map(|details| &details.row);
                let line = row.and_then(|row| log::lines_about(self, row).get(at).copied());
                if let Some(line) = line.and_then(|at| self.log().get(at)).cloned() {
                    self.turn_to(Where::Log);
                    self.log_chosen = Some(line);
                }
            }
            (view::EARLIER, What::Select(selection)) => self.earlier_at = selection.lead,
            (view::TABS, What::Change(Value::Choice(tab))) => self.tab = tab.min(page::EARLIER),
            (view::SPLIT, What::Change(Value::Number(side))) => self.side = side as f32,
            (view::BELOW, What::Change(Value::Number(above))) => {
                let below = view::MOST_BELOW - above as f32;
                match self.place.has_entries() {
                    true => self.below = below,
                    false => self.below_log = below,
                }
            }
            ("keys.signs", What::Change(Value::Bool(on))) => {
                if let Some(id) = self.lead.clone() {
                    self.change(id, field::SIGNS, on.then_some("yes"), cx);
                }
            }
            ("keys.asks.while" | "keys.asks.always", What::Change(Value::Bool(true))) => {
                let always = id == "keys.asks.always";
                if let Some(id) = self.lead.clone() {
                    self.change(id, field::ASKS, always.then_some("always"), cx);
                }
            }
            (id, What::Activate) => self.activate(id, cx),
            _ => {}
        }
    }

    fn list_id(&self) -> &'static str {
        match self.place {
            Where::Log => log::LOG,
            Where::Allowed => log::ALLOWED,
            Where::ToLookAt => view::LOOK_AT,
            _ => view::ITEMS,
        }
    }

    fn activate(&mut self, id: &str, cx: &mut Cx<Msg>) {
        if self.activate_more(id, cx) {
            return;
        }
        let row = self.chosen().cloned();
        match (id, row) {
            ("keys.copy", Some(row)) => {
                if let Some(name) = row.kind.main_field() {
                    self.copy_field(&row, name, cx);
                }
            }
            ("keys.copy-user", Some(row)) => self.copy_field(&row, field::USER, cx),
            ("keys.copy-code", Some(row)) => self.copy_field(&row, field::CODE, cx),
            ("keys.site", Some(row)) => {
                if let Some(address) = self.site_of(&row) {
                    self.outside.site(address, cx);
                }
            }
            ("keys.edit", _) => self.edit(cx),
            ("keys.delete", _) => self.delete(cx),
            ("keys.bring-back", _) => {
                let ids: Vec<Id> = self
                    .marked_rows()
                    .iter()
                    .map(|row| row.id.clone())
                    .collect();
                self.act("This wasn't brought back.", Request::BringBack { ids }, cx);
            }
            ("keys.erase", _) => self.erase(false),
            ("keys.erase-all", _) => self.erase(true),
            ("keys.asks-always", Some(row)) => {
                let on = !row.asks_always;
                self.change(row.id, field::ASKS, on.then_some("always"), cx);
            }
            ("keys.lock", _) => self.act("It isn't locked.", Request::Lock, cx),
            ("keys.unlock", _) => self.go(Place::page(Page::Unlock), cx),
            ("keys.select-all", _) => {
                self.marked = self
                    .list
                    .iter()
                    .map(|at| self.source()[*at].id.clone())
                    .collect();
            }
            ("keys.find-now", _) => cx.focus(MAIN, view::FIND),
            ("keys.apps", _) => {
                self.shows_apps = !self.shows_apps;
                match self.shows_apps {
                    true => {
                        self.turn_to(Where::Apps);
                        self.read(cx);
                    }
                    false if self.place == Where::Apps => self.turn_to(Where::All),
                    false => {}
                }
            }
            ("keys.refresh", _) => self.try_again(cx),
            ("keys.show-all", _) => self.only = None,
            ("keys.import", _) => self.open_part(part::open(Page::Import), cx),
            ("keys.export", _) => self.open_part(part::open(Page::Export), cx),
            ("keys.generator", _) => self.open_part(part::open(Page::Generator), cx),
            ("keys.computers", _) => self.open_part(part::open(Page::Computers), cx),
            ("keys.words", _) => self.open_part(crate::words::open(), cx),
            ("keys.one-password", _) => self.open_part(part::open(Page::OnePassword), cx),
            ("keys.status.one-password", _) => {
                // What the panel says is what somebody wants to see.
                let state = &self.one_password;
                let part = match state.now == Now::Same && state.differ() > 0 {
                    true => one_password::open_at_differences(),
                    false => part::open(Page::OnePassword),
                };
                self.open_part(part, cx);
            }
            ("keys.leaks", _) => self.open_part(crate::leaks::open(), cx),
            ("keys.put-back", _) => self.open_part(crate::back::open(), cx),
            ("keys.move-in", _) => self.open_part(crate::move_in::open(), cx),
            ("keys.options", _) => self.open_part(crate::options::open(), cx),
            ("keys.about", _) => self.outside.app("about", cx),
            ("keys.status.allowed", _) => self.turn_to(Where::Allowed),
            (log::TAKE_BACK, _) => self.take_back(self.grant_chosen.into_iter().collect(), cx),
            (log::TAKE_ALL_BACK, _) => {
                self.take_back(self.allowed.iter().map(|grant| grant.id).collect(), cx);
            }
            _ => {}
        }
    }

    /// Those with something behind their name.
    fn activate_more(&mut self, id: &str, cx: &mut Cx<Msg>) -> bool {
        let after = |start: &str| id.strip_prefix(start);
        if let Some(kind) = after("keys.new.") {
            self.begin(Editor::new(Kind::parse(kind)), cx);
        } else if let Some(key) = after(view::GO) {
            self.turn_to(place_of(key, true));
        } else if let Some(tab) = after(view::TAB).and_then(|tab| tab.parse::<usize>().ok()) {
            self.tab = tab.min(page::EARLIER);
        } else if let Some(grant) = after(log::TAKE_ONE_BACK).and_then(|id| id.parse().ok()) {
            self.take_back(vec![grant], cx);
        } else if let Some(does) = after("keys.look.") {
            let does = Does::ALL.into_iter().find(|one| one.key() == does);
            if let Some(does) = does {
                self.look(does, cx);
            }
        } else if id.starts_with("keys.earlier.") {
            self.earlier(id, cx);
        } else {
            // The lower half says which entry it is about: the list can be one step ahead.
            let Some(details) = self.details.clone() else {
                return false;
            };
            let row = &details.row;
            let named = |start: &str| page::name_of(&details, after(start)?);
            if let Some(name) = named(page::SHOW) {
                self.turn(view::current(row, &name), cx);
            } else if let Some(name) = named(page::COPY) {
                self.copy_field(row, &name, cx);
            } else if let Some(at) = after(page::SITE).and_then(|at| at.parse::<usize>().ok()) {
                let address = row.websites.get(at).and_then(|site| self.address(site));
                if let Some(address) = address {
                    self.outside.site(address, cx);
                }
            } else {
                return false;
            }
        }
        true
    }

    fn try_again(&mut self, cx: &mut Cx<Msg>) {
        self.refused = None;
        if self.is_gone && !self.is_following {
            (self.is_gone, self.is_following) = (false, true);
            follow(cx);
        }
        self.read(cx);
        self.read_guard(cx);
    }

    fn with_part(
        &mut self,
        key: &str,
        cx: &mut Cx<Msg>,
        work: impl FnOnce(&mut dyn Part, &mut Cx<Msg>) -> Stays,
    ) {
        let Some(at) = self.parts.iter().position(|part| part.key() == key) else {
            return;
        };
        if work(&mut *self.parts[at], cx) == Stays::Closes {
            self.parts.remove(at);
            if key == crate::words::KEY {
                // They can be those of the profile, too, by now.
                self.outside.read_profile(cx);
            }
        }
    }

    fn mine(&mut self, own_: Own, cx: &mut Cx<Msg>) {
        match own_ {
            Own::Gone => {
                (self.is_gone, self.is_following) = (true, false);
                self.close_up();
                self.status = None;
            }
            Own::Back => {
                self.code_problem = None;
                self.read(cx);
            }
            Own::Quit => cx.quit(),
            Own::Read(opening, read) => self.has_come(opening, read, cx),
            Own::Details(id, details) => match details {
                Ok(details) if self.is_open() && self.lead.as_ref() == Some(&id) => {
                    self.take_details(*details);
                }
                // It has gone, and the list hears that in a moment.
                _ => {}
            },
            // Until the next one, it stays as it was.
            Own::OnePassword(state) => {
                if let Ok(state) = state
                    && self.is_open()
                    && self.has_1password()
                {
                    self.one_password = *state;
                }
            }
            Own::Profile(own) => match own {
                Ok(own) if self.profile.as_ref() != Some(&own) => {
                    self.profile = Some(own);
                    if self.has_read && self.is_open() {
                        self.lists_hints();
                    }
                }
                Ok(_) => {}
                // Then nothing is said about it.
                Err(why) => tracing::debug!("the profile: {why}"),
            },
            Own::ToEdit(details) => match details {
                Ok(details) if self.is_open() => {
                    let editor = Editor::of(&details, cx);
                    self.begin(editor, cx);
                }
                Ok(_) => {}
                Err(why) => self.say("This can't be changed.", &why),
            },
            Own::Value {
                which,
                why,
                what,
                value,
            } => match value {
                // It was locked meanwhile.
                Ok(_) if !self.may_show() => {}
                Ok(value) if why == Reason::Copy => {
                    self.copy_secret(what, value, cx);
                }
                Ok(value) => {
                    let number = self.values.show(which, value);
                    cx.after(MINUTE, Msg::Own(Own::Over(number)));
                }
                Err(why) => self.say("This value can't be shown.", &why),
            },
            Own::Digits { id, copied, digits } => match digits {
                // The next one is asked for once somebody can see it.
                Ok(_) if !self.may_show() => self.code_problem = None,
                Ok(digits) if copied => {
                    let title = self.rows.iter().find(|row| row.id == id);
                    let title = title.map(|row| clean(&row.title, 60)).unwrap_or_default();
                    let what = format!("One-time code of {title}");
                    self.copy_secret(what, digits.digits, cx);
                }
                Ok(digits) => {
                    self.code_problem = None;
                    self.values.told(id, digits, cx.now().timestamp());
                    self.ticks += 1;
                    cx.after(SECOND, Msg::Own(Own::Tick(self.ticks)));
                }
                Err(why) if copied => self.say("There is no code.", &why),
                Err(why) => self.code_problem = Some(why.to_string()),
            },
            Own::Over(number) => self.values.is_over(number),
            // Only while somebody sees the clock.
            Own::Tick(ticks) => {
                if ticks == self.ticks && self.code_wanted().is_some() {
                    cx.after(SECOND, Msg::Own(Own::Tick(ticks)));
                }
            }
            Own::Late => self.is_late = true,
            Own::GuardChanged => match self.is_reading_guard {
                true => self.reads_guard_again = true,
                false => self.read_guard(cx),
            },
            Own::ReadGuard => {
                self.is_reading_guard = false;
                if std::mem::take(&mut self.reads_guard_again) {
                    self.read_guard(cx);
                }
                self.end_permissions(cx);
            }
            Own::Guard(guarded) => {
                match guarded {
                    Ok(guarded) if self.is_open() => {
                        self.guard_problem = None;
                        self.guarded = Some(guarded);
                        self.end_permissions(cx);
                    }
                    Ok(_) => {}
                    // The entries are more important, and they are there.
                    Err(why) => {
                        tracing::warn!("The log can't be read: {why}");
                        self.guard_problem = self.is_open().then_some(why);
                    }
                }
                // An agent that works makes many lines. They come once a second at most.
                cx.after(SECOND, Msg::Own(Own::ReadGuard));
            }
            Own::TakenBack(done) => {
                if let Err(why) = done {
                    self.trouble = Some(Trouble {
                        what: "This wasn't taken back.".into(),
                        why,
                    });
                }
                self.reads_guard_again = false;
                self.read_guard(cx);
            }
            Own::Opened(what, done) => {
                if let Err(why) = done {
                    self.trouble = Some(Trouble {
                        what: what.into(),
                        why,
                    });
                }
            }
            Own::Did(what, done) => match done {
                Err(why) if !what.is_empty() => self.say(what, &why),
                _ => {}
            },
            Own::Editor { id, number, value } => {
                if let Some(editor) = self.editor.as_mut().filter(|_| self.status.is_some()) {
                    editor.came(&id, number, value);
                    if self.is_covered {
                        editor.hide();
                    }
                }
            }
            Own::Saved(saved) => self.saved(saved, cx),
            Own::HalfMade(id, why) => {
                self.quits = false;
                if let Some(editor) = &mut self.editor {
                    editor.is_made(id, &why);
                }
            }
            Own::KeepDraft(typed) => {
                if typed == self.typed && self.editor.is_some() {
                    self.keep_draft(cx);
                }
            }
            Own::KeptDraft(kept) => {
                if let Some(editor) = &mut self.editor {
                    editor.is_kept(kept);
                }
            }
            Own::Draft(draft) => {
                let draft = draft
                    .ok()
                    .filter(|draft| !draft.is_empty() && self.is_open());
                let Some(draft) = draft else { return };
                self.draft = Some(draft);
            }
        }
        // What was typed before the lock needs the entries, to know whether its own is still there.
        if self.has_read
            && self.is_open()
            && self.editor.is_none()
            && let Some(draft) = self.draft.take()
        {
            self.editor = Editor::from_draft(&draft, &self.rows);
        }
    }

    /// Leaves out the permissions that are over, and looks again when the next one is.
    fn end_permissions(&mut self, cx: &mut Cx<Msg>) {
        let now = cx.now().timestamp();
        let all = self.guarded.iter().flat_map(|guarded| &guarded.allowed);
        self.allowed = all
            .filter(|grant| grant.always || grant.until > now)
            .cloned()
            .collect();
        self.allowed
            .sort_by_key(|grant| (grant.always, grant.until, grant.id));
        let mut ends = self.allowed.iter().filter(|grant| !grant.always);
        let next = ends.next().map(|grant| grant.until);
        let Some(next) = next.filter(|next| Some(*next) != self.ends) else {
            return;
        };
        self.ends = Some(next);
        let wait = Duration::try_from(next.duration_since(now)).unwrap_or_default();
        cx.after(wait + SECOND, Msg::Own(Own::ReadGuard));
    }
}

/// Without a place that isn't there any more, or that is hidden.
fn place_of(key: &str, shows_apps: bool) -> Where {
    let more = [
        Where::Others,
        Where::Allowed,
        Where::Log,
        Where::ToLookAt,
        Where::Deleted,
    ];
    let kinds = doma_keys::KINDS.into_iter().map(Where::Kind);
    let apps = shows_apps.then_some(Where::Apps);
    let mut all = kinds.chain(more).chain(apps);
    all.find(|place| place.key() == key).unwrap_or(Where::All)
}

fn within(saved: Option<f32>, usual: f32, [least, most]: [f32; 2]) -> f32 {
    let saved = saved.filter(|size| size.is_finite());
    saved.unwrap_or(usual).clamp(least, most)
}

impl App for Keys {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let mut all = vec![view::spec()];
        all.extend(self.editor.as_ref().map(editor::spec));
        all.extend(self.parts.iter().map(|part| part.window()));
        let parent = if self.editor.is_some() {
            editor::WINDOW
        } else {
            MAIN
        };
        if self.sure.is_some() {
            all.push(WindowSpec::alert(view::SURE, APP.name, parent));
        }
        if self.trouble.is_some() {
            all.push(WindowSpec::alert(view::TROUBLE, APP.name, parent));
        }
        // A part has another one if it wants.
        for window in all.iter_mut().filter(|window| window.icon.is_none()) {
            window.icon = Some("key".into());
        }
        all
    }

    fn not_yet(&self, window: &str) -> bool {
        let waits = match self.is_open() {
            true => !self.has_read,
            false => self.status.is_none() && !self.is_gone && self.refused.is_none(),
        };
        window == MAIN && waits && !self.is_late
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            MAIN => view::main(self, cx),
            view::TROUBLE => self.trouble.as_ref().map_or_else(View::new, view::trouble),
            view::SURE => self.sure.as_ref().map_or_else(View::new, view::sure),
            editor::WINDOW => self
                .editor
                .as_ref()
                .map_or_else(View::new, |editor| editor.view(cx)),
            window => {
                let part = self.parts.iter().find(|part| part.key() == window);
                part.map_or_else(View::new, |part| part.view(cx))
            }
        }
    }

    fn menu(&self, window: &str, id: &str) -> Vec<MenuItem> {
        match (window, id) {
            (editor::WINDOW, id) => self
                .editor
                .as_ref()
                .map(|editor| editor.menu(id))
                .unwrap_or_default(),
            (_, view::NEW) => view::new_items(),
            _ => view::row_menu(self),
        }
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        match list {
            view::ITEMS => (0..self.list.len())
                .find(|at| self.row_at(*at).is_some_and(|row| row.title == name)),
            log::LOG => self
                .log_rows
                .iter()
                .position(|at| doma_keys::sentence(&self.log()[*at]) == name),
            _ => None,
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let window = event.window.clone();
        match window.as_str() {
            MAIN => self.main_event(event, cx),
            view::TROUBLE => {
                if matches!(event.what, What::Activate | What::Close | What::Cancel) {
                    self.trouble = None;
                }
            }
            view::SURE => match (event.id.as_str(), event.what) {
                ("keys.sure.yes", What::Activate) => self.answered(true, cx),
                ("keys.sure.no", What::Activate) => self.answered(false, cx),
                ("keys.sure.cancel", What::Activate) | (_, What::Close | What::Cancel) => {
                    self.quits = false;
                    self.sure = None;
                }
                _ => {}
            },
            editor::WINDOW => {
                let saves = event.id == "keys.editor.save" && event.what == What::Activate;
                if saves {
                    self.save(cx);
                } else if let Some(editor) = &mut self.editor {
                    match editor.event(event, cx) {
                        Wish::Nothing => {}
                        Wish::Changed => self.has_typed(cx),
                        Wish::Cancel => self.cancel_editor(cx),
                        Wish::Generator => self.open_part(part::open(Page::Generator), cx),
                    }
                }
            }
            key => {
                let key = key.to_owned();
                self.with_part(&key, cx, |part, cx| part.event(event, cx));
            }
        }
        self.settle(cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Happened(news) => {
                match &news {
                    News::Status(status) => self.hear(status.clone(), cx),
                    News::Changed => self.read(cx),
                    News::Closing if self.editor.is_some() => self.keep_draft(cx),
                    _ => {}
                }
                let keys: Vec<&'static str> = self.parts.iter().map(|part| part.key()).collect();
                for key in keys {
                    let news = Msg::Happened(news.clone());
                    self.with_part(key, cx, |part, cx| part.message(news, cx));
                }
            }
            Msg::Answer { to, .. } | Msg::Done { to, .. } => {
                self.with_part(to, cx, |part, cx| part.message(message, cx));
            }

            Msg::GoTo(place) => self.go(place, cx),
            Msg::Words if self.is_open() => self.open_part(crate::words::open(), cx),
            Msg::Words => {}
            // It was locked meanwhile.
            Msg::Made(_) if !self.may_show() => {}
            Msg::Made(password) => {
                let editor = self.editor.get_or_insert_with(|| Editor::new(Kind::Login));
                if editor.made(password.clone()) {
                    self.has_typed(cx);
                    cx.raise(editor::WINDOW);
                } else {
                    self.copy_secret("New password".into(), password, cx);
                    self.trouble = Some(Trouble {
                        what: "What you are changing has no field for a password.".into(),
                        why: "The new one is on the clipboard for a minute. Paste it where you want it.".into(),
                    });
                }
            }
            Msg::Copied { what, secret } if self.may_show() => self.copy_secret(what, secret, cx),
            // It was locked meanwhile.
            Msg::Copied { .. } => {}
            Msg::Site(address) => {
                if let Some(address) = self.address(&address) {
                    self.outside.site(address, cx);
                }
            }
            Msg::App(app) => self.outside.start(app, cx),
            Msg::Own(own) => self.mine(own, cx),
        }
        self.settle(cx);
    }

    fn desktop(&mut self, line: &ToProgram, cx: &mut Cx<Msg>) {
        let ToProgram::Lock { state } = line else {
            return;
        };
        // Also behind the picture that comes when nobody is there.
        self.is_covered = *state != LockState::Open;
        if self.is_covered {
            self.values.forget();
            if let Some(editor) = &mut self.editor {
                editor.hide();
            }
            self.parts.retain_mut(|part| part.locked() == Stays::Open);
        }
        self.settle(cx);
    }

    fn called(&mut self, words: Vec<String>, cx: &mut Cx<Msg>) {
        if !words.is_empty() {
            self.only_unlocks = false;
            self.go(Place::of(&words), cx);
        }
        self.settle(cx);
    }

    /// Nothing secret, and no name of an entry either: this is a file in the home folder.
    fn save(&self) -> serde_json::Value {
        let saved = Saved {
            place: self.place.key().into(),
            tab: self.tab,
            shows_apps: self.shows_apps,
            folded: !self.unfolds,
            side: Some(self.side),
            below: Some(self.below),
            below_log: Some(self.below_log),
            items: self.columns.items.saved(),
            log: self.columns.log.saved(),
        };
        serde_json::to_value(saved).unwrap_or_default()
    }
}
