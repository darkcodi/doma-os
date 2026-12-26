//! Everything between the first key and the session that starts.

use doma_lock::card::{Attempt, Card, Do as Next, Edit, Note, wrong};
use doma_lock::person::Person;
use doma_lock::secret::Secret;
use doma_lock::talk::Say;

pub const STARTING: &str = "Starting your session…";
pub const NO_NAME: &str = "Type the name of your account first.";

/// What has to happen next.
#[derive(Debug, PartialEq)]
pub enum Do {
    /// Ask the login service about this account.
    Begin(Attempt, String),
    Answer(Attempt, Secret),
    Stop(Attempt),
    /// Have the session started.
    Start(Attempt),
    /// End with 0. The session starts as soon as the greeter is gone.
    End,
    Leave(Leave),
}

/// The two buttons in the corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    Restart,
    ShutDown,
}

impl Leave {
    fn going_on(self) -> &'static str {
        match self {
            Leave::Restart => "Restarting…",
            Leave::ShutDown => "Shutting down…",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    SigningIn,
    Starting(Attempt),
    Leaving(Leave),
    Done,
}

#[derive(Debug)]
pub struct Greeter {
    pub card: Card,
    /// Everyone who can sign in here. Nearly always one. With none, the account has to be typed.
    people: Vec<Person>,
    chosen: usize,
    account: String,
    pub computer: Option<String>,
    /// `Version 1.0`
    pub version: String,
    stage: Stage,
}

impl Greeter {
    pub fn new(people: Vec<Person>, computer: Option<String>, version: String) -> Greeter {
        Greeter {
            card: Card::default(),
            people,
            chosen: 0,
            account: String::new(),
            computer,
            version,
            stage: Stage::SigningIn,
        }
    }

    pub fn people(&self) -> &[Person] {
        &self.people
    }

    /// The number of [`Greeter::person`] among [`Greeter::people`].
    pub fn chosen(&self) -> usize {
        self.chosen
    }

    /// Who is about to sign in. `None`: nobody is known here, so the account has to be typed.
    pub fn person(&self) -> Option<&Person> {
        self.people.get(self.chosen)
    }

    /// What was typed for the account, while [`Greeter::person`] is `None`.
    pub fn account(&self) -> &str {
        &self.account
    }

    /// A password is being checked, or was right. Who signs in stays as it is until then.
    pub fn is_busy(&self) -> bool {
        self.stage != Stage::SigningIn || self.card.is_busy()
    }

    /// Whether a password can be typed. Also while another one is checked, see [`Card`].
    pub fn can_type(&self) -> bool {
        self.stage == Stage::SigningIn
    }

    /// Whether the buttons in the corner work.
    pub fn can_leave(&self) -> bool {
        self.stage == Stage::SigningIn
    }

    /// The line below the field.
    pub fn note(&self) -> Option<Note> {
        let going_on = |text: &str| {
            Some(Note {
                text: text.to_owned(),
                wrong: false,
            })
        };
        match self.stage {
            Stage::SigningIn => self.card.note(),
            Stage::Starting(_) | Stage::Done => going_on(STARTING),
            Stage::Leaving(how) => going_on(how.going_on()),
        }
    }

    pub fn edit(&mut self, edit: Edit) {
        if self.can_type() {
            self.card.edit(edit);
        }
    }

    pub fn edit_account(&mut self, edit: Edit) {
        if self.is_busy() {
            return;
        }
        match edit {
            Edit::Insert(text) if self.account.len() < 256 => self.account.push_str(text.expose()),
            Edit::Insert(_) => {}
            Edit::Backspace => drop(self.account.pop()),
            Edit::Clear => self.account.clear(),
        }
    }

    /// Somebody else signs in.
    pub fn choose(&mut self, index: usize) -> Vec<Do> {
        if self.is_busy() || index >= self.people.len() || index == self.chosen {
            return vec![];
        }
        self.chosen = index;
        self.cancel()
    }

    pub fn submit(&mut self) -> Vec<Do> {
        if !self.can_type() {
            return vec![];
        }
        if self.name().is_empty() {
            let next = self.card.forget(wrong(NO_NAME));
            return self.follow(next);
        }
        let next = self.card.submit();
        self.follow(next)
    }

    pub fn cancel(&mut self) -> Vec<Do> {
        if self.stage != Stage::SigningIn {
            return vec![];
        }
        let next = self.card.cancel();
        self.follow(next)
    }

