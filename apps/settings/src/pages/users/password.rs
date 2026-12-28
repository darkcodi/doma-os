//! What is typed in the window for a new password, and where the change is. [`doma_lock::change`] does the rest.

use super::copy;
use doma_lock::card::Edit;
use doma_lock::change::{Outcome, Step};
use doma_lock::secret::{KeptOut, Secret};

/// PAM takes no longer one. These are bytes, and a letter can have up to four.
const LONGEST: usize = 500;
/// More than that isn't even kept. It is a lot more, so that nobody gets a password whose end is missing.
const MOST: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Old,
    New,
    Again,
}

impl Field {
    pub const ALL: [Field; 3] = [Field::Old, Field::New, Field::Again];

    pub fn id(self) -> &'static str {
        match self {
            Field::Old => "settings.users.old",
            Field::New => "settings.users.new",
            Field::Again => "settings.users.again",
        }
    }

    pub fn named(id: &str) -> Option<Field> {
        Field::ALL.into_iter().find(|field| field.id() == id)
    }
}

/// What is wrong with what was typed. A balloon says it below the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrong {
    /// The computer has another one.
    Old,
    /// The new one is the old one.
    Same,
    /// The second time, it was something else.
    Different,
    /// There is no room for it.
    TooLong,
    /// The second time, it has to be typed. Otherwise somebody could have letters that their keyboard doesn't, and could never
    /// sign in again: nothing can be pasted there.
    Pasted,
}

