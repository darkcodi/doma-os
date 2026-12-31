//! **Move in SSH keys…**: takes private keys out of `~/.ssh` and into Doma Keys. `doma_key_programs::move_in` finds them, tries each one at
//! its server and moves it. This is the window around that.
//!
//! **No key leaves its file before the 24 words are typed.** Until then it is in both places, and the window says so.

use crate::part::{self, Msg, Part, Stays};
use crate::view::MAIN;
use doma_guard::clean;
use doma_key_programs::move_in;
use doma_keys::{Client, Secret};
use doma_toolkit::Part as Ground;
use doma_toolkit::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

const KEY: &str = "move-in";
const LIST: &str = "move-in.list";
const ROW: &str = "move-in.key.";
const TICK: &str = "move-in.take.";

/// A key in a file.
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// `~/.ssh/id_ed25519`
    pub file: String,
    pub name: String,
    /// `Ed25519`
    pub kind: String,
    pub servers: Vec<String>,
    pub needs_passphrase: bool,
    /// Why it can't move in.
    pub why_not: Option<String>,
}

/// What came of one.
#[derive(Debug, Clone)]
pub struct Moved {
    pub file_is_gone: bool,
    pub waits_for_words: bool,
    /// No server knows the key, so only the owner can say whether its file goes: [`Mover::take_away`].
    pub is_untried: bool,
    /// What its server has said.
    pub said: String,
}

/// Who finds keys and moves them. Both take their time.
pub trait Mover: Send + Sync {
    fn found(&self) -> Vec<Found>;
    /// The one with this number among those that were found.
    fn move_in(
        &self,
        keys: &mut Client,
        at: usize,
        passphrase: Option<Secret>,
    ) -> Result<Moved, String>;
    /// Removes the file of one that [nobody could try](Moved::is_untried).
    fn take_away(&self, keys: &mut Client, at: usize) -> Result<Moved, String>;
}

struct Key {
    found: Found,
    takes: bool,
    done: Option<Result<Moved, String>>,
}

pub struct MoveIn {
    mover: Arc<dyn Mover>,
    /// `None` until they are found.
    keys: Option<Vec<Key>>,
    chosen: Option<usize>,
    passphrase: Secret,
    /// The one that is on its way.
    moving: Option<usize>,
}

pub fn open() -> Option<Box<dyn Part>> {
    let home = std::env::home_dir()?;
    Some(with(Arc::new(Here {
        home,
        found: Mutex::default(),
        left: Mutex::default(),
    })))
}

/// This computer.
struct Here {
    home: PathBuf,
    found: Mutex<Vec<move_in::Found>>,
    /// The files of keys that nobody could try, by the number of the key.
    left: Mutex<BTreeMap<usize, move_in::Left>>,
}

fn shown(moved: &move_in::Moved) -> Moved {
    Moved {
        file_is_gone: moved.file_is_gone,
        waits_for_words: moved.waits_for_words,
        is_untried: moved.left.is_some(),
        said: moved.said.clone(),
    }
}

impl Mover for Here {
    fn found(&self) -> Vec<Found> {
        let found = move_in::found(&self.home);
        let shown = |key: &move_in::Found| {
            let file = match key.file.strip_prefix(&self.home) {
                Ok(inside) => format!("~/{}", inside.display()),
                Err(_) => key.file.display().to_string(),
            };
            Found {
                file,
                name: key.name.clone(),
                kind: key.kind.clone(),
                servers: key.servers.clone(),
                needs_passphrase: key.needs_passphrase,
                why_not: key.why_not.clone(),
            }
        };
        let all = found.iter().map(shown).collect();
        *self.found.lock().unwrap_or_else(PoisonError::into_inner) = found;
        all
    }

    fn move_in(
        &self,
        keys: &mut Client,
        at: usize,
        passphrase: Option<Secret>,
    ) -> Result<Moved, String> {
        let found = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        let found = found.get(at).cloned().ok_or("This key has gone.")?;
        let moved = move_in::move_in(keys, &self.home, &found, passphrase)?;
        let is = shown(&moved);
        let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        left.extend(moved.left.map(|one| (at, one)));
        Ok(is)
    }

