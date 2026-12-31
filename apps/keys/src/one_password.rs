//! **1Password…**: signs in once, shows what will happen before anything does, and afterwards how things are.
//!
//! One window with a page for each [`Now`]: the app of 1Password and the two other ways, the second factor, the numbers of the first time with
//! **Start**, how things are, and the question about many at once. **All of it comes from the service** (`Request::OnePassword`), and this
//! window asks again whenever something has happened. It never has a secret for longer than it is being typed.
//!
//! | File | What it has |
//! | --- | --- |
//! | `view.rs` | The pages |
//! | [`words`] | The short sentences: the status bar, what stays different, why it waits |
//! | [`matters`] | What **To look at** says about it |

pub mod matters;
mod view;
pub mod words;

use crate::part::{self, Msg, Part, Stays};
use crate::rows;
use doma_guard::clean;
use doma_keys::one_password::{
    AtApp, Button, ByApp, Changes, Now, OnePassword, SignIn, Trouble, Wish,
};
use doma_keys::window::{Page as Window, Place};
use doma_keys::{AddOn, Event as Happened, Id, Refusal, Reply, Request, Secret};
use doma_toolkit::{Cx, Event, Key, Value, View, ViewCx, What, WindowSpec};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

const KEY: &str = "one-password";

const STATE: u32 = 1;
const ROWS: u32 = 2;
const DID: u32 = 3;
const STATUS: u32 = 4;

/// Three ways lead to the same account. The first one is the usual one, because nothing secret is kept for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    App,
    /// Doma signs in by itself.
    Doma,
    ServiceAccount,
}

/// What stands in the place of what the service says, because somebody wants to go there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wants {
    SignIn(Way),
    /// The four steps before Doma changes a password in 1Password.
    Trial,
    TurnOff,
    /// How things are, while something waits for a yes.
    State,
}

/// What the window shows. Each has its own view.
#[derive(Debug, PartialEq)]
enum Page<'a> {
    /// The service hasn't said anything yet.
    Reads,
    SignIn(Way),
    Trial,
    TurnOff,
    Begins,
    Code,
    Password,
    First,
    /// Before it has ever been the same, something is in the way.
    Waits(&'a Trouble),
    Asks,
    State,
    /// From a newer Doma.
    Other,
}

/// What it shows of an entry.
struct Named {
    title: String,
    icon: &'static str,
}

pub struct SameAs {
    state: Option<OnePassword>,
    /// The last thing that it was, and not only on its way to.
    rested: Option<Now>,
    names: BTreeMap<Id, Named>,
    wants: Option<Wants>,
    /// The way that somebody has tried, for a page that says what was wrong.
    tried: Way,
    account: String,
    address: String,
    email: String,
    secret_key: Zeroizing<String>,
    /// The password of 1Password, the code, or the token of a service account. Only one of them is ever asked for.
    typed: Zeroizing<String>,
    keeps: bool,
    /// The last answer that is on its way is about a sign-in.
    signs_in: bool,
    /// What it does right now. Empty if it waits for the owner.
    busy: &'static str,
    trouble: String,
    tab: usize,
    /// The chosen line of what stays different.
    chosen: usize,
    /// The chosen vault.
    vault: usize,
    /// Whether Firefox offers passwords of Doma Keys, too.
    add_on: AddOn,
    /// The owner has clicked **Start** in this window.
    has_just_begun: bool,
}

pub fn open() -> Option<Box<dyn Part>> {
    Some(Box::new(SameAs::new()))
}

/// The same, at the list of what isn't the same.
pub fn open_at_differences() -> Option<Box<dyn Part>> {
    Some(Box::new(SameAs {
        tab: 2,
        ..SameAs::new()
    }))
}

impl SameAs {
    fn new() -> SameAs {
        SameAs {
            state: None,
            rested: None,
            names: BTreeMap::new(),
            wants: None,
            tried: Way::App,
            account: String::new(),
            address: "my.1password.com".into(),
            email: String::new(),
            secret_key: Zeroizing::default(),
            typed: Zeroizing::default(),
            keeps: true,
            signs_in: false,
            busy: "",
            trouble: String::new(),
            tab: 0,
            chosen: 0,
            vault: 0,
            add_on: AddOn::Unknown,
            has_just_begun: false,
        }
    }

