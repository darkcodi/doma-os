//! What a command prints: one JSON value, or sentences.

use crate::error::Error;
use serde::Serialize;
use serde_json::Value;
use std::io::Write;

/// What came out of a command that worked.
#[derive(Debug)]
pub struct Said {
    /// `None` if everything has been said already.
    json: Option<Value>,
    text: String,
    /// Not 0 for a check that found something.
    pub exit: u8,
}

impl Said {
    pub fn new(json: &impl Serialize, text: impl Into<String>) -> Said {
        Said {
            json: Some(serde_json::to_value(json).unwrap_or_default()),
            text: text.into(),
            exit: 0,
        }
    }

    /// Everything has been printed already.
    pub fn nothing() -> Said {
        Said {
            json: None,
            text: String::new(),
            exit: 0,
        }
    }

    /// The same words, whether somebody asked for JSON or not.
    pub fn plain(text: &str) -> Said {
        Said {
            text: text.into(),
            ..Said::nothing()
        }
    }

    pub fn exit(self, exit: u8) -> Said {
        Said { exit, ..self }
    }

    /// One more sentence for people. Programs know already.
    pub fn add(&mut self, sentence: &str) {
        self.text = format!("{}\n{sentence}", self.text.trim_end());
    }

    pub fn print(&self, json: bool) {
        if json && let Some(value) = &self.json {
            line(value);
        } else if !self.text.is_empty() {
            let end = if self.text.ends_with('\n') { "" } else { "\n" };
            out(&format!("{}{end}", self.text));
        }
    }
}

/// One JSON value on a line of its own.
pub fn line(value: &impl Serialize) {
    out(&(serde_json::to_string(value).unwrap_or_default() + "\n"));
}

/// Whoever reads the output may stop at any time, as `head` does. That is no failure.
fn out(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

/// For the person who waits. Never on stdout, where a program reads.
pub fn note(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

pub fn failed(error: &Error, json: bool) {
    if json {
        line(&error.json());
    } else {
        note(&error.message);
    }
}
