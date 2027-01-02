//! What programs may do with the owner's consent. `services/guard` decides it as root, and this is how the others ask it.
//!
//! ```no_run
//! # async fn example() -> Result<(), doma_bus::Error> {
//! use doma_guard::{Guard, Kind, Question};
//! let guard = Guard::system().await?;
//! let question = Question {
//!     kind: Kind::Key,
//!     title: "Key for GitHub".into(),
//!     icon: "key".into(),
//!     wants: "push to GitHub".into(),
//!     item: "0f3a".into(),
//!     minutes: 240,
//!     ..Question::default()
//! };
//! // Whoever wants it, held by its number: `doma_who::hold`, or what the kernel says about a socket.
//! let who = doma_who::hold(4711).expect("it runs");
//! let verdict = guard.ask(&question, &who).await?;
//! if verdict.answer.is_yes() { /* … */ }
//! # Ok(())
//! # }
//! ```

//!
//! Hooks that run as root, such as the one in `sudo`, ask over a socket instead, see [`root`].

#[cfg(feature = "bus")]
mod client;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod files;
pub mod proof;
pub mod root;
mod types;

#[cfg(feature = "bus")]
pub use client::{Guard, agrees, caller, is_proven, prove, prove_at, proven, typed_part};
pub use types::{
    Answer, By, Entry, Grant, Kind, Launch, Program, Question, Said, Shown, Verdict, Who,
};

/// The system user of the vault of Doma Keys. Beside root, only this one may ask and write into the log.
pub const KEYS_USER: &str = "doma-keys";
/// The system user that shows the questions, so that no program of the owner can reach into the window.
pub const WINDOW_USER: &str = "doma-question";

/// One line in which everything can be seen, with at most so many letters. Names and commands come from strangers: a line break could
/// fake a line of Doma's, and some characters turn the words around. A question mark stands for what can't be seen.
pub fn clean(text: &str, most: usize) -> String {
    let is_odd = |c: char| {
        c.is_control()
            || matches!(c,
                '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
                | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}'
                | '\u{fff0}'..='\u{fffd}' | '\u{e000}'..='\u{f8ff}' | '\u{e0000}'..='\u{10ffff}')
    };
    let mut out = String::new();
    let mut left = most;
    for c in text.trim().chars() {
        if left == 0 {
            // The end is gone, and that has to be seen.
            out.pop();
            out.push('…');
            break;
        }
        left -= 1;
        out.push(match c {
            '\t' | '\n' => ' ',
            c if is_odd(c) => '?',
            c if c.is_whitespace() => ' ',
            c => c,
        });
    }
    out
}

/// Words of a command as somebody would type them in a shell, so that `rm "a b"` can be told from `rm a b`.
pub fn command(words: &[String]) -> String {
    let quoted = |word: &String| {
        let plain = |c: char| c.is_alphanumeric() || "@%+=:,./-_~^[]{}".contains(c);
        if !word.is_empty() && word.chars().all(plain) {
            word.clone()
        } else {
            format!("'{}'", word.replace('\'', "'\\''"))
        }
    };
    words.iter().map(quoted).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests;