    fn page(&self) -> Page<'_> {
        let Some(state) = &self.state else {
            return Page::Reads;
        };
        match self.wants {
            Some(Wants::SignIn(way)) => return Page::SignIn(way),
            Some(Wants::Trial) => return Page::Trial,
            Some(Wants::TurnOff) => return Page::TurnOff,
            Some(Wants::State) => return Page::State,
            None => {}
        }
        // Until then, the window is a wizard, and afterwards it says how things are.
        let begun = state.has_begun;
        match &state.now {
            Now::Off => Page::SignIn(self.tried),
            Now::WantsCode => Page::Code,
            Now::WantsPassword => Page::Password,
            Now::First(_) => Page::First,
            Now::Asks(_) => Page::Asks,
            Now::Other => Page::Other,
            Now::Trouble(Trouble::WrongCode) => Page::Code,
            Now::Trouble(Trouble::WrongSignIn) if begun && !state.email.is_empty() => {
                Page::Password
            }
            Now::Trouble(why) if !begun && is_about_the_sign_in(why) => {
                Page::SignIn(self.way_of(state))
            }
            Now::Same | Now::Trouble(_) | Now::Looks if begun => Page::State,
            Now::Fetches { .. } | Now::Begins { .. } if begun => Page::State,
            Now::Trouble(why) => Page::Waits(why),
            Now::Same | Now::Looks | Now::Fetches { .. } | Now::Begins { .. } => Page::Begins,
        }
    }

    fn way_of(&self, state: &OnePassword) -> Way {
        match (&state.app, state.email.is_empty()) {
            (Some(_), _) => Way::App,
            (None, false) => Way::Doma,
            (None, true) => self.tried,
        }
    }

    /// Why it doesn't go on, in one sentence.
    fn says(&self) -> Option<String> {
        if !self.trouble.is_empty() {
            return Some(self.trouble.clone());
        }
        let state = self.state.as_ref()?;
        match (&state.now, self.page()) {
            // The page says it itself.
            (_, Page::Waits(_) | Page::State | Page::TurnOff | Page::Trial) => None,
            (Now::Trouble(why), _) => Some(why.to_string()),
            _ => None,
        }
    }

    fn is_free(&self) -> bool {
        self.busy.is_empty()
    }

    fn read(&self, cx: &mut Cx<Msg>) {
        part::ask(cx, KEY, STATE, Request::OnePassword(Wish::State));
        part::ask(cx, KEY, ROWS, Request::Rows { apps: false });
    }

    fn does(&mut self, busy: &'static str, wish: Wish, cx: &mut Cx<Msg>) {
        self.busy = busy;
        self.trouble.clear();
        part::ask(cx, KEY, DID, Request::OnePassword(wish));
    }

    /// Nothing secret stays here.
    fn forget(&mut self) {
        self.secret_key = Zeroizing::default();
        self.typed = Zeroizing::default();
    }

    /// Whether everything that this page needs is typed.
    fn can_sign_in(&self, way: Way) -> bool {
        let has = |text: &str| !text.trim().is_empty();
        match way {
            Way::App => has(&self.account),
            Way::Doma => {
                has(&self.address)
                    && has(&self.email)
                    && has(&self.secret_key)
                    && !self.typed.is_empty()
            }
            Way::ServiceAccount => has(&self.typed),
        }
    }

    fn sign_in(&mut self, way: Way, cx: &mut Cx<Msg>) {
        let trimmed = |text: &str| text.trim().to_owned();
        let sign_in = match way {
            Way::App => SignIn {
                app: Some(ByApp {
                    account: trimmed(&self.account),
                    changes: Changes::default(),
                }),
                ..SignIn::default()
            },
            Way::Doma => SignIn {
                address: trimmed(&self.address),
                email: trimmed(&self.email),
                secret_key: Secret::new(self.secret_key.trim()),
                // One can begin with a space.
                password: Secret::from(std::mem::take(&mut self.typed)),
                ..SignIn::default()
            },
            Way::ServiceAccount => SignIn {
                token: Some(Secret::new(self.typed.trim())),
                ..SignIn::default()
            },
        };
        self.forget();
        self.tried = way;
        // From here on, the service says which page it is.
        self.wants = None;
        let busy = match way {
            Way::App => "Asking 1Password…",
            Way::Doma | Way::ServiceAccount => "Signing in…",
        };
        let keeps = self.keeps && way == Way::Doma;
        self.does(busy, Wish::SignIn { sign_in, keeps }, cx);
        self.signs_in = true;
    }

    /// **Cancel** before it has begun: nothing has changed on either side, and the sign-in is forgotten, too.
    fn cancel(&mut self, cx: &mut Cx<Msg>) -> Stays {
        let begun = self.state.as_ref().is_some_and(|state| state.has_begun);
        if self.wants.is_some() {
            self.wants = None;
            self.trouble.clear();
            self.forget();
            let is_off = self
                .state
                .as_ref()
                .is_none_or(|state| state.now == Now::Off);
            return if is_off { Stays::Closes } else { Stays::Open };
        }
        match &self.state {
            Some(state) if state.now != Now::Off && !begun => {
                // The window doesn't wait: the service may still be in the middle of a sign-in.
                part::ask(cx, KEY, DID, Request::OnePassword(Wish::SignOut));
                Stays::Closes
            }
            _ => Stays::Closes,
        }
    }

    fn at_app(&self) -> Option<&AtApp> {
        match &self.state.as_ref()?.now {
            Now::Trouble(Trouble::App(at)) => Some(at),
            _ => None,
        }
    }

    /// The button beside a sentence about the app of 1Password.
    fn helps(&mut self, button: Button, cx: &mut Cx<Msg>) {
        match button {
            Button::Open => part::app(cx, part::OtherApp::OnePassword),
            Button::Get => part::app(cx, part::OtherApp::GetOnePassword),
            Button::AskAgain => self.look(cx),
            Button::Name => {
                let app = self.state.as_ref().and_then(|state| state.app.as_ref());
                self.account = app.map(|app| app.account.clone()).unwrap_or_default();
                self.wants = Some(Wants::SignIn(Way::App));
                cx.focus(KEY, "one-password.account");
            }
        }
    }

    fn look(&mut self, cx: &mut Cx<Msg>) {
        self.does("Looking in 1Password…", Wish::Look, cx);
    }

    /// The box at a vault.
    fn turns_vault(&mut self, id: &str, cx: &mut Cx<Msg>) {
        let Some(state) = &mut self.state else { return };
        for vault in state.vaults.iter_mut().filter(|vault| vault.id == id) {
            vault.is_left_out = !vault.is_left_out;
        }
        let away = state.vaults.iter().filter(|vault| vault.is_left_out);
        let vaults = away.map(|vault| vault.id.clone()).collect();
        self.does("Looking at your vaults…", Wish::LeaveOut { vaults }, cx);
    }

    fn turns_changes(&mut self, changes: Changes, cx: &mut Cx<Msg>) {
        self.wants = None;
        self.does("Saving…", Wish::Changes { changes }, cx);
    }

    fn heard(&mut self, new: OnePassword) {
        let had_begun = self.state.as_ref().map(|state| state.has_begun);
        self.has_just_begun |= had_begun == Some(false) && new.has_begun;
        // Somebody has said yes, so there is nothing to look at any more.
        let waits = matches!(new.now, Now::Asks(_) | Now::WantsPassword);
        if self.wants == Some(Wants::State) && !waits {
            self.wants = None;
        }
        // A wrong password goes there and back again: the page has to say then what was wrong, although it is where it was before.
        let is_on_its_way = matches!(
            new.now,
            Now::Fetches { .. } | Now::Begins { .. } | Now::Looks
        );
        if !is_on_its_way && self.rested.as_ref() != Some(&new.now) {
            // What was wrong a moment ago is another thing now. And it may need somebody before the answer to the last click is there, such
            // as for a code.
            self.trouble.clear();
            self.busy = "";
            self.rested = Some(new.now.clone());
        }
        if self.email.is_empty() {
            self.email = new.email.clone();
        }
        let differences = words::differences(&new).len();
        self.chosen = self.chosen.min(differences.saturating_sub(1));
        self.state = Some(new);
    }

    fn did(&mut self, answer: Result<Reply, Refusal>, cx: &mut Cx<Msg>) {
        self.busy = "";
        let signs_in = std::mem::take(&mut self.signs_in);
        match answer {
            Ok(Reply::OnePassword(state)) => self.heard(*state),
            // The owner has just said so, or wasn't there. Everything is as before.
            Err(Refusal::No | Refusal::Nobody) => {}
            Err(why) => {
                self.trouble = why.to_string();
                if signs_in {
                    // Also if it was the same before, with another account.
                    self.wants = Some(Wants::SignIn(self.tried));
                }
                // It may have got further than this answer.
                self.read(cx);
            }
            Ok(_) => self.trouble = "Doma Keys gave an odd answer.".into(),
        }
        if let Some(field) = self.first_field() {
            cx.focus(KEY, field);
        }
    }

    /// Where somebody types next.
    fn first_field(&self) -> Option<&'static str> {
        match self.page() {
            Page::Code => Some("one-password.code"),
            Page::Password => Some("one-password.password"),
            Page::SignIn(Way::App) => Some("one-password.account"),
            Page::SignIn(Way::Doma) if self.email.is_empty() => Some("one-password.email"),
            Page::SignIn(Way::Doma) => Some("one-password.secret-key"),
            Page::SignIn(Way::ServiceAccount) => Some("one-password.token"),
            _ => None,
        }
    }

    fn next(&mut self, cx: &mut Cx<Msg>) -> Stays {
        match self.page() {
            Page::SignIn(way) if self.can_sign_in(way) => self.sign_in(way, cx),
            Page::Code if !self.typed.trim().is_empty() => {
                let code: String = self
                    .typed
                    .chars()
                    .filter(|sign| !sign.is_whitespace())
                    .collect();
                let code = Secret::from(Zeroizing::new(code));
                self.forget();
                self.does("Signing in…", Wish::Code { code }, cx);
            }
            Page::Password if !self.typed.is_empty() => {
                let password = Secret::from(std::mem::take(&mut self.typed));
                self.does("Signing in…", Wish::Password { password }, cx);
            }
            Page::First => {
                self.does("Doma asks you in a window of its own…", Wish::Begin, cx);
            }
            Page::Asks => self.does("Going on…", Wish::GoOn, cx),
            Page::Trial => self.turns_changes(Changes::All, cx),
            Page::TurnOff => {
                self.wants = None;
                self.does("Turning it off…", Wish::SignOut, cx);
            }
            _ => {}
        }
        Stays::Open
    }

    fn clicked(&mut self, id: &str, cx: &mut Cx<Msg>) -> Stays {
        match id {
            "one-password.next" => return self.next(cx),
            "one-password.back" => {
                self.forget();
                self.trouble.clear();
                (self.wants, self.tried) = (Some(Wants::SignIn(Way::App)), Way::App);
            }
            "one-password.by-doma" | "one-password.by-service-account" => {
                let way = match id {
                    "one-password.by-doma" => Way::Doma,
                    _ => Way::ServiceAccount,
                };
                self.trouble.clear();
                self.wants = Some(Wants::SignIn(way));
            }
            "one-password.open-app" => self.helps(Button::Open, cx),
            "one-password.help" => {
                if let Some(button) = self.at_app().and_then(AtApp::button) {
                    self.helps(button, cx);
                }
            }
            "one-password.look" => self.look(cx),
            "one-password.settings" => self.wants = Some(Wants::State),
            "one-password.questions" => self.wants = None,
            "one-password.sign-in-again" => {
                let way = self.state.as_ref().map(|state| self.way_of(state));
                self.wants = way.map(Wants::SignIn);
            }
            "one-password.go-on" => self.does("Going on…", Wish::GoOn, cx),
            "one-password.turn-off" => self.wants = Some(Wants::TurnOff),
            "one-password.trial" => self.wants = Some(Wants::Trial),
            "one-password.entry" => self.goes_to_entry(cx),
            _ => {}
        }
        Stays::Open
    }

    /// The main window shows the entry of the chosen line.
    fn goes_to_entry(&self, cx: &mut Cx<Msg>) {
        let Some(state) = &self.state else { return };
        let all = words::differences(state);
        if let Some(id) = all.get(self.chosen).and_then(|stay| stay.id.as_ref()) {
            part::go_to(cx, Place::entry(id.clone()));
        }
    }
}