    fn take_away(&self, keys: &mut Client, at: usize) -> Result<Moved, String> {
        let left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        let left = left.get(&at).cloned().ok_or("This key has gone.")?;
        move_in::take_away(keys, &self.home, &left).map(|moved| shown(&moved))
    }
}

pub fn with(mover: Arc<dyn Mover>) -> Box<dyn Part> {
    Box::new(MoveIn {
        mover,
        keys: None,
        chosen: None,
        passphrase: Secret::default(),
        moving: None,
    })
}

impl MoveIn {
    fn waiting(&self) -> impl Iterator<Item = (usize, &Key)> {
        let keys = self.keys.iter().flatten().enumerate();
        keys.filter(|(_, key)| key.takes && !matches!(key.done, Some(Ok(_))))
    }

    /// One after the other, because each can ask for something.
    fn next(&mut self, cx: &mut Cx<Msg>) {
        // The chosen one goes first, because a passphrase was typed for that one.
        let chosen = self.chosen;
        let next = self.waiting().filter(|(_, key)| key.done.is_none());
        let next = next.min_by_key(|(at, _)| (Some(*at) != chosen, *at));
        let next = next.map(|(at, key)| (at, key.found.needs_passphrase));
        let Some((at, needs)) = next else {
            self.moving = None;
            return;
        };
        self.chosen = Some(at);
        if needs && self.passphrase.is_empty() {
            self.moving = None;
            cx.focus(KEY, "move-in.passphrase");
            return;
        }
        let passphrase = needs.then(|| std::mem::take(&mut self.passphrase));
        self.works(at, cx, move |mover, keys| {
            mover.move_in(keys, at, passphrase)
        });
    }

    fn works(
        &mut self,
        at: usize,
        cx: &mut Cx<Msg>,
        work: impl FnOnce(&dyn Mover, &mut Client) -> Result<Moved, String> + Send + 'static,
    ) {
        self.moving = Some(at);
        let (mover, socket) = (self.mover.clone(), part::socket());
        cx.work(move || {
            let moved = part::with_client(socket, |keys| Ok(work(&*mover, keys)));
            let moved = moved.unwrap_or_else(|why| Err(why.to_string()));
            Msg::Done {
                to: KEY,
                what: 1,
                done: Box::new((at, moved)),
            }
        });
    }

    /// The chosen one, if only its file is left to do.
    fn untried(&self) -> Option<usize> {
        let at = self.chosen.filter(|_| self.moving.is_none())?;
        let done = self.keys.as_ref()?.get(at)?.done.as_ref()?;
        done.as_ref()
            .is_ok_and(|moved| moved.is_untried)
            .then_some(at)
    }

    fn state(&self, at: usize, key: &Key) -> (&'static str, String) {
        match (&key.done, &key.found.why_not) {
            _ if self.moving == Some(at) => ("recent", "Moving in...".into()),
            (Some(Ok(moved)), _) if moved.file_is_gone => ("ok", "It is in Doma Keys".into()),
            (Some(Ok(_)), _) => ("ok", "In Doma Keys, and still in its file".into()),
            (Some(Err(_)), _) => ("error", "It stays where it is".into()),
            (None, Some(_)) => ("info", "It can't move in".into()),
            (None, None) => ("key-file", "In its file".into()),
        }
    }

