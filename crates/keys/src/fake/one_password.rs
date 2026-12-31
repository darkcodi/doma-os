//! The made-up 1Password behind the made-up Doma Keys. It knows one account, and nothing really comes or goes.

use super::Fake;
use crate::Id;
use crate::one_password::*;
use crate::request::Refusal;
use jiff::Timestamp;

/// The account that it knows, with the password [`super::PASSWORD`].
pub const EMAIL: &str = "sam@example.org";
/// The same account in the app of 1Password.
pub const ACCOUNT: &str = "Sam";
/// A service account.
pub const TOKEN: &str = "ops_made-up";
/// The second factor, if [`Fake::set_one_password`] has asked for one.
pub const CODE: &str = "123456";

fn vaults() -> Vec<Vault> {
    let vault = |id: &str, name: &str, items| Vault {
        id: id.repeat(26),
        name: name.into(),
        items,
        is_own: id == "p",
        is_left_out: false,
        takes_new: id == "p",
    };
    vec![vault("p", "Personal", 298), vault("t", "Family", 14)]
}

fn of_sam(now: Now) -> OnePassword {
    OnePassword {
        now,
        address: "my.1password.com".into(),
        email: EMAIL.into(),
        keeps_password: true,
        vaults: vaults(),
        ..OnePassword::default()
    }
}

/// The same through the app, which is the first way.
fn by_app(now: Now) -> OnePassword {
    OnePassword {
        now,
        app: Some(ByApp {
            account: ACCOUNT.into(),
            changes: Changes::Trial,
        }),
        vaults: vaults(),
        ..OnePassword::default()
    }
}

const FIRST: Preview = Preview {
    come: 296,
    go: 3,
    same: 12,
    different: 4,
    newer: 0,
    put_away: 0,
    only_here: 0,
};

pub(super) fn answer(state: &mut OnePassword, wish: Wish, now: Timestamp) -> Result<(), Refusal> {
    let is_on = state.now != Now::Off;
    match wish {
        Wish::State => {}
        Wish::SignIn {
            sign_in: SignIn { app: Some(app), .. },
            ..
        } => {
            let now = match app.account.as_str() {
                ACCOUNT => Now::First(FIRST),
                // It is the app that says so, in the middle of the work.
                _ => Now::Trouble(Trouble::App(AtApp::NoSuchAccount)),
            };
            *state = OnePassword {
                app: Some(app),
                ..by_app(now)
            };
        }
        Wish::SignIn { sign_in, keeps } => {
            let is_right = match &sign_in.token {
                Some(token) => token.reveal() == TOKEN,
                None => sign_in.email == EMAIL && sign_in.password.reveal() == super::PASSWORD,
            };
            if !is_right {
                return Err(Refusal::Other(Trouble::WrongSignIn.to_string()));
            }
            let mut there = of_sam(Now::First(FIRST));
            if sign_in.token.is_some() {
                (there.address, there.email) = Default::default();
            }
            *state = OnePassword {
                keeps_password: keeps && sign_in.token.is_none(),
                ..there
            };
        }
        Wish::Code { code } => {
            if code.reveal() != CODE {
                return Err(Refusal::Other(Trouble::WrongCode.to_string()));
            }
            state.now = Now::First(FIRST);
        }
        Wish::Password { password } => {
            if password.reveal() != super::PASSWORD {
                return Err(Refusal::Other(Trouble::WrongSignIn.to_string()));
            }
            state.now = Now::Same;
        }
        // Everything has other numbers there, so it is the first time again.
        Wish::GoOn if state.now == Now::Trouble(Trouble::AnotherAccount) => {
            (state.now, state.has_begun, state.last) = (Now::First(FIRST), false, None);
        }
        Wish::Begin | Wish::GoOn | Wish::Look if is_on => {
            (state.now, state.has_begun) = (Now::Same, true);
            (state.same, state.waits, state.last) = (315, 0, Some(now));
        }
        Wish::LeaveOut { vaults } => {
            for vault in &mut state.vaults {
                vault.is_left_out = vaults.contains(&vault.id);
            }
            let stay_away = state.vaults.iter().filter(|vault| vault.is_left_out);
            let stay_away: usize = stay_away.map(|vault| vault.items).sum();
            if let Now::First(first) = &mut state.now {
                first.come = FIRST.come.saturating_sub(stay_away);
            }
        }
        Wish::Changes { changes } => match &mut state.app {
            Some(app) => app.changes = changes,
            None => return Err(Refusal::NotKnown),
        },
        Wish::SignOut => *state = OnePassword::default(),
        Wish::Begin | Wish::GoOn | Wish::Look => {
            return Err(Refusal::Other("Nobody has signed in to 1Password.".into()));
        }
    }
    Ok(())
}

