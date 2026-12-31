//! *Refused: your SSH keys*: the balloon about protected files (`docs/PROTECTED_FILES.md`), and the one that says once what is protected now.
//!
//! The guard keeps what was refused. Whoever sends the hint only says that there is something new, and its words come from the guard and from
//! nobody else. **Allow…** allows nothing yet: the guard asks in a window of its own, whoever has clicked here.

use crate::model::Asked;
use doma_bus::Error;
use doma_guard::files::{Files, Refused, State, Thing};
use doma_taskbar::model::apps::Icon;
use doma_taskbar::model::tray::Picture;
use jiff::{SignedDuration, Timestamp};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use tokio::sync::OnceCell;
use zbus::Connection;

/// The hint that `apps/taskbar/src/engine/refused.rs` sends.
pub const HINT: &str = "x-doma-refused";
/// The key of **Allow…**, with the number that the guard has given it. No other program can send a button with this key.
const ALLOW: &str = "doma-refused-allow:";
/// Everything that was refused, in Event Viewer.
const LIST: &str = "doma:events/protected-files";
/// The window in Control Panel.
const WINDOW: &str = "doma:settings/protected-files";
/// Whoever works with something else has to notice it. After that it is on the list.
const SHOWN: i32 = 20_000;
/// An older one was already said, or is too old to be of use.
const RECENT: SignedDuration = SignedDuration::from_secs(15);
/// So many are remembered.
const MOST: usize = 100;
/// So many fit into one balloon.
const SENTENCES: usize = 2;

/// The number in the key of a button.
pub fn number_in(key: &str) -> Option<u64> {
    key.strip_prefix(ALLOW)?.parse().ok()
}

pub fn is_button(key: &str) -> bool {
    key.starts_with(ALLOW)
}

/// The number of a refusal and when the guard wanted it to be said. A new guard begins with the same numbers.
type Said = (Timestamp, u64);

/// The way to the guard, and what was said already.
#[derive(Debug, Default)]
pub struct Guard {
    /// The system bus, if it isn't the usual one.
    bus: Option<Connection>,
    files: OnceCell<Files>,
    told: Mutex<BTreeSet<Said>>,
    /// A file that says that the owner knows what is protected. Without one, nobody is told.
    mark: Option<PathBuf>,
}

impl Guard {
    /// `state` is Doma's folder for what a computer remembers.
    pub fn new(state: PathBuf) -> Guard {
        Guard {
            mark: Some(state.join("knows-protected-files")),
            ..Guard::default()
        }
    }

    pub fn on(self, bus: Connection) -> Guard {
        Guard {
            bus: Some(bus),
            ..self
        }
    }

    async fn files(&self) -> Result<&Files, Error> {
        let connect = || async {
            match &self.bus {
                Some(bus) => Files::on(bus).await,
                None => Files::system().await,
            }
        };
        self.files.get_or_try_init(connect).await
    }

    /// The balloon about everything that the guard wants to be said and nobody has said yet. One signal can be for several.
    pub async fn balloon(&self) -> Result<Option<Asked>, Error> {
        let all = self.files().await?.refused().await?;
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Timestamp::now();
        let new: Vec<&Refused> = all.iter().filter(|one| is_new(one, &told, now)).collect();
        told.extend(new.iter().filter_map(|one| said(one)));
        while told.len() > MOST {
            told.pop_first();
        }
        Ok(match new.as_slice() {
            [] => None,
            [one] => Some(asked(one)),
            some => Some(asked_about(some)),
        })
    }

    /// Asks the owner how far one of them may go. Returns what to say if that doesn't work.
    pub async fn allow(&self, id: u64) -> Option<Asked> {
        let allowed = async { self.files().await?.allow(id).await };
        allowed.await.err().map(|error| failure(&error))
    }

