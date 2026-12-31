//! The made-up 1Password behind the made-up Doma Keys. It knows one account, and nothing really comes or goes.

use super::Fake;
use crate::one_password::*;
use crate::request::Refusal;
use jiff::Timestamp;

/// The account that it knows, with the password [`super::PASSWORD`].
pub const EMAIL: &str = "sam@example.org";
/// The second factor, if [`Fake::set_one_password`] has asked for one.
pub const CODE: &str = "123456";

fn vaults() -> Vec<Vault> {
    let vault = |id: &str, name: &str, items| Vault {
        id: id.repeat(26),
        name: name.into(),
        items,
        is_own: id == "p",
        is_left_out: false,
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
        last: None,
        waits: 0,
        holds: 0,
        same: 0,
        stays: Vec::new(),
    }
}

const FIRST: Preview = Preview {
    come: 296,
    go: 3,
    same: 12,
    different: 4,
    put_away: 0,
    only_here: 0,
};

pub(super) fn answer(state: &mut OnePassword, wish: Wish, now: Timestamp) -> Result<(), Refusal> {
    let is_on = state.now != Now::Off;
    match wish {
        Wish::State => {}
        Wish::SignIn { sign_in, keeps } => {
            if sign_in.email != EMAIL || sign_in.password.reveal() != super::PASSWORD {
                return Err(Refusal::Other(Trouble::WrongSignIn.to_string()));
            }
            *state = OnePassword {
                keeps_password: keeps,
                ..of_sam(Now::First(FIRST))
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
        Wish::Begin | Wish::GoOn | Wish::Look if is_on => {
            state.now = Now::Same;
            (state.same, state.waits, state.last) = (315, 0, Some(now));
        }
        Wish::LeaveOut { vaults } => {
            for vault in &mut state.vaults {
                vault.is_left_out = vaults.contains(&vault.id);
            }
        }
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
        let now = match word {
            "off" => {
                self.set_one_password(OnePassword::default());
                return Some(());
            }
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
            _ => return None,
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
        let stays = stays.map(|(title, why)| Stay {
            id: entry(title),
            title: title.into(),
            why,
        });
        self.set_one_password(OnePassword {
            last,
            same: if is_known { 315 } else { 0 },
            waits: usize::from(word == "no-network"),
            stays: if is_known { stays.into() } else { Vec::new() },
            ..of_sam(now)
        });
        Some(())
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
}