impl Fake {
    /// How things are with 1Password from now on.
    pub fn set_one_password(&self, state: OnePassword) {
        let mut world = self.world();
        world.status.one_password = state.now.standing();
        world.one_password = state;
        world.changed();
    }

    /// `1password first`, and what else [`super::wish::WISHES`] has. `None` for a word that nobody knows.
    pub(super) fn one_password_wish(&self, word: &str) -> Option<()> {
        let entry = |title: &str| {
            self.world()
                .items
                .iter()
                .find(|one| one.is_called(title))
                .map(|one| one.id.clone())
        };
        let id = |title: &str| entry(title).into_iter();
        let is_app = word.starts_with("app ") || word == "same-by-app";
        let many = |count: usize| {
            let world = self.world();
            let ids: Vec<Id> = world.items.iter().map(|item| item.id.clone()).collect();
            ids.into_iter().cycle().take(count).collect::<Vec<Id>>()
        };
        let now = match word {
            "off" => {
                self.set_one_password(OnePassword::default());
                return Some(());
            }
            "same-by-app" => Now::Same,
            "newer" => Now::Other,
            "asks-all" => Now::Asks(Many {
                deleted_there: many(12),
                passwords_there: id("npm").chain(id("GitHub")).collect(),
                deleted_here: id("Library").collect(),
                passwords_here: id("Hetzner").collect(),
                new_here: many(3),
            }),
            "asks-new" => Now::Asks(Many {
                new_here: many(17),
                ..Many::default()
            }),
            "holds" => Now::Same,
            "another-account" => Now::Trouble(Trouble::AnotherAccount),
            "empty" => Now::Trouble(Trouble::Empty),
            "wrong" => Now::Trouble(Trouble::WrongSignIn),
            "fetches" => Now::Fetches {
                done: 6 << 20,
                all: 15 << 20,
            },
            "begins" => Now::Begins {
                done: 120,
                all: 312,
            },
            "code" => Now::WantsCode,
            "password" => Now::WantsPassword,
            "first" => Now::First(FIRST),
            "same" => Now::Same,
            "looks" => Now::Looks,
            "asks" => Now::Asks(Many {
                deleted_there: id("npm").chain(id("Library")).chain(id("GitHub")).collect(),
                ..Many::default()
            }),
            "no-network" => Now::Trouble(Trouble::NoNetwork),
            "too-many" => Now::Trouble(Trouble::TooMany),
            "changed-more" => Now::Trouble(Trouble::ChangedMore),
            app => Now::Trouble(Trouble::App(at_app(app.strip_prefix("app ")?)?)),
        };
        let is_known = !matches!(
            now,
            Now::Fetches { .. } | Now::Begins { .. } | Now::WantsCode | Now::First(_)
        );
        let last = is_known.then(|| self.world().now());
        let stays = [
            ("npm", Why::NoPassword),
            ("Library", Why::File("card.pdf".into())),
            ("PC", Why::SshKey),
        ];
        let mut stays: Vec<Stay> = stays
            .map(|(title, why)| Stay {
                id: entry(title),
                title: title.into(),
                why,
            })
            .into();
        if is_app {
            stays.extend(
                [
                    ("GitHub", Why::ChangeThere),
                    ("Old bank", Why::OnlyInArchive),
                ]
                .map(|(title, why)| Stay {
                    id: entry(title),
                    title: title.into(),
                    why,
                }),
            );
        }
        let there = if is_app { by_app(now) } else { of_sam(now) };
        self.set_one_password(OnePassword {
            has_begun: is_known,
            last,
            same: if is_known { 315 } else { 0 },
            waits: usize::from(word == "no-network"),
            holds: if word == "holds" { 12 } else { 0 },
            stays: if is_known { stays } else { Vec::new() },
            ..there
        });
        Some(())
    }
}

