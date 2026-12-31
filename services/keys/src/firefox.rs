//! The socket of the add-on, `/run/doma-keys/firefox/socket`: which logins fit a page, the list, and what somebody has just typed. **The rules
//! are in [`doma_keys::firefox`],** and what a field and a site are is in `doma_keys_firefox`.
//!
//! ```text
//! a click in a field ─► rows for this site ─► the list on the desktop ─► a click in it ─► the page gets this one login
//! a form is sent ─► its field is gone ─► at most five times an hour: is that known? ─► a balloon ─► Save
//! ```
//!
//! **Whoever sends something here may be lying.** The messenger is Doma's own, but every program can start a Firefox with an add-on that says
//! what it likes. So a page only gets what the owner has clicked on the desktop, in a list that names the site, and nobody hears anything that
//! wasn't clicked: not whether there is a login, and not whether a password is right.

use crate::passkeys;
use doma_guard::{By, Program};
use doma_keys::door::{self, Peer, greet, receive_text, send};
use doma_keys::firefox::{
    Ask, CHANGES_AFTER, Choice, FromPage, LONGEST, Offer, Place, SAVES, ToPage, What, opens,
};
use doma_keys::one_password::Standing;
use doma_keys::{
    Asker, Code, Core, Event, Feed, Id, Kind, NewEntry, Recipe, Refusal, Row, Secret, Use, field,
    generate,
};
use doma_keys_firefox::fields::{For, sort};
use doma_keys_firefox::sites::{Fits, Site};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::io;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// In a build for tests, no program is a part of an installed system.
const IS_A_TRIAL: bool = cfg!(any(test, debug_assertions));
const MESSENGER: &str = "doma-keys-firefox";
/// The programs of a Firefox, as its packages call them.
const FIREFOX: [&str; 6] = [
    "firefox",
    "firefox-bin",
    "firefox-esr",
    "firefox-devedition",
    "firefox-beta",
    "firefox-nightly",
];
/// So many of them run at the same time.
const VISITS: usize = 16;
/// Questions of one messenger that wait at the same time.
const WAITING: usize = 16;
/// Without a message for so long, the messenger may end.
const REST: Duration = Duration::from_secs(60);
/// Rows with a login. Whoever has more finds them in the window.
const ROWS: usize = 12;
/// While somebody has just signed in, Doma Keys may still be opening.
const OPENS: Duration = Duration::from_secs(3);
/// A name from the page before counts for so long.
const NAMES: Duration = Duration::from_secs(10 * 60);
/// What a list can bring from 1Password comes within this time, or nobody waits for it any more.
const ELSEWHERE: Duration = Duration::from_secs(8);
/// The add-on looks for half a minute what became of a form. After that, nobody says anything about it.
const LATE: Duration = Duration::from_secs(60);
/// Nobody reads a list and closes it in so short a time.
const SEEN: Duration = Duration::from_millis(500);
/// The add-on cuts what is longer than so many letters, and half a password is none.
const CUT: usize = 1000;

/// Answers on this socket until the service ends.
pub fn serve(listener: UnixListener, core: Arc<dyn Core>) -> io::Result<()> {
    let known = Arc::new(Known::default());
    let visits = Arc::new(());
    loop {
        let stream = door::next(&listener)?;
        if Arc::strong_count(&visits) > VISITS {
            continue;
        }
        let (core, known, visit) = (core.clone(), known.clone(), visits.clone());
        door::begin("firefox", move || {
            let _visit = visit;
            if let Err(why) = visit_of(stream, core, known) {
                tracing::debug!("A messenger of Firefox is gone: {why}");
            }
        });
    }
}

// ---- Who is heard ----

/// `.firefox-wrapped`, as nixpkgs calls it, is `firefox`.
fn plain(name: &str) -> &str {
    let name = name.trim_start_matches('.');
    name.strip_suffix("-wrapped").unwrap_or(name)
}

/// Whether this is Doma's own messenger. Any program could start another one, and that could say that a click was at the bank.
fn is_messenger(program: &Program) -> bool {
    let is_ours = program.of_system
        // After an update, Firefox still starts the one that it has begun with.
        || doma_who::is_in_a_system(Path::new(&program.file), MESSENGER)
        || IS_A_TRIAL && !program.file.contains("/false/");
    plain(&program.name) == MESSENGER && is_ours
}

/// Whether this is a Firefox that somebody has installed, and not only a program with this name.
fn is_firefox(program: &Program) -> bool {
    let is_installed = program.of_system
        || ["/nix/store/", "/app/"]
            .iter()
            .any(|place| program.file.starts_with(place));
    FIREFOX.contains(&plain(&program.name)) && (is_installed || IS_A_TRIAL)
}

/// The Firefox that has started this messenger. `None` if nobody may hear it.
fn firefox_of(by: &Asker) -> Option<i32> {
    match &by.who.programs[..] {
        [own, above, ..] if is_messenger(own) && is_firefox(above) => Some(above.pid),
        _ => None,
    }
}

// ---- What stays known while the service runs ----

/// One document in one Firefox. Its number comes from Firefox, and no other document gets it.
type Document = (i32, String);

/// Everything here is short and forgets what is old. **Nothing of it is secret,** but for the names of accounts.
#[derive(Default)]
struct Known(Mutex<Remembers>);

#[derive(Default)]
struct Remembers {
    /// Documents in which somebody has used a field to sign in.
    used: VecDeque<Document>,
    /// Fields in which somebody has pressed Escape.
    left_alone: VecDeque<(Document, String)>,
    /// The name that somebody has typed or filled in last, by the tab and the site, and the login that it belongs to.
    names: VecDeque<Name>,
    /// When what was sent at a site was looked at.
    looked: HashMap<String, VecDeque<Instant>>,
    /// When the password of a login was changed from here.
    changed: HashMap<Id, Instant>,
}