    pub fn hear(&mut self, attempt: Attempt, say: Say) -> Vec<Do> {
        if self.stage != Stage::SigningIn {
            return vec![];
        }
        let mut next = self.card.hear(attempt, say);
        if next.contains(&Next::Granted) {
            self.stage = Stage::Starting(attempt);
            next.retain(|next| *next != Next::Granted);
            let mut next = self.follow(next);
            next.push(Do::Start(attempt));
            return next;
        }
        self.follow(next)
    }

    /// The login service has taken note of the session, or why not.
    pub fn started(&mut self, attempt: Attempt, result: Result<(), String>) -> Vec<Do> {
        if self.stage != Stage::Starting(attempt) {
            return vec![];
        }
        match result {
            Ok(()) => {
                self.stage = Stage::Done;
                vec![Do::End]
            }
            Err(why) => {
                self.stage = Stage::SigningIn;
                self.card.start_over(Note {
                    text: why,
                    wrong: true,
                });
                vec![]
            }
        }
    }

    pub fn took_too_long(&mut self, turn: u64) -> Vec<Do> {
        if self.stage != Stage::SigningIn {
            return vec![];
        }
        let next = self.card.took_too_long(turn);
        self.follow(next)
    }

    pub fn leave(&mut self, how: Leave) -> Vec<Do> {
        if !self.can_leave() {
            return vec![];
        }
        let next = self.card.forget(None);
        self.stage = Stage::Leaving(how);
        let mut next = self.follow(next);
        next.push(Do::Leave(how));
        next
    }

    /// The computer doesn't restart or shut down after all. `why` is a sentence.
    pub fn stays(&mut self, why: &str) {
        if let Stage::Leaving(how) = self.stage {
            let what = match how {
                Leave::Restart => "restart",
                Leave::ShutDown => "shut down",
            };
            self.stage = Stage::SigningIn;
            let note = wrong(&format!("The computer can't {what}. {}", why.trim()));
            self.card.forget(note);
        }
    }

    /// Before sleep, so that the next person finds an empty field.
    pub fn falls_asleep(&mut self) -> Vec<Do> {
        self.cancel()
    }

    fn name(&self) -> &str {
        self.person()
            .map_or(self.account.trim(), |person| &person.account)
    }

