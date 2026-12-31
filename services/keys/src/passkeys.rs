//! Makes a passkey and signs with it, on top of [`doma_keys_firefox::passkeys`]. `firefox.rs` calls everything in here.
//!
//! A page asks in one of two ways:
//!
//! - **At once** ([`Ask::GetPasskey`], [`Ask::CreatePasskey`]): [`answer`] shows a small window in front of Firefox and waits for the click.
//! - **In the list at a field:** the add-on keeps the question until somebody clicks that field. Then [`at_field`] has the rows for the list, and
//!   [`chosen`] the answer. Until then, nothing in here knows about that page, and nothing runs for it.
//!
//! What a page may have is decided three times, and never by the page: Firefox says where it is from, the rules of the standard say which site
//! that is, and the owner clicks. Whatever isn't for Doma goes on to Firefox, which then asks for a security key, as without Doma Keys.
//!
//! **The page hears of a new passkey only once it is on the disk.** Otherwise a site could have one that nobody else has.

use doma_keys::firefox::{Ask, Choice, FromPage, Offer, Place, ToPage, What};
use doma_keys::one_password::Standing;
use doma_keys::{
    Asker, Core, Id, Kind, NewEntry, Passkey, PasskeyRow, Refusal, Row, Secret, State, Travel, Use,
    field,
};
use doma_keys_firefox::passkeys::{self, NotOurs, Options};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// The name of an account in a list, at most.
const LONGEST_NAME: usize = 100;
/// The passkeys of one site in the list at a field. More of them fit on no display, and the window has them all.
const ROWS: usize = 12;
/// So many letters of a row fit into the window.
const LONGEST_ROW: usize = 50;

/// The names of errors, as the standard has them.
const NOT_ALLOWED: &str = "NotAllowedError";
/// There is one already. A page only hears this after a click, or it could find out who somebody is.
const THERE_IS_ONE: &str = "InvalidStateError";
/// It couldn't be saved.
const NOT_SAVED: &str = "UnknownError";

#[derive(Debug, PartialEq)]
enum End {
    /// Firefox asks for a security key, or says what is wrong with the question.
    NotOurs,
    Refused(&'static str),
}

impl From<NotOurs> for End {
    fn from(_: NotOurs) -> End {
        End::NotOurs
    }
}

// ---- Pages that don't wait any more ----

/// The messenger, by its number and its start, and what the add-on calls this question. No page can close the window of another one.
/// Without a name for the question, the whole messenger is meant.
type Name = (i32, u64, String);

fn name(by: &Asker, passkey: &str) -> Name {
    // The add-on takes 36 letters. Whoever lies could take a million.
    const LONGEST: usize = 64;
    let (pid, start) = by.run().unwrap_or_default();
    (pid, start, passkey.chars().take(LONGEST).collect())
}

struct Waits {
    name: Name,
    /// The window that is open for it.
    offer: Option<u64>,
    is_over: bool,
}

/// Everybody who waits for a click right now.
static WAITING: Mutex<Vec<Waits>> = Mutex::new(Vec::new());
/// Those that were over before anybody has started with them. The one message can overtake the thread of the other.
static OVER: Mutex<VecDeque<Name>> = Mutex::new(VecDeque::new());
const REMEMBERED: usize = 64;

/// A tab of one Firefox, and when it has opened a window without a click in the page.
type ByItself = ((i32, u64, i64), Instant);
static BY_THEMSELVES: Mutex<VecDeque<ByItself>> = Mutex::new(VecDeque::new());
/// So many of them in a minute. The window takes the keyboard, so a page that loads itself again and again could keep somebody from working.
const BY_ITSELF: usize = 3;
const MINUTE: Duration = Duration::from_secs(60);

fn waiting() -> MutexGuard<'static, Vec<Waits>> {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn over() -> MutexGuard<'static, VecDeque<Name>> {
    OVER.lock().unwrap_or_else(PoisonError::into_inner)
}

fn is_over_early(name: Name) {
    let mut over = over();
    over.push_back(name);
    if over.len() > REMEMBERED {
        over.pop_front();
    }
}

/// Whether a window may open for this page now. After a click in the page, always.
fn may_open(by: &Asker, asked: &FromPage) -> bool {
    if asked.clicked {
        return true;
    }
    // Firefox and not the messenger, because that ends whenever it has nothing to do.
    let firefox = by.who.programs.get(1).map(|one| (one.pid, one.start));
    let (pid, start) = firefox.unwrap_or_default();
    let tab = (pid, start, asked.page.tab);
    let mut all = BY_THEMSELVES.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|(_, at)| at.elapsed() < MINUTE);
    let may = all.iter().filter(|(other, _)| *other == tab).count() < BY_ITSELF;
    if may {
        all.push_back((tab, Instant::now()));
    }
    may
}

/// One question from its beginning to its end.
struct Question<'a> {
    core: &'a dyn Core,
    by: &'a Asker,
    asked: &'a FromPage,
    name: Name,
    site: String,
}