/// A tab of one Firefox, and the site that is in it.
type Tab = (i32, i64, String);

struct Name {
    tab: Tab,
    since: Instant,
    name: String,
    login: Option<Id>,
}

/// The number of the document, which Firefox makes and which is short. Whoever lies could fill the memory with something else.
fn number_of(asked: &FromPage) -> Option<String> {
    asked
        .page
        .document
        .clone()
        .filter(|number| number.len() <= 100)
}

/// As much of a name as the add-on sends.
fn beginning(text: &str) -> String {
    text.chars().take(80).collect()
}

/// Keeps the newest ones.
fn push<T>(list: &mut VecDeque<T>, one: T) {
    list.push_back(one);
    if list.len() > 200 {
        list.pop_front();
    }
}

impl Known {
    fn lock(&self) -> MutexGuard<'_, Remembers> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether a balloon comes says whether a password is right. So nobody may find that out often.
    fn may_look(&self, site: &str) -> bool {
        const HOUR: Duration = Duration::from_secs(60 * 60);
        let mut known = self.lock();
        known.looked.retain(|_, times| {
            times.retain(|time| time.elapsed() < HOUR);
            !times.is_empty()
        });
        // Nobody signs in at so many sites in an hour.
        if known.looked.len() >= 200 && !known.looked.contains_key(site) {
            return false;
        }
        let times = known.looked.entry(site.into()).or_default();
        if times.len() >= SAVES {
            return false;
        }
        times.push_back(Instant::now());
        true
    }

    /// A balloon can be clicked by every program. So one after the other can't push a good password out of the earlier ones.
    fn may_change(&self, id: &Id) -> bool {
        let mut known = self.lock();
        known
            .changed
            .retain(|_, time| time.elapsed() < CHANGES_AFTER);
        let is_first = !known.changed.contains_key(id);
        known.changed.entry(id.clone()).or_insert_with(Instant::now);
        is_first
    }

    fn name(&self, tab: &Tab) -> Option<(String, Option<Id>)> {
        let mut known = self.lock();
        known.names.retain(|one| one.since.elapsed() < NAMES);
        let mut names = known.names.iter().rev();
        let one = names.find(|one| one.tab == *tab)?;
        Some((one.name.clone(), one.login.clone()))
    }

    fn has_name(&self, tab: Tab, name: &str, login: Option<Id>) {
        let mut known = self.lock();
        known.names.retain(|one| one.tab != tab);
        let since = Instant::now();
        let name = name.into();
        push(
            &mut known.names,
            Name {
                tab,
                since,
                name,
                login,
            },
        );
    }
}

// ---- One messenger ----

/// What somebody has sent, until it is clear whether the site took it.
struct Pending {
    tab: i64,
    site: Site,
    origin: String,
    user: String,
    password: Secret,
    since: Instant,
    /// The balloon.
    offer: Option<u64>,
}

type Form = (Option<String>, u64);

#[derive(Default)]
struct Here {
    /// The list that is open.
    list: Option<(Form, u64)>,
    pending: HashMap<Form, Pending>,
}

/// All that anybody needs of a message to send it back.
#[derive(Deserialize)]
struct Unread {
    ask: Ask,
    number: u64,
}

struct Visit {
    core: Arc<dyn Core>,
    known: Arc<Known>,
    by: Asker,
    firefox: i32,
    to: Mutex<UnixStream>,
    here: Mutex<Here>,
    /// Questions that wait for the owner.
    waiting: AtomicUsize,
    /// [`REST`], or less in a test.
    rest: Duration,
}

/// `false` after this time without anything to read.
fn is_readable(stream: &UnixStream, patience: Option<Duration>) -> io::Result<bool> {
    let patience = patience.map(|time| Timespec::try_from(time).unwrap_or_default());
    loop {
        let mut ends = [PollFd::new(stream, PollFlags::IN)];
        match poll(&mut ends, patience.as_ref()) {
            Err(rustix::io::Errno::INTR) => {}
            ready => return Ok(ready? > 0),
        }
    }
}

fn visit_of(stream: UnixStream, core: Arc<dyn Core>, known: Arc<Known>) -> io::Result<()> {
    let peer = Peer::of(&stream)?;
    let Some(by) = core.who(peer.process()) else {
        return Ok(());
    };
    let Some(firefox) = firefox_of(&by) else {
        // In the log of the computer and not in that of the owner: every program can do this all day.
        tracing::warn!(
            "Another program than Doma's messenger in Firefox wanted to be heard: {}",
            by.who.by.line
        );
        return Ok(());
    };
    let is_driven = greet(&stream, &peer)?.is_driven;
    core.has_add_on();
    let by = Asker {
        by: By {
            name: "Firefox".into(),
            ..by.by.clone()
        },
        ..by
    };
    let visit = Arc::new(Visit {
        core,
        known,
        by,
        firefox,
        to: Mutex::new(stream.try_clone()?),
        here: Mutex::default(),
        waiting: AtomicUsize::new(0),
        rest: REST,
    });
    let result = visit.clone().listen(&stream, &peer, is_driven);
    visit.ends();
    result
}

