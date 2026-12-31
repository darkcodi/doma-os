//! **Import…**: a file of 1Password, a table, `.env` files and SSH keys, with what is left out by name. An encrypted copy of Doma Keys comes
//! back here as well. Package 9.
//!
//! The window never looks into a file itself: `doma-key-reader` does that without any rights (`crates/key-import`), and then it ends. The
//! window has the entries only between the second page and the click on **Import**.
//!
//! | File | What it has |
//! | --- | --- |
//! | [`files`] | The dialog for files, opening one, and deleting it. **Export…** uses it, too |
//! | `after.rs` | What the last page does when somebody clicks **Finish** |
//! | `view.rs` | The three pages |

mod after;
pub mod files;
mod view;

use crate::part::{self, Msg, Part, Stays};
use doma_guard::clean;
use doma_key_import::{Question, Source, Trouble, reader};
use doma_keys::window::{self, Place};
use doma_keys::{
    Bytes, Event as Happened, Kind, NewEntry, Reply, Request, Row, Secret, Status, Travel, field,
};
use doma_toolkit::{Cx, Event, Value, View, ViewCx, What, WindowSpec};
use files::{Ask, Chosen, Same};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

const KEY: &str = "import";

const CHOSEN: u32 = 1;
const READ: u32 = 2;
const STATUS: u32 = 3;
const IMPORTED: u32 = 4;
const FINISHED: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Which,
    What,
    Done,
}

/// What a file wants to have before it opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needs {
    Nothing,
    Passphrase,
    /// It is an encrypted copy.
    Words,
}

/// What comes in, for the list.
struct Line {
    title: String,
    kind: Kind,
    about: String,
}

/// What is in the file, until it is in Doma Keys.
struct Comes {
    source: Source,
    entries: Vec<NewEntry>,
    lines: Vec<Line>,
    left_out: Vec<String>,
    remarks: Vec<String>,
}

/// What came of it.
struct Done {
    /// `None` for an encrypted copy.
    source: Option<Source>,
    new: usize,
    changed: usize,
    same: usize,
    deleted: usize,
    /// Entries of an encrypted copy that don't open.
    unread: usize,
    left_out: usize,
    /// How many entries say **File in 1Password**.
    with_files: usize,
}

pub struct Import {
    page: Page,
    /// As it was typed or picked: `~/Downloads/a.1pux`.
    file: String,
    needs: Needs,
    typed: Zeroizing<String>,
    /// What it does right now. Empty if it waits for the owner.
    busy: &'static str,
    trouble: String,
    /// The file that was read. Another one could take its name.
    same: Option<Same>,
    copy: Option<Bytes>,
    comes: Option<Comes>,
    done: Option<Done>,
    status: Status,
    deletes: bool,
    stays_out: bool,
}

pub fn open() -> Option<Box<dyn Part>> {
    Some(Box::new(Import {
        page: Page::Which,
        file: String::new(),
        needs: Needs::Nothing,
        typed: Zeroizing::default(),
        busy: "",
        trouble: String::new(),
        same: None,
        copy: None,
        comes: None,
        done: None,
        status: Status::default(),
        deletes: false,
        stays_out: false,
    }))
}

enum Content {
    Entries(doma_key_import::Import),
    Copy(Bytes),
}

/// The answer of the thread that has read a file.
struct Read(Result<(Content, Same), Trouble>);

