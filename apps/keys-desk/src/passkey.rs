//! The window in front of Firefox when a page wants a passkey, or wants to make one: [`Place::Window`](doma_keys::firefox::Place::Window).
//!
//! It is an ordinary window of Doma, so no page can draw over it or read it. **Its first line has the site,** as Firefox says it, and nothing in
//! it comes from the page but the name of the account. A page can open it at any moment, so a click or a key counts only after a while: whoever
//! types on when it comes has answered nothing.

use doma_ask::guard::{AFTER_KEYS, Guard, LOOK_FIRST, Wait};
use doma_ask::view::{Icon, inside};
use doma_ask::words::breakable;
use doma_guard::clean;
use doma_keys::firefox::{Choice, Offer, What as Row};
use doma_toolkit::*;

/// The key of the window.
pub const WINDOW: &str = "passkey";
const LIST: &str = "passkey.list";
/// As wide as the question about a key.
const WIDTH: f32 = 430.0;
/// It is at least so high inside, so that the buttons are where they are in the other questions.
const HEIGHT: f32 = 104.0;
/// So many accounts show. More of them scroll.
const ROWS: usize = 6;

/// One question of a page, from the moment it shows to the click.
pub struct Passkey {
    offer: Offer,
    /// Which of the accounts, by its place among them.
    chosen: usize,
    guard: Guard,
}

/// What the page wants, by what the rows are.
#[derive(Clone, Copy, PartialEq)]
enum Wants {
    SignIn,
    Make,
    /// It has one already and doesn't want a second one.
    Nothing,
    Unlock,
}