impl Question<'_> {
    fn new<'a>(
        core: &'a dyn Core,
        by: &'a Asker,
        asked: &'a FromPage,
        site: String,
    ) -> Question<'a> {
        let (name, all) = (name(by, &asked.passkey), name(by, ""));
        let mut waiting = waiting();
        let mut over = over();
        let is_over = over.iter().position(|other| *other == name);
        is_over.map(|at| over.remove(at));
        waiting.push(Waits {
            name: name.clone(),
            offer: None,
            is_over: is_over.is_some() || over.contains(&all),
        });
        Question {
            core,
            by,
            asked,
            name,
            site,
        }
    }

    fn is_over(&self) -> bool {
        waiting()
            .iter()
            .any(|one| one.name == self.name && one.is_over)
    }

    /// Shows these in a window in front of Firefox. A security key is always one of the ways, because Doma can't know what somebody has.
    fn choose(&self, mut choices: Vec<Choice>) -> Result<usize, End> {
        choices.push(Choice::new(What::AnotherWay));
        let last = choices.len() - 1;
        // Firefox has started the messenger, and the guard has looked at both.
        let firefox = self.by.who.programs.get(1).map_or(0, |one| one.pid);
        let is_new = choices.iter().any(|one| one.what == What::NewPasskey);
        let offer = Offer {
            isnt_on_phone: is_new && self.core.status().one_password != Standing::Off,
            ..Offer::new(Place::Window, firefox, &self.site, choices)
        };
        {
            let mut waiting = waiting();
            let own = waiting.iter_mut().find(|one| one.name == self.name);
            let own = own.ok_or(End::Refused(NOT_ALLOWED))?;
            // After unlocking, the second window is still the same question.
            if own.is_over || own.offer.is_none() && !may_open(self.by, self.asked) {
                return Err(End::Refused(NOT_ALLOWED));
            }
            // From here on, `enough` closes it, also before it has opened.
            own.offer = Some(offer.number);
        }
        match self.core.offer(offer) {
            _ if self.is_over() => Err(End::Refused(NOT_ALLOWED)),
            None => Err(End::Refused(NOT_ALLOWED)),
            Some(at) if at == last => Err(End::NotOurs),
            Some(at) => Ok(at),
        }
    }

    /// Whether anybody can look into the entries. While it is locked, it offers to open it: a page can't be told that there is nothing.
    fn opens(&self) -> Result<(), End> {
        match self.core.status().state {
            State::Open => return Ok(()),
            State::Opening => {}
            State::Locked | State::OtherPassword => {
                self.choose(vec![Choice::new(What::Unlock)])?;
                self.core.open_to_unlock();
            }
            // Nobody can say that there is a passkey, so a security key is all that helps.
            State::New | State::Damaged | State::Other => return Err(End::NotOurs),
        }
        let is_open = self.core.wait_open(false, Place::Window.patience());
        match is_open && !self.is_over() {
            true => Ok(()),
            false => Err(End::Refused(NOT_ALLOWED)),
        }
    }
}

impl Drop for Question<'_> {
    fn drop(&mut self) {
        waiting().retain(|one| one.name != self.name);
    }
}

/// The page doesn't wait any more. The window closes, and [`answer`] comes back.
pub fn enough(core: &dyn Core, by: &Asker, asked: &FromPage) {
    let name = name(by, &asked.passkey);
    let offer = {
        let mut waiting = waiting();
        let Some(one) = waiting.iter_mut().find(|one| one.name == name) else {
            return is_over_early(name);
        };
        one.is_over = true;
        one.offer
    };
    if let Some(offer) = offer {
        core.close(offer);
    }
}

/// This messenger has hung up, for example because Firefox has ended.
pub fn gone(core: &dyn Core, by: &Asker) {
    let (pid, start, _) = name(by, "");
    let of_it = |one: &&mut Waits| (one.name.0, one.name.1) == (pid, start);
    let offers: Vec<u64> = {
        let mut waiting = waiting();
        let all = waiting.iter_mut().filter(of_it);
        all.filter_map(|one| {
            one.is_over = true;
            one.offer
        })
        .collect()
    };
    offers.into_iter().for_each(|offer| core.close(offer));
    over().retain(|other| (other.0, other.1) != (pid, start));
    // Its last question may not have begun yet.
    is_over_early(name(by, ""));
}

// ---- What a page asks for ----

/// Whether a page may promise passkeys. While it is locked, too: a click opens it.
pub fn ready(core: &dyn Core, asked: &FromPage) -> ToPage {
    let is_there = |state| {
        matches!(
            state,
            State::Open | State::Opening | State::Locked | State::OtherPassword
        )
    };
    ToPage::Ready {
        number: asked.number,
        passkeys: !asked.is_driven && is_there(core.status().state),
    }
}

/// The answer to [`Ask::GetPasskey`] and [`Ask::CreatePasskey`]. Waits for the owner's click, so it needs a thread of its own. [`enough`] for
/// the same `passkey` closes the window, and then this comes back.
pub fn answer(core: &dyn Core, by: &Asker, asked: &FromPage) -> ToPage {
    let (credential, refused) = split(match asked.ask {
        _ if asked.is_driven || asked.page.is_in_another() => Err(End::NotOurs),
        Ask::GetPasskey => get(core, by, asked),
        Ask::CreatePasskey => create(core, by, asked),
        _ => Err(End::NotOurs),
    });
    ToPage::Answer {
        number: asked.number,
        credential,
        refused,
    }
}

fn split(result: Result<Value, End>) -> (Option<Value>, Option<String>) {
    match result {
        Ok(credential) => (Some(credential), None),
        Err(End::NotOurs) => (None, None),
        Err(End::Refused(why)) => (None, Some(why.into())),
    }
}

/// A passkey of an entry.
struct One {
    entry: Row,
    passkey: PasskeyRow,
}

/// The passkeys of this site. An entry that was deleted has none.
fn all_of(core: &dyn Core, site: &str) -> Vec<One> {
    let rows = core.rows().into_iter().filter(|row| row.deleted.is_none());
    let mut all: Vec<One> = rows
        .flat_map(|entry| {
            let own = entry.passkeys.iter().filter(|one| one.site == site);
            let own: Vec<PasskeyRow> = own.cloned().collect();
            own.into_iter().map(move |passkey| One {
                entry: entry.clone(),
                passkey,
            })
        })
        .collect();
    // The account that somebody has used last, and then the newest passkey.
    let order = |one: &One| {
        (
            one.entry.used.as_ref().map(|used| used.at),
            one.passkey.made,
        )
    };
    all.sort_by_key(|one| std::cmp::Reverse(order(one)));
    all
}