/// Opens the file and has it read. It may take a few seconds.
fn read(path: &Path, passphrase: Option<Secret>) -> Result<(Content, Same), Trouble> {
    use std::io::{Read, Seek};
    let (mut file, same) = files::open(path)?;
    let mut first = [0; 64];
    let length = file.read(&mut first).unwrap_or(0);
    let unread = |_| Trouble::Other("This file can't be read.".into());
    file.rewind().map_err(unread)?;
    if doma_keys::is_a_copy(&first[..length]) {
        let mut all = Vec::new();
        file.take(doma_key_import::LARGEST)
            .read_to_end(&mut all)
            .map_err(unread)?;
        return Ok((Content::Copy(Bytes(all)), same));
    }
    let name = |path: Option<&std::ffi::OsStr>| {
        let name = path.unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    // `..` and links don't belong into the name of a project.
    let whole = path.canonicalize().unwrap_or_else(|_| path.into());
    let folder = whole.parent().unwrap_or(Path::new("/"));
    let question = Question {
        name: name(whole.file_name()),
        folder: folder.to_string_lossy().into_owned(),
        path: files::shown(&whole),
        passphrase,
    };
    Ok((Content::Entries(reader::read(&file, &question)?), same))
}

impl Import {
    fn path(&self) -> PathBuf {
        let file = self.file.trim();
        match file.strip_prefix("~/") {
            Some(rest) => files::home().join(rest),
            None => file.into(),
        }
    }

    /// The name of the file, for sentences.
    fn name(&self) -> String {
        let path = self.path();
        let name = path.file_name().unwrap_or_default();
        clean(&name.to_string_lossy(), 60)
    }

    fn set_file(&mut self, file: String) {
        self.file = file;
        (self.needs, self.copy, self.same) = (Needs::Nothing, None, None);
        self.typed = Zeroizing::default();
        self.trouble.clear();
    }

    /// **Next** on the first page.
    fn go_on(&mut self, cx: &mut Cx<Msg>) {
        self.trouble.clear();
        if let Some(copy) = &self.copy {
            let request = Request::BringCopy {
                file: copy.clone(),
                words: self.take_typed(),
            };
            self.busy = "Bringing it back…";
            part::ask(cx, KEY, IMPORTED, request);
            return;
        }
        let passphrase = (self.needs == Needs::Passphrase).then(|| self.take_typed());
        let path = self.path();
        self.busy = "Reading the file…";
        cx.work(move || Msg::Done {
            to: KEY,
            what: READ,
            done: Box::new(Read(read(&path, passphrase))),
        });
    }

    fn take_typed(&mut self) -> Secret {
        Secret::from(std::mem::take(&mut self.typed))
    }

    fn was_read(&mut self, read: Read, cx: &mut Cx<Msg>) {
        self.busy = "";
        match read.0 {
            Ok((Content::Copy(copy), same)) => {
                (self.copy, self.same) = (Some(copy), Some(same));
                self.needs = Needs::Words;
            }
            Ok((Content::Entries(import), same)) => {
                self.same = Some(same);
                if import.entries.is_empty() {
                    self.trouble = "There is nothing in this file for Doma Keys.".into();
                    return;
                }
                let line = |entry: &NewEntry| {
                    let row = Row::of_new(entry);
                    Line {
                        title: clean(&row.title, 80),
                        about: clean(&row.about, 80),
                        kind: row.kind,
                    }
                };
                let words = |all: Vec<String>| all.iter().map(|text| clean(text, 200)).collect();
                self.comes = Some(Comes {
                    source: import.source,
                    lines: import.entries.iter().map(line).collect(),
                    entries: import.entries,
                    left_out: words(import.left_out),
                    remarks: words(import.remarks),
                });
                self.page = Page::What;
            }
            Err(Trouble::Locked) => self.needs = Needs::Passphrase,
            Err(why) => self.trouble = why.to_string(),
        }
        if self.needs != Needs::Nothing {
            cx.focus(KEY, "import.secret");
        }
    }

    /// **Import** on the second page. The entries go to the service, and nothing of them stays here.
    fn bring(&mut self, cx: &mut Cx<Msg>) {
        let Some(comes) = &mut self.comes else { return };
        let entries = std::mem::take(&mut comes.entries);
        let file_in = format!("{}File in 1Password", field::MORE);
        let with_files = entries.iter().filter(|entry| entry.get(&file_in).is_some());
        self.done = Some(Done {
            source: Some(comes.source),
            new: 0,
            changed: 0,
            same: 0,
            deleted: 0,
            unread: 0,
            left_out: comes.left_out.len(),
            with_files: with_files.count(),
        });
        self.trouble.clear();
        self.busy = "Importing…";
        part::ask(cx, KEY, IMPORTED, Request::Import { entries });
    }

    fn was_imported(&mut self, answer: Result<Reply, doma_keys::Refusal>, cx: &mut Cx<Msg>) {
        self.busy = "";
        self.comes = None;
        match answer {
            Ok(Reply::Imported {
                new,
                changed,
                same,
                deleted,
                unread,
            }) => {
                let done = self.done.take();
                let done = done.unwrap_or(Done {
                    source: None,
                    new,
                    changed,
                    same,
                    deleted,
                    unread,
                    left_out: 0,
                    with_files: 0,
                });
                self.done = Some(Done {
                    new,
                    changed,
                    same,
                    deleted,
                    unread,
                    ..done
                });
                self.copy = None;
                self.page = Page::Done;
                part::ask(cx, KEY, STATUS, Request::Status);
            }
            Ok(_) => self.failed("Doma Keys gave an odd answer. Nothing has come in.".into()),
            Err(why) => self.failed(why.to_string()),
        }
    }

    /// Nothing has come in, and nothing of the file is here any more. The first page can read it again.
    fn failed(&mut self, why: String) {
        self.trouble = why;
        self.done = None;
        self.page = Page::Which;
    }

    /// Whether the last page offers to delete the file. The others have a place where they are used, and something else moves them.
    fn is_an_export(&self) -> bool {
        let source = self.done.as_ref().and_then(|done| done.source);
        matches!(
            source,
            Some(Source::OnePassword | Source::Firefox | Source::Table)
        )
    }

    fn may_delete(&self) -> bool {
        self.is_an_export() && self.same.is_some() && self.status.files_may_go()
    }

    fn was_told(&mut self, status: Status) {
        let could = self.may_delete();
        self.status = status;
        if !could && self.may_delete() {
            // What was left out is only in the file.
            self.deletes = self.done.as_ref().is_some_and(|done| done.left_out == 0);
        }
    }

    fn finish(&mut self, cx: &mut Cx<Msg>) -> Stays {
        let file = (self.deletes && self.may_delete()).then_some(self.same);
        let file = file.flatten().map(|same| (self.path(), same));
        if file.is_none() && !self.stays_out {
            return self.close(cx);
        }
        self.busy = "Finishing…";
        let stays_out = self.stays_out;
        cx.spawn(async move {
            Msg::Done {
                to: KEY,
                what: FINISHED,
                done: Box::new(after::finish(file, stays_out).await),
            }
        });
        Stays::Open
    }

    /// Until the 24 words are typed, one forgotten password would lose everything that has just come in. So the way leads there.
    fn close(&self, cx: &mut Cx<Msg>) -> Stays {
        let is_new = self.done.as_ref().is_some_and(|done| done.new > 0);
        if is_new && self.status.travel == Travel::NoWords {
            part::go_to(cx, Place::page(window::Page::Computers));
        }
        Stays::Closes
    }

    fn was_finished(&mut self, finished: after::Finished, cx: &mut Cx<Msg>) -> Stays {
        self.busy = "";
        // What has worked isn't done twice.
        self.deletes &= finished.file.is_err();
        self.stays_out &= finished.setting.is_err();
        let mut troubles = [finished.file, finished.setting].into_iter();
        match troubles.find_map(Result::err) {
            Some(why) => {
                self.trouble = why;
                Stays::Open
            }
            None => self.close(cx),
        }
    }
}

impl Part for Import {
    fn key(&self) -> &'static str {
        KEY
    }

    fn window(&self) -> WindowSpec {
        view::window()
    }

    fn view(&self, cx: &ViewCx) -> View {
        view::view(self, cx)
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) {
        part::ask(cx, KEY, STATUS, Request::Status);
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays {
        let is_free = self.busy.is_empty();
        match (event.id.as_str(), event.what) {
            // Closing it in the middle of an import changes nothing about that.
            ("", What::Close | What::Cancel) | ("import.cancel", What::Activate) => {
                return Stays::Closes;
            }
            ("import.file", What::Change(Value::Text(file))) if is_free => self.set_file(file),
            ("import.choose", What::Activate) if is_free => {
                let ask = Ask::Open {
                    title: "Bring in passwords and keys",
                };
                files::choose(cx, KEY, CHOSEN, ask);
            }
            ("import.secret", What::Change(Value::Text(typed))) if is_free => {
                self.typed = Zeroizing::new(typed);
            }
            ("import.next", What::Activate) if is_free => match self.page {
                Page::Which if self.can_go_on() => self.go_on(cx),
                Page::Which => {}
                Page::What => self.bring(cx),
                Page::Done => return self.finish(cx),
            },
            ("import.back", What::Activate) if is_free && self.page == Page::What => {
                self.comes = None;
                self.page = Page::Which;
            }
            // This window stays, because its file is still there.
            ("import.same", What::Activate) if is_free => {
                part::go_to(cx, Place::page(window::Page::OnePassword));
            }
            ("import.delete", What::Change(Value::Bool(on))) => self.deletes = on,
            ("import.stay-out", What::Change(Value::Bool(on))) => self.stays_out = on,
            _ => {}
        }
        Stays::Open
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) -> Stays {
        match message {
            Msg::Happened(Happened::Status(status)) => self.was_told(status),
            Msg::Answer { what, answer, .. } => match (what, answer) {
                (STATUS, Ok(Reply::Status(status))) => self.was_told(status),
                (IMPORTED, answer) => self.was_imported(answer, cx),
                _ => {}
            },
            Msg::Done { what, done, .. } => match what {
                CHOSEN => match done.downcast::<Chosen>().map(|chosen| chosen.0) {
                    Ok(Ok(files)) => {
                        if let Some(file) = files.first() {
                            self.set_file(files::shown(file));
                        }
                    }
                    Ok(Err(why)) => self.trouble = why,
                    Err(_) => {}
                },
                READ => {
                    if let Ok(read) = done.downcast::<Read>() {
                        self.was_read(*read, cx);
                    }
                }
                FINISHED => {
                    if let Ok(finished) = done.downcast::<after::Finished>() {
                        return self.was_finished(*finished, cx);
                    }
                }
                _ => {}
            },
            _ => {}
        }
        Stays::Open
    }

    fn locked(&mut self) -> Stays {
        self.typed = Zeroizing::default();
        self.comes = None;
        match self.page {
            // Nothing secret is on it, and it says what is left to do.
            Page::Done => Stays::Open,
            _ => Stays::Closes,
        }
    }
}

impl Import {
    fn can_go_on(&self) -> bool {
        !self.file.trim().is_empty()
            && (self.needs == Needs::Nothing || !self.typed.trim().is_empty())
    }
}
