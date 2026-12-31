//! What Doma Keys shows on the desktop: the list at a field of Firefox, the window about a passkey, and the balloon after a sign-in. It never
//! has a value: it shows names, and says to the service which row was clicked.
//!
//! | File | What it does |
//! | --- | --- |
//! | `list.rs` | Where the list goes, and what is in it |
//! | `passkey.rs` | The window about a passkey |
//! | `balloon.rs` | The balloon, which goes through Doma's notifications |
//! | `link.rs` | Talks to the service, and lends it the session bus and the files of oo7 |
//!
//! **The click in here is the consent.** So:
//!
//! - It only shows something for the window that somebody works in, if that belongs to the Firefox that asks. There is one exception: whoever has
//!   unlocked Doma Keys for a page that wants a passkey still sees the window of Doma Keys, and gets the passkeys for that page.
//! - Nothing counts in the first half second, or somebody who is typing or clicking could hit something that they haven't seen yet.
//! - The keys of the list come from the compositor. Neither there nor in the window about a passkey does a keyboard or a mouse count that a
//!   program has made (`compositor/src/desktop/list.rs`).

pub mod balloon;
pub mod link;
pub mod list;
pub mod passkey;

use doma_ask::guard::Wait;
use doma_desktop::{Front, ListKey, ToCompositor, ToProgram};
use doma_keys::firefox::{Offer, Place, What as Row};
use doma_keys::one_password::Standing;
use doma_keys::window::{Page, Place as Goes};
use doma_toolkit::{App, AppInfo, Cx, Event, View, ViewCx, What, WindowSpec};
use link::Link;
use list::List;
use passkey::Passkey;
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "keys-desk",
    name: "Doma Keys",
};

/// So long, nothing counts.
const FIRST: Duration = Duration::from_millis(500);
/// An older desktop doesn't say what is in front.
const ANSWERS: Duration = Duration::from_secs(5);

/// The question to the desktop whether somebody has the window of Doma Keys in front already. Offers count from 1.
const IS_LOOKING: u64 = u64::MAX;

/// A finished build has no switches for tests.
const IS_A_TRIAL: bool = cfg!(debug_assertions);

pub enum Msg {
    /// The service says something.
    Keys(doma_keys::Event),
    /// It has gone, and with it everything that waited.
    Gone,
    /// The desktop hasn't said where this one goes.
    Late(u64),
    /// This one has been there long enough for a click.
    Seen(u64),
    /// Somebody has clicked in the balloon, or closed it.
    Balloon(u64, Option<usize>),
    /// The same for the balloon about 1Password.
    OnePassword(bool),
    /// The time for unlocking Doma Keys for this one is over.
    Unlocked(u64),
    /// The window about a passkey has been there for a moment.
    Looked(Wait),
    /// The service knows what was clicked.
    Said,
}

/// Something that shows. Only one at a time, because there is only one keyboard.
struct Shown {
    offer: Offer,
    /// Somebody has had the time to see it.
    is_seen: bool,
    how: How,
}

enum How {
    List(List),
    Passkey(Passkey),
}

pub struct Desk {
    link: Link,
    /// What the next answer of the desktop is about.
    waits: Option<Offer>,
    shown: Option<Shown>,
    /// Somebody unlocks Doma Keys for a passkey at the site of this offer, in the same Firefox.
    unlocks: Option<Offer>,
    balloon: Option<balloon::Balloon>,
    needs_you: NeedsYou,
}

/// 1Password waits for something that only the owner can say, such as whether so many deletions are right. **One balloon says so, once,**
/// until everything is the same again. It looks every two minutes, and nobody wants to hear that each time.
#[derive(Default)]
enum NeedsYou {
    #[default]
    No,
    /// The desktop is asked what is in front.
    Asks,
    Shows {
        /// The balloon goes with it.
        _closes: balloon::Closes,
    },
    /// Somebody has seen it, or has the window open.
    Said,
}

impl Desk {
    /// With the service of this computer.
    pub fn start(cx: &mut Cx<Msg>) -> Desk {
        let link = Link::of_this_computer();
        link.listen(cx.sender());
        Desk::new(link)
    }

    pub fn new(link: Link) -> Desk {
        Desk {
            link,
            waits: None,
            shown: None,
            unlocks: None,
            balloon: None,
            needs_you: NeedsYou::No,
        }
    }

    fn hears_of_1password(&mut self, standing: Standing, cx: &mut Cx<Msg>) {
        match (standing, &self.needs_you) {
            (Standing::WantsYou, NeedsYou::No) => {
                self.needs_you = NeedsYou::Asks;
                cx.desktop(ToCompositor::Front {
                    request: IS_LOOKING,
                });
                cx.after(ANSWERS, Msg::Late(IS_LOOKING));
            }
            // The balloon goes with it.
            (Standing::Same | Standing::Off, _) => self.needs_you = NeedsYou::No,
            _ => {}
        }
    }