fn clean(name: &str) -> String {
    doma_guard::clean(name, LONGEST_NAME)
}

/// The rows of these. A site that forgets to say which ones it knows makes a second one for the same account, and the first one may be dead
/// there. Nothing is thrown away for that, so the day tells them apart, or the time if somebody has tried it again at once.
fn choices(all: &[One]) -> Vec<Choice> {
    const TIMES: [&str; 3] = ["%-d %B %Y", "%-d %B %Y, %H:%M", "%-d %B %Y, %H:%M:%S"];
    let zone = jiff::tz::TimeZone::system();
    let name = |one: &One| {
        let names = [&one.passkey.name, &one.entry.user, &one.entry.title];
        let name = names.into_iter().find(|name| !name.trim().is_empty());
        name.map_or("without a name".into(), |name| clean(name))
    };
    let time = |one: &One, how: &str| {
        let made = one.passkey.made.to_zoned_datetime(zone.clone());
        made.strftime(how).to_string()
    };
    let row = |one: &One| {
        let own = name(one);
        let is_twice = |how: &str| {
            let same = all.iter().filter(|other| name(other) == own);
            same.filter(|other| time(other, how) == time(one, how))
                .count()
                > 1
        };
        let own = match all.iter().filter(|other| name(other) == own).count() {
            1 => own,
            _ => {
                let how = TIMES.into_iter().find(|how| !is_twice(how));
                let from = format!(", from {}", time(one, how.unwrap_or(TIMES[2])));
                // If something has to go, then the end of the name, and never what tells the two apart.
                let left = LONGEST_ROW.saturating_sub(from.chars().count());
                doma_guard::clean(&own, left) + &from
            }
        };
        Choice::of(What::Passkey, &own)
    };
    all.iter().map(row).collect()
}

/// Those that this page can use. What somebody has put into the archive of 1Password is offered only if the site asks for this very one: then
/// they have typed the name of that account.
fn fitting(core: &dyn Core, options: &Options, site: &str) -> Vec<One> {
    let mut all = all_of(core, site);
    all.retain(|one| match one.entry.is_put_away() {
        true => options.names(&one.passkey.number),
        false => options.takes(&one.passkey.number),
    });
    all
}

fn get(core: &dyn Core, by: &Asker, asked: &FromPage) -> Result<Value, End> {
    let options = Options::read(&asked.options)?;
    let site = options.signs_in_at(&asked.page.origin)?;
    let question = Question::new(core, by, asked, site.clone());
    question.opens()?;
    let all = fitting(core, &options, &site);
    if all.is_empty() {
        return Err(End::NotOurs);
    }
    let at = question.choose(choices(&all))?;
    let one = all.get(at).ok_or(End::Refused(NOT_ALLOWED))?;
    signs_in(
        core,
        by,
        asked,
        &options,
        &one.entry.id,
        &one.passkey.number,
    )
}

/// Whether a passkey is somewhere else, too. One that was made after everything had arrived there for the last time isn't.
fn is_backed_up(core: &dyn Core, passkey: &Passkey) -> bool {
    matches!(core.status().travel, Travel::Together { last: Some(last), .. } if passkey.made < last)
}

/// After the click.
fn signs_in(
    core: &dyn Core,
    by: &Asker,
    asked: &FromPage,
    options: &Options,
    id: &Id,
    number: &str,
) -> Result<Value, End> {
    let site = options.signs_in_at(&asked.page.origin)?;
    let field = format!("{}{number}", field::PASSKEY);
    let values = core.click(by, id, &Use::Passkey { site }, &[&field]);
    let values = values.map_err(|_| End::Refused(NOT_ALLOWED))?;
    let (_, value) = values.first().ok_or(End::Refused(NOT_ALLOWED))?;
    let passkey: Passkey =
        serde_json::from_str(value.reveal()).map_err(|_| End::Refused(NOT_ALLOWED))?;
    let origin = &asked.page.origin;
    let is_backed_up = is_backed_up(core, &passkey);
    passkeys::get(options, origin, number, &passkey, is_backed_up).map_err(Into::into)
}

fn create(core: &dyn Core, by: &Asker, asked: &FromPage) -> Result<Value, End> {
    let options = Options::read(&asked.options)?;
    let site = options.makes_for(&asked.page.origin)?;
    if asked.mediation == "conditional" {
        // The page wants one without a word, because somebody has just signed in with a password. Doma never makes one without a click, and
        // the standard has this answer for that.
        return Err(End::Refused(NOT_ALLOWED));
    }
    let question = Question::new(core, by, asked, site.clone());
    question.opens()?;
    let all = all_of(core, &site);
    let there = all.iter().find(|one| options.knows(&one.passkey.number));
    if let Some(there) = there {
        let mut row = choices(std::slice::from_ref(there));
        row[0].what = What::HasPasskey;
        question.choose(row)?;
        return Err(End::Refused(THERE_IS_ONE));
    }
    let account = match clean(options.account()) {
        empty if empty.is_empty() => site.clone(),
        account => account,
    };
    question.choose(vec![Choice::of(What::NewPasskey, &account)])?;

    let origin = &asked.page.origin;
    let (number, passkey, answer) = passkeys::create(&options, origin, &account)?;
    let field = format!("{}{number}", field::PASSKEY);
    let mut text = Zeroizing::new(Vec::with_capacity(2048));
    serde_json::to_writer(&mut *text, &passkey).map_err(|_| End::Refused(NOT_SAVED))?;
    let text = String::from_utf8(std::mem::take(&mut *text));
    let value = Secret::new(text.map_err(|_| End::Refused(NOT_SAVED))?);

    let what = Use::NewPasskey { site: site.clone() };
    let kept = match account_of(core, &all, &options, &site, &account) {
        Some(id) => core.change(by, &id, vec![(field.clone(), Some(value.clone()))], &what),
        None => Err(Refusal::NoSuchEntry),
    };
    let kept = match kept {
        // There is none yet, or somebody has just erased it.
        Err(Refusal::NoSuchEntry) => {
            let host = doma_keys::host(origin);
            let website = match host.split_once(':').map_or(host, |(host, _)| host) == site {
                true => origin.clone(),
                false => format!("https://{site}"),
            };
            let new = NewEntry::new(Kind::Login, &site)
                .with(field::WEBSITE, &website)
                .with(field::USER, &account)
                .with_secret(&field, value);
            core.keep(by, new, false, &what, None).map(drop)
        }
        kept => kept,
    };
    match kept {
        Ok(()) => Ok(answer),
        Err(why) => {
            tracing::warn!("A new passkey couldn't be saved: {why}");
            Err(End::Refused(NOT_SAVED))
        }
    }
}