    /// More about the chosen one.
    fn about(&self) -> String {
        let key = self.chosen.and_then(|at| self.keys.as_ref()?.get(at));
        let Some(key) = key else { return String::new() };
        match (&key.done, &key.found.why_not) {
            (Some(Err(why)), _) => clean(why, 400),
            (Some(Ok(moved)), _) if moved.waits_for_words => {
                "Its file goes once your 24 words are typed. Until then, one forgotten password would lose the key.".into()
            }
            (Some(Ok(moved)), _) => match moved.said.is_empty() {
                true => "ssh and Git go on using it, and Doma asks when a program wants it.".into(),
                false => clean(&moved.said, 400),
            },
            (None, Some(why)) => clean(why, 400),
            (None, None) if key.found.needs_passphrase => {
                "It has a passphrase. Type it once, and from then on Doma Keys keeps it safe.".into()
            }
            (None, None) => match key.found.servers.is_empty() {
                true => "Doma puts it in. It knows no server to try it at, so the private file stays until you say that it can go.".into(),
                false => format!(
                    "Doma tries it at {}, and then takes the private file away. The .pub stays.",
                    clean(&key.found.servers.join(", "), 100)
                ),
            },
        }
    }

    fn waits_for_words(&self) -> bool {
        let mut done = self
            .keys
            .iter()
            .flatten()
            .filter_map(|key| key.done.as_ref());
        done.any(|done| done.as_ref().is_ok_and(|moved| moved.waits_for_words))
    }

    fn list(&self, keys: &[Key], cx: &ViewCx) -> View {
        let [name, kind, state] = cx.look().size.keys.move_in;
        let columns = Columns::new([
            Column::new("name", "Key", name).unsorted(),
            Column::new("kind", "Sort", kind).unsorted(),
            Column::growing("state", "Where it is", state).unsorted(),
        ])
        .fit(cx, LIST);
        List::new(LIST, keys.len())
            .name("SSH keys")
            .columns(&columns)
            .selection(&Selection::maybe(self.chosen))
            .show(cx, |at| {
                let key = &keys[at];
                let title = clean(&key.found.name, 60);
                let is_done = matches!(key.done, Some(Ok(_)));
                let can = key.found.why_not.is_none() && !is_done && self.moving.is_none();
                let tick = tick(format!("{TICK}{at}"), title.as_str(), key.takes).disabled(!can);
                let (picture, words) = self.state(at, key);
                let cells = [
                    named_with(tick, clean(&key.found.file, 80)),
                    text(clean(&key.found.kind, 40)).cut_end(),
                    row([icon(picture, 16.0), text(words.as_str()).cut_end()])
                        .gap(4.0)
                        .align(Align::Center),
                ];
                columns
                    .row(cx, cells)
                    .id(format!("{ROW}{at}"))
                    .name(title)
                    .value(words)
            })
            .bar_when_needed()
            .surface(Ground::Sunk)
            .first_focus()
    }
}