    /// Whoever has the window in front sees it there.
    fn says_that_1password_waits(&mut self, front: Option<&Front>, cx: &mut Cx<Msg>) {
        if !matches!(self.needs_you, NeedsYou::Asks) {
            return;
        }
        let window = front.and_then(|front| front.window.as_ref());
        self.needs_you = match window.is_some_and(|window| window.app == doma_keys::window::APP) {
            true => NeedsYou::Said,
            false => NeedsYou::Shows {
                _closes: balloon::needs_you(cx),
            },
        };
    }

    fn says(&self, offer: u64, row: Option<usize>, cx: &mut Cx<Msg>) {
        let link = self.link.clone();
        cx.work(move || {
            link.chosen(offer, row);
            Msg::Said
        });
    }

    /// Takes the list away. `row` is what was chosen in it.
    fn close(&mut self, row: Option<usize>, cx: &mut Cx<Msg>) {
        if let Some(waits) = self.waits.take() {
            self.says(waits.number, None, cx);
        }
        if let Some(shown) = self.shown.take() {
            tracing::debug!("The list closes with {row:?}.");
            self.says(shown.offer.number, row, cx);
        }
    }

    /// Somebody has clicked, or pressed Enter.
    fn choose(&mut self, row: Option<usize>, cx: &mut Cx<Msg>) {
        let is_seen = self.shown.as_ref().is_some_and(|shown| shown.is_seen);
        if row.is_none() || is_seen {
            self.close(row, cx);
        }
    }

    fn keys(&mut self, event: doma_keys::Event, cx: &mut Cx<Msg>) {
        use doma_keys::Event;
        if let Event::Offer(offer) = &event {
            // Nobody's names.
            tracing::debug!(
                "A list with {} rows, {:?}.",
                offer.choices.len(),
                offer.place
            );
        }
        match event {
            Event::Offer(offer) => match offer.place {
                Place::Balloon => {
                    if let Some(old) = self.balloon.replace(balloon::show(&offer, cx)) {
                        self.says(old.offer, None, cx);
                    }
                }
                Place::Field(_) | Place::Pointer | Place::Window => {
                    self.close(None, cx);
                    let request = offer.number;
                    cx.desktop(ToCompositor::Front { request });
                    cx.after(ANSWERS, Msg::Late(request));
                    self.waits = Some(offer);
                }
                Place::Other => self.says(offer.number, None, cx),
            },
            Event::Rows { offer, more } => {
                let waits = self.waits.iter_mut();
                let shown = self.shown.iter_mut().map(|shown| &mut shown.offer);
                let mut all = waits.chain(shown);
                let is_over = more.is_empty();
                if let Some(open) = all.find(|open| open.number == offer) {
                    open.choices.extend(more);
                }
                let shown = self.shown.as_mut();
                if let Some(shown) = shown.filter(|shown| shown.offer.number == offer)
                    && let How::List(list) = &mut shown.how
                {
                    list.is_over |= is_over;
                    list.widens(&shown.offer);
                    // The first one that somebody could choose. They have to see it before it counts, as a new list.
                    if list.marks_first(&shown.offer) {
                        shown.is_seen = false;
                        cx.after(FIRST, Msg::Seen(offer));
                    }
                }
            }
            Event::Gone { offer } => {
                self.waits.take_if(|waits| waits.number == offer);
                self.shown.take_if(|shown| shown.offer.number == offer);
                self.balloon.take_if(|balloon| balloon.offer == offer);
            }
            Event::Open { unlocks: true, .. } => self.link.open(Goes::page(Page::Unlock), cx),
            Event::Open { id, .. } => {
                self.link.open(id.map(Goes::entry).unwrap_or_default(), cx);
            }
            Event::Unanswered { said } => balloon::unanswered(said, cx),
            Event::NotSaved { said } => balloon::not_saved(said, cx),
            Event::Status(status) if !status.is_open() => {
                // One that leads to unlocking stays.
                let leads = |shown: &Shown| {
                    let mut choices = shown.offer.choices.iter();
                    choices.any(|choice| choice.what == Row::Unlock)
                };
                if self.shown.as_ref().is_some_and(|shown| !leads(shown)) {
                    self.close(None, cx);
                }
                if let Some(balloon) = self.balloon.take() {
                    self.says(balloon.offer, None, cx);
                }
            }
            Event::Status(status) => self.hears_of_1password(status.one_password, cx),
            _ => {}
        }
    }

    /// The desktop says what is in front.
    fn is_in_front(&mut self, front: &Front, cx: &mut Cx<Msg>) {
        let Some(offer) = self.waits.take() else {
            return;
        };
        let window = front.window.as_ref().and_then(|window| window.pid);
        // `doma-fake keys-wish` has no Firefox.
        let is_wish = IS_A_TRIAL && offer.firefox == 0;
        let is_theirs = window.is_some_and(|pid| list::is_below(pid as i32, offer.firefox));
        let unlocked = self.unlocks.take();
        let goes_on = offer.place == Place::Window
            && unlocked.is_some_and(|one| one.firefox == offer.firefox && one.site == offer.site);
        if !is_theirs && !is_wish && !goes_on {
            tracing::warn!("A Firefox that nobody works in wanted to show a list.");
            return self.says(offer.number, None, cx);
        }
        let how = match List::at(&offer, front) {
            Some(list) => How::List(list),
            None => How::Passkey(Passkey::new(offer.clone(), cx, Msg::Looked)),
        };
        let number = offer.number;
        self.shown = Some(Shown {
            how,
            is_seen: false,
            offer,
        });
        cx.after(FIRST, Msg::Seen(number));
    }
}