/// Such as another password. What was typed has to be typed once more.
fn is_about_the_sign_in(why: &Trouble) -> bool {
    matches!(
        why,
        Trouble::WrongSignIn | Trouble::OtherSignIn | Trouble::App(AtApp::NoSuchAccount)
    )
}

impl Part for SameAs {
    fn key(&self) -> &'static str {
        KEY
    }

    fn window(&self) -> WindowSpec {
        view::window()
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) {
        self.read(cx);
        part::ask(cx, KEY, STATUS, Request::Status);
    }

    fn view(&self, cx: &ViewCx) -> View {
        view::view(self, cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays {
        let is_free = self.is_free();
        let id = event.id.as_str();
        match (id, event.what) {
            // It goes on without the window, and the status bar says how it is.
            ("", What::Close) | ("one-password.close", What::Activate) => return Stays::Closes,
            ("", What::Cancel) | ("one-password.cancel", What::Activate) => return self.cancel(cx),
            ("one-password.account", What::Change(Value::Text(text))) if is_free => {
                self.account = text;
            }
            ("one-password.address", What::Change(Value::Text(text))) if is_free => {
                self.address = text;
            }
            ("one-password.email", What::Change(Value::Text(text))) if is_free => {
                self.email = text;
            }
            ("one-password.secret-key", What::Change(Value::Text(text))) if is_free => {
                self.secret_key = Zeroizing::new(text);
            }
            (
                "one-password.password" | "one-password.code" | "one-password.token",
                What::Change(Value::Text(text)),
            ) if is_free => self.typed = Zeroizing::new(text),
            ("one-password.keeps", What::Change(Value::Bool(on))) => self.keeps = on,
            // Off counts at once. On, the four steps come first.
            ("one-password.changes", What::Change(Value::Bool(on))) if is_free => match on {
                true => self.wants = Some(Wants::Trial),
                false => self.turns_changes(Changes::Trial, cx),
            },
            (id, What::Change(Value::Bool(_))) if is_free => {
                if let Some(vault) = id.strip_prefix(view::TICK) {
                    self.turns_vault(vault, cx);
                }
            }
            (view::VAULTS, What::Select(selection)) => {
                self.vault = selection.lead.unwrap_or_default();
            }
            (view::VAULTS, What::Key(key)) if key.is(Key::Char(' ')) && is_free => {
                let vaults = self.state.as_ref().map(|state| &state.vaults);
                let vault = vaults.and_then(|vaults| vaults.get(self.vault));
                if let Some(id) = vault.map(|vault| vault.id.clone()) {
                    self.turns_vault(&id, cx);
                }
            }
            (view::TABS, What::Change(Value::Choice(tab))) => self.tab = tab,
            (view::DIFFERENCES, What::Select(selection)) => {
                self.chosen = selection.lead.unwrap_or_default();
            }
            (view::DIFFERENCES, What::Open(at)) => {
                self.chosen = at;
                self.goes_to_entry(cx);
            }
            (_, What::Activate) if is_free => return self.clicked(&event.id, cx),
            _ => {}
        }
        Stays::Open
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Stays {
        match message {
            Msg::Happened(Happened::Status(_) | Happened::Changed) => self.read(cx),
            Msg::Answer { what, answer, .. } => match (what, answer) {
                (STATE, Ok(Reply::OnePassword(state))) => {
                    let was = self.first_field();
                    self.heard(*state);
                    let now = self.first_field();
                    if let Some(field) = now.filter(|_| now != was) {
                        cx.focus(KEY, field);
                    }
                }
                (ROWS, Ok(Reply::Rows(rows))) => {
                    let named = |row: doma_keys::Row| {
                        let named = Named {
                            title: clean(&row.title, 60),
                            icon: rows::icon(&row.kind),
                        };
                        (row.id, named)
                    };
                    self.names = rows.into_iter().map(named).collect();
                }
                (STATUS, Ok(Reply::Status(status))) => self.add_on = status.add_on,
                (DID, answer) => self.did(answer, cx),
                // It says so itself in a moment, and then this window closes.
                (_, Err(Refusal::Locked | Refusal::NotThere)) => {}
                (_, Err(why)) => self.trouble = why.to_string(),
                _ => {}
            },
            _ => {}
        }
        Stays::Open
    }

    /// What was typed goes with it.
    fn locked(&mut self) -> Stays {
        self.forget();
        Stays::Closes
    }
}

/// Where the last page of an import and the empty window of Doma Keys lead.
pub fn place() -> Place {
    Place::page(Window::OnePassword)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The service tries a password before it says no, so the page goes away for a moment.
    #[test]
    fn what_was_wrong_stays_until_it_is_another_thing() {
        let off = OnePassword::default;
        let begins = || OnePassword {
            now: Now::Begins { done: 0, all: 0 },
            ..off()
        };
        let mut same = SameAs::new();
        same.heard(off());
        same.tried = Way::Doma;
        same.heard(begins());
        same.trouble = Trouble::WrongSignIn.to_string();
        // One of them was asked before the answer and comes behind it.
        same.heard(begins());
        same.heard(off());
        assert_eq!(same.page(), Page::SignIn(Way::Doma));
        assert_eq!(same.says(), Some(Trouble::WrongSignIn.to_string()));
        same.heard(begins());
        same.heard(OnePassword {
            now: Now::WantsCode,
            ..off()
        });
        assert_eq!(same.says(), None);
    }
}