impl Part for MoveIn {
    fn key(&self) -> &'static str {
        KEY
    }

    fn window(&self) -> WindowSpec {
        WindowSpec::dialog(
            KEY,
            "Move in SSH keys",
            MAIN,
            Look::built_in().size.keys.move_in_window,
        )
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) {
        let mover = self.mover.clone();
        cx.work(move || Msg::Done {
            to: KEY,
            what: 0,
            done: Box::new(mover.found()),
        });
    }

    fn view(&self, cx: &ViewCx) -> View {
        let sizes = &cx.look().size.keys;
        let words = "An SSH key in a file can be copied by every program that runs as you. In Doma Keys, programs use it without seeing it, and only once you allow that.";
        let inside = match &self.keys {
            None => empty("move-in.empty", "Looking into ~/.ssh...", "").surface(Ground::Sunk),
            Some(keys) if keys.is_empty() => empty(
                "move-in.empty",
                "No keys in ~/.ssh",
                "Doma's own key for your profile isn't one of them.",
            )
            .surface(Ground::Sunk),
            Some(keys) => self.list(keys, cx),
        };
        let chosen = self.chosen.and_then(|at| self.keys.as_ref()?.get(at));
        let asks = chosen.is_some_and(|key| {
            key.found.needs_passphrase && key.takes && !matches!(key.done, Some(Ok(_)))
        });
        let field = password_field("move-in.passphrase", self.passphrase.reveal())
            .name("Passphrase")
            .disabled(self.moving.is_some())
            .grow();
        let passphrase = row([text("Passphrase:"), field])
            .gap(8.0)
            .align(Align::Center);
        let passphrase = match asks {
            true => passphrase,
            false => gap(0.0),
        };
        let some = self.waiting().next().is_some();
        let needs = asks && self.passphrase.is_empty();
        let first = match self.waits_for_words() {
            true => button("move-in.words", "Type the 24 words..."),
            false => button("move-in.move", "Move in")
                .on_return()
                .disabled(!some || needs || self.moving.is_some()),
        };
        let done = !some && self.keys.is_some();
        let away = self
            .untried()
            .map(|_| button("move-in.take-away", "Take the file away"));
        column([
            paragraph(words),
            column([inside.grow()])
                .align(Align::Stretch)
                .height(sizes.move_in_list)
                .margins(8.0, 0.0, 8.0, 0.0),
            column([
                paragraph(self.about()).id("move-in.about"),
                passphrase.margins(6.0, 0.0, 0.0, 0.0),
            ])
            .align(Align::Stretch)
            .height(sizes.move_in_about),
            buttons([first].into_iter().chain(away).chain([
                button("move-in.close", if done { "Close" } else { "Cancel" }).on_escape(),
            ]))
            .margins(8.0, 0.0, 0.0, 0.0),
        ])
        .align(Align::Stretch)
        .padding(12.0)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays {
        match (event.id.as_str(), event.what) {
            ("move-in.close", What::Activate) | ("", What::Close | What::Cancel) => {
                return Stays::Closes;
            }
            (LIST, What::Select(selection)) => {
                if self.chosen != selection.lead {
                    self.passphrase = Secret::default();
                }
                self.chosen = selection.lead;
            }
            ("move-in.passphrase", What::Change(Value::Text(text))) => {
                self.passphrase = Secret::new(text)
            }
            ("move-in.move", What::Activate) if self.moving.is_none() => {
                // Those that didn't work before are tried again.
                for key in self.keys.iter_mut().flatten() {
                    key.done.take_if(|done| done.is_err());
                }
                self.next(cx);
            }
            ("move-in.take-away", What::Activate) => {
                if let Some(at) = self.untried() {
                    self.works(at, cx, move |mover, keys| mover.take_away(keys, at));
                }
            }
            ("move-in.words", What::Activate) => {
                part::words(cx);
                return Stays::Closes;
            }
            (id, What::Change(Value::Bool(on))) => {
                let at = id
                    .strip_prefix(TICK)
                    .and_then(|at| at.parse::<usize>().ok());
                if let Some(at) = at
                    && let Some(key) = self.keys.as_mut().and_then(|keys| keys.get_mut(at))
                {
                    key.takes = on && key.found.why_not.is_none();
                    self.chosen = Some(at);
                }
            }
            _ => {}
        }
        Stays::Open
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Stays {
        match message {
            Msg::Done { what: 0, done, .. } => {
                if let Ok(found) = done.downcast::<Vec<Found>>() {
                    let keys = found.into_iter().map(|found| Key {
                        takes: found.why_not.is_none(),
                        found,
                        done: None,
                    });
                    let keys: Vec<Key> = keys.collect();
                    self.chosen = (!keys.is_empty()).then_some(0);
                    self.keys = Some(keys);
                }
            }
            Msg::Done { what: 1, done, .. } => {
                if let Ok(done) = done.downcast::<(usize, Result<Moved, String>)>() {
                    let (at, moved) = *done;
                    if let Some(key) = self.keys.as_mut().and_then(|keys| keys.get_mut(at)) {
                        key.done = Some(moved);
                    }
                    self.next(cx);
                }
            }

            _ => {}
        }
        Stays::Open
    }

    fn locked(&mut self) -> Stays {
        self.passphrase = Secret::default();
        Stays::Closes
    }
}

#[cfg(test)]
pub(crate) mod tests;