impl App for Desk {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let shown = self.shown.iter();
        let window = shown.map(|shown| match &shown.how {
            How::List(list) => list.window(),
            How::Passkey(window) => window.window(),
        });
        window.collect()
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        match &self.shown {
            Some(shown) => match &shown.how {
                How::List(list) => list.view(&shown.offer),
                How::Passkey(window) => window.view(cx),
            },
            None => View::new(),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let Some(shown) = &mut self.shown else { return };
        let list = match &mut shown.how {
            How::List(list) => list,
            // It waits before the first click by itself, because it takes the keyboard.
            How::Passkey(window) => {
                if let Some(row) = window.event(&event, cx, Msg::Looked) {
                    let offer = &shown.offer;
                    let choice = row.and_then(|row| offer.choices.get(row));
                    let unlocks = choice.is_some_and(|choice| choice.what == Row::Unlock);
                    self.unlocks = unlocks.then(|| offer.clone());
                    if unlocks {
                        // So long, the page waits for it. After that, nobody expects a window in front of what they are doing.
                        let number = offer.number;
                        cx.after(Place::Window.patience(), Msg::Unlocked(number));
                    }
                    self.close(row, cx);
                }
                return;
            }
        };
        let row = list::row_of(&event.id);
        match event.what {
            What::Activate if row.is_some() => self.choose(row, cx),
            What::Hover(true) if row.is_some() => list.at = row,
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Keys(event) => self.keys(event, cx),
            Msg::Gone => {
                self.waits = None;
                self.shown = None;
                self.balloon = None;
                // The next service says how it is.
                self.needs_you = NeedsYou::No;
            }
            Msg::Late(IS_LOOKING) => self.says_that_1password_waits(None, cx),
            Msg::OnePassword(is_clicked) => {
                self.needs_you = NeedsYou::Said;
                if is_clicked {
                    self.link.open(Goes::page(Page::OnePassword), cx);
                }
            }
            Msg::Late(number) => {
                if self.waits.take_if(|waits| waits.number == number).is_some() {
                    self.says(number, None, cx);
                }
            }
            Msg::Seen(number) => {
                if let Some(shown) = self
                    .shown
                    .as_mut()
                    .filter(|shown| shown.offer.number == number)
                {
                    shown.is_seen = true;
                }
            }
            Msg::Balloon(offer, row) => {
                tracing::debug!("The balloon ends with {row:?}.");
                if self
                    .balloon
                    .take_if(|balloon| balloon.offer == offer)
                    .is_some()
                {
                    self.says(offer, row, cx);
                }
            }
            Msg::Looked(wait) => {
                if let Some(shown) = &mut self.shown
                    && let How::Passkey(window) = &mut shown.how
                {
                    window.looked(wait, cx, Msg::Looked);
                }
            }
            Msg::Unlocked(number) => {
                self.unlocks.take_if(|unlocks| unlocks.number == number);
            }
            Msg::Said => {}
        }
    }

    fn desktop(&mut self, line: &ToProgram, cx: &mut Cx<Msg>) {
        match line {
            ToProgram::Done(done) if done.request == IS_LOOKING => {
                let front = done.result.clone().filter(|_| done.ok);
                let front = front.and_then(|front| serde_json::from_value::<Front>(front).ok());
                self.says_that_1password_waits(front.as_ref(), cx);
            }
            ToProgram::Done(done) => {
                let is_ours = |waits: &Offer| waits.number == done.request;
                if !self.waits.as_ref().is_some_and(is_ours) {
                    return;
                }
                let front = done.result.clone().filter(|_| done.ok);
                match front.and_then(|front| serde_json::from_value(front).ok()) {
                    Some(front) => self.is_in_front(&front, cx),
                    None => self.close(None, cx),
                }
            }
            ToProgram::ListKey { key } => {
                tracing::debug!("The list gets {key:?}.");
                let Some(shown) = &mut self.shown else { return };
                let How::List(list) = &mut shown.how else {
                    return;
                };
                match key {
                    ListKey::Up => list.go(&shown.offer, -1),
                    ListKey::Down => list.go(&shown.offer, 1),
                    // With nothing to choose yet, it closes, and Firefox has the next one.
                    ListKey::Enter => {
                        let row = list.at;
                        self.choose(row, cx);
                    }
                    ListKey::Escape => {
                        let mut choices = shown.offer.choices.iter();
                        let row = choices.position(|choice| choice.what == Row::NotNow);
                        self.close(row, cx);
                    }
                    ListKey::Away => self.close(None, cx),
                }
            }
            ToProgram::Lock { state } if state.is_covered() => self.close(None, cx),
            _ => {}
        }
    }

    fn stays_without_windows(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests;