/// The login that this account has already: the one with a passkey for the same account, or the one with the same name at this site.
fn account_of(
    core: &dyn Core,
    all: &[One],
    options: &Options,
    site: &str,
    account: &str,
) -> Option<Id> {
    let user = options.user();
    // In the archive of 1Password it would be offered nowhere, and in a vault that is shared, others could delete it.
    let is_own = |row: &Row| !row.is_put_away() && row.shared.is_empty();
    let mut there = all.iter().filter(|one| is_own(&one.entry));
    if let Some(one) = there.find(|one| one.passkey.user == user) {
        return Some(one.entry.id.clone());
    }
    let fits = |row: &Row| {
        row.deleted.is_none()
            && is_own(row)
            && row.kind == Kind::Login
            && row.user.trim().eq_ignore_ascii_case(account)
            && row
                .websites
                .iter()
                .any(|one| passkeys::is_the_same(one, site))
    };
    core.rows().into_iter().find(fits).map(|row| row.id)
}

// ---- In the list at a field ----

/// Which passkey a row of the list stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    id: Id,
    number: String,
}

/// The passkeys for the list at this field, if its page waits for one. **Without that, no list may have any,** because a page that doesn't wait
/// can do nothing with it.
pub fn at_field(core: &dyn Core, asked: &FromPage) -> Vec<(Choice, Wanted)> {
    if asked.passkey.is_empty() || asked.is_driven || asked.page.is_in_another() {
        return Vec::new();
    }
    let options = Options::read(&asked.options);
    let site = options.and_then(|options| Ok((options.signs_in_at(&asked.page.origin)?, options)));
    let Ok((site, options)) = site else {
        return Vec::new();
    };
    let mut all = fitting(core, &options, &site);
    all.truncate(ROWS);
    let rows = choices(&all);
    let wanted = all.into_iter().map(|one| Wanted {
        id: one.entry.id,
        number: one.passkey.number,
    });
    rows.into_iter().zip(wanted).collect()
}

