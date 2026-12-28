//! The conversation about a password, as the greeter and the lock screen both have it.
//!
//! The owner types and presses `Return`. Whoever checks the password asks for it, sometimes asks for more, and answers yes or
//! no, now or much later or never. [`Card`] turns both sides into one state that can be drawn, and says in [`Do`] what has to
//! happen next. It does nothing itself, so late, missing and wrong answers can all be tested in a line.
//!
//! **Every attempt has a number.** What is said about an earlier one is ignored, so an answer that arrives after `Esc` or after
//! sleep can't open anything.
//!
//! **Typing never has to wait.** Whoever notices a typo right after `Return` types the password again, while PAM still holds back
//! its no. Those letters are the beginning of the next attempt. If they were lost, only the end of the password would arrive, and
//! the right one would be wrong again.

use crate::secret::Secret;
use crate::talk::Say;
use std::time::Duration;

/// How long an answer may take. PAM waits two seconds after a wrong password on purpose, and a slow disk may add some.
pub const PATIENCE: Duration = Duration::from_secs(60);

pub const PASSWORD: &str = "Password";
pub const CHECKING: &str = "Checking…";
pub const WRONG: &str = "That password isn't right. Try again.";
/// If more than the password was asked for, nobody knows which of the answers was wrong.
pub const WRONG_ANSWER: &str = "That isn't right. Start again with your password.";
pub const TOO_LONG: &str = "Checking takes too long. Try again.";
pub const CAPS_LOCK: &str = "Caps Lock is on";

/// Questions and messages come from other programs. Longer ones are cut.
const LONGEST: usize = 300;
/// PAM takes no more, and a book on the keyboard shouldn't fill the memory.
const LONGEST_ANSWER: usize = 1024;

/// One try to get in. A number is never used twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Attempt(u64);

/// What has to happen next.
#[derive(Debug, PartialEq)]
pub enum Do {
    /// Start asking whether this is the right person.
    Begin(Attempt),
    /// The answer to the last [`Say::Ask`].
    Answer(Attempt, Secret),
    /// Nobody waits for this attempt any more.
    Stop(Attempt),
    /// The right person. Said once.
    Granted,
}

/// What a key does to the text in the field. The cursor is always at the end: nobody corrects dots in the middle.
#[derive(Debug, PartialEq)]
pub enum Edit {
    Insert(Secret),
    Backspace,
    Clear,
}

/// The line below the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    /// Something went wrong, and the owner has to do something else.
    pub wrong: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Nothing is going on. `Return` begins an attempt.
    Ready,
    /// The other side is busy.
    Waiting,
    /// The other side waits for something that isn't typed yet.
    Asked,
    Granted,
}

#[derive(Debug)]
pub struct Card {
    state: State,
    attempt: u64,
    /// Goes up with every wait, so that a deadline knows which wait it belongs to.
    turn: u64,
    typed: Secret,
    /// The password, until somebody asks for it.
    kept: Option<Secret>,
    question: String,
    hidden: bool,
    /// The password of this attempt has been handed over.
    answered: bool,
    note: Option<Note>,
    /// The other side has said itself what is wrong.
    explained: bool,
    /// `Return` was pressed after what was typed ahead, so the next attempt begins as soon as this one has failed.
    eager: bool,
}

impl Default for Card {
    fn default() -> Self {
        Card {
            state: State::Ready,
            attempt: 0,
            turn: 0,
            typed: Secret::default(),
            kept: None,
            question: PASSWORD.into(),
            hidden: true,
            answered: false,
            note: None,
            explained: false,
            eager: false,
        }
    }
}

impl Card {
    /// What the field asks for: `Password`, or what PAM wants to know.
    pub fn question(&self) -> &str {
        &self.question
    }

    /// Whether the field shows dots.
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn typed(&self) -> &Secret {
        &self.typed
    }

    /// An attempt is being checked, or was right. Until it was right, letters for the next one can be typed.
    pub fn is_busy(&self) -> bool {
        matches!(self.state, State::Waiting | State::Granted)
    }