impl Passkey {
    /// `looked` makes the message that comes back to [`Passkey::looked`].
    pub fn new<M: Send + 'static>(offer: Offer, cx: &mut Cx<M>, looked: fn(Wait) -> M) -> Passkey {
        let mut guard = Guard::default();
        cx.after(LOOK_FIRST, looked(guard.begin()));
        Passkey {
            offer,
            chosen: 0,
            guard,
        }
    }

    pub fn number(&self) -> u64 {
        self.offer.number
    }

    fn wants(&self) -> Wants {
        let is = |what| self.offer.choices.iter().any(|choice| choice.what == what);
        match () {
            () if is(Row::Unlock) => Wants::Unlock,
            () if is(Row::NewPasskey) => Wants::Make,
            () if is(Row::HasPasskey) => Wants::Nothing,
            () => Wants::SignIn,
        }
    }

    /// The accounts with their place in the offer. What a newer Doma has in there isn't shown, and keeps its number.
    fn accounts(&self) -> Vec<(usize, &Choice)> {
        let is_one = |choice: &Choice| {
            matches!(
                choice.what,
                Row::Passkey | Row::NewPasskey | Row::HasPasskey | Row::Unlock
            )
        };
        let all = self.offer.choices.iter().enumerate();
        all.filter(|(_, choice)| is_one(choice)).collect()
    }

    fn another_way(&self) -> Option<usize> {
        let mut all = self.offer.choices.iter();
        all.position(|choice| choice.what == Row::AnotherWay)
    }

    pub fn window(&self) -> WindowSpec {
        WindowSpec::dialog(WINDOW, "Passkey", "", WIDTH).icon("fingerprint")
    }

    pub fn view(&self, cx: &ViewCx) -> View {
        let ready = self.guard.is_ready();
        let site = clean(&self.offer.site, 80);
        let accounts: Vec<String> = self
            .accounts()
            .iter()
            .map(|(_, one)| clean(&one.name, 60))
            .collect();
        let (head, more, yes) = match self.wants() {
            Wants::SignIn if accounts.len() > 1 => {
                (format!("Which passkey for {site}?"), "", "Sign in")
            }
            Wants::SignIn => (format!("Sign in at {site}?"), "", "Sign in"),
            Wants::Make => (
                format!("Make a passkey for {site}?"),
                "With it, a click signs you in there, without a password.",
                "Make passkey",
            ),
            Wants::Nothing => (
                format!("You already have a passkey for {site}."),
                "Sign in with it. You don't need a second one.",
                "OK",
            ),
            Wants::Unlock => (
                format!("{site} asks for a passkey."),
                "Doma Keys is locked.",
                "Unlock Doma Keys...",
            ),
        };
        let mut body = Vec::new();
        match &accounts[..] {
            _ if self.wants() == Wants::Unlock => {}
            [] => {}
            [one] => body.push(
                grid(
                    [Track::Fit, Track::Share(1.0, 0.0.into())],
                    [
                        text("Account:"),
                        paragraph(breakable(one))
                            .name(one.as_str())
                            .id("passkey.account"),
                    ],
                )
                .gap(12.0),
            ),
            several => body.push(self.list(several, cx).enabled(ready)),
        }
        if !more.is_empty() {
            body.push(paragraph(more));
        }
        // Whoever has 1Password there would look for it in vain.
        if self.offer.isnt_on_phone {
            let words = "It works on your computers and not on your phone.";
            body.push(paragraph(words).id("passkey.phone"));
        }
        let mut buttons = vec![button("passkey.yes", yes).on_return().enabled(ready)];
        if self.another_way().is_some() {
            buttons.push(button("passkey.key", "Use a security key").enabled(ready));
        }
        if self.wants() != Wants::Nothing {
            buttons.push(button("passkey.cancel", "Cancel").enabled(ready));
        }
        let picture = Icon::Look("fingerprint".into());
        inside(&picture, &head, body, buttons, HEIGHT, ready)
    }

    fn list(&self, accounts: &[String], cx: &ViewCx) -> View {
        let shown = accounts.len().clamp(2, ROWS) as f32;
        let list = List::new(LIST, accounts.len())
            .name("Passkeys")
            .selection(&Selection::one(self.chosen))
            .show(cx, |at| {
                named("fingerprint", accounts[at].as_str(), false)
                    .id(format!("{LIST}.{at}"))
                    .name(accounts[at].as_str())
            })
            .bar_when_needed();
        row([list])
            .align(Align::Stretch)
            .surface(Part::Sunk)
            .height(shown * cx.look().size.row + 6.0)
            .rigid()
    }

    fn yes(&self) -> Option<usize> {
        self.accounts().get(self.chosen).map(|(at, _)| *at)
    }

    /// `Some` once it is over: with the row that was chosen, or without one.
    pub fn event<M: Send + 'static>(
        &mut self,
        event: &Event,
        cx: &mut Cx<M>,
        looked: fn(Wait) -> M,
    ) -> Option<Option<usize>> {
        match &event.what {
            // It got the keyboard, or came back from behind the lock screen: what is typed now began before that.
            What::Active(true) | What::Shown(true) => {
                cx.after(LOOK_FIRST, looked(self.guard.begin()));
                return None;
            }
            What::Active(false) | What::Shown(false) | What::Resized { .. } => return None,
            // Closing it is never a yes, so nobody has to wait for that.
            What::Close | What::Cancel => return Some(None),
            _ if !self.guard.is_ready() => {
                self.guard.typed();
                return None;
            }
            _ => {}
        }
        match (&event.what, event.id.as_str()) {
            (What::Select(rows), LIST) => {
                // A click below the last row chooses nothing, and then the last one stays.
                self.chosen = rows.single().unwrap_or(self.chosen);
                None
            }
            // A double-click, as in every list.
            (What::Open(at), LIST) => {
                self.chosen = *at;
                self.yes().map(Some)
            }
            (What::Activate, "passkey.yes") => self.yes().map(Some),
            (What::Activate, "passkey.key") => self.another_way().map(Some),
            (What::Activate, "passkey.cancel") => Some(None),
            _ => None,
        }
    }

    /// The time before the first click is over.
    pub fn looked<M: Send + 'static>(&mut self, wait: Wait, cx: &mut Cx<M>, looked: fn(Wait) -> M) {
        if let Some(again) = self.guard.over(wait) {
            cx.after(AFTER_KEYS, looked(again));
        }
    }
}

/// The window by itself, for tests and pictures: `passkey` in the examples.
#[doc(hidden)]
pub mod alone;
#[cfg(test)]
mod tests;