/// Somebody has clicked that row. The page that waits gets its answer.
pub fn chosen(core: &dyn Core, by: &Asker, asked: &FromPage, wanted: &Wanted) -> ToPage {
    let options = Options::read(&asked.options).map_err(End::from);
    let signed =
        options.and_then(|options| signs_in(core, by, asked, &options, &wanted.id, &wanted.number));
    let (credential, refused) = split(signed);
    // The page goes on waiting for a click in the list if this one came to nothing. Only an answer ends that.
    ToPage::Passkey {
        page: asked.page.clone(),
        passkey: asked.passkey.clone(),
        credential,
        refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::fake::{Fake, asker, chain};
    use doma_keys::firefox::Page;
    use doma_keys::{Event, Feed, Request, Role};
    use doma_keys_firefox::passkeys::site::Website;
    use serde_json::json;
    use std::thread;

    const SHOP: &str = "https://shop.example";

    /// The messenger below a Firefox, as the guard says it.
    fn firefox() -> Asker {
        chain(&[("doma-keys-firefox", false), ("firefox", false)])
    }

    /// One that no other test has.
    fn another_firefox(start: u64) -> Asker {
        let mut one = firefox();
        one.who.programs[0].start = start;
        one
    }

    fn asks(ask: Ask, origin: &str, options: Value) -> FromPage {
        FromPage {
            ask,
            number: 7,
            page: Page {
                tab: 2,
                document: Some("d-1".into()),
                origin: origin.into(),
                url: format!("{origin}/login"),
                top: format!("{origin}/login"),
                ..Page::default()
            },
            passkey: "p-1".into(),
            options,
            clicked: true,
            ..FromPage::default()
        }
    }

    fn credential(answer: ToPage) -> Value {
        match answer {
            ToPage::Answer {
                credential: Some(credential),
                ..
            }
            | ToPage::Passkey {
                credential: Some(credential),
                ..
            } => credential,
            other => panic!("{other:?}"),
        }
    }

    fn refused(answer: ToPage) -> Option<String> {
        match answer {
            ToPage::Answer {
                number: 7,
                credential: None,
                refused,
            } => refused,
            other => panic!("{other:?}"),
        }
    }

    fn words(keys: &Fake) -> Vec<String> {
        let offer = keys.offered().pop().unwrap();
        assert_eq!(offer.site, "shop.example");
        assert_eq!((offer.place, offer.firefox), (Place::Window, 101));
        offer.choices.iter().filter_map(Choice::words).collect()
    }

    /// Makes one at this site, with the click for it.
    fn make(keys: &Fake, shop: &mut Website, name: &str) -> Value {
        keys.will_click(Some(0));
        let asked = asks(Ask::CreatePasskey, SHOP, shop.wants_one(name));
        let made = credential(answer(keys, &firefox(), &asked));
        shop.registers(&made).unwrap();
        made
    }

    #[test]
    fn a_page_makes_a_passkey_and_signs_in_with_it() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        let made = make(&keys, &mut shop, "sam");
        assert_eq!(
            words(&keys),
            ["Make a passkey for sam", "Use a security key"]
        );
        let rows = keys.rows();
        let row = &rows[0];
        assert_eq!(
            (row.title.as_str(), row.user.as_str()),
            ("shop.example", "sam")
        );
        assert_eq!(row.websites, [SHOP]);
        assert_eq!(row.passkeys[0].number, made["id"]);
        assert_eq!(row.passkeys[0].user, "AQID");

        // Any of this site, and then this very one.
        for number in [&[][..], &[made["id"].as_str().unwrap()]] {
            keys.will_click(Some(0));
            let asked = asks(Ask::GetPasskey, SHOP, shop.asks(number));
            let got = credential(answer(&keys, &firefox(), &asked));
            assert_eq!(shop.signs_in(&got).unwrap(), "AQID");
            assert_eq!(words(&keys), ["Passkey: sam", "Use a security key"]);
        }
        let log = keys.logged();
        let said: Vec<&str> = log.iter().map(|line| line.program.as_str()).collect();
        let sign_in = "Passkey for shop.example";
        assert_eq!(said, ["New passkey for shop.example", sign_in, sign_in]);
        assert!(
            keys.asked().is_empty(),
            "the click is the answer, and nobody is asked again"
        );
    }

    #[test]
    fn a_passkey_goes_into_the_login_of_its_account() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        let login = |site: &str, user: &str| {
            keys.add(NewEntry::login(user, site, user, Secret::new("made-up")))
        };
        let other = login(SHOP, "sam-bot");
        login("https://bank.example", "sam@example.org");
        let own = login("https://login.shop.example/a", "Sam@example.org");
        make(&keys, &mut shop, "sam@example.org");
        let rows = keys.rows();
        assert_eq!(rows.len(), 3);
        let has: Vec<&Id> = rows
            .iter()
            .filter(|row| !row.passkeys.is_empty())
            .map(|row| &row.id)
            .collect();
        assert_eq!(has, [&own]);
        // The site calls the account something else now, and it is still the same one.
        make(&keys, &mut shop, "Sam");
        assert_eq!(keys.details(&own).unwrap().row.passkeys.len(), 2);
        assert!(keys.details(&other).unwrap().row.passkeys.is_empty());
        // Its password is still there.
        assert_eq!(
            keys.value(&own, field::PASSWORD).unwrap().reveal(),
            "made-up"
        );
    }

    #[test]
    fn a_passkey_never_goes_where_others_can_delete_it() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        // Somebody in a shared vault of 1Password has put an item there that looks like the owner's.
        let theirs = NewEntry::login("Shop", SHOP, "sam", Secret::new("made-up"));
        let theirs = keys.add(theirs.with(field::SHARED, "Team"));
        make(&keys, &mut shop, "sam");
        assert!(keys.details(&theirs).unwrap().row.passkeys.is_empty());
        assert_eq!(keys.rows().len(), 2);
    }

    #[test]
    fn two_for_the_same_account_are_told_apart_by_their_day() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        make(&keys, &mut shop, "sam");
        make(&keys, &mut shop, "sam");
        keys.will_click(Some(1));
        let asked = asks(Ask::GetPasskey, SHOP, shop.asks(&[]));
        let got = credential(answer(&keys, &firefox(), &asked));
        shop.signs_in(&got).unwrap();
        let words = words(&keys);
        assert_eq!(words.len(), 3);
        assert!(words[0].starts_with("Passkey: sam, from "), "{words:?}");
    }

    #[test]
    fn a_second_copy_is_refused_and_only_after_a_click() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        let made = make(&keys, &mut shop, "sam");
        let mut again = shop.wants_one("sam");
        again["excludeCredentials"] = json!([{ "type": "public-key", "id": made["id"] }]);
        let asked = asks(Ask::CreatePasskey, SHOP, again);
        // Closed: the page doesn't hear that there is one.
        keys.will_click(None);
        let closed = refused(answer(&keys, &firefox(), &asked));
        assert_eq!(closed.as_deref(), Some("NotAllowedError"));
        assert_eq!(
            words(&keys),
            ["There is a passkey for sam", "Use a security key"]
        );
        keys.will_click(Some(0));
        let clicked = refused(answer(&keys, &firefox(), &asked));
        assert_eq!(clicked.as_deref(), Some("InvalidStateError"));
        // A security key can still be a second one.
        keys.will_click(Some(1));
        assert_eq!(refused(answer(&keys, &firefox(), &asked)), None);
        assert_eq!(keys.rows()[0].passkeys.len(), 1);
    }

    #[test]
    fn whatever_isnt_for_doma_goes_on_to_firefox_without_a_window() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        make(&keys, &mut shop, "sam");
        let before = keys.offered().len();
        let hands_on = |asked: FromPage| {
            assert_eq!(
                refused(answer(&keys, &firefox(), &asked)),
                None,
                "{asked:?}"
            );
            assert_eq!(keys.offered().len(), before, "{asked:?}");
        };
        // Another site asks for it, and for one of its own that nobody has.
        hands_on(asks(
            Ask::GetPasskey,
            "https://news.example",
            shop.asks(&[]),
        ));
        hands_on(asks(
            Ask::CreatePasskey,
            "https://news.example",
            shop.wants_one("sam"),
        ));
        hands_on(asks(
            Ask::GetPasskey,
            "https://news.example",
            json!({ "challenge": "AAAA" }),
        ));
        // The site means a key that somebody plugs in.
        hands_on(asks(Ask::GetPasskey, SHOP, shop.asks(&["AQID"])));
        // A frame, somebody who clicks by a program, and nonsense.
        let mut frame = asks(Ask::GetPasskey, SHOP, shop.asks(&[]));
        frame.page.top = "https://news.example/".into();
        hands_on(frame);
        let mut driven = asks(Ask::GetPasskey, SHOP, shop.asks(&[]));
        driven.is_driven = true;
        hands_on(driven);
        for odd in [
            json!(null),
            json!([1]),
            json!({}),
            json!({ "challenge": 7 }),
        ] {
            hands_on(asks(Ask::GetPasskey, SHOP, odd.clone()));
            hands_on(asks(Ask::CreatePasskey, SHOP, odd));
        }
        hands_on(asks(Ask::Sent, SHOP, shop.asks(&[])));
    }

    #[test]
    fn nobody_makes_one_without_a_click() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        let mut asked = asks(Ask::CreatePasskey, SHOP, shop.wants_one("sam"));
        keys.will_click(None);
        let closed = refused(answer(&keys, &firefox(), &asked));
        assert_eq!(closed.as_deref(), Some("NotAllowedError"));
        asked.mediation = "conditional".into();
        let quietly = refused(answer(&keys, &firefox(), &asked));
        assert_eq!(quietly.as_deref(), Some("NotAllowedError"));
        assert_eq!((keys.offered().len(), keys.rows().len()), (1, 0));
    }

    /// The desk: gives the next list that it is told to show.
    fn shown(desk: &Feed) -> Offer {
        loop {
            match desk.next().unwrap() {
                Event::Offer(offer) => return offer,
                _ => continue,
            }
        }
    }

    #[test]
    fn a_page_that_stops_waiting_closes_the_window() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        let desk = keys.desk(Vec::new());
        let asked = asks(Ask::CreatePasskey, SHOP, shop.wants_one("sam"));
        let start = |keys: &Fake, asked: &FromPage| {
            let (keys, asked) = (keys.clone(), asked.clone());
            thread::spawn(move || answer(&keys, &another_firefox(78), &asked))
        };
        let gone = |number: u64| loop {
            if let Event::Gone { offer } = desk.next().unwrap() {
                return assert_eq!(offer, number);
            }
        };
        let page = start(&keys, &asked);
        let offer = shown(&desk);
        // Another page can't close it, and neither can the same page of another Firefox.
        let other = FromPage {
            passkey: "p-2".into(),
            ..asked.clone()
        };
        enough(&keys, &another_firefox(78), &other);
        enough(&keys, &asker(Role::Program), &asked);
        assert!(!page.is_finished());
        enough(&keys, &another_firefox(78), &asked);
        gone(offer.number);
        assert_eq!(
            refused(page.join().unwrap()).as_deref(),
            Some("NotAllowedError")
        );

        // The word that it is enough comes first.
        let early = FromPage {
            passkey: "p-3".into(),
            ..asked.clone()
        };
        enough(&keys, &another_firefox(78), &early);
        let before = keys.offered().len();
        assert_eq!(
            refused(answer(&keys, &another_firefox(78), &early)).as_deref(),
            Some("NotAllowedError")
        );
        assert_eq!(keys.offered().len(), before);

        // Firefox ends.
        let page = start(&keys, &asked);
        let offer = shown(&desk);
        super::gone(&keys, &another_firefox(78));
        gone(offer.number);
        assert_eq!(
            refused(page.join().unwrap()).as_deref(),
            Some("NotAllowedError")
        );
        assert!(keys.rows().is_empty());
        assert!(
            waiting()
                .iter()
                .all(|one| one.name.0 != 100 || one.name.2 != "p-1")
        );
    }

    #[test]
    fn while_it_is_locked_a_click_opens_it_first() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        make(&keys, &mut shop, "sam");
        keys.set_state(State::Locked);
        let ready = |keys: &Fake| super::ready(keys, &FromPage::default());
        assert_eq!(
            ready(&keys),
            ToPage::Ready {
                number: 0,
                passkeys: true
            }
        );
        // It isn't opened: the page hears nothing about what is in there.
        keys.will_click(Some(0));
        let asked = asks(Ask::GetPasskey, SHOP, shop.asks(&[]));
        assert_eq!(
            refused(answer(&keys, &firefox(), &asked)).as_deref(),
            Some("NotAllowedError")
        );
        assert_eq!(words(&keys), ["Unlock Doma Keys...", "Use a security key"]);

        let desk = keys.desk(Vec::new());
        let page = {
            let (keys, asked) = (keys.clone(), asked.clone());
            thread::spawn(move || answer(&keys, &firefox(), &asked))
        };
        let unlock = shown(&desk);
        // The password, in the window that opens.
        keys.set_state(State::Open);
        let click = |offer: Offer| {
            let chosen = Request::Chosen {
                offer: offer.number,
                row: Some(0),
            };
            keys.more(&asker(Role::Desk), chosen).unwrap()
        };
        click(unlock);
        click(shown(&desk));
        shop.signs_in(&credential(page.join().unwrap())).unwrap();

        for state in [State::New, State::Damaged, State::Other] {
            keys.set_state(state);
            assert_eq!(
                ready(&keys),
                ToPage::Ready {
                    number: 0,
                    passkeys: false
                }
            );
            assert_eq!(refused(answer(&keys, &firefox(), &asked)), None);
        }
    }

    #[test]
    fn a_passkey_that_isnt_saved_is_never_shown_to_the_page() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        let desk = keys.desk(Vec::new());
        let asked = asks(Ask::CreatePasskey, SHOP, shop.wants_one("sam"));
        let page = {
            let keys = keys.clone();
            thread::spawn(move || answer(&keys, &firefox(), &asked))
        };
        let offer = shown(&desk);
        // The screen locks right before the click.
        keys.set_state(State::Locked);
        let chosen = Request::Chosen {
            offer: offer.number,
            row: Some(0),
        };
        keys.more(&asker(Role::Desk), chosen).unwrap();
        assert_eq!(
            refused(page.join().unwrap()).as_deref(),
            Some("UnknownError")
        );
        keys.set_state(State::Open);
        assert!(keys.rows().is_empty());
    }

    #[test]
    fn a_page_that_waits_gets_its_passkey_from_the_list_at_a_field() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        make(&keys, &mut shop, "sam");
        let mut asked = asks(Ask::Field, SHOP, shop.asks(&[]));
        let rows = at_field(&keys, &asked);
        let (choice, wanted) = &rows[0];
        assert_eq!(
            (rows.len(), choice.words().unwrap().as_str()),
            (1, "Passkey: sam")
        );
        let got = chosen(&keys, &firefox(), &asked, wanted);
        assert!(
            matches!(&got, ToPage::Passkey { page, passkey, .. } if page.tab == 2 && passkey == "p-1")
        );
        shop.signs_in(&credential(got)).unwrap();

        // Somebody changes the question between the list and the click.
        let mut other = asked.clone();
        other.page.origin = "https://news.example".into();
        other.page.top = "https://news.example/".into();
        let got = chosen(&keys, &firefox(), &other, wanted);
        assert!(matches!(
            got,
            ToPage::Passkey {
                credential: None,
                ..
            }
        ));
        assert!(at_field(&keys, &other).is_empty());

        // No page waits, so there is no row that would do nothing.
        asked.passkey.clear();
        assert!(at_field(&keys, &asked).is_empty());
    }

    #[test]
    fn what_was_deleted_signs_nobody_in() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        make(&keys, &mut shop, "sam");
        let id = keys.rows()[0].id.clone();
        keys.delete(&asker(Role::Window), &[id]).unwrap();
        let asked = asks(Ask::GetPasskey, SHOP, shop.asks(&[]));
        assert_eq!(refused(answer(&keys, &firefox(), &asked)), None);
        assert_eq!(keys.offered().len(), 1);
    }

    #[test]
    fn names_of_a_page_are_cleaned_and_no_key_shows_itself() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        let long = format!("sam\n\u{202e}{}", "x".repeat(400));
        make(&keys, &mut shop, &long);
        let row = keys.rows().remove(0);
        assert!(row.user.chars().count() <= LONGEST_NAME && !row.user.contains(['\n', '\u{202e}']));
        let passkey = &row.passkeys[0];
        assert_eq!(passkey.name, row.user);
        let value = keys
            .value(&row.id, &format!("passkey/{}", passkey.number))
            .unwrap();
        let key = serde_json::from_str::<Passkey>(value.reveal()).unwrap().key;
        let seen = format!("{row:?}{:?}{:?}", keys.logged(), keys.offered());
        assert!(!key.is_empty() && !seen.contains(key.reveal()));
        // Without a name, it goes by its site.
        let mut nobody = shop.wants_one("");
        nobody["user"] = json!({ "id": "BAUG", "name": " ", "displayName": "" });
        keys.will_click(Some(0));
        answer(&keys, &firefox(), &asks(Ask::CreatePasskey, SHOP, nobody));
        assert_eq!(words(&keys)[0], "Make a passkey for shop.example");
    }

    /// Whether the site hears that it is on another computer, too.
    fn is_said_to_travel(credential: &Value) -> bool {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        let data = credential["response"]["authenticatorData"].as_str();
        URL_SAFE_NO_PAD.decode(data.unwrap()).unwrap()[32] & 0x10 != 0
    }

    #[test]
    fn a_site_hears_of_a_copy_only_once_there_is_one() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        let had = |seconds: i64, waits| Travel::Together {
            last: Some(jiff::Timestamp::now() + jiff::Span::new().seconds(seconds)),
            waits,
        };
        let mut signs_in = |keys: &Fake| {
            keys.will_click(Some(0));
            let asked = asks(Ask::GetPasskey, SHOP, shop.asks(&[]));
            is_said_to_travel(&credential(answer(keys, &firefox(), &asked)))
        };
        // Everything has arrived there but for the one that is made right now. A site could offer to take the password away for that.
        keys.set_travel(had(-1, false));
        let mut other = Website::new(SHOP, "shop.example");
        assert!(!is_said_to_travel(&make(&keys, &mut other, "sam")));
        assert!(!signs_in(&keys), "it hasn't left yet");
        keys.set_travel(had(1, false));
        assert!(signs_in(&keys));
        // Something else is on its way.
        keys.set_travel(had(1, true));
        assert!(signs_in(&keys));
        keys.set_travel(Travel::NoWords);
        assert!(!signs_in(&keys));
    }

    #[test]
    fn what_is_in_the_archive_of_1password_is_offered_only_by_its_number() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        make(&keys, &mut shop, "sam");
        let old = keys.rows().remove(0);
        let archived = Secret::new(doma_keys::one_password::ARCHIVED);
        let goes = vec![(field::TAG.to_owned(), Some(archived))];
        let what = Use::Change { fields: Vec::new() };
        keys.change(&asker(Role::Window), &old.id, goes, &what)
            .unwrap();
        // Neither in a window nor in the list, as with its password.
        let any = asks(Ask::GetPasskey, SHOP, shop.asks(&[]));
        assert_eq!(refused(answer(&keys, &firefox(), &any)), None);
        assert_eq!(keys.offered().len(), 1);
        assert!(at_field(&keys, &any).is_empty());
        // Somebody has typed the name, and the site wants this very one.
        let number = old.passkeys[0].number.clone();
        keys.will_click(Some(0));
        let own = asks(Ask::GetPasskey, SHOP, shop.asks(&[&number]));
        shop.signs_in(&credential(answer(&keys, &firefox(), &own)))
            .unwrap();
        // A new one doesn't go in there, or nobody would find it.
        make(&keys, &mut shop, "sam");
        assert_eq!(keys.details(&old.id).unwrap().row.passkeys.len(), 1);
        assert_eq!(at_field(&keys, &any).len(), 1);
    }

    #[test]
    fn two_from_the_same_day_are_told_apart_too() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        let there = |name: &str, times: &[&str]| {
            let new = NewEntry::new(Kind::Login, name).with(field::WEBSITE, SHOP);
            let add = |new: NewEntry, time: &&str| {
                let passkey = Passkey {
                    site: "shop.example".into(),
                    user: "AQID".into(),
                    name: name.into(),
                    key: Secret::new("AQID"),
                    made: time.parse().unwrap(),
                };
                let text = serde_json::to_string(&passkey).unwrap();
                new.with_secret(
                    &format!("{}{name}{time}", field::PASSKEY),
                    Secret::new(text),
                )
            };
            keys.add(times.iter().fold(new, add));
        };
        // The site has lost the first one, or the page was closed too early, and somebody tries again at once.
        there("sam", &["2026-12-30T10:05:10Z", "2026-12-30T10:05:40Z"]);
        there("sam-bot", &["2026-12-30T10:05:10Z", "2026-12-30T11:09:10Z"]);
        let long = "sam.with.a.very.long.name.that.goes.on.and.on@mail.department.example.org";
        there(long, &["2026-12-28T10:05:10Z", "2026-12-30T11:09:10Z"]);
        let asked = asks(Ask::Field, SHOP, shop.asks(&[]));
        let rows = at_field(&keys, &asked);
        let mut words: Vec<String> = rows.iter().filter_map(|(row, _)| row.words()).collect();
        assert_eq!(words.len(), 6);
        words.sort();
        words.dedup();
        assert_eq!(words.len(), 6, "{words:?}");
        // As short as it can be: the day, the time, and only then the seconds.
        let count = |fits: &dyn Fn(&str) -> bool| words.iter().filter(|one| fits(one)).count();
        assert_eq!(count(&|one| one.ends_with("December 2026")), 2, "{words:?}");
        assert_eq!(count(&|one| one.matches(':').count() == 2), 2, "{words:?}");
        assert_eq!(count(&|one| one.matches(':').count() == 3), 2, "{words:?}");
    }

    #[test]
    fn nobody_is_locked_out_by_having_many_accounts() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        for at in 0..20 {
            let mut one = shop.wants_one(&format!("sam-{at}"));
            one["user"]["id"] = json!(format!("AAA{}", char::from(b'A' + at)));
            keys.will_click(Some(0));
            shop.registers(&credential(answer(
                &keys,
                &firefox(),
                &asks(Ask::CreatePasskey, SHOP, one),
            )))
            .unwrap();
        }
        keys.will_click(None);
        answer(
            &keys,
            &firefox(),
            &asks(Ask::GetPasskey, SHOP, shop.asks(&[])),
        );
        assert_eq!(words(&keys).len(), 21);
        // The list at a field is no longer than the display.
        let field = asks(Ask::Field, SHOP, shop.asks(&[]));
        assert_eq!(at_field(&keys, &field).len(), ROWS);
    }

    #[test]
    fn a_page_that_loads_itself_again_and_again_cant_keep_somebody_busy() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        let mut asked = asks(Ask::CreatePasskey, SHOP, shop.wants_one("sam"));
        (asked.page.tab, asked.clicked) = (71, false);
        let windows = |asked: &FromPage| {
            let before = keys.offered().len();
            keys.will_click(None);
            let no = refused(answer(&keys, &firefox(), asked));
            assert_eq!(no.as_deref(), Some("NotAllowedError"));
            keys.offered().len() - before
        };
        let times: Vec<usize> = (0..5).map(|_| windows(&asked)).collect();
        assert_eq!(times, [1, 1, 1, 0, 0]);
        // From another site in the same tab, too.
        let mut other = asks(
            Ask::CreatePasskey,
            "https://news.example",
            shop.wants_one("sam"),
        );
        other.options["rp"]["id"] = json!("news.example");
        (other.page.tab, other.clicked) = (71, false);
        assert_eq!(windows(&other), 0);
        // Whoever clicks there wants it, and nobody else has to wait.
        asked.clicked = true;
        assert_eq!(windows(&asked), 1);
        (asked.page.tab, asked.clicked) = (72, false);
        assert_eq!(windows(&asked), 1);
    }

    #[test]
    fn nothing_opens_for_a_firefox_that_has_gone_meanwhile() {
        let (keys, mut shop) = (Fake::new(), Website::new(SHOP, "shop.example"));
        let gone_one = another_firefox(77);
        // Its last message has started a thread that comes too late.
        super::gone(&keys, &gone_one);
        keys.will_click(Some(0));
        let asked = asks(Ask::CreatePasskey, SHOP, shop.wants_one("sam"));
        let late = refused(answer(&keys, &gone_one, &asked));
        assert_eq!(late.as_deref(), Some("NotAllowedError"));
        assert!(keys.offered().is_empty() && keys.rows().is_empty());
    }

    #[test]
    fn nobody_can_fill_the_memory_with_numbers() {
        let keys = Fake::new();
        let mut asked = asks(Ask::Enough, SHOP, json!({}));
        asked.passkey = "x".repeat(1_000_000);
        for _ in 0..REMEMBERED {
            enough(&keys, &firefox(), &asked);
        }
        let kept: usize = over().iter().map(|(_, _, name)| name.len()).sum();
        assert!(kept < 100_000, "{kept} bytes");
    }
}