    pub fn is_granted(&self) -> bool {
        self.state == State::Granted
    }

    /// Whether [`Card::submit`] does anything.
    pub fn can_submit(&self) -> bool {
        match self.state {
            State::Ready | State::Asked => true,
            State::Waiting => !self.typed.is_empty(),
            State::Granted => false,
        }
    }

    /// The line below the field.
    pub fn note(&self) -> Option<Note> {
        self.note.clone().or_else(|| {
            (self.state == State::Waiting).then(|| Note {
                text: CHECKING.into(),
                wrong: false,
            })
        })
    }

    /// Which wait this is, for [`Card::took_too_long`]. `None` while nobody waits.
    pub fn waits(&self) -> Option<u64> {
        (self.state == State::Waiting).then_some(self.turn)
    }

    /// Something was typed in the field.
    pub fn edit(&mut self, edit: Edit) {
        if self.is_granted() {
            return;
        }
        self.eager = false;
        match edit {
            Edit::Insert(text) => {
                if !text.is_empty() && self.state == State::Ready {
                    self.note = None;
                }
                if self.typed.len() + text.len() <= LONGEST_ANSWER {
                    self.typed.push(text.expose());
                }
            }
            Edit::Backspace => self.typed.pop(),
            Edit::Clear => self.typed = Secret::default(),
        }
    }

    /// The whole text of the field, for tests.
    pub fn typing(&mut self, text: Secret) {
        self.edit(Edit::Clear);
        self.edit(Edit::Insert(text));
    }

    /// `Return`, or the button.
    pub fn submit(&mut self) -> Vec<Do> {
        match self.state {
            State::Ready => {
                self.attempt += 1;
                self.answered = false;
                self.explained = false;
                self.note = None;
                // An empty field is no wrong password. The account may have none, and if it does, the field asks for it.
                self.kept = Some(self.typed.take()).filter(|text| !text.is_empty());
                self.wait();
                vec![Do::Begin(Attempt(self.attempt))]
            }
            State::Asked if self.typed.is_empty() && !self.answered => vec![],
            State::Asked => {
                self.answered = true;
                self.note = None;
                self.wait();
                vec![Do::Answer(Attempt(self.attempt), self.typed.take())]
            }
            // `Return` twice is one attempt. With letters in between it is another one, and that waits its turn.
            State::Waiting => {
                self.eager = !self.typed.is_empty();
                vec![]
            }
            State::Granted => vec![],
        }
    }

    /// The other side of `attempt` says something.
    pub fn hear(&mut self, attempt: Attempt, say: Say) -> Vec<Do> {
        let current =
            attempt == Attempt(self.attempt) && matches!(self.state, State::Waiting | State::Asked);
        if !current {
            return vec![];
        }
        match say {
            Say::Ask { text, hidden } => {
                if hidden && let Some(password) = self.kept.take() {
                    self.answered = true;
                    self.wait();
                    return vec![Do::Answer(attempt, password)];
                }
                self.question = question(&text, hidden);
                self.hidden = hidden;
                self.state = State::Asked;
                // What was typed ahead is a password. It answers the first question for one, and nothing else.
                if !hidden || self.answered {
                    self.typed = Secret::default();
                }
                self.go_on(self.eager)
            }
            Say::Tell { text, wrong } => {
                let text = readable(&text);
                if !text.is_empty() {
                    self.explained |= wrong;
                    self.note = Some(Note { text, wrong });
                }
                vec![]
            }
            Say::Granted => {
                self.reset(None);
                self.state = State::Granted;
                vec![Do::Granted]
            }
            Say::Denied => {
                let said = self.note.take().filter(|_| self.explained);
                let words = if self.asked_more() {
                    WRONG_ANSWER
                } else {
                    WRONG
                };
                let eager = self.eager;
                self.end(said.or_else(|| wrong(words)));
                self.go_on(eager)
            }
            Say::Failed { text } => {
                self.end(wrong(&readable(&text)));
                vec![]
            }
        }
    }

