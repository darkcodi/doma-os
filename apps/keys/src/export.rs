//! **Export…**: an encrypted copy, a table for another password manager, and SSH keys as files. Package 9.
//!
//! The service asks before it gives everything away at once, in the window of the guard. So nobody is asked here as well. An encrypted copy
//! comes back with **Import…**.

use crate::import::files::{self, Ask, Chosen};
use crate::part::{self, Msg, Part as Window, Stays};
use doma_guard::clean;
use doma_keys::{
    Event as Happened, Exported, How, Id, Kind, Reason, Refusal, Reply, Request, Row, State,
    Status, Travel, field,
};
use doma_toolkit::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const KEY: &str = "export";
const LIST: &str = "export.keys.list";

const STATUS: u32 = 1;
const ROWS: u32 = 2;
const CHOSEN: u32 = 3;
const EXPORTED: u32 = 4;
const WRITTEN: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Sealed,
    Table,
    Keys,
}

/// An SSH key that can become a file.
struct Own {
    id: Id,
    title: String,
    about: String,
    public: String,
    on: bool,
}

pub struct Export {
    way: Way,
    keys: Vec<Own>,
    chosen: Selection,
    status: Status,
    busy: &'static str,
    trouble: String,
    /// What has worked.
    said: String,
    place: Option<PathBuf>,
}

pub fn open() -> Option<Box<dyn Window>> {
    Some(Box::new(Export {
        way: Way::Sealed,
        keys: Vec::new(),
        chosen: Selection::none(),
        status: Status::default(),
        busy: "",
        trouble: String::new(),
        said: String::new(),
        place: None,
    }))
}

struct Written {
    /// `Ok` is what the window says afterwards.
    said: Result<String, String>,
    /// These keys are files by now.
    keys: Vec<Id>,
}

/// A name for a file out of a title, which can have anything in it.
fn name_of(title: &str) -> String {
    let fine = |c: char| match c {
        c if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '@' | '+') => c,
        _ => '-',
    };
    let name: String = title.trim().chars().map(fine).take(60).collect();
    let name = name.trim_matches(['-', '.']);
    match name {
        "" => "key".into(),
        name => name.into(),
    }
}

/// Fetches one key after the other and writes it. None of them is in the memory of the window for longer than that.
fn write_keys(socket: Option<PathBuf>, folder: &Path, keys: Vec<(Id, String, String)>) -> Written {
    let mut names = BTreeSet::new();
    let mut done = Vec::new();
    let all = keys.len();
    let write = || -> Result<(), String> {
        for (id, title, public) in keys {
            let own = name_of(&title);
            let mut name = own.clone();
            for number in 2.. {
                if names.insert(name.clone()) {
                    break;
                }
                name = format!("{own}-{number}");
            }
            let request = Request::Show {
                id: id.clone(),
                field: field::PRIVATE_KEY.into(),
                since: None,
                why: Reason::File,
            };
            let value = part::with_client(socket.clone(), |keys| keys.ask(&request));
            let secret = match value {
                Ok(Reply::Secret(secret)) => secret,
                Ok(_) => return Err("Doma Keys gave an odd answer.".into()),
                Err(Refusal::TooOften) => {
                    return Err(
                        "Doma Keys gives at most 20 in a minute. Save the others after that."
                            .into(),
                    );
                }
                Err(why) => return Err(why.to_string()),
            };
            files::write(&folder.join(&name), secret.reveal().as_bytes(), true)?;
            if !public.is_empty() {
                let line = format!("{public}\n");
                files::write(&folder.join(format!("{name}.pub")), line.as_bytes(), true)?;
            }
            done.push(id);
        }
        Ok(())
    };
    let result = write();
    let count = match all {
        1 => "The key is".to_owned(),
        all => format!("{all} keys are"),
    };
    let said = match result {
        Ok(()) => Ok(format!(
            "{count} in {}. They have no passphrase, so keep the files to yourself.",
            clean(&files::shown(folder), 80)
        )),
        Err(why) if !done.is_empty() => Err(format!("{} of {all} are written. {why}", done.len())),
        Err(why) => Err(why),
    };
    Written { said, keys: done }
}

fn write_all(path: &Path, file: Exported, left_out: usize) -> Written {
    let name = clean(&files::shown(path), 80);
    let (written, said) = match file {
        Exported::Sealed(bytes) => (
            files::write(path, &bytes.0, false),
            format!("{name} is there. Only the 24 words open it. Import… brings it back."),
        ),
        Exported::Table(text) => {
            let more = match left_out {
                0 => String::new(),
                1 => " 1 entry has no place in a table.".into(),
                count => format!(" {count} entries have no place in a table."),
            };
            let said =
                format!("{name} is there.{more} Delete it as soon as the other program has it.");
            (files::write(path, text.reveal().as_bytes(), false), said)
        }
    };
    Written {
        said: written.map(|()| said),
        keys: Vec::new(),
    }
}