/// `not-open`, and `stranger` for a program with a name.
fn at_app(word: &str) -> Option<AtApp> {
    match word {
        "stranger" => Some(AtApp::Stranger("free-games".into())),
        word => serde_json::from_value(word.into()).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::asker;
    use crate::{Core, Reply, Request, Role, Secret, door};
    use doma_guard::Answer;

    fn ask(keys: &Fake, wish: Wish) -> Result<OnePassword, Refusal> {
        match door::answer(keys, &asker(Role::Window), Request::OnePassword(wish))? {
            Reply::OnePassword(state) => Ok(*state),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn nothing_leaves_before_the_owner_has_said_so_outside_of_the_window() {
        let keys = Fake::with_content();
        assert_eq!(ask(&keys, Wish::State).unwrap().now, Now::Off);
        assert!(ask(&keys, Wish::Begin).is_err());
        let sign_in = |password: &str| Wish::SignIn {
            sign_in: SignIn {
                email: EMAIL.into(),
                password: Secret::new(password),
                ..SignIn::default()
            },
            keeps: true,
        };
        let wrong = ask(&keys, sign_in("beryl")).unwrap_err();
        assert_eq!(wrong.to_string(), Trouble::WrongSignIn.to_string());
        assert_eq!(ask(&keys, sign_in("amber")).unwrap().now, Now::First(FIRST));
        assert_eq!(keys.asked().len(), 0);

        keys.will_say(Answer::No);
        assert_eq!(ask(&keys, Wish::Begin), Err(Refusal::No));
        let question = keys.asked().pop().unwrap();
        assert_eq!(
            question.wants,
            "send your logins to 1Password, now and from now on"
        );
        assert_eq!(question.facts[0].1, EMAIL);
        assert_eq!(question.facts[1].1, "3 logins");
        assert_eq!(question.minutes, 0);
        assert_eq!(ask(&keys, Wish::Begin).unwrap().now, Now::Same);
        let entries = keys.rows().len();
        assert_eq!(ask(&keys, Wish::SignOut).unwrap().now, Now::Off);
        assert_eq!(keys.rows().len(), entries);
    }

    #[test]
    fn every_wish_for_a_state_is_known() {
        let keys = Fake::with_content();
        let all = super::super::wish::WISHES
            .split("1password STATE")
            .nth(1)
            .unwrap();
        let all = all.split("\n  add ").next().unwrap();
        let words = all.split([',', ' ', ':', '\n']);
        let words = words.filter(|word| !word.is_empty() && !["or", "STATE"].contains(word));
        let words: Vec<&str> = words.collect();
        assert!(words.len() > 25, "{words:?}");
        let mut is_app = false;
        for word in words {
            if word == "app" {
                is_app = true;
                continue;
            }
            let wish = format!("1password {}{word}", if is_app { "app " } else { "" });
            keys.wish(&wish).unwrap();
        }
        assert!(keys.wish("1password dances").is_err());
        assert!(keys.wish("1password app dances").is_err());
    }

    #[test]
    fn the_first_way_goes_through_the_app() {
        let keys = Fake::with_content();
        let sign_in = |account: &str| Wish::SignIn {
            sign_in: SignIn {
                app: Some(ByApp {
                    account: account.into(),
                    changes: Changes::Trial,
                }),
                ..SignIn::default()
            },
            keeps: false,
        };
        let state = ask(&keys, sign_in("Somebody")).unwrap();
        let nobody = Trouble::App(AtApp::NoSuchAccount);
        assert_eq!(state.now, Now::Trouble(nobody));
        assert_eq!(ask(&keys, sign_in(ACCOUNT)).unwrap().now, Now::First(FIRST));
        let family = vaults()[1].id.clone();
        let vaults = vec![family];
        let Now::First(first) = ask(&keys, Wish::LeaveOut { vaults }).unwrap().now else {
            panic!("it has begun");
        };
        assert_eq!(first.come, 282);
        ask(&keys, Wish::Begin).unwrap();
        assert_eq!(keys.asked()[0].facts[0].1, ACCOUNT);
        let changes = Changes::All;
        let state = ask(&keys, Wish::Changes { changes }).unwrap();
        assert_eq!(state.app.unwrap().changes, Changes::All);
    }
}