    /// [`PATIENCE`] has passed since [`Card::waits`] returned `turn`.
    pub fn took_too_long(&mut self, turn: u64) -> Vec<Do> {
        if self.waits() != Some(turn) {
            return vec![];
        }
        self.end(wrong(TOO_LONG));
        vec![Do::Stop(Attempt(self.attempt))]
    }

    /// `Esc`: an empty field, whatever was going on.
    pub fn cancel(&mut self) -> Vec<Do> {
        self.forget(None)
    }

    /// Ends what is going on, forgets what was typed and says why, if there is a reason worth reading.
    pub fn forget(&mut self, note: Option<Note>) -> Vec<Do> {
        let running = matches!(self.state, State::Waiting | State::Asked);
        if self.state != State::Granted {
            self.reset(note);
        }
        if running {
            vec![Do::Stop(Attempt(self.attempt))]
        } else {
            vec![]
        }
    }

    /// The yes led nowhere, because the session couldn't start.
    pub fn start_over(&mut self, note: Note) {
        self.reset(Some(note));
    }

    fn wait(&mut self) {
        self.state = State::Waiting;
        self.turn += 1;
    }

    /// Whether something else than the password was asked for.
    fn asked_more(&self) -> bool {
        self.question != PASSWORD || !self.hidden
    }

    /// Submits what was typed ahead, if `Return` was pressed behind it.
    fn go_on(&mut self, eager: bool) -> Vec<Do> {
        self.eager = false;
        if eager && !self.typed.is_empty() {
            self.submit()
        } else {
            vec![]
        }
    }

    /// The attempt is over without a yes. What was typed ahead stays for the next one, unless it could be the answer to another
    /// question.
    fn end(&mut self, note: Option<Note>) {
        let ahead = self.state == State::Waiting && !self.asked_more();
        let typed = self.typed.take();
        self.reset(note);
        if ahead {
            self.typed = typed;
        }
    }

    fn reset(&mut self, note: Option<Note>) {
        self.state = State::Ready;
        self.eager = false;
        self.typed = Secret::default();
        self.kept = None;
        self.question = PASSWORD.into();
        self.hidden = true;
        self.note = note;
    }
}

/// A [`Note`] about something that went wrong.
pub fn wrong(text: &str) -> Option<Note> {
    Some(Note {
        text: text.to_owned(),
        wrong: true,
    })
}

/// `Password: ` is `Password`.
fn question(text: &str, hidden: bool) -> String {
    let text = readable(text);
    let text = text.trim_end_matches([':', ' ']);
    match text {
        "" if hidden => PASSWORD.into(),
        "" => "Answer".into(),
        _ => text.to_owned(),
    }
}