    /// The balloon after the update that has brought all of this, if the owner hasn't seen it on this computer.
    pub async fn beginning(&self) -> Option<Asked> {
        let mark = self.mark.as_ref()?;
        if mark.exists() {
            return None;
        }
        let state = async { self.files().await?.state().await };
        match state.await {
            Ok(state) => beginning(&state),
            Err(error) => {
                tracing::info!("nobody knows what is protected: {error}");
                None
            }
        }
    }

    /// The owner has seen it.
    pub fn knows(&self) {
        let Some(mark) = &self.mark else { return };
        let folder = mark.parent().map(std::fs::create_dir_all);
        let written = folder
            .unwrap_or(Ok(()))
            .and_then(|()| std::fs::write(mark, ""));
        if let Err(error) = written {
            tracing::warn!("this balloon comes again: {}: {error}", mark.display());
        }
    }
}

fn said(one: &Refused) -> Option<Said> {
    one.balloon.map(|at| (at, one.id))
}

/// The guard has marked it, and nobody has said it. What it hasn't marked is only in the list, whatever else is in there.
fn is_new(one: &Refused, told: &BTreeSet<Said>, now: Timestamp) -> bool {
    said(one).is_some_and(|said| !told.contains(&said) && now.duration_since(said.0) < RECENT)
}

/// The text of a notification can have marks, and in this one are names of files.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

fn about(sign: &str, address: &str) -> Asked {
    Asked {
        app: "Doma".into(),
        address: Some(address.into()),
        actions: vec![(address.to_owned(), "Show".to_owned())],
        picture: Some(Picture::Icon(Icon::look(sign))),
        timeout: SHOWN,
        ..Asked::default()
    }
}

fn asked(one: &Refused) -> Asked {
    let mut asked = Asked {
        title: one.title(),
        text: plain(&one.sentence()),
        ..about("shield-warning", LIST)
    };
    if one.can_allow {
        let key = format!("{ALLOW}{}", one.id);
        asked.actions.push((key, "Allow…".into()));
    }
    asked
}

/// Several at once, the first one first. Each of them is in the list, with **Allow** beside it.
fn asked_about(new: &[&Refused]) -> Asked {
    let sentences = new.iter().rev().take(SENTENCES).map(|one| one.sentence());
    let mut text = sentences.collect::<Vec<String>>().join(" ");
    match new.len().saturating_sub(SENTENCES) {
        0 => {}
        1 => text += " One more was refused as well.",
        more => text += &format!(" {more} more were refused as well."),
    }
    let who: BTreeSet<&str> = new.iter().map(|one| one.who.as_str()).collect();
    let title = match who.len() {
        1 => format!("Refused {} times", new.len()),
        many => format!("Refused: {many} programs"),
    };
    Asked {
        title,
        text: plain(&text),
        ..about("shield-warning", LIST)
    }
}

fn failure(error: &Error) -> Asked {
    let text = match error {
        Error::Bus(_) => "The part of Doma that looks after this doesn't answer.".into(),
        error => error.sentence(),
    };
    Asked {
        title: "It couldn't be allowed".into(),
        text: plain(&text),
        ..about("shield-warning", LIST)
    }
}