impl Visit {
    fn listen(
        self: Arc<Self>,
        stream: &UnixStream,
        peer: &Peer,
        is_driven: bool,
    ) -> io::Result<()> {
        let mut last = None;
        loop {
            let patience = last.map(|_| self.rest);
            if !is_readable(stream, patience)? {
                if self.waiting.load(Ordering::SeqCst) == 0
                    && let Some(number) = last.take()
                {
                    self.here().pending.clear();
                    self.send(&ToPage::Rest { number });
                }
                continue;
            }
            let Some((text, _)) = receive_text(stream, LONGEST, Some(peer))? else {
                return Ok(());
            };
            let Ok(asked) = serde_json::from_slice::<FromPage>(&text) else {
                // From an add-on that is newer, or a page has put something odd into its question. It must not wait for ever.
                if let Ok(Unread { ask, number }) = serde_json::from_slice(&text) {
                    last = Some(number);
                    self.is_driven(&FromPage {
                        ask,
                        number,
                        ..FromPage::default()
                    });
                }
                continue;
            };
            last = Some(asked.number);
            if is_driven || asked.is_driven {
                self.is_driven(&asked);
            } else {
                self.clone().hear(asked);
            }
        }
    }

    fn here(&self) -> MutexGuard<'_, Here> {
        self.here.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, message: &ToPage) {
        let stream = self.to.lock().unwrap_or_else(PoisonError::into_inner);
        if let Err(why) = send(&stream, message, &[]) {
            tracing::debug!("Firefox doesn't hear any more: {why}");
        }
    }

    /// A program controls this Firefox, so nobody knows who clicks there. Security keys go on as without Doma Keys.
    fn is_driven(&self, asked: &FromPage) {
        let number = asked.number;
        match asked.ask {
            Ask::GetPasskey | Ask::CreatePasskey => self.send(&ToPage::Answer {
                number,
                credential: None,
                refused: None,
            }),
            Ask::Ready => self.send(&ToPage::Ready {
                number,
                passkeys: false,
            }),
            _ => {}
        }
    }

    fn hear(self: Arc<Self>, asked: FromPage) {
        // Without what is in it.
        tracing::debug!("Firefox says {:?}, form {}.", asked.ask, asked.form);
        self.forgets();
        match asked.ask {
            Ask::Field | Ask::Button => self.later(asked, Visit::at_field),
            Ask::Away => self.close_list(&asked),
            Ask::Sent => self.sent(asked),
            Ask::Gone => self.later(asked, Visit::gone),
            Ask::Back => self.back(&asked),
            Ask::GetPasskey | Ask::CreatePasskey => {
                self.later(asked, |visit, asked| {
                    visit.send(&passkeys::answer(&*visit.core, &visit.by, asked));
                });
            }
            Ask::Enough => passkeys::enough(&*self.core, &self.by, &asked),
            Ask::Ready => self.send(&passkeys::ready(&*self.core, &asked)),
            Ask::Begins => self.core.add_on_begins(),
            Ask::Other => {}
        }
    }

    /// Does something that waits for the owner, while more messages come.
    fn later(self: Arc<Self>, asked: FromPage, does: fn(&Visit, &FromPage)) {
        if self.waiting.fetch_add(1, Ordering::SeqCst) >= WAITING {
            self.waiting.fetch_sub(1, Ordering::SeqCst);
            // The page of a passkey would wait for ever.
            return self.is_driven(&asked);
        }
        let visit = self.clone();
        let started = thread::Builder::new()
            .name("firefox-asks".into())
            .spawn(move || {
                // Also if it panics, or the messenger would never rest.
                struct Ends(Arc<Visit>);
                impl Drop for Ends {
                    fn drop(&mut self) {
                        self.0.waiting.fetch_sub(1, Ordering::SeqCst);
                    }
                }
                let ends = Ends(visit);
                does(&ends.0, &asked);
            });
        if let Err(why) = started {
            tracing::warn!("Firefox gets no answer: {why}");
            self.waiting.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Firefox has gone, and nobody could fill in anything any more. A balloon stays, because what was typed counts.
    fn ends(&self) {
        passkeys::gone(&*self.core, &self.by);
        let list = self.here().list.take();
        if let Some((_, number)) = list {
            self.core.close(number);
        }
    }

    // ---- The list ----

    fn close_list(&self, asked: &FromPage) {
        let mut here = self.here();
        let form = (number_of(asked), asked.form);
        if let Some((_, number)) = here.list.take_if(|(open, _)| *open == form) {
            drop(here);
            self.core.close(number);
        }
    }

    fn document(&self, asked: &FromPage) -> Option<Document> {
        Some((self.firefox, number_of(asked)?))
    }

    fn tab(&self, asked: &FromPage, site: &Site) -> Tab {
        (self.firefox, asked.page.tab, site.short_name())
    }

    fn at_field(&self, asked: &FromPage) {
        let is_button = asked.ask == Ask::Button;
        // Without a field that somebody works in, the add-on only knows the address of the tab, which is from Firefox, too.
        let origin = match is_button && asked.page.origin.is_empty() {
            true => &asked.page.top,
            false => &asked.page.origin,
        };
        let Some(site) = Site::of(origin) else {
            // A page that isn't encrypted gets nothing. The key in the toolbar still leads to the window.
            if is_button {
                let name = doma_keys::host(&asked.page.top);
                let rows = vec![Line::new(Does::Open)];
                let offer = self.offer(asked, name, &rows);
                if self.core.offer(offer) == Some(0) {
                    self.core.open(None);
                }
            }
            return;
        };
        let kinds = sort(&asked.fields);
        let at = kinds.get(asked.at).copied().unwrap_or(For::Other);
        if at == For::Other && !is_button {
            return;
        }
        if let Some(document) = self.document(asked) {
            let signs_in = kinds
                .iter()
                .any(|kind| *kind != For::Other && *kind != For::Code);
            if signs_in && !asked.page.private && !self.core.never_saves(&site.short_name()) {
                push(&mut self.known.lock().used, document);
                self.send(&ToPage::Watch {
                    page: asked.page.clone(),
                    form: asked.form,
                });
            }
        }
        let name = asked.fields.get(asked.at).map(|field| {
            // Its place too, because a page can leave out everything else.
            let parts = [&field.r#type, &field.name, &field.id].map(|part| beginning(part));
            format!("{} {parts:?}", asked.at)
        });
        let left_alone = self.document(asked).zip(name);
        let is_wanted = is_button || asked.by_key;
        if asked.quiet
            || !is_wanted && !asked.fields.get(asked.at).is_some_and(|field| field.seen)
            || !is_wanted
                && left_alone
                    .as_ref()
                    .is_some_and(|one| self.known.lock().left_alone.contains(one))
        {
            return;
        }
        let asks = Asks {
            asked,
            site: &site,
            kinds: &kinds,
            at,
        };
        let mut rows = self.rows(&asks);
        // Before anybody looks at 1Password, so that nothing gets lost that comes at once.
        let news = self.core.watch();
        // It may be on the phone already.
        let is_for_a_login = matches!(at, For::User | For::Password);
        if is_for_a_login
            && !rows.iter().any(|row| row.does.fits())
            && self.core.looks_elsewhere(&site.short_name())
        {
            if !is_wanted {
                // What comes stands right below it, and nothing else is in the way.
                rows.retain(|row| matches!(row.does, Does::Show(_) | Does::NotNow));
            }
            rows.insert(0, Line::new(Does::Nothing));
        }
        let choices: Vec<Choice> = rows.iter().map(|row| row.choice.clone()).collect();
        if !opens(&choices, is_wanted, at == For::NewPassword) {
            return news.close();
        }
        if let Some((row, does)) = self.choose(&asks, rows, &news) {
            let count = self.logins(&site).len();
            self.does(&asks, &row, &does, left_alone);
            // Only now, because whoever has clicked in the list is the owner. A number before that would say to everybody where they have logins.
            if !matches!(does, Does::NotNow | Does::Unlock | Does::Nothing) {
                self.send(&ToPage::Button {
                    tab: asked.page.tab,
                    text: match count {
                        0 => String::new(),
                        count => count.to_string(),
                    },
                });
            }
        }
    }

    fn offer(&self, asked: &FromPage, site: &str, rows: &[Line]) -> Offer {
        let [_, _, width, height] = asked.place;
        let is_somewhere = asked
            .place
            .iter()
            .all(|one| one.is_finite() && one.abs() < 1e5)
            && width >= 1.0
            && height >= 1.0;
        let place = match is_somewhere {
            true => Place::Field(asked.place),
            false => Place::Pointer,
        };
        let choices = rows.iter().map(|row| row.choice.clone()).collect();
        Offer::new(place, self.firefox, site, choices)
    }

    /// Shows the list and waits for the click. Rows that come meanwhile are at its end.
    fn choose(&self, asks: &Asks<'_>, rows: Vec<Line>, news: &Feed) -> Option<(Choice, Does)> {
        let offer = self.offer(asks.asked, &asks.site.name(), &rows);
        let number = offer.number;
        let form = (number_of(asks.asked), asks.asked.form);
        self.here().list = Some((form, number));
        let looks = rows.first().is_some_and(|row| row.does == Does::Nothing);
        let is_short = looks && rows.iter().all(|row| row.does != Does::Open);
        let list = Mutex::new(List {
            number,
            rows,
            looks,
            is_short,
        });
        let (ends, ended) = std::sync::mpsc::channel::<()>();
        let chosen = thread::scope(|scope| {
            begin_in(scope, || {
                while let Some(event) = news.next() {
                    match event {
                        Event::Changed => self.brings(asks, &list),
                        // See `Core::looks_elsewhere`: until then, it says that somebody looks.
                        Event::Status(status) if status.one_password != Standing::Looks => {
                            self.has_looked(asks, &list);
                        }
                        _ => {}
                    }
                }
            });
            if looks {
                let list = &list;
                begin_in(scope, move || {
                    if ended.recv_timeout(ELSEWHERE) == Err(RecvTimeoutError::Timeout) {
                        self.has_looked(asks, list);
                    }
                });
            }
            let chosen = self.core.offer(offer);
            news.close();
            drop(ends);
            chosen
        });
        self.here().list.take_if(|(_, open)| *open == number);
        let row = List::of(&list).rows.get(chosen?).cloned()?;
        Some((row.choice, row.does))
    }

    /// Something has changed here while a list is open. What is new for it comes to its end.
    fn brings(&self, asks: &Asks<'_>, list: &Mutex<List>) {
        let mut list = List::of(list);
        let mut more = self.rows(asks);
        more.retain(|row| list.rows.iter().all(|other| other.does != row.does));
        if list.is_short {
            // Only what somebody waits for.
            more.retain(|row| row.does.fits() || matches!(row.does, Does::Show(_)));
        }
        if !more.is_empty() {
            let choices = more.iter().map(|row| row.choice.clone()).collect();
            list.rows.extend(more);
            self.core.add_rows(list.number, choices);
        }
    }

    /// 1Password has answered, or nobody waits for it any more. A list that has nothing for anybody goes away by itself.
    fn has_looked(&self, asks: &Asks<'_>, list: &Mutex<List>) {
        if !List::of(list).looks {
            return;
        }
        self.brings(asks, list);
        let mut list = List::of(list);
        list.looks = false;
        let has_something = |row: &Line| !matches!(row.does, Does::Nothing | Does::NotNow);
        match list.rows.iter().any(has_something) {
            true => self.core.add_rows(list.number, Vec::new()),
            false => self.core.close(list.number),
        }
    }

    /// The logins for this site, the best one first. Then the one that was used last, and then the oldest.
    fn logins(&self, site: &Site) -> Vec<(Fits, Row)> {
        let mut all = self.all_logins(site);
        all.retain(|(_, row)| !row.is_put_away());
        all
    }

    /// Also those that somebody has put away in 1Password. They aren't offered, but they are no news either.
    fn all_logins(&self, site: &Site) -> Vec<(Fits, Row)> {
        let rows = self.core.rows().into_iter();
        let rows = rows.filter(|row| row.kind == Kind::Login && row.deleted.is_none());
        let mut found: Vec<(Fits, Row)> = rows
            .filter_map(|row| {
                let best = row.websites.iter().filter_map(|one| site.fits(one)).min()?;
                Some((best, row))
            })
            .collect();
        found.sort_by(|(fits, one), (others, other)| {
            let used = |row: &Row| row.used.as_ref().map(|used| used.at);
            let order = fits.cmp(others).then(used(other).cmp(&used(one)));
            // Nobody else gets in front of the owner by making a login for the same site.
            let strange = |row: &Row| !row.shared.is_empty() && row.used.is_none();
            let order = strange(one).cmp(&strange(other)).then(order);
            order.then(one.made.cmp(&other.made))
        });
        found
    }

    fn rows(&self, asks: &Asks<'_>) -> Vec<Line> {
        if !self.core.wait_open(false, OPENS) {
            return vec![Line::new(Does::Unlock), Line::new(Does::NotNow)];
        }
        let is_button = asks.asked.ask == Ask::Button;
        let can_fill = asks.kinds.iter().any(|kind| *kind != For::Other);
        let logins = self.logins(asks.site);
        let is_code = asks.at == For::Code;
        let mut rows: Vec<Line> = Vec::new();
        for (fits, row) in logins
            .iter()
            // What only has a passkey has nothing to fill in. Its row comes below, if the page waits for it.
            .filter(|(_, row)| match is_code {
                true => row.has_code,
                false => row.has_password || row.has_code || row.passkeys.is_empty(),
            })
            .take(ROWS)
        {
            let own = |row: &Row| match row.user.trim() {
                "" => row.title.clone(),
                user => user.to_owned(),
            };
            let is_twice = logins
                .iter()
                .filter(|(_, other)| own(other) == own(row))
                .count()
                > 1;
            let name = match is_twice && !row.user.trim().is_empty() {
                true => format!("{}, {}", own(row), row.title),
                false => own(row),
            };
            let at = match fits {
                Fits::Exactly => "",
                Fits::Above => {
                    let mut sites = row.websites.iter();
                    let site = sites.find(|one| asks.site.fits(one).is_some());
                    site.map_or("", |site| doma_keys::host(site))
                }
            };
            // 1Password has it without a password, and never says whether there is a passkey.
            let is_only_there = !row.has_password && !row.has_code && !row.vault.is_empty();
            let does = match (is_code, can_fill && !is_only_there) {
                (true, _) => Does::Code(row.id.clone()),
                (false, true) => Does::Fill(row.id.clone()),
                // The key in the toolbar, on a page without a field to sign in.
                (false, false) => Does::Show(row.id.clone()),
            };
            let what = match (is_code, is_only_there) {
                (true, _) => What::Code,
                (false, true) => What::OnlyThere,
                (false, false) => What::Login,
            };
            rows.push(Line {
                choice: Choice {
                    at: at.into(),
                    shared: row.shared.clone(),
                    ..Choice::of(what, &name)
                },
                does,
            });
        }
        if !is_code {
            let passkeys = passkeys::at_field(&*self.core, asks.asked).into_iter();
            rows.extend(passkeys.map(|(choice, wanted)| Line {
                choice,
                does: Does::Passkey(wanted),
            }));
        }
        let has_password = |kind: &For| matches!(kind, For::Password | For::NewPassword);
        if !is_code && asks.kinds.iter().any(has_password) {
            // The first row is marked. In a field for a new password, nobody wants the user name of an account that they have already.
            let at = match asks.at {
                For::NewPassword => 0,
                _ => rows.len(),
            };
            rows.insert(at, Line::new(Does::NewPassword));
        }
        // Only for whoever asks for the list, or it would open at each click there.
        if (is_button || asks.asked.by_key) && self.core.never_saves(&asks.site.short_name()) {
            rows.push(Line::new(Does::SaveAgain));
        }
        rows.push(Line::new(Does::Open));
        if !is_button {
            rows.push(Line::new(Does::NotNow));
        }
        rows
    }

    /// Somebody has clicked this row.
    fn does(
        &self,
        asks: &Asks<'_>,
        row: &Choice,
        does: &Does,
        left_alone: Option<(Document, String)>,
    ) {
        let site = asks.site.name();
        match does {
            Does::Fill(id) => self.fills(asks, id),
            Does::Code(id) => {
                let what = Use::Fill { site };
                let values = self.core.click(&self.by, id, &what, &[field::CODE]);
                let code = values.ok().and_then(|mut values| values.pop());
                let code = code.and_then(|(_, code)| Code::parse(code.reveal()).ok());
                match code {
                    Some(code) => self.fill(asks, |kind| match kind {
                        For::Code => Some(code_now(&code)),
                        _ => None,
                    }),
                    None => tracing::warn!("There is no one-time code to fill in."),
                }
            }
            Does::Passkey(wanted) => {
                self.send(&passkeys::chosen(&*self.core, &self.by, asks.asked, wanted));
            }
            Does::NewPassword => self.fills_new(asks),
            Does::SaveAgain => self.core.save_again(&asks.site.short_name()),
            Does::Show(id) => self.core.open(Some(id.clone())),
            Does::Open => self.core.open(None),
            Does::Unlock => self.core.open_to_unlock(),
            Does::NotNow => {
                if let Some(field) = left_alone {
                    push(&mut self.known.lock().left_alone, field);
                }
            }
            Does::Nothing => {}
        }
        tracing::debug!("{:?} was chosen in the list for Firefox.", row.what);
    }

    /// Sends the page a value for each of its fields that somebody can see.
    fn fill(&self, asks: &Asks<'_>, value: impl Fn(For) -> Option<Secret>) {
        let fields = asks.kinds.iter().zip(&asks.asked.fields).enumerate();
        let mut boxes = 0;
        let values = fields
            .filter(|(_, (_, field))| field.seen)
            .filter_map(|(at, (kind, field))| {
                let value = value(*kind)?;
                // One digit for each, from left to right.
                if *kind == For::Code && field.most == 1 {
                    boxes += 1;
                    let digit = value.reveal().get(boxes - 1..boxes)?;
                    return Some((at, digit.into()));
                }
                Some((at, value))
            })
            .collect();
        self.send(&ToPage::Fill {
            page: asks.asked.page.clone(),
            form: asks.asked.form,
            values,
        });
    }

    fn fills(&self, asks: &Asks<'_>, id: &Id) {
        let Ok(details) = self.core.details(id) else {
            return tracing::warn!("The login that was chosen isn't there any more.");
        };
        let has = |name: &str| {
            let mut fields = details.fields.iter();
            fields.any(|field| field.name == name && !field.is_gone)
        };
        // Nobody has said yet that the site took the new one. But if it is all that there is, it is worth a try.
        let password = match has(field::PASSWORD) || !has(field::NEW_PASSWORD) {
            true => field::PASSWORD,
            false => field::NEW_PASSWORD,
        };
        let mut wanted = vec![field::USER, password];
        let wants_code = asks.kinds.contains(&For::Code) && details.row.has_code;
        if wants_code {
            wanted.push(field::CODE);
        }
        let what = Use::Fill {
            site: asks.site.name(),
        };
        let values = match self.core.click(&self.by, id, &what, &wanted) {
            Ok(values) => values,
            Err(why) => return tracing::warn!("The login can't be filled in: {why}"),
        };
        let get = |name: &str| {
            let mut values = values.iter();
            let found = values.find(|(field, value)| field == name && !value.is_empty());
            found.map(|(_, value)| value.clone())
        };
        let name = get(field::USER).map(|name| name.reveal().to_owned());
        self.known.has_name(
            self.tab(asks.asked, asks.site),
            &name.unwrap_or_default(),
            Some(id.clone()),
        );
        self.fill(asks, |kind| match kind {
            For::User => get(field::USER),
            For::Password => get(password),
            For::Code => Some(code_now(&Code::parse(get(field::CODE)?.reveal()).ok()?)),
            For::NewPassword | For::Other => None,
        });
    }

    /// **It is on the disk before the page gets it.** Otherwise somebody could have an account with a password that nobody knows.
    fn fills_new(&self, asks: &Asks<'_>) {
        let into = match asks.kinds.contains(&For::NewPassword) {
            true => For::NewPassword,
            false => For::Password,
        };
        // A page can cut what is longer and say nothing.
        let fields = asks.kinds.iter().zip(&asks.asked.fields);
        let new = fields.filter(|(kind, _)| **kind == into);
        let mut recipe = Recipe::default();
        for (_, field) in new.filter(|(_, field)| field.most > 0) {
            recipe.length = recipe.length.min(field.most as usize);
        }
        let password = match generate(&recipe) {
            Ok(password) => password,
            Err(why) => return tracing::warn!("There is no new password: {why}"),
        };
        let site = asks.site.name();
        let what = Use::Save { site };
        let tab = self.tab(asks.asked, asks.site);
        // A form with the old password next to the new one is about a login that is there. Otherwise it is a new account.
        let is_change =
            asks.kinds.contains(&For::Password) && asks.kinds.contains(&For::NewPassword);
        let logins = self.logins(asks.site);
        // Somebody else can put a login for this site into a vault that they share with the owner, and would read the new password there. So that
        // one gets it only if the owner has just signed in with it.
        let own = logins.iter().map(|(_, row)| row);
        let own: Vec<&Row> = own.filter(|row| row.shared.is_empty()).collect();
        let last = self.known.name(&tab).and_then(|(name, id)| {
            let is_theirs =
                |row: &Row| !name.is_empty() && row.user.trim().eq_ignore_ascii_case(&name);
            let typed = own.iter().find(|row| is_theirs(row));
            id.or_else(|| typed.map(|row| row.id.clone()))
        });
        let last = last.filter(|id| !is_change || logins.iter().any(|(_, row)| row.id == *id));
        let login = match (is_change, &own[..]) {
            (true, [only]) if last.is_none() => Some(only.id.clone()),
            (true, _) => last,
            // The one that was made a moment ago for this page, if somebody clicks again.
            (false, _) => last.filter(|id| self.is_unfinished(id)),
        };
        let kept = match &login {
            Some(id) => {
                let new = vec![(field::NEW_PASSWORD.to_owned(), Some(password.clone()))];
                self.core
                    .change(&self.by, id, new, &what)
                    .map(|()| id.clone())
            }
            None => {
                let new = NewEntry::new(Kind::Login, &asks.site.short_name())
                    .with(field::WEBSITE, &asks.asked.page.origin)
                    .with_secret(field::NEW_PASSWORD, password.clone());
                let kept = self.core.keep(&self.by, new, false, &what, None);
                kept.map(|kept| kept.id)
            }
        };
        match kept {
            Ok(id) if !is_change => self.known.has_name(tab, "", Some(id)),
            Ok(_) => {}
            Err(why) => {
                let what = format!("The new password for {}", asks.site.name());
                return self.not_saved(
                    &format!("{what} isn't in Doma Keys, so the page didn't get it."),
                    &why,
                );
            }
        }
        self.fill(asks, |kind| (kind == into).then(|| password.clone()));
    }

    /// Only a password that Doma has made is in there, and no name yet.
    fn is_unfinished(&self, id: &Id) -> bool {
        self.core.details(id).is_ok_and(|details| {
            let has = |name: &str| {
                let mut fields = details.fields.iter();
                fields.any(|field| field.name == name && !field.is_gone)
            };
            details.row.deleted.is_none()
                && details.row.user.is_empty()
                && has(field::NEW_PASSWORD)
                && !has(field::PASSWORD)
        })
    }

    /// They have clicked it, so they would rely on it.
    fn not_saved(&self, what: &str, why: &Refusal) {
        tracing::warn!("Something from Firefox can't be saved: {why}");
        self.core.not_saved(&format!("{what} {why}"));
    }

    // ---- What somebody has typed ----

    fn sent(&self, asked: FromPage) {
        let Some(site) = Site::of(&asked.page.origin) else {
            return;
        };
        let was_used = self
            .document(&asked)
            .is_some_and(|document| self.known.lock().used.contains(&document));
        if !was_used
            || asked.page.private
            || asked.values.len() != asked.fields.len()
            || self.core.never_saves(&site.short_name())
        {
            return;
        }
        let kinds = sort(&asked.fields);
        let value = |wanted: For| {
            let mut values = kinds.iter().zip(&asked.values);
            let found = values.find(|(kind, value)| **kind == wanted && !value.is_empty());
            found.map(|(_, value)| value.clone())
        };
        let tab = self.tab(&asked, &site);
        let name = value(For::User).map(|name| name.reveal().trim().to_owned());
        let name = match name.filter(|name| !name.is_empty() && name.len() < 200) {
            Some(name) => {
                // Somebody has typed another account than the one that was filled in before.
                let before = self.known.name(&tab).filter(|(known, _)| {
                    known.is_empty() || known.trim().eq_ignore_ascii_case(&name)
                });
                let before = before.and_then(|(_, id)| id);
                self.known.has_name(tab, &name, before);
                name
            }
            // It was on the page before.
            None => self
                .known
                .name(&tab)
                .map(|(name, _)| name)
                .unwrap_or_default(),
        };
        let password = value(For::NewPassword).or_else(|| value(For::Password));
        let is_whole = |password: &Secret| password.reveal().encode_utf16().count() < CUT;
        let Some(password) = password.filter(is_whole) else {
            return;
        };
        let pending = Pending {
            tab: asked.page.tab,
            site,
            origin: asked.page.origin.clone(),
            user: name,
            password,
            since: Instant::now(),
            offer: None,
        };
        let mut here = self.here();
        // Whoever has mistyped it sends it again. Only the last one counts, although the add-on still says for a while what becomes of the others.
        let is_same = |other: &Pending| other.tab == pending.tab && other.site == pending.site;
        let before = here.pending.extract_if(|_, other| is_same(other));
        let balloons: Vec<u64> = before.filter_map(|(_, other)| other.offer).collect();
        if here.pending.len() >= WAITING {
            here.pending.clear();
        }
        let form = (number_of(&asked), asked.form);
        here.pending.insert(form, pending);
        drop(here);
        balloons.into_iter().for_each(|one| self.core.close(one));
    }

    /// What the page has said nothing about doesn't stay in memory.
    fn forgets(&self) {
        let is_late = |one: &Pending| one.offer.is_none() && one.since.elapsed() >= LATE;
        self.here().pending.retain(|_, one| !is_late(one));
    }

    /// The field has come back, so the site didn't take it.
    fn back(&self, asked: &FromPage) {
        let form = (number_of(asked), asked.form);
        let mut here = self.here();
        let offer = here.pending.get_mut(&form).and_then(|one| one.offer.take());
        drop(here);
        if let Some(offer) = offer {
            self.core.close(offer);
        }
    }

    fn gone(&self, asked: &FromPage) {
        let form = (number_of(asked), asked.form);
        let mut here = self.here();
        let Some(one) = here
            .pending
            .get_mut(&form)
            .filter(|one| one.offer.is_none())
        else {
            return;
        };
        let offer = Offer::new(Place::Balloon, self.firefox, &one.site.name(), Vec::new());
        let number = offer.number;
        one.offer = Some(number);
        let (site, origin) = (one.site.clone(), one.origin.clone());
        let (user, password) = (one.user.clone(), one.password.clone());
        drop(here);
        self.offers_to_save(offer, site, origin, user, password);
        // Nobody needs it any more, unless the field has come back meanwhile.
        let mut here = self.here();
        if here
            .pending
            .get(&form)
            .is_some_and(|one| one.offer == Some(number))
        {
            here.pending.remove(&form);
        }
    }

    fn offers_to_save(
        &self,
        mut offer: Offer,
        site: Site,
        origin: String,
        user: String,
        password: Secret,
    ) {
        let short = site.short_name();
        if !self.core.wait_open(false, OPENS) || !self.known.may_look(&short) {
            return;
        }
        let Some(news) = self.news(&site, &user, &password) else {
            return;
        };
        let first = match &news {
            News::Other(_) => What::Replace,
            News::New | News::Made(_) => What::Save,
        };
        // Only what the page has said. Every program can read a balloon, and every program can start a Firefox that says it was at a bank.
        offer.user = user.clone();
        // The list is on the desktop, where nobody reads it but the owner.
        let asks_for = match &news {
            News::Other(row) if user.is_empty() => row.user.clone(),
            _ => user.clone(),
        };
        let typed = user.clone();
        offer.choices = vec![Choice::new(first), Choice::new(What::NotForThisSite)];
        let chosen = self.core.offer(offer);
        if chosen == Some(1) {
            return self.core.never_save(&short);
        }
        if chosen != Some(0) {
            return;
        }
        let what = Use::Save { site: site.name() };
        let is_new = matches!(news, News::New);
        let done = match news {
            News::New => {
                let new = NewEntry::login(&short, &origin, &user, password);
                self.core
                    .keep(&self.by, new, false, &what, None)
                    .map(|_| ())
            }
            News::Made(row) if self.known.may_change(&row.id) => {
                let mut fields = vec![
                    (field::PASSWORD.to_owned(), Some(password)),
                    (field::NEW_PASSWORD.to_owned(), None),
                ];
                if row.user.is_empty() && !user.is_empty() {
                    fields.push((field::USER.to_owned(), Some(Secret::new(user))));
                }
                self.core.change(&self.by, &row.id, fields, &what)
            }
            News::Other(row) => {
                // Every program can click in a balloon, but not in this list.
                // If others can read it there, this is where the owner sees that.
                let name = match asks_for.is_empty() && !row.shared.is_empty() {
                    true => &row.title,
                    false => &asks_for,
                };
                let choices = vec![
                    Choice {
                        shared: row.shared.clone(),
                        ..Choice::of(What::ReplaceIt, name)
                    },
                    Choice::new(What::NotNow),
                ];
                let list = Offer::new(Place::Pointer, self.firefox, &site.name(), choices);
                let fields = vec![(field::PASSWORD.to_owned(), Some(password))];
                let asked = Instant::now();
                match self.core.offer(list) {
                    Some(0) if self.known.may_change(&row.id) => {
                        self.core.change(&self.by, &row.id, fields, &what)
                    }
                    Some(0) => Err(Refusal::TooOften),
                    // It never opened: somebody has clicked in the balloon while they were in another window.
                    None if asked.elapsed() < SEEN => Err(Refusal::Other(
                        "Firefox has to be in front for that.".into(),
                    )),
                    _ => return,
                }
            }
            News::Made(_) => Err(Refusal::TooOften),
        };
        if let Err(why) = done {
            let who = match typed.is_empty() {
                true => site.name(),
                false => format!("{typed} at {}", site.name()),
            };
            let what = match is_new {
                true => "isn't in Doma Keys.",
                false => "isn't changed in Doma Keys.",
            };
            self.not_saved(&format!("{who} {what}"), &why);
        }
    }

    /// What is new about this. `None` if it is known, or if nobody can say which login it belongs to.
    fn news(&self, site: &Site, user: &str, password: &Secret) -> Option<News> {
        let logins = self.all_logins(site);
        let has = |row: &Row, name: &str| self.core.has(&row.id, name, password);
        let made = logins.iter().find(|(_, row)| has(row, field::NEW_PASSWORD));
        if let Some((_, row)) = made {
            return Some(News::Made(row.clone()));
        }
        let is_theirs = |row: &Row| user.is_empty() || row.user.trim().eq_ignore_ascii_case(user);
        let mut own = logins
            .iter()
            .map(|(_, row)| row)
            .filter(|row| is_theirs(row));
        if own.clone().any(|row| has(row, field::PASSWORD)) {
            return None;
        }
        match (own.next(), own.next()) {
            (None, _) => Some(News::New),
            (Some(_), Some(_)) if user.is_empty() => None,
            // It has only a passkey, so there is no other password that this one could replace.
            (Some(row), _)
                if !row.has_password && !row.passkeys.is_empty() && row.shared.is_empty() =>
            {
                Some(News::Made(row.clone()))
            }
            (Some(row), _) => Some(News::Other(row.clone())),
        }
    }
}

/// Without room for one more thread, what it would have done is left out. A panic would end the whole service.
fn begin_in<'a>(scope: &'a thread::Scope<'a, '_>, work: impl FnOnce() + Send + 'a) {
    if let Err(why) = thread::Builder::new().spawn_scoped(scope, work) {
        tracing::warn!("What comes later isn't in the list for Firefox: {why}");
    }
}

fn code_now(code: &Code) -> Secret {
    let now = jiff::Timestamp::now().as_second();
    code.at(now.try_into().unwrap_or_default()).digits
}

enum News {
    New,
    /// Doma has made this password for that login, or the login had only a passkey until now.
    Made(Row),
    /// The login has another one.
    Other(Row),
}

/// What a list is about.
struct Asks<'a> {
    asked: &'a FromPage,
    site: &'a Site,
    kinds: &'a [For],
    /// What the field is for in which somebody has clicked.
    at: For,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Does {
    Fill(Id),
    Code(Id),
    Passkey(passkeys::Wanted),
    NewPassword,
    /// Takes *Not for this site* back.
    SaveAgain,
    /// Opens the window at this entry.
    Show(Id),
    Open,
    Unlock,
    NotNow,
    /// 1Password is being asked.
    Nothing,
}

impl Does {
    /// Somebody can sign in with it, so nobody has to look at 1Password for them.
    fn fits(&self) -> bool {
        matches!(
            self,
            Does::Fill(_) | Does::Code(_) | Does::Passkey(_) | Does::Unlock
        )
    }
}

#[derive(Debug, Clone)]
struct Line {
    choice: Choice,
    does: Does,
}

/// A list that is open, and that can get more rows.
struct List {
    number: u64,
    rows: Vec<Line>,
    /// 1Password is still being asked.
    looks: bool,
    /// The list has only what was found there, and nothing else to do.
    is_short: bool,
}

impl List {
    fn of(list: &Mutex<List>) -> MutexGuard<'_, List> {
        list.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Line {
    /// One that is about no entry.
    fn new(does: Does) -> Line {
        let what = match does {
            Does::NewPassword => What::NewPassword,
            Does::SaveAgain => What::SaveAgain,
            Does::Unlock => What::Unlock,
            Does::NotNow => What::NotNow,
            Does::Nothing => What::Looks,
            _ => What::Open,
        };
        Line {
            choice: Choice::new(what),
            does,
        }
    }
}

#[cfg(test)]
#[path = "firefox/tests.rs"]
mod tests;
