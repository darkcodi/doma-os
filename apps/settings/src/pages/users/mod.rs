//! Users and Passwords: who sits here, as the sign-in and the lock screen show them, and their password.
//!
//! The name and the picture are settings of the profile. The password is none, and nothing about it leaves this program but
//! through the pipes of [`doma_lock::change`].

pub mod password;

use super::scope::Scope;
use crate::desk::{Desk, Reach};
use crate::page::{Cx, Latest, Page};
use crate::view;
use doma_lock::change::{Outcome, Programs, Step, Ways, change};
use doma_lock::person::Person;
use doma_lock::secret::Secret;
use doma_profile::{Change, Portrait};
use doma_toolkit::{Event, Key, View, ViewCx, WindowSpec};
use password::{Password, Start};
use serde_json::Value;
use std::sync::Arc;

/// The windows of this page.
pub const PASSWORD: &str = "users.password";
pub const PICTURE: &str = "users.picture";

pub const NAME: &str = "settings.users.name";
pub const CHANGE_PICTURE: &str = "settings.users.picture";
pub const CHANGE_PASSWORD: &str = "settings.users.password";

const ACCOUNT_KEY: &str = "account.name";
const NAME_KEY: &str = "account.full-name";
const PICTURE_KEY: &str = "account.picture";

/// What changes a password on this computer, or why nothing can.
pub type FindWays = Arc<dyn Fn() -> Result<Box<dyn Ways>, String> + Send + Sync>;

/// The programs of this computer, found once somebody needs them.
pub fn programs() -> FindWays {
    Arc::new(|| {
        let own =
            doma_beside::program().map_err(|e| format!("Doma can't find its own folder: {e}."))?;
        Ok(Box::new(Programs::here(&own)?))
    })
}

pub enum Msg {
    /// The change with this number goes on.
    Step(u64, Step),
    Ended(u64, Outcome),
}

pub struct Users {
    pub scope: Scope,
    /// Whoever runs this program. The profile may know more about them.
    me: Person,
    ways: FindWays,
    /// What stands in the field for the name, if it isn't what the profile has.
    typed: Option<String>,
    /// The window with the pictures is open.
    choosing: bool,
    /// The window for the password is open.
    password: Option<Password>,
    changes: Latest,
}

impl Users {
    pub fn new(me: Person, ways: FindWays) -> Users {
        Users {
            scope: Scope::of_these(&[NAME_KEY, PICTURE_KEY]),
            me,
            ways,
            typed: None,
            choosing: false,
            password: None,
            changes: Latest::default(),
        }
    }

    // What there is to see.

    /// `ana`
    pub fn account<'a>(&'a self, desk: &'a Desk) -> &'a str {
        let account = desk.setup().and_then(|setup| setup.account.as_ref());
        account.map_or(&self.me.account, |account| &account.name)
    }

