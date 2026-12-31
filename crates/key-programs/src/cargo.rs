//! `cargo-credential-doma`: what `cargo` asks a credential provider. One line of JSON for each question and each answer.
//! <https://doc.rust-lang.org/cargo/reference/credential-provider-protocol.html>
//!
//! Cargo itself sends the token to the registry, so it has to see it. It asks for one only after it has built the package, so the package's
//! own build script comes too early for it.

use crate::{moving, prompt};
use doma_keys::{Client, Find, NewEntry, Refusal, Secret, Wants, field};
use serde::Deserialize;
use serde_json::json;
use std::io::{self, BufRead, Read, Write};
use zeroize::Zeroizing;

/// The name of crates.io in Cargo's settings.
pub const CRATES_IO: &str = "crates-io";
/// Its name for people.
const CRATES_IO_SERVER: &str = "crates.io";
/// What Cargo calls this program, in `~/.cargo/config.toml`.
pub const PROGRAM: &str = "cargo-credential-doma";
/// Cargo wants a token before it packs anything, and stops without one. crates.io never gets to see that one, so any word will do.
const NOT_NEEDED: &str = "kept-in-doma-keys";
const LONGEST: u64 = 64 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Question {
    registry: Registry,
    kind: String,
    operation: Option<String>,
    name: Option<String>,
    vers: Option<String>,
    /// `cargo login TOKEN`
    token: Option<Secretly>,
    login_url: Option<String>,
}

/// A token in plain text, as Cargo writes it.
#[derive(Deserialize)]
#[serde(transparent)]
struct Secretly(Zeroizing<String>);

impl std::fmt::Debug for Secretly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("(secret)")
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Registry {
    index_url: String,
    name: Option<String>,
}

/// Where the token for a registry goes: `crates.io`, or the server of its list.
pub fn server(index: &str) -> &str {
    let index = index.strip_prefix("registry+").unwrap_or(index);
    let index = index.strip_prefix("sparse+").unwrap_or(index);
    match index.trim_end_matches('/') {
        "https://index.crates.io"
        | "https://github.com/rust-lang/crates.io-index"
        | "https://github.com/rust-lang/crates.io-index.git" => CRATES_IO_SERVER,
        _ => doma_keys::host(index),
    }
}

/// The origin of its entry, [`field::FROM`].
pub fn origin(registry: &str) -> String {
    format!("cargo:{registry}")
}

/// Cargo's words for why there is no token.
enum No {
    /// Cargo looks somewhere else then, such as in its own file.
    NotHere,
    NotPossible,
    /// Doma Keys is locked, so nobody can say whether it has one.
    Locked,
    Because(String),
}

impl From<Refusal> for No {
    fn from(why: Refusal) -> No {
        match why {
            // A Doma without Doma Keys, or another one than when the token moved in.
            Refusal::NotThere | Refusal::NoSuchEntry => No::NotHere,
            Refusal::Locked => No::Locked,
            Refusal::OtherServer => No::Because(
                "The entry in Doma Keys for this registry belongs to another server.".into(),
            ),
            why => No::Because(why.to_string()),
        }
    }
}

