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

#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod types;

pub use types::{Answer, By, Entry, Grant, Kind, Question, Shown, Verdict};

use doma_bus::{Error, GuardProxy};
use doma_who::{Chain, Reader};
use serde::de::DeserializeOwned;
use std::os::fd::{AsFd, OwnedFd};
use zbus::names::UniqueName;

/// Where hooks of `sudo` and others ask, which run as root and can't wait for a message bus.
pub const SOCKET: &str = "/run/doma/guard/root.sock";
/// The system user of the vault of Doma Keys. Beside root, only this one may ask and write into the log.
pub const KEYS_USER: &str = "doma-keys";
/// The system user that shows the questions, so that no program of the owner can reach into the window.
pub const WINDOW_USER: &str = "doma-question";

/// The service, for whoever asks it.
#[derive(Debug, Clone)]
pub struct Guard {
    proxy: GuardProxy<'static>,
}

impl Guard {
    pub async fn system() -> Result<Guard, Error> {
        Guard::on(&zbus::Connection::system().await?).await
    }

    pub async fn on(bus: &zbus::Connection) -> Result<Guard, Error> {
        let proxy = GuardProxy::builder(bus)
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        Ok(Guard { proxy })
    }

    /// For its signals.
    pub fn proxy(&self) -> &GuardProxy<'static> {
        &self.proxy
    }

    /// Asks the owner, if nothing allows it yet, and waits for the answer. It also gets into the log. Only for root and for the vault of
    /// Doma Keys. Dropping this closes the window only once `who` has ended.
    pub async fn ask(&self, question: &Question, who: impl AsFd) -> Result<Verdict, Error> {
        let answer = self.proxy.ask(&json(question)?, who.as_fd().into()).await;
        read(&answer.map_err(Error::from)?)
    }

    /// Adds a line to the log, for something that nobody was asked about. For the same ones.
    pub async fn write(&self, entry: &Entry) -> Result<(), Error> {
        Ok(self.proxy.write(&json(entry)?).await?)
    }

    /// The log, the newest line first. `None` for every kind.
    pub async fn log(&self, kind: Option<Kind>) -> Result<Vec<Entry>, Error> {
        let kind = match kind {
            Some(kind) => json(&kind)?.trim_matches('"').to_owned(),
            None => String::new(),
        };
        read(&self.proxy.log(&kind).await?)
    }

    /// What is allowed right now.
    pub async fn allowed(&self) -> Result<Vec<Grant>, Error> {
        read(&self.proxy.allowed().await?)
    }

    /// Takes a permission back. Anybody may, because it only makes things stricter.
    pub async fn take_back(&self, id: u64) -> Result<(), Error> {
        Ok(self.proxy.take_back(id).await?)
    }
}

/// Which program has sent this message, for a service of root. `None` if it has gone, or the bus doesn't know.
///
/// The owner clicked in it if [`Chain::part_of_doma`] is a name, and typed it if [`Chain::typed`]. Ask for everything else.
pub async fn caller(
    bus: &zbus::Connection,
    reader: &Reader,
    sender: &UniqueName<'_>,
) -> Option<(Chain, OwnedFd)> {
    let known = zbus::fdo::DBusProxy::new(bus).await.ok()?;
    let ask = || known.get_connection_credentials(sender.to_owned().into());
    let pid = ask().await.ok()?.process_id()?;
    let held = doma_who::hold(i32::try_from(pid).ok()?)?;
    let chain = reader.of_pidfd(held.as_fd())?;
    // Its number could have gone to another process before anybody held it. Then its connection is over.
    (ask().await.ok()?.process_id() == Some(pid)).then_some((chain, held))
}

pub(crate) fn json(value: &impl serde::Serialize) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|error| Error::Failed(format!("{error}.")))
}

pub(crate) fn read<T: DeserializeOwned>(text: &str) -> Result<T, Error> {
    serde_json::from_str(text).map_err(|error| Error::Failed(format!("{error}.")))
}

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
