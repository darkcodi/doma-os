//! What `cargo` asks a credential provider: one line of JSON for each question and each answer.
//! <https://doc.rust-lang.org/cargo/reference/credential-provider-protocol.html>
//!
//! Cargo itself sends the token to the registry, so it has to see it. What it says about a crate is what it will publish, with the
//! checksum of the file.

use serde::Deserialize;
use std::io::{self, BufRead, Read, Write};
use zeroize::Zeroizing;

#[derive(Debug, Deserialize)]
struct Question {
    registry: Registry,
    kind: String,
    operation: Option<String>,
    name: Option<String>,
    vers: Option<String>,
    cksum: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct Registry {
    #[serde(rename = "index-url")]
    pub index: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Use {
    Publish {
        name: String,
        version: String,
        checksum: String,
    },
    Yank {
        name: String,
        version: String,
    },
    /// Cargo wants a token before it packs anything, and stops without one. A public registry such as crates.io never gets to see
    /// that one, so any word will do, and nobody has to be asked.
    Read,
    /// `cargo owner`, and what comes later.
    Other(String),
}

/// Talks to Cargo until it hangs up.
pub fn answer(
    mut from: impl BufRead,
    mut to: impl Write,
    token: impl Fn(&Registry, &Use) -> Option<Zeroizing<String>>,
) -> io::Result<()> {
    writeln!(to, r#"{{"v":[1]}}"#)?;
    to.flush()?;
    let mut line = String::new();
    while from.by_ref().take(64 * 1024).read_line(&mut line)? > 0 {
        let question: Option<Question> = serde_json::from_str(&line).ok();
        line.clear();
        let answer = match question.as_ref().map(|q| (q, q.kind.as_str())) {
            Some((question, "get")) => match token(&question.registry, &question.what()) {
                Some(token) => Zeroizing::new(format!(
                    r#"{{"Ok":{{"kind":"get","token":{},"cache":"never","operation_independent":false}}}}"#,
                    serde_json::Value::from(token.as_str())
                )),
                None => refusal("other", "you didn't allow it in Doma Keys"),
            },
            // `cargo login` and `cargo logout`: the window is the place for that.
            Some(_) => refusal("operation-not-supported", ""),
            None => refusal("other", "Doma Keys doesn't understand this Cargo"),
        };
        writeln!(to, "{}", *answer)?;
        to.flush()?;
    }
    Ok(())
}

fn refusal(kind: &str, message: &str) -> Zeroizing<String> {
    let mut error = serde_json::json!({ "kind": kind });
    if !message.is_empty() {
        error["message"] = message.into();
        error["caused-by"] = serde_json::json!([]);
    }
    Zeroizing::new(serde_json::json!({ "Err": error }).to_string())
}

impl Question {
    fn what(&self) -> Use {
        match (
            self.operation.as_deref(),
            &self.name,
            &self.vers,
            &self.cksum,
        ) {
            (Some("publish"), Some(name), Some(version), Some(checksum)) => Use::Publish {
                name: name.clone(),
                version: version.clone(),
                checksum: checksum.clone(),
            },
            (Some("yank"), Some(name), Some(version), _) => Use::Yank {
                name: name.clone(),
                version: version.clone(),
            },
            (Some("read") | None, ..) => Use::Read,
            (Some(other), ..) => Use::Other(other.into()),
        }
    }
}