    /// What the profile has as their name. Empty if it has none.
    fn full_name<'a>(&self, desk: &'a Desk) -> &'a str {
        let account = desk.setup().and_then(|setup| setup.account.as_ref());
        account
            .and_then(|account| account.full_name.as_deref())
            .unwrap_or_default()
    }

    /// What the field shows.
    pub fn name<'a>(&'a self, desk: &'a Desk) -> &'a str {
        self.typed
            .as_deref()
            .unwrap_or_else(|| self.full_name(desk))
    }

    /// `Ana Sommer`, or the account if there is no name.
    pub fn called<'a>(&'a self, desk: &'a Desk) -> &'a str {
        match self.full_name(desk) {
            "" => self.account(desk),
            name => name,
        }
    }

    pub fn picture(&self, desk: &Desk) -> Option<Portrait> {
        desk.setup()?.account.as_ref()?.picture
    }

    pub fn is_choosing(&self) -> bool {
        self.choosing
    }

    pub fn password(&self) -> Option<&Password> {
        self.password.as_ref()
    }

    // What a person does.

    pub fn type_name(&mut self, name: String) {
        self.typed = Some(name);
    }

    /// `Esc` in the field: what is there again.
    pub fn forget_typed(&mut self) {
        self.typed = None;
    }

    /// `Return` in the field, or the keyboard goes elsewhere.
    pub fn typing_ends(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(name) = self.typed.take() else {
            return;
        };
        let name = name.trim();
        if name == self.full_name(desk) {
            return;
        }
        let name = (!name.is_empty()).then(|| Value::from(name));
        self.set(NAME_KEY, name, desk, cx);
    }

    pub fn choose(&mut self, choosing: bool) {
        self.choosing = choosing;
    }

    pub fn set_picture(&mut self, picture: Portrait, desk: &Desk, cx: &mut Cx<Msg>) {
        if self.picture(desk) != Some(picture) {
            self.set(PICTURE_KEY, Some(picture.name().into()), desk, cx);
        }
    }

    /// The arrow keys lead from one picture to the next, and choose it.
    pub fn step_to(&mut self, key: Key, from: Portrait, desk: &Desk, cx: &mut Cx<Msg>) {
        let at = Portrait::ALL.iter().position(|one| *one == from);
        let to = at.and_then(|at| match key {
            Key::Left => at.checked_sub(1),
            Key::Right => Some(at + 1),
            Key::Up => at.checked_sub(view::users::ACROSS),
            Key::Down => Some(at + view::users::ACROSS),
            Key::Home => Some(0),
            Key::End => Some(Portrait::ALL.len() - 1),
            _ => None,
        });
        if let Some(picture) = to.and_then(|to| Portrait::ALL.get(to)) {
            self.set_picture(*picture, desk, cx);
            cx.focus_in(PICTURE, view::users::picture_id(*picture));
        }
    }

    fn set(&self, key: &str, value: Option<Value>, desk: &Desk, cx: &mut Cx<Msg>) {
        let computers = self.scope.computers(desk);
        let mut changes = Vec::new();
        // Nothing can be said about somebody whose account the profile doesn't have.
        if desk.setup().is_some_and(|setup| setup.account.is_none()) {
            changes.push(Change::Set {
                key: ACCOUNT_KEY.into(),
                value: self.me.account.clone().into(),
                computers: computers.clone(),
            });
        }
        let key = key.to_owned();
        changes.push(match value {
            Some(value) => Change::Set {
                key,
                value,
                computers,
            },
            None => Change::Unset { key, computers },
        });
        cx.apply(changes);
    }

    /// For which computers the changes count.
    pub fn count_for(&mut self, reach: Reach, desk: &Desk, cx: &mut Cx<Msg>) {
        if reach == self.scope.reach(desk) {
            return;
        }
        if reach == Reach::Here {
            return self.scope.only_here();
        }
        let (name, picture) = (self.full_name(desk).to_owned(), self.picture(desk));
        self.scope.for_all(desk, cx, |key| {
            let value = match key {
                NAME_KEY if !name.is_empty() => name.clone().into(),
                PICTURE_KEY => picture?.name().into(),
                _ => return None,
            };
            Some(Change::Set {
                key: key.into(),
                value,
                computers: desk.reach(Reach::All),
            })
        });
    }

    // The password.

    pub fn change_password(&mut self) {
        if self.password.is_none() {
            self.password = Some(Password::new());
        }
    }

    /// **Cancel**, or the end of it. While the password changes, the window stays.
    pub fn close_password(&mut self) {
        if !self.is_changing() {
            self.password = None;
        }
    }

    fn is_changing(&self) -> bool {
        self.password.as_ref().is_some_and(Password::is_busy)
    }

    /// Something in the window for the password.
    pub fn with_password(&mut self, run: impl FnOnce(&mut Password)) {
        if let Some(password) = &mut self.password {
            run(password);
        }
    }

    /// **OK**
    pub fn submit(&mut self, cx: &mut Cx<Msg>) {
        let Some(password) = &mut self.password else {
            return;
        };
        let (old, new) = match password.begin() {
            Start::With(old, new) => (old, new),
            Start::Not(field) => return cx.focus_in(PASSWORD, field.id()),
        };
        let number = self.changes.next();
        let (ways, tell) = (self.ways.clone(), cx.sender());
        cx.block(move || {
            let step = |step| tell.send(Msg::Step(number, step));
            let outcome = match ways() {
                Ok(mut ways) => change(&mut *ways, &old, &new, &step),
                Err(why) => Outcome::Unchecked(why),
            };
            Msg::Ended(number, outcome)
        });
    }
}

impl Page for Users {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "users"
    }

    fn show(&mut self, _: &Desk, _: &mut Cx<Msg>) {}

    /// Whoever types a name and closes the window means it.
    fn leave(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.typing_ends(desk, cx);
    }

    fn hide(&mut self) {
        self.typed = None;
        self.choosing = false;
        self.password = None;
        self.changes.forget();
    }

    fn message(&mut self, message: Msg, _: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Step(number, step) if self.changes.is(number) => {
                self.with_password(|password| password.goes_on(step));
            }
            Msg::Ended(number, outcome) if self.changes.is(number) => {
                if let Some(password) = &mut self.password
                    && let Some(field) = password.end(outcome)
                {
                    cx.focus_in(PASSWORD, field.id());
                }
            }
            Msg::Step(..) | Msg::Ended(..) => {}
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        let id = match place {
            "name" => NAME,
            "picture" => CHANGE_PICTURE,
            "password" => CHANGE_PASSWORD,
            _ => return None,
        };
        Some(id.into())
    }

    fn takes_back(&self, id: &str, _: &Desk) -> bool {
        id == NAME && self.typed.is_some()
    }

    /// The window has no tabs.
    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        &[]
    }

    fn view(&self, desk: &Desk, cx: &ViewCx) -> View {
        view::users::view(self, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::users::event(self, event, desk, cx);
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::users::windows(self)
    }

    fn waits_for_answer(&self) -> bool {
        self.is_changing()
    }

    fn window_view(&self, window: &str, desk: &Desk, cx: &ViewCx) -> View {
        view::users::window_view(self, window, desk, cx)
    }
}

/// A secret of its own with the same text.
pub(crate) fn copy(secret: &Secret) -> Secret {
    Secret::new(secret.expose())
}