impl Export {
    /// Without the words, nothing could open the copy any more.
    fn has_words(&self) -> bool {
        !matches!(
            self.status.travel,
            Travel::NoWords | Travel::Found { .. } | Travel::Other
        )
    }

    fn is_ready(&self) -> bool {
        self.busy.is_empty()
            && self.status.state == State::Open
            && match self.way {
                Way::Sealed => self.has_words(),
                Way::Table => true,
                Way::Keys => self.keys.iter().any(|key| key.on),
            }
    }

    fn was_told(&mut self, status: Status) {
        self.status = status;
    }

    fn set_rows(&mut self, rows: Vec<Row>) {
        let keys = rows
            .into_iter()
            .filter(|row| row.kind == Kind::SshKey && row.deleted.is_none());
        let mut keys: Vec<Own> = keys
            .map(|row| Own {
                title: clean(&row.title, 80),
                about: clean(&row.about, 80),
                id: row.id,
                public: row.public_key,
                on: true,
            })
            .collect();
        keys.sort_by_key(|key| key.title.to_lowercase());
        self.keys = keys;
    }

    fn save(&mut self, cx: &mut Cx<Msg>) {
        self.trouble.clear();
        self.said.clear();
        let day = cx.now().date();
        let ask = match self.way {
            Way::Sealed => Ask::Save {
                title: "Save an encrypted copy",
                name: format!("Doma Keys {day}.doma-keys"),
            },
            Way::Table => Ask::Save {
                title: "Save a table with all passwords",
                name: format!("Passwords {day}.csv"),
            },
            Way::Keys => Ask::Folder {
                title: "Where do the SSH keys go?",
            },
        };
        files::choose(cx, KEY, CHOSEN, ask);
    }

    fn was_chosen(&mut self, place: PathBuf, cx: &mut Cx<Msg>) {
        let how = match self.way {
            Way::Sealed => How::Sealed,
            Way::Table => How::Table,
            Way::Keys => {
                let these = self.keys.iter().filter(|key| key.on);
                let these: Vec<_> = these
                    .map(|key| (key.id.clone(), key.title.clone(), key.public.clone()))
                    .collect();
                let socket = part::socket();
                self.busy = "Writing the files…";
                cx.work(move || Msg::Done {
                    to: KEY,
                    what: WRITTEN,
                    done: Box::new(write_keys(socket, &place, these)),
                });
                return;
            }
        };
        self.place = Some(place);
        self.busy = "Doma asks you in a window of its own…";
        part::ask(cx, KEY, EXPORTED, Request::Export { how });
    }

    fn was_exported(&mut self, answer: Result<Reply, Refusal>, cx: &mut Cx<Msg>) {
        self.busy = "";
        let place = self.place.take();
        match (answer, place) {
            (Ok(Reply::Exported { file, left_out }), Some(place)) => {
                self.busy = "Writing the file…";
                cx.work(move || Msg::Done {
                    to: KEY,
                    what: WRITTEN,
                    done: Box::new(write_all(&place, file, left_out)),
                });
            }
            (Err(why), _) => self.trouble = why.to_string(),
            _ => self.trouble = "Doma Keys gave an odd answer.".into(),
        }
    }

    fn says(&self) -> View {
        let is_trouble = self.busy.is_empty() && !self.trouble.is_empty();
        let words = match (self.busy, is_trouble) {
            (_, true) => self.trouble.as_str(),
            ("", _) => self.said.as_str(),
            (busy, _) => busy,
        };
        let line = label("export.says", words).wrapped();
        match is_trouble {
            true => line.ink(Paint::Warn),
            false => line,
        }
    }

    fn ways(&self, cx: &ViewCx) -> View {
        let indent = cx.look().size.keys_parts.indent;
        let is_free = self.busy.is_empty();
        let way = |id: &str, own: Way, title: &str, words: String| {
            column([
                radio(id, title.to_owned(), self.way == own).enabled(is_free),
                paragraph(words).soft().margins(2.0, 0.0, 0.0, indent),
            ])
        };
        let sealed = match self.has_words() {
            true => {
                "Only the 24 words open it. Keep it on a USB drive, in case everything else is lost."
            }
            false => "Only the 24 words open it. Type them first, in Computers… in the menu Tools.",
        };
        let keys = match self.keys.len() {
            0 => "There are no SSH keys in Doma Keys.",
            _ => "Each one becomes a file without a passphrase.",
        };
        let list = List::new(LIST, self.keys.len())
            .name("SSH keys")
            .selection(&self.chosen)
            .show(cx, |at| {
                let key = &self.keys[at];
                row([
                    named_with(
                        tick(format!("export.key.{at}"), key.title.as_str(), key.on),
                        key.title.as_str(),
                    )
                    .grow(),
                    text(key.about.as_str()).soft(),
                ])
                .id(format!("export.line.{at}"))
                .role(Kit::ListItem)
                .name(key.title.as_str())
            })
            .surface(Part::Sunk)
            .bar_when_needed()
            .height(cx.look().size.keys_parts.keys)
            .margins(4.0, 0.0, 0.0, indent);
        let shows_keys = self.way == Way::Keys && !self.keys.is_empty();
        radios(
            "export.way",
            "What to save",
            [
                way("export.sealed", Way::Sealed, "An encrypted copy of everything", sealed.into()),
                way(
                    "export.table",
                    Way::Table,
                    "A table for another password manager",
                    "It has the name, website, user name, password, one-time code and note of each login, and everybody who gets it can \
                     read them. Everything else has no place in it, such as SSH keys, tokens and passkeys."
                        .into(),
                ),
                way("export.keys", Way::Keys, "SSH keys as files", keys.into()),
            ]
            .into_iter()
            .chain(shows_keys.then_some(list)),
        )
        .gap(10.0)
    }
}