/// *Protected: SSH keys, Firefox and Telegram.* Nothing if there was nothing to protect.
fn beginning(state: &State) -> Option<Asked> {
    let things = state.began_with.iter().filter_map(|id| Thing::of(id));
    let names: Vec<&str> = things.map(|thing| thing.name).collect();
    let (last, first) = names.split_last()?;
    if !state.on || !state.trouble.is_empty() {
        return None;
    }
    let all = match first {
        [] => last.to_string(),
        first => format!("{} and {last}", first.join(", ")),
    };
    let rest = "Only their own programs can open them now. A backup that runs as you misses them.";
    // More than three don't fit into a title.
    let (title, text) = match names.len() {
        ..=3 => (format!("Protected: {all}"), rest.to_owned()),
        _ => (
            "Protected: your keys and passwords".into(),
            format!("{all}. {rest}"),
        ),
    };
    Some(Asked {
        title,
        text,
        ..about("shield-on", WINDOW)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_balloon_says_who_and_offers_what_can_be() {
        let mut one = Refused {
            id: 7,
            thing: "ssh-keys".into(),
            file: "~/.ssh/a<b>".into(),
            who: "A build script of the project shop".into(),
            starter: "Claude Code".into(),
            started: "cargo".into(),
            can_allow: true,
            balloon: Some(Timestamp::now()),
            ..Refused::default()
        };
        let balloon = asked(&one);
        assert_eq!(balloon.title, "Refused: your SSH keys");
        assert!(balloon.text.contains("~/.ssh/a&lt;b>."), "{}", balloon.text);
        let words: Vec<&str> = balloon.actions.iter().map(|(_, text)| &**text).collect();
        assert_eq!(words, ["Show", "Allow…"]);
        assert_eq!(number_in(&balloon.actions[1].0), Some(7));
        one.can_allow = false;
        assert_eq!(asked(&one).actions.len(), 1);
        // Once, and once more when the guard says so again.
        let (now, mut told) = (Timestamp::now(), BTreeSet::new());
        assert!(is_new(&one, &told, now));
        let later = now + SignedDuration::from_secs(60);
        assert!(!is_new(&one, &told, later));
        told.extend(said(&one));
        assert!(!is_new(&one, &told, now));
        one.balloon = Some(later);
        assert!(is_new(&one, &told, later));
        // What the guard hasn't marked, however new it is.
        one.balloon = None;
        assert!(!is_new(&one, &told, later));
    }

    /// A program can start another one that is refused at the same moment.
    #[test]
    fn nobody_hides_behind_another_one() {
        let one = |id, who: &str, file: &str| Refused {
            id,
            who: who.into(),
            file: file.into(),
            thing: "ssh-keys".into(),
            ..Refused::default()
        };
        let (script, cat, rg) = (
            one(1, "A build script of the project shop", "~/.ssh/work"),
            one(2, "cat", "~/.ssh/other"),
            one(3, "rg", "~/.ssh/other"),
        );
        // The newest one comes first, as the guard says them.
        let two = asked_about(&[&cat, &script]);
        assert_eq!(two.title, "Refused: 2 programs");
        assert_eq!(
            two.text,
            "A build script of the project shop wanted to open ~/.ssh/work. cat wanted to open ~/.ssh/other."
        );
        assert_eq!(two.actions.len(), 1, "each of them has its own question");
        let three = asked_about(&[&rg, &cat, &script]);
        assert_eq!(three.title, "Refused: 3 programs");
        assert!(
            three.text.starts_with("A build script")
                && three.text.ends_with("One more was refused as well.")
        );
        assert_eq!(
            asked_about(&[&cat, &one(4, "cat", "~/x")]).title,
            "Refused 2 times"
        );
    }

    #[test]
    fn the_first_balloon_names_what_was_there() {
        let state = |things: &[&str]| State {
            on: true,
            began_with: things.iter().map(|thing| thing.to_string()).collect(),
            ..State::default()
        };
        let title = |things: &[&str]| beginning(&state(things)).map(|asked| asked.title);
        assert_eq!(title(&[]), None);
        assert_eq!(title(&["ssh-keys"]).unwrap(), "Protected: SSH keys");
        assert_eq!(
            title(&["ssh-keys", "firefox", "telegram"]).unwrap(),
            "Protected: SSH keys, Firefox and Telegram"
        );
        let many = ["ssh-keys", "github-token", "firefox", "telegram", "newer"];
        let many = beginning(&state(&many)).unwrap();
        assert_eq!(many.title, "Protected: your keys and passwords");
        assert!(
            many.text
                .starts_with("SSH keys, GitHub token, Firefox and Telegram. Only")
        );
        // Nothing is protected, so there is nothing to say.
        let broken = State {
            trouble: "The kernel doesn't take it.".into(),
            ..state(&["ssh-keys"])
        };
        assert!(beginning(&broken).is_none());
    }
}