/// Talks to Cargo until it hangs up. `connect` reaches Doma Keys, and is only called when something is asked.
pub fn answer(
    mut from: impl BufRead,
    mut to: impl Write,
    connect: impl Fn() -> Result<Client, Refusal>,
) -> io::Result<()> {
    writeln!(to, r#"{{"v":[1]}}"#)?;
    to.flush()?;
    let mut line = Zeroizing::new(String::with_capacity(4096));
    while from.by_ref().take(LONGEST).read_line(&mut line)? > 0 {
        let question = serde_json::from_str::<Question>(&line).ok();
        line.clear();
        let done = match &question {
            Some(question) => question.answer(&connect),
            None => Err(No::Because(
                "Doma Keys doesn't understand this version of Cargo.".into(),
            )),
        };
        let other = |message: &str| json!({ "kind": "other", "message": message, "caused-by": [] });
        let answer = done.unwrap_or_else(|why| {
            let error = match why {
                No::NotHere => json!({ "kind": "not-found" }),
                No::NotPossible => json!({ "kind": "operation-not-supported" }),
                No::Because(message) => other(&message),
                No::Locked => other(&Refusal::Locked.to_string()),
            };
            Zeroizing::new(json!({ "Err": error }).to_string())
        });
        to.write_all(answer.as_bytes())?;
        to.write_all(b"\n")?;
        to.flush()?;
    }
    Ok(())
}

impl Question {
    fn answer(
        &self,
        connect: &dyn Fn() -> Result<Client, Refusal>,
    ) -> Result<Zeroizing<String>, No> {
        // Without a name, only `--index` says which one it is.
        let name = self.registry.name.as_deref().ok_or(No::NotHere)?;
        match self.kind.as_str() {
            "get" => {
                let token = self.token(name, &mut connect()?);
                let (token, again) = token.map_err(|why| match why {
                    // It has stayed there when the others moved, and works without Doma Keys.
                    No::Locked if moving::cargo_has_a_token(name) => No::NotHere,
                    why => why,
                })?;
                let token = Zeroizing::new(
                    serde_json::to_string(token.reveal())
                        .map_err(|_| No::Because("The token isn't one.".into()))?,
                );
                Ok(Zeroizing::new(format!(
                    r#"{{"Ok":{{"kind":"get","token":{},"cache":"{again}","operation_independent":false}}}}"#,
                    *token
                )))
            }
            "login" => self.login(name, &mut connect()?),
            "logout" => Err(No::Because(format!(
                "The token is in Doma Keys. Delete “{}” there.",
                title(name)
            ))),
            _ => Err(No::NotPossible),
        }
    }

    /// The token, and for how long Cargo may remember it.
    fn token(&self, registry: &str, keys: &mut Client) -> Result<(Secret, &'static str), No> {
        let server = server(&self.registry.index_url);
        let from = origin(registry);
        let package = |version: bool| {
            let name = self.name.as_deref().unwrap_or("a package");
            match self.vers.as_deref().filter(|_| version) {
                Some(version) => format!("{name} {version}"),
                None => name.to_owned(),
            }
        };
        let (what, package) = match self.operation.as_deref() {
            Some("read") | None => {
                let wants = Wants::Server {
                    name: server.into(),
                };
                if server == CRATES_IO_SERVER {
                    // Without a token in here, Cargo has to look in its own file, or it says too late that there is none.
                    let is_here = keys.names()?.iter().any(|name| name.from == from);
                    let word = is_here.then(|| Secret::new(NOT_NEEDED));
                    return word.map(|word| (word, "never")).ok_or(No::NotHere);
                }
                return Ok((give(keys, from, wants)?, "session"));
            }
            Some("owners") => ("owner", package(false)),
            Some(what @ ("publish" | "yank" | "unyank")) => (what, package(true)),
            // Nobody could say what it is.
            Some(_) => return Err(No::NotPossible),
        };
        let wants = Wants::Publish {
            what: what.into(),
            package,
            server: Some(server.into()),
        };
        Ok((give(keys, from, wants)?, "never"))
    }

    /// `cargo login`: a new token takes the place of the one that is there, after a question.
    fn login(&self, registry: &str, keys: &mut Client) -> Result<Zeroizing<String>, No> {
        let token = match &self.token {
            Some(token) => Secret::from(token.0.clone()),
            None => {
                let at = self
                    .login_url
                    .as_deref()
                    .unwrap_or(&self.registry.index_url);
                let said = prompt::hidden(&format!("Paste the token from {}: ", plain(at)));
                said.map_err(|error| {
                    No::Because(format!("There is nobody to ask for the token: {error}."))
                })?
            }
        };
        if token.reveal().trim().is_empty() {
            return Err(No::Because("That is no token.".into()));
        }
        let server = server(&self.registry.index_url);
        let new = entry(registry, server, Secret::new(token.reveal().trim()));
        keys.keep(new, true)?;
        Ok(Zeroizing::new(r#"{"Ok":{"kind":"login"}}"#.into()))
    }
}

fn title(registry: &str) -> &str {
    match registry {
        CRATES_IO => CRATES_IO_SERVER,
        other => other,
    }
}

/// The token of a registry, on its way into Doma Keys.
pub fn entry(registry: &str, server: &str, token: Secret) -> NewEntry {
    NewEntry::token(title(registry), &origin(registry), server, token)
}

fn give(keys: &mut Client, from: String, wants: Wants) -> Result<Secret, Refusal> {
    let mut values = keys.give(Find::From(from), &[field::TOKEN], wants)?;
    values
        .pop()
        .map(|(_, token)| token)
        .ok_or(Refusal::NoSuchEntry)
}

/// An address from a registry, for a terminal.
fn plain(address: &str) -> String {
    address
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registry_is_its_server_and_not_its_name() {
        for (index, of) in [
            ("https://github.com/rust-lang/crates.io-index", "crates.io"),
            ("sparse+https://index.crates.io/", "crates.io"),
            (
                "registry+https://github.com/rust-lang/crates.io-index",
                "crates.io",
            ),
            (
                "sparse+https://index.crates.io.evil.example/",
                "index.crates.io.evil.example",
            ),
            (
                "sparse+https://crates.work.example/api/",
                "crates.work.example",
            ),
            (
                "sparse+https://index.crates.io@evil.example/",
                "evil.example",
            ),
            (
                "https://github.com/rust-lang/crates.io-index2",
                "github.com",
            ),
            ("sparse+https://index.crates.io.git/", "index.crates.io.git"),
        ] {
            assert_eq!(server(index), of, "{index}");
        }
    }

    #[test]
    fn a_token_never_shows_in_a_question() {
        let line = r#"{"v":1,"registry":{"index-url":"x"},"kind":"login","token":"cio_secret"}"#;
        let question: Question = serde_json::from_str(line).unwrap();
        assert!(!format!("{question:?}").contains("cio_secret"));
    }
}
