//! The lines between the lock screen and `doma-check-password`, one JSON object each.
//!
//! PAM asks and the owner answers. What it asks depends on how the computer is set up: nearly always one password, sometimes
//! also a code from a phone. So this is a conversation and not a single question.

use serde::{Deserialize, Serialize};

/// Longer lines aren't read, so that a broken program can't fill the memory.
pub const LONGEST_LINE: usize = 64 * 1024;

/// From `doma-check-password` to the lock screen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "say", rename_all = "kebab-case")]
pub enum Say {
    /// Wants an [`Answer`]. `hidden`: the answer must not be readable on the screen.
    Ask { text: String, hidden: bool },
    /// Something to read. Wants no answer.
    Tell {
        text: String,
        /// Something went wrong.
        #[serde(default)]
        wrong: bool,
    },
    /// The right person. Counts only if the program then ends with 0, see `doma_lock::checker`.
    Granted,
    /// The wrong password, or an account that may not sign in.
    Denied,
    /// The question couldn't be settled at all. `text` is one sentence for the owner.
    Failed { text: String },
}

/// From the lock screen to `doma-check-password`, one for each [`Say::Ask`].
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Answer {
    pub answer: String,
}

impl Drop for Answer {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.answer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_look_as_documented() {
        let line = |say: Say| serde_json::to_string(&say).unwrap();
        assert_eq!(
            line(Say::Ask {
                text: "Password: ".into(),
                hidden: true
            }),
            r#"{"say":"ask","text":"Password: ","hidden":true}"#
        );
        assert_eq!(line(Say::Granted), r#"{"say":"granted"}"#);
        assert_eq!(line(Say::Denied), r#"{"say":"denied"}"#);
    }
}