    fn follow(&self, next: Vec<Next>) -> Vec<Do> {
        next.into_iter()
            .filter_map(|next| match next {
                Next::Begin(attempt) => Some(Do::Begin(attempt, self.name().to_owned())),
                Next::Answer(attempt, secret) => Some(Do::Answer(attempt, secret)),
                Next::Stop(attempt) => Some(Do::Stop(attempt)),
                // `hear` has seen to it.
                Next::Granted => None,
            })
            .collect()
    }
}

/// What greetd starts: the session manager of the system that runs now, and what has to be set for it.
///
/// The system may have been switched since the greeter started. So the path goes through `/run/current-system`, and names the
/// program beside the greeter only where there is no such system.
pub fn session() -> (Vec<String>, Vec<String>) {
    let program = "doma-session-manager";
    let system = std::path::Path::new("/run/current-system/sw/bin").join(program);
    let beside = || {
        let own = doma_beside::program().ok()?;
        Some(own.parent()?.join(program))
    };
    let path = if system.exists() {
        system
    } else {
        beside().unwrap_or(system)
    };
    let environment = ["XDG_SESSION_TYPE=wayland", "XDG_CURRENT_DESKTOP=Doma"];
    (
        vec![path.to_string_lossy().into_owned()],
        environment.map(str::to_owned).into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_lock::card::{PASSWORD, WRONG};

    fn greeter(names: &[&str]) -> Greeter {
        let people = names.iter().map(|name| Person::new(name, None)).collect();
        Greeter::new(people, Some("desktop".into()), "Version 1.0".into())
    }

    fn begun(greeter: &mut Greeter, password: &str) -> (Attempt, String) {
        greeter.card.typing(Secret::new(password));
        match greeter.submit().pop() {
            Some(Do::Begin(attempt, account)) => (attempt, account),
            other => panic!("{other:?}"),
        }
    }

    fn text(greeter: &Greeter) -> String {
        greeter.note().map(|note| note.text).unwrap_or_default()
    }

    #[test]
    fn signing_in_starts_the_session_and_then_ends() {
        let mut greeter = greeter(&["ana"]);
        let (attempt, account) = begun(&mut greeter, "amber");
        assert_eq!(account, "ana");
        assert_eq!(greeter.hear(attempt, Say::Granted), [Do::Start(attempt)]);
        assert!(greeter.is_busy() && !greeter.can_leave());
        assert_eq!(text(&greeter), STARTING);
        assert_eq!(greeter.started(attempt, Ok(())), [Do::End]);
        // Ending twice would be one time too many.
        assert_eq!(greeter.started(attempt, Ok(())), []);
        assert_eq!(greeter.leave(Leave::Restart), []);
        assert_eq!(greeter.cancel(), []);
    }

    #[test]
    fn a_session_that_cant_start_is_said_and_can_be_tried_again() {
        let mut greeter = greeter(&["ana"]);
        let (attempt, _) = begun(&mut greeter, "amber");
        greeter.hear(attempt, Say::Granted);
        let why = "Your session can't start: no such file.";
        assert_eq!(greeter.started(attempt, Err(why.into())), []);
        assert_eq!(text(&greeter), why);
        assert!(!greeter.is_busy());
        let (again, _) = begun(&mut greeter, "amber");
        assert_eq!(greeter.started(attempt, Ok(())), [], "that one is over");
        assert_eq!(greeter.hear(again, Say::Granted), [Do::Start(again)]);
    }

    #[test]
    fn a_wrong_password_starts_nothing() {
        let mut greeter = greeter(&["ana"]);
        let (attempt, _) = begun(&mut greeter, "ember");
        assert_eq!(greeter.hear(attempt, Say::Denied), []);
        assert_eq!(text(&greeter), WRONG);
        assert!(greeter.can_leave());
    }

    #[test]
    fn a_password_typed_ahead_is_tried_for_the_same_person() {
        let mut greeter = greeter(&["ana", "bo"]);
        let (first, _) = begun(&mut greeter, "ambre");
        greeter.edit(Edit::Insert(Secret::new("amber")));
        assert_eq!(greeter.submit(), []);
        assert_eq!(greeter.choose(1), [], "not while a password is checked");
        let next = greeter.hear(first, Say::Denied);
        let [Do::Begin(second, account)] = &next[..] else {
            panic!("{next:?}");
        };
        assert_eq!(account, "ana");
        assert_eq!(greeter.hear(*second, Say::Granted), [Do::Start(*second)]);
        greeter.edit(Edit::Insert(Secret::new("amber")));
        assert!(greeter.card.typed().is_empty());
    }

    #[test]
    fn another_person_gets_an_empty_field() {
        let mut greeter = greeter(&["ana", "bo"]);
        let (attempt, _) = begun(&mut greeter, "");
        greeter.hear(
            attempt,
            Say::Ask {
                text: PASSWORD.into(),
                hidden: true,
            },
        );
        greeter.card.typing(Secret::new("amb"));
        assert_eq!(greeter.choose(1), [Do::Stop(attempt)]);
        assert!(greeter.card.typed().is_empty());
        assert_eq!(begun(&mut greeter, "x").1, "bo");
        assert_eq!(greeter.choose(0), [], "not while a password is checked");
        assert_eq!(greeter.choose(7), []);
    }

    #[test]
    fn without_a_known_account_it_asks_for_one() {
        let mut greeter = greeter(&[]);
        assert_eq!(greeter.person(), None);
        greeter.card.typing(Secret::new("amber"));
        assert_eq!(greeter.submit(), []);
        assert_eq!(text(&greeter), NO_NAME);
        greeter.edit_account(Edit::Insert(Secret::new(" ana ")));
        assert_eq!(begun(&mut greeter, "amber").1, "ana");
    }

    #[test]
    fn restarting_ends_the_attempt_and_says_so() {
        let mut greeter = greeter(&["ana"]);
        let (attempt, _) = begun(&mut greeter, "amber");
        assert_eq!(
            greeter.leave(Leave::Restart),
            [Do::Stop(attempt), Do::Leave(Leave::Restart)]
        );
        assert_eq!(text(&greeter), "Restarting…");
        // The yes that was on its way doesn't start a session on a computer that shuts down.
        assert_eq!(greeter.hear(attempt, Say::Granted), []);
        assert_eq!(greeter.leave(Leave::ShutDown), [], "one of them is enough");
    }

    #[test]
    fn a_computer_that_stays_on_says_why() {
        let mut greeter = greeter(&["ana"]);
        greeter.leave(Leave::ShutDown);
        greeter.stays("Somebody else is signed in.");
        assert_eq!(
            text(&greeter),
            "The computer can't shut down. Somebody else is signed in."
        );
        assert!(greeter.can_leave());
        begun(&mut greeter, "amber");
    }

    #[test]
    fn sleep_empties_the_field() {
        let mut greeter = greeter(&["ana"]);
        greeter.card.typing(Secret::new("amb"));
        assert_eq!(greeter.falls_asleep(), []);
        assert!(greeter.card.typed().is_empty());
        let (attempt, _) = begun(&mut greeter, "amber");
        assert_eq!(greeter.falls_asleep(), [Do::Stop(attempt)]);
        assert_eq!(greeter.hear(attempt, Say::Granted), []);
    }
}