impl Wrong {
    pub fn field(self) -> Field {
        match self {
            Wrong::Old => Field::Old,
            Wrong::Same | Wrong::TooLong => Field::New,
            Wrong::Different | Wrong::Pasted => Field::Again,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum State {
    Typing(Option<Wrong>),
    Busy(Step),
    /// There is something to read, and only **OK**.
    Ended(Outcome),
}

/// What **OK** leads to.
pub enum Start {
    /// The old one and the new one.
    With(Secret, Secret),
    /// This field has to be filled first, or differently.
    Not(Field),
}

pub struct Password {
    typed: [Secret; 3],
    /// **Show what I type**
    pub shows: bool,
    state: State,
    /// From the first letter on, no other program looks into the memory of this one. Not before: a name that was typed right
    /// before this window opened may still be on its way to the profile, which wants to know who asks.
    closed: Option<KeptOut>,
}

impl Password {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Password {
        Password {
            typed: Default::default(),
            shows: false,
            state: State::Typing(None),
            closed: None,
        }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn is_busy(&self) -> bool {
        matches!(self.state, State::Busy(_))
    }

    pub fn typed(&self, field: Field) -> &Secret {
        &self.typed[field as usize]
    }

    /// Whether **OK** does something. An empty password isn't possible.
    pub fn can_begin(&self) -> bool {
        matches!(self.state, State::Typing(_)) && self.typed.iter().all(|typed| !typed.is_empty())
    }

    pub fn edit(&mut self, field: Field, edit: Edit) {
        let State::Typing(wrong) = &mut self.state else {
            return;
        };
        // `doma screen stats` looks into programs on a virtual screen. No password of anybody is typed there.
        if self.closed.is_none() && std::env::var_os("DOMA_SCREEN").is_none() {
            self.closed = Some(KeptOut::begin());
        }
        // What was wrong is being changed.
        *wrong = None;
        let typed = &mut self.typed[field as usize];
        match edit {
            Edit::Insert(text) if typed.len() + text.len() <= MOST => typed.push(text.expose()),
            Edit::Insert(_) => {}
            Edit::Backspace => typed.pop(),
            Edit::Clear => *typed = Secret::default(),
        }
    }

    /// Somebody wanted to paste the new one for the second time.
    pub fn has_to_be_typed(&mut self) {
        if matches!(self.state, State::Typing(_)) {
            self.state = State::Typing(Some(Wrong::Pasted));
        }
    }

    pub fn begin(&mut self) -> Start {
        if let Some(empty) = Field::ALL
            .into_iter()
            .find(|field| self.typed(*field).is_empty())
        {
            return Start::Not(empty);
        }
        let wrong = if self.typed(Field::New).len() > LONGEST {
            Some(Wrong::TooLong)
        } else if self.typed(Field::New) != self.typed(Field::Again) {
            Some(Wrong::Different)
        } else if self.typed(Field::New) == self.typed(Field::Old) {
            Some(Wrong::Same)
        } else {
            None
        };
        if let Some(wrong) = wrong {
            return Start::Not(self.is_wrong(wrong));
        }
        self.state = State::Busy(Step::Checking);
        Start::With(copy(self.typed(Field::Old)), copy(self.typed(Field::New)))
    }

    /// Whoever sees dots can't find the mistake in them, so the field is empty again.
    fn is_wrong(&mut self, wrong: Wrong) -> Field {
        self.state = State::Typing(Some(wrong));
        self.typed[wrong.field() as usize] = Secret::default();
        if wrong.field() == Field::New {
            self.typed[Field::Again as usize] = Secret::default();
        }
        wrong.field()
    }

    pub fn goes_on(&mut self, step: Step) {
        if self.is_busy() {
            self.state = State::Busy(step);
        }
    }

    /// Returns the field that something has to be typed into again.
    pub fn end(&mut self, outcome: Outcome) -> Option<Field> {
        if outcome == Outcome::WrongOld {
            return Some(self.is_wrong(Wrong::Old));
        }
        // Nobody needs them any more.
        self.typed = Default::default();
        self.state = State::Ended(outcome);
        None
    }
}

/// How hard it is to guess, as a hint: anything is allowed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Good {
    /// From 0 to 1, for the bar.
    pub part: f64,
    pub words: &'static str,
}

/// What people try first.
const COMMON: [&str; 16] = [
    "password", "passwort", "qwert", "qwertz", "azerty", "12345", "abc", "letmein", "iloveyou",
    "admin", "welcome", "dragon", "monkey", "secret", "hallo", "doma",
];

/// `names` are those that anybody knows: of the person, of the account.
pub fn how_good(password: &Secret, names: &[&str]) -> Good {
    let small = Secret::new(password.expose().to_lowercase());
    let text = small.expose();
    let letters = password.letters() as f64;
    if letters == 0.0 {
        return Good {
            part: 0.0,
            words: "",
        };
    }
    let kinds = [
        password.expose().chars().any(char::is_lowercase),
        password.expose().chars().any(char::is_uppercase),
        password.expose().chars().any(|c| c.is_ascii_digit()),
        password.expose().chars().any(|c| !c.is_alphanumeric()),
    ];
    let kinds = kinds.into_iter().filter(|kind| *kind).count() as f64;
    // A letter like the one before it, or the next one in the alphabet, says little.
    let pairs = text.chars().zip(text.chars().skip(1));
    let dull = pairs
        .filter(|(one, next)| (*next as i64 - *one as i64).abs() <= 1)
        .count() as f64;
    let known = names.iter().flat_map(|name| name.split_whitespace());
    let known = known
        .map(str::to_lowercase)
        .filter(|name| name.chars().count() >= 3 && text.contains(name.as_str()))
        .map(|name| name.chars().count());
    let common = COMMON.iter().filter(|word| text.contains(**word));
    let known: usize = known.chain(common.map(|word| word.len())).sum();
    // With 16 letters of one kind, or 12 of three, it is as good as the installer wants it.
    let worth = (letters - 0.8 * dull - 0.8 * known as f64) * (0.82 + 0.18 * kinds);
    let part = (worth / 16.0).clamp(0.05, 1.0);
    Good {
        part,
        words: match part {
            ..0.5 => "Easy to guess",
            ..0.8 => "Could be better",
            _ => "Hard to guess",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(old: &str, new: &str, again: &str) -> Password {
        let mut password = Password::new();
        for (field, text) in Field::ALL.into_iter().zip([old, new, again]) {
            password.edit(field, Edit::Insert(Secret::new(text)));
        }
        password
    }

    #[test]
    fn nothing_begins_before_all_of_it_is_right() {
        assert!(!typed("amber", "", "").can_begin());
        let mut password = typed("amber", "blue boat", "blue baot");
        assert!(matches!(password.begin(), Start::Not(Field::Again)));
        assert_eq!(*password.state(), State::Typing(Some(Wrong::Different)));
        assert!(password.typed(Field::Again).is_empty());
        // The balloon goes with the next letter.
        password.edit(Field::Again, Edit::Insert(Secret::new("b")));
        assert_eq!(*password.state(), State::Typing(None));

        let mut password = typed("amber", "amber", "amber");
        assert!(matches!(password.begin(), Start::Not(Field::New)));
        assert_eq!(*password.state(), State::Typing(Some(Wrong::Same)));

        // One with its end cut off would never sign anybody in.
        let (long, longer) = ("ა".repeat(166), "ა".repeat(200));
        let mut password = typed("amber", &longer, &longer);
        assert!(matches!(password.begin(), Start::Not(Field::New)));
        assert_eq!(*password.state(), State::Typing(Some(Wrong::TooLong)));
        assert!(password.typed(Field::Again).is_empty());
        assert!(matches!(
            typed("amber", &long, &long).begin(),
            Start::With(..)
        ));

        let mut password = typed("amber", "blue boat", "blue boat");
        assert!(matches!(password.begin(), Start::With(..)) && password.is_busy());
    }

    #[test]
    fn a_wrong_old_one_keeps_the_new_one_and_everything_else_is_forgotten() {
        let mut password = typed("ember", "blue boat", "blue boat");
        password.begin();
        assert_eq!(password.end(Outcome::WrongOld), Some(Field::Old));
        assert!(password.typed(Field::Old).is_empty());
        assert_eq!(password.typed(Field::New).expose(), "blue boat");

        password.edit(Field::Old, Edit::Insert(Secret::new("amber")));
        password.begin();
        assert_eq!(password.end(Outcome::Done { behind: false }), None);
        assert!(
            Field::ALL
                .iter()
                .all(|field| password.typed(*field).is_empty())
        );
    }

    #[test]
    fn others_are_kept_out_from_the_first_letter_on() {
        let mut password = Password::new();
        assert!(password.closed.is_none());
        password.edit(Field::Old, Edit::Insert(Secret::new("a")));
        assert!(password.closed.is_some());
    }

    #[test]
    fn a_hint_says_how_good_it_is() {
        let words = |text: &str| how_good(&Secret::new(text), &["Ana Sommer", "ana"]).words;
        assert_eq!(words(""), "");
        for easy in [
            "x",
            "amber",
            "password123",
            "ana.sommer",
            "aaaaaaaaaaaaaaaa",
            "123456789",
        ] {
            assert_eq!(words(easy), "Easy to guess", "{easy}");
        }
        for hard in [
            "correct horse battery",
            "Tr0ub4dor&3xyQ9",
            "vier blaue Boote",
        ] {
            assert_eq!(words(hard), "Hard to guess", "{hard}");
        }
        assert_eq!(words("blueboat7x"), "Could be better");
    }
}