impl Window for Export {
    fn key(&self) -> &'static str {
        KEY
    }

    fn window(&self) -> WindowSpec {
        let width = Look::built_in().size.keys_parts.export;
        WindowSpec::dialog(KEY, "Export", "keys", width).icon("key")
    }

    fn view(&self, cx: &ViewCx) -> View {
        dialog(
            "save",
            [self.ways(cx), self.says().margins(10.0, 0.0, 0.0, 0.0)],
            [
                button("export.save", "Save…")
                    .on_return()
                    .enabled(self.is_ready()),
                button("export.close", "Close").on_escape(),
            ],
        )
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) {
        part::ask(cx, KEY, STATUS, Request::Status);
        part::ask(cx, KEY, ROWS, Request::Rows { apps: false });
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays {
        let is_free = self.busy.is_empty();
        match (event.id.as_str(), event.what) {
            ("", What::Close | What::Cancel) | ("export.close", What::Activate) => {
                return Stays::Closes;
            }
            ("export.sealed", What::Change(_)) if is_free => self.way = Way::Sealed,
            ("export.table", What::Change(_)) if is_free => self.way = Way::Table,
            ("export.keys", What::Change(_)) if is_free => self.way = Way::Keys,
            ("export.save", What::Activate) if self.is_ready() => self.save(cx),
            (LIST, What::Select(chosen)) => self.chosen = chosen,
            (LIST, What::Key(key)) if key.is(Key::Char(' ')) => {
                let rows: Vec<usize> = self.chosen.rows().collect();
                let on = !rows
                    .iter()
                    .all(|at| self.keys.get(*at).is_some_and(|key| key.on));
                for at in rows {
                    if let Some(key) = self.keys.get_mut(at) {
                        key.on = on;
                    }
                }
            }
            (id, What::Change(Value::Bool(on))) => {
                let at = id
                    .strip_prefix("export.key.")
                    .and_then(|at| at.parse::<usize>().ok());
                if let Some(key) = at.and_then(|at| self.keys.get_mut(at)) {
                    key.on = on;
                }
            }
            _ => {}
        }
        Stays::Open
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Stays {
        match message {
            Msg::Happened(Happened::Status(status)) => self.was_told(status),
            Msg::Answer { what, answer, .. } => match (what, answer) {
                (STATUS, Ok(Reply::Status(status))) => self.was_told(status),
                (ROWS, Ok(Reply::Rows(rows))) => self.set_rows(rows),
                (EXPORTED, answer) => self.was_exported(answer, cx),
                (_, Err(why)) => self.trouble = why.to_string(),
                _ => {}
            },
            Msg::Done { what, done, .. } => match what {
                CHOSEN => match done.downcast::<Chosen>().map(|chosen| chosen.0) {
                    Ok(Ok(files)) => {
                        if let Some(place) = files.into_iter().next() {
                            self.was_chosen(place, cx);
                        }
                    }
                    Ok(Err(why)) => self.trouble = why,
                    Err(_) => {}
                },
                WRITTEN => {
                    self.busy = "";
                    if let Ok(written) = done.downcast::<Written>() {
                        match written.said {
                            Ok(said) => self.said = said,
                            Err(why) => {
                                self.trouble = why;
                                // The next **Save…** has only the others. It would stop at the first file that is there.
                                let there = |key: &Own| written.keys.contains(&key.id);
                                self.keys.iter_mut().for_each(|key| key.on &= !there(key));
                            }
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
        Stays::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_becomes_a_name_that_stays_in_its_folder() {
        for (title, name) in [
            ("PC", "PC"),
            ("Server at home", "Server-at-home"),
            ("../../.bashrc", "bashrc"),
            ("..", "key"),
            ("", "key"),
            ("a/b\nc\u{202e}d", "a-b-c-d"),
        ] {
            assert_eq!(name_of(title), name, "{title:?}");
        }
        assert_eq!(name_of(&"x".repeat(500)).len(), 60);
    }
}