/// One line without control characters, and not endless.
pub(crate) fn readable(text: &str) -> String {
    let clean: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(LONGEST) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(text: &str, hidden: bool) -> Say {
        Say::Ask {
            text: text.into(),
            hidden,
        }
    }

    fn tell(text: &str, wrong: bool) -> Say {
        Say::Tell {
            text: text.into(),
            wrong,
        }
    }

    /// Types and presses `Return`.
    fn submitted(card: &mut Card, text: &str) -> Attempt {
        card.typing(Secret::new(text));
        match card.submit()[..] {
            [Do::Begin(attempt)] => attempt,
            ref other => panic!("{other:?}"),
        }
    }

    fn text(card: &Card) -> String {
        card.note().map(|note| note.text).unwrap_or_default()
    }

    #[test]
    fn the_right_password_opens() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "amber");
        assert!(card.is_busy());
        assert_eq!(text(&card), CHECKING);
        assert_eq!(
            card.hear(attempt, ask("Password: ", true)),
            [Do::Answer(attempt, Secret::new("amber"))]
        );
        assert_eq!(card.hear(attempt, Say::Granted), [Do::Granted]);
        // Once, and never again.
        assert_eq!(card.hear(attempt, Say::Granted), []);
        assert_eq!(card.submit(), []);
        assert!(card.is_busy() && card.typed().is_empty());
    }

    #[test]
    fn a_wrong_password_says_so_and_empties_the_field() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "ember");
        card.hear(attempt, ask("Password: ", true));
        assert_eq!(card.hear(attempt, Say::Denied), []);
        assert_eq!(card.note(), wrong(WRONG));
        assert!(!card.is_busy() && card.typed().is_empty());
        // The words go away with the next letter, and not with the empty field.
        card.typing(Secret::default());
        assert_eq!(text(&card), WRONG);
        card.typing(Secret::new("a"));
        assert_eq!(card.note(), None);
    }

    #[test]
    fn what_is_said_about_an_earlier_attempt_opens_nothing() {
        let mut card = Card::default();
        let first = submitted(&mut card, "amber");
        card.hear(first, ask("Password: ", true));
        assert_eq!(card.cancel(), [Do::Stop(first)]);
        assert_eq!(card.hear(first, Say::Granted), []);
        assert!(!card.is_granted());

        let second = submitted(&mut card, "x");
        assert_ne!(first, second);
        assert_eq!(card.hear(first, Say::Granted), []);
        assert!(!card.is_granted());
        assert_eq!(card.hear(first, ask("Password: ", true)), []);
        // The one that counts still gets its password.
        assert_eq!(
            card.hear(second, ask("Password: ", true)),
            [Do::Answer(second, Secret::new("x"))]
        );
    }

    #[test]
    fn an_account_without_a_password_gets_in_with_return() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "");
        assert_eq!(card.hear(attempt, Say::Granted), [Do::Granted]);
    }

    #[test]
    fn return_on_an_empty_field_is_no_wrong_password() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "");
        assert_eq!(card.hear(attempt, ask("Password: ", true)), []);
        assert!(!card.is_busy());
        assert_eq!((card.question(), card.is_hidden()), (PASSWORD, true));
        assert_eq!(card.submit(), [], "nobody gets an empty password to check");
        card.typing(Secret::new("amber"));
        assert_eq!(
            card.submit(),
            [Do::Answer(attempt, Secret::new("amber"))],
            "the attempt that waits is the one that goes on"
        );
    }

    #[test]
    fn a_second_question_is_asked_in_its_own_words() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "amber");
        card.hear(attempt, ask("Password: ", true));
        assert_eq!(card.hear(attempt, ask("Verification code:  ", false)), []);
        assert_eq!(card.question(), "Verification code");
        assert!(!card.is_hidden() && !card.is_busy());
        card.typing(Secret::new("123456"));
        assert_eq!(card.submit(), [Do::Answer(attempt, Secret::new("123456"))]);
        card.hear(attempt, Say::Denied);
        assert_eq!(text(&card), WRONG_ANSWER);
        assert_eq!((card.question(), card.is_hidden()), (PASSWORD, true));
    }

    #[test]
    fn a_password_is_never_the_answer_to_a_question_everyone_can_read() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "amber");
        assert_eq!(card.hear(attempt, ask("Code: ", false)), []);
        assert!(card.typed().is_empty());
        card.typing(Secret::new("123456"));
        card.submit();
        // It still goes where it belongs.
        assert_eq!(
            card.hear(attempt, ask("Password: ", true)),
            [Do::Answer(attempt, Secret::new("amber"))]
        );
    }

    #[test]
    fn a_reason_from_the_other_side_beats_ours() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "ember");
        card.hear(attempt, ask("Password: ", true));
        card.hear(
            attempt,
            tell("The account is locked\ndue to 3 failed logins.", true),
        );
        card.hear(attempt, Say::Denied);
        assert_eq!(text(&card), "The account is locked due to 3 failed logins.");
        // It belongs to that attempt only.
        let attempt = submitted(&mut card, "ember");
        card.hear(attempt, Say::Denied);
        assert_eq!(text(&card), WRONG);
    }

    #[test]
    fn a_hint_shows_while_waiting_and_doesnt_count_as_a_reason() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "ember");
        card.hear(attempt, tell("Touch your key", false));
        assert_eq!(card.note().map(|note| note.wrong), Some(false));
        assert_eq!(text(&card), "Touch your key");
        card.hear(attempt, Say::Denied);
        assert_eq!(text(&card), WRONG);
    }

    #[test]
    fn an_answer_that_never_comes_ends_the_attempt() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "amber");
        let begun = card.waits().unwrap();
        card.hear(attempt, ask("Password: ", true));
        let answered = card.waits().unwrap();
        assert_ne!(begun, answered);
        assert_eq!(card.took_too_long(begun), [], "that wait is over");
        assert_eq!(card.took_too_long(answered), [Do::Stop(attempt)]);
        assert_eq!(text(&card), TOO_LONG);
        assert_eq!(card.hear(attempt, Say::Granted), []);
        assert_eq!(card.waits(), None);
    }

    #[test]
    fn a_failure_is_no_wrong_password() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "amber");
        card.hear(
            attempt,
            Say::Failed {
                text: "The sign-in service doesn't answer.".into(),
            },
        );
        assert_eq!(text(&card), "The sign-in service doesn't answer.");
        assert!(!card.is_busy());
    }

    #[test]
    fn return_twice_is_one_attempt() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "amber");
        assert!(!card.can_submit());
        assert_eq!(card.submit(), []);
        assert_eq!(
            card.hear(attempt, ask("", true)),
            [Do::Answer(attempt, Secret::new("amber"))]
        );
        assert_eq!(card.hear(attempt, Say::Denied), [], "nothing was typed");
    }

    /// Somebody notices the typo at once, and PAM takes two seconds to say so.
    #[test]
    fn letters_typed_while_checking_are_the_next_attempt() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "ambre");
        card.edit(Edit::Insert(Secret::new("a")));
        // The question comes after the first letter, and gets the password that was submitted.
        assert_eq!(
            card.hear(attempt, ask("Password: ", true)),
            [Do::Answer(attempt, Secret::new("ambre"))]
        );
        card.edit(Edit::Insert(Secret::new("mb")));
        assert_eq!(text(&card), CHECKING);
        assert_eq!(card.hear(attempt, Say::Denied), []);
        assert_eq!((text(&card).as_str(), card.typed().letters()), (WRONG, 3));
        card.edit(Edit::Insert(Secret::new("er")));
        assert_eq!(card.note(), None);
        let Some(Do::Begin(attempt)) = card.submit().pop() else {
            panic!("the next attempt begins");
        };
        assert_eq!(
            card.hear(attempt, ask("Password: ", true)),
            [Do::Answer(attempt, Secret::new("amber"))]
        );
    }

    #[test]
    fn return_behind_them_begins_it_as_soon_as_the_first_has_failed() {
        let mut card = Card::default();
        let first = submitted(&mut card, "ambre");
        card.hear(first, ask("Password: ", true));
        card.typing(Secret::new("amber"));
        assert!(card.can_submit());
        assert_eq!(card.submit(), [], "one after the other");
        let Some(Do::Begin(second)) = card.hear(first, Say::Denied).pop() else {
            panic!("the next attempt begins");
        };
        assert_eq!(text(&card), CHECKING);
        assert_eq!(
            card.hear(second, ask("Password: ", true)),
            [Do::Answer(second, Secret::new("amber"))]
        );
        assert_eq!(card.hear(second, Say::Denied), [], "and only that one");

        // Another letter after `Return` means that it wasn't finished.
        let third = submitted(&mut card, "ambre");
        card.typing(Secret::new("amb"));
        card.submit();
        card.edit(Edit::Insert(Secret::new("e")));
        assert_eq!(card.hear(third, Say::Denied), []);
        assert_eq!(card.typed().letters(), 4);
    }

    #[test]
    fn letters_typed_ahead_wait_for_the_question_after_an_empty_field() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "");
        card.typing(Secret::new("amb"));
        assert_eq!(card.hear(attempt, ask("Password: ", true)), []);
        card.edit(Edit::Insert(Secret::new("er")));
        assert_eq!(card.submit(), [Do::Answer(attempt, Secret::new("amber"))]);
    }

    /// Everybody can read the answer to a second question, and the service that asks isn't the one that knows the password.
    #[test]
    fn letters_typed_ahead_never_answer_another_question() {
        for hidden in [false, true] {
            let mut card = Card::default();
            let attempt = submitted(&mut card, "amber");
            card.hear(attempt, ask("Password: ", true));
            card.typing(Secret::new("amber"));
            card.submit();
            assert_eq!(card.hear(attempt, ask("Code: ", hidden)), []);
            assert!(card.typed().is_empty());
            // And a code typed ahead is no password.
            card.typing(Secret::new("1"));
            card.submit();
            card.typing(Secret::new("2"));
            card.submit();
            assert_eq!(card.hear(attempt, Say::Denied), []);
            assert!(card.typed().is_empty());
        }
    }

    #[test]
    fn letters_typed_ahead_go_away_with_a_yes_and_with_escape() {
        let mut card = Card::default();
        let attempt = submitted(&mut card, "ambre");
        card.typing(Secret::new("amb"));
        assert_eq!(card.cancel(), [Do::Stop(attempt)]);
        assert!(card.typed().is_empty());
        let attempt = submitted(&mut card, "amber");
        card.typing(Secret::new("amber"));
        card.submit();
        assert_eq!(card.hear(attempt, Say::Granted), [Do::Granted]);
        assert!(card.typed().is_empty() && !card.can_submit());
        card.typing(Secret::new("more"));
        assert!(card.typed().is_empty());
    }

    #[test]
    fn a_book_on_the_keyboard_is_no_password() {
        let mut card = Card::default();
        for _ in 0..5_000 {
            card.edit(Edit::Insert(Secret::new("a")));
        }
        assert_eq!(card.typed().len(), LONGEST_ANSWER);
        card.edit(Edit::Backspace);
        assert_eq!(card.typed().len(), LONGEST_ANSWER - 1);
        card.edit(Edit::Clear);
        assert!(card.typed().is_empty());
    }

    #[test]
    fn escape_empties_the_field() {
        let mut card = Card::default();
        card.typing(Secret::new("ambr"));
        assert_eq!(card.cancel(), []);
        assert!(card.typed().is_empty());
    }

    #[test]
    fn hostile_words_stay_one_line() {
        assert_eq!(question("\u{1b}[31mPIN\n:", true), "[31mPIN");
        assert_eq!(question(" : ", false), "Answer");
        let long = readable(&"a".repeat(5000));
        assert_eq!(long.chars().count(), LONGEST + 1);
    }

    /// Whatever arrives in whatever order, only a yes to the current attempt opens.
    #[test]
    fn no_order_of_events_opens_without_a_yes() {
        // A small generator of its own, so that a failure repeats.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        for _ in 0..2_000 {
            let mut card = Card::default();
            for _ in 0..30 {
                let attempt = Attempt(next(6));
                let running = matches!(card.state, State::Waiting | State::Asked);
                let current = running && attempt == Attempt(card.attempt);
                let (done, opens) = match next(9) {
                    0 => (card.submit(), false),
                    1 => (card.cancel(), false),
                    2 => (card.hear(attempt, ask("Password", true)), false),
                    3 => (card.hear(attempt, ask("Code", false)), false),
                    4 => (card.hear(attempt, Say::Denied), false),
                    5 => (card.hear(attempt, Say::Granted), current),
                    6 => (card.took_too_long(next(8)), false),
                    7 => (card.hear(attempt, tell("Hello", true)), false),
                    _ => {
                        card.typing(Secret::new("x"));
                        (vec![], false)
                    }
                };
                assert_eq!(done.contains(&Do::Granted), opens);
                if card.is_granted() {
                    break;
                }
            }
        }
    }
}
