//! The set of files for the repository, the other computers, and the 24 words, on top of `doma-vault`.
//!
//! Whoever carries the files is believed in nothing. The profile service brings the set as it is there ([`Request::Exchange`]) and hears what
//! it should be instead. It says when it has sent that ([`Request::Sent`]) or why it can't ([`Request::Stays`]). **That something has
//! arrived counts only once a set that came back from there says so.**

use crate::core::{Open, id};
use crate::service::{now, refused};
use doma_keys::Id;
use doma_keys::{
    About, AtHost, Bytes, Computer, Files, GoneComputer, Hint, HostKey, Inside, Paper, Refusal,
    Reply, Request, Secret, Travel, Why,
};
use doma_vault::{Access, Asked, Notice, RecoveryKey, Set, Stamp};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What this computer remembers of that, in `here.sealed`. **Only add fields.**
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Carried {
    /// When the repository had last what this computer has.
    pub last: Option<Timestamp>,
    /// Why nothing gets there.
    pub why: Option<Why>,
    /// The owner wants to be let in without the words.
    pub asks: bool,
    /// They have said that both screens show this code.
    pub compared: Option<String>,
    pub hints: Vec<Hint>,
    /// When this computer has last taken in everything that the repository had.
    pub took: Option<Timestamp>,
}

fn time(milliseconds: u64) -> Option<Timestamp> {
    Timestamp::from_millisecond(i64::try_from(milliseconds).ok()?).ok()
}

fn files(files: Files) -> doma_vault::Files {
    let files = files.0.into_iter();
    files.map(|(path, file)| (path, file.0)).collect()
}

fn to_carry(files: doma_vault::Files) -> Files {
    let files = files.into_iter();
    Files(files.map(|(path, file)| (path, Bytes(file))).collect())
}

/// The sentence of `doma-secrets` says which word is wrong, and never what somebody has typed.
fn parse(words: &Secret) -> Result<RecoveryKey, Refusal> {
    RecoveryKey::parse(words.reveal()).map_err(|error| Refusal::Other(error.to_string()))
}

fn from_words(error: doma_vault::Error) -> Refusal {
    match error {
        doma_vault::Error::Secrets(doma_secrets::Error::WrongRecoveryKey) => Refusal::WrongWords,
        error => refused(error),
    }
}

/// Answers `Exchange`, `Sent`, `Stays`, `OwnKey`, `Computers`, `LookInside`, `Words`, `NewWords`, `WasLost`, `AskToEnter`, `SameCode`, `LetIn`,
/// `SendAway`, `RemoveComputer`, `GitKey`, `AtHost`, `IsAtHost`, `OnlyIReadIt` and `BringCopy`. `core.rs` tells everybody afterwards what has
/// changed.
pub fn more(open: &mut Open, request: Request) -> Result<Reply, Refusal> {
    let now = now();
    let reply = match request {
        Request::Exchange { there } => exchange(open, files(there), now),
        Request::Sent { files: sent } => {
            // One that this computer hasn't made says nothing.
            open.vault.sent(&files(sent)).map_err(refused)?;
            open.here.travel.why = None;
            Ok(Reply::Done)
        }
        Request::Stays { why } => {
            open.here.travel.why = Some(why);
            Ok(Reply::Done)
        }
        Request::OwnKey { line } => {
            let line = line.trim();
            let is_one = line.len() < 2_000 && !line.contains(['\n', '\r']);
            if !is_in(open) {
                // The carrier says it again later, and not only at the next sign-in.
                return Err(Refusal::Other("Nobody has typed the 24 words yet.".into()));
            }
            if is_one {
                open.vault.note_own_key(line, now).map_err(refused)?;
            }
            Ok(Reply::Done)
        }
        Request::Computers => computers(open),
        Request::LookInside { words } => look_inside(open, &parse(&words)?),
        Request::Words { words } => {
            words_typed(open, &parse(&words)?, now)?;
            Ok(Reply::Done)
        }
        Request::NewWords { words } => {
            open.vault
                .change_words(&parse(&words)?, now)
                .map_err(refused)?;
            Ok(Reply::Done)
        }
        Request::WasLost { name } => {
            // Everybody else is taken off the list.
            if name != open.vault.computer() {
                return Err(Refusal::NoSuchEntry);
            }
            // Only if this computer has really taken a place.
            open.vault.was_lost(now).map_err(refused)?;
            Ok(Reply::Done)
        }
        Request::AskToEnter => {
            let nobody =
                "Doma hasn't found your other computers yet. Your repository has nothing of them.";
            let there = open.vault.found();
            let there = there.ok_or_else(|| Refusal::Other(nobody.into()))?;
            let code = match open.vault.access() {
                Ok(Access::Asking { code, .. }) => code,
                _ => {
                    open.here.travel.compared = None;
                    open.vault.ask(&there).map_err(refused)?.0.code
                }
            };
            open.here.travel.asks = true;
            Ok(Reply::Text(code))
        }
        Request::SameCode { code } => match open.vault.access() {
            Ok(Access::Asking { code: own, .. }) if own == code => {
                open.here.travel.compared = Some(code);
                Ok(Reply::Done)
            }
            _ => Err(Refusal::Other(OTHER_CODE.into())),
        },
        Request::LetIn { name, code } => {
            let asking = asking(open, &name, &code)?;
            open.vault.allow(&asking, now).map_err(refused)?;
            Ok(Reply::Done)
        }
        Request::SendAway { name, code } => {
            let asking = asking(open, &name, &code)?;
            open.vault.decline(&asking).map_err(refused)?;
            Ok(Reply::Done)
        }
        Request::RemoveComputer { name, words } => {
            let words = words.as_ref().map(parse).transpose()?;
            open.vault
                .remove_computer(&name, words.as_ref(), now)
                .map_err(from_words)?;
            Ok(Reply::Done)
        }
        Request::GitKey => {
            let paper = open.vault.paper();
            let first = || Refusal::Other("Type your 24 words first.".into());
            Ok(Reply::Text(paper.ok_or_else(first)?.line))
        }
        Request::AtHost => Ok(Reply::AtHost(at_host(open))),
        Request::IsAtHost { key, yes } => {
            let key = match &key {
                HostKey::Paper => doma_vault::HostKey::Paper,
                HostKey::Computer(name) => doma_vault::HostKey::Computer(name),
            };
            open.vault.note_at_host(key, yes, now).map_err(refused)?;
            Ok(Reply::Done)
        }
        Request::OnlyIReadIt { yes } => {
            open.here.only_i_read_it = yes;
            Ok(Reply::Done)
        }
        Request::BringCopy { file, words } => {
            let words = parse(&words)?;
            let took = open.vault.take_in_copy(&file.0, &words, now);
            let took = took.map_err(from_words)?;
            Ok(Reply::Imported {
                new: took.new,
                changed: took.changed,
                same: took.same,
                deleted: took.deleted,
                unread: took.unread,
            })
        }
        _ => Err(Refusal::NotKnown),
    };
    settle(open);
    reply
}

/// What was ignored about an entry counts again once that is another one.
fn settle(open: &mut Open) {
    for path in open.vault.take_changed() {
        if let Some(id) = id(&path) {
            crate::checks::is_different(&mut open.here, &id);
        }
    }
}

/// Whether this computer belongs to the set in the repository, or would be the first in it.
fn is_in(open: &Open) -> bool {
    matches!(open.vault.access(), Ok(Access::Allowed { .. })) && open.vault.found().is_none()
}

/// The time at which something has happened, by milliseconds.
fn exchange(open: &mut Open, there: doma_vault::Files, now: u64) -> Result<Reply, Refusal> {
    let mut answer = None;
    if open.here.travel.asks {
        let compared = open.here.travel.compared.clone();
        let asked = open.vault.asked(&there, compared.as_deref());
        match asked.map_err(refused)? {
            Asked::LetIn => {
                let notices = open.vault.enter(None, &there, now).map_err(refused)?;
                open.here.travel.asks = false;
                open.here.travel.compared = None;
                note(open, notices);
            }
            Asked::Send(files) => answer = Some(files),
            // The owner hasn't said yet that both screens show the same, or somebody else has answered.
            Asked::Waits | Asked::Compare(_) => return Ok(exchanged(open, None)),
            Asked::Declined | Asked::NobodyThere => open.here.travel.asks = false,
        }
    }
    if answer.is_none() {
        let notices = open.vault.take_in(&there, now).map_err(refused)?;
        note(open, notices);
        open.here.travel.took = Some(Timestamp::now());
        tidy(open, now);
        answer = open.vault.to_send(&there, now).map_err(refused)?;
    }
    if answer.is_none() && open.vault.is_together().map_err(refused)? {
        open.here.travel.last = Some(Timestamp::now());
        open.here.travel.why = None;
    }
    Ok(exchanged(open, answer))
}

fn exchanged(open: &Open, files: Option<doma_vault::Files>) -> Reply {
    Reply::Exchange {
        files: files.map(to_carry),
        only_i_read_it: open.here.only_i_read_it,
    }
}

/// For **To look at**, each of them once.
fn note(open: &mut Open, notices: Vec<Notice>) {
    for notice in notices {
        let hint = match notice {
            Notice::BecameOne {
                name,
                had_another: true,
            } => had_another_hint(id(&name)),
            Notice::WentBack { .. }
            | Notice::NotWhole
            | Notice::Strange(_)
            | Notice::KeyFromStranger => Hint {
                id: None,
                about: About::WentBack,
            },
            Notice::BecameOne { .. } | Notice::Removed | Notice::NotIn => continue,
        };
        notes_hint(open, hint);
    }
}

fn had_another_hint(id: Option<Id>) -> Hint {
    Hint {
        id,
        about: About::HadAnother,
    }
}

fn notes_hint(open: &mut Open, hint: Hint) {
    // It has happened again since somebody has ignored it.
    open.here.ignored.retain(|ignored| *ignored != hint);
    if !open.here.travel.hints.contains(&hint) {
        open.here.travel.hints.push(hint);
    }
}

/// The same password was changed here and at 1Password. The one that lost is in **Earlier values**.
pub(crate) fn had_another(open: &mut Open, id: &Id) {
    notes_hint(open, had_another_hint(Some(id.clone())));
}

/// Whether other computers can know something that this one hasn't heard: there is a repository, and nobody has taken in what is there for an
/// hour.
pub(crate) fn is_behind(open: &Open, now: Timestamp) -> bool {
    const LONG_AGO: SignedDuration = SignedDuration::from_mins(60);
    let has_others = match status(open) {
        // They are there, and nobody has let this one in yet.
        Travel::Found { .. } => return true,
        Travel::Together { .. } => true,
        Travel::OnlyHere { why } => matches!(why, Why::MayNotSend | Why::NobodyKnows),
        _ => false,
    };
    let took = open.here.travel.took;
    has_others && took.is_none_or(|took| now.duration_since(took).abs() > LONG_AGO)
}

/// Between two looks, not more than this counts. **A clock that is put right jumps by years,** and from here that looks like a computer that was
/// off for so long. What somebody has deleted a minute ago would be gone for good, on all computers.
const COUNTS: u64 = 7 * 24 * 60 * 60 * 1000;

/// Lets go of what was deleted 30 days ago. After opening, and after each look.
pub fn tidy(open: &mut Open, now: u64) {
    let millis = |at: Timestamp| u64::try_from(at.as_millisecond()).unwrap_or_default();
    let last = open.here.looked.map_or(now, millis);
    let jump = now.saturating_sub(last).saturating_sub(COUNTS);
    open.here.looked = time(now);
    let deleted: Vec<(String, bool)> = open
        .vault
        .entries()
        .filter(|(_, entry)| entry.deleted().is_some())
        .map(|(path, entry)| (path.to_owned(), entry.is_erased()))
        .collect();
    let mut seen = BTreeMap::new();
    for (path, is_erased) in deleted {
        let Some(id) = id(&path).filter(|_| !is_erased) else {
            continue;
        };
        let first = open.here.deleted.get(id.as_str()).copied();
        let first = first.map_or(now, |first| millis(first).saturating_add(jump).min(now));
        seen.insert(id.to_string(), time(first).unwrap_or(Timestamp::MIN));
        let tidied = open
            .vault
            .change(&path, now, |entry, _| entry.tidy(first, now));
        if let Err(error) = tidied {
            tracing::warn!("What was deleted long ago stays for now: {error}");
        }
    }
    open.here.deleted = seen;
    let vault = &open.vault;
    open.here.was_in.retain(|id, _| {
        let entry = Id::parse(id).and_then(|id| vault.get(&crate::core::path(&id)));
        entry.is_some_and(|entry| !entry.is_erased())
    });
}

const OTHER_CODE: &str = "This computer doesn't ask any more, or its code is another one now.";

fn asking(open: &Open, name: &str, code: &str) -> Result<doma_vault::Asking, Refusal> {
    let asking = open.vault.asking().map_err(refused)?;
    let mut asking = asking.into_iter();
    asking
        .find(|asking| asking.computer == name && asking.code == code)
        .ok_or_else(|| Refusal::Other(OTHER_CODE.into()))
}

fn computers(open: &Open) -> Result<Reply, Refusal> {
    let own = open.vault.computer();
    let mut list = match is_in(open) {
        true => open.vault.computers().map_err(refused)?,
        false => Vec::new(),
    };
    if !list.iter().any(|name| name == own) {
        list.insert(0, own.to_owned());
    }
    // When each has changed something last, by the entries themselves.
    let mut last: BTreeMap<&str, u64> = BTreeMap::new();
    for (_, entry) in open.vault.entries() {
        for value in entry.fields().flat_map(|(_, values)| values) {
            let Stamp { time, by } = &value.at;
            let last = last.entry(by).or_default();
            *last = (*last).max(*time);
        }
    }
    let list = list.into_iter().map(|name| Computer {
        is_this: name == own,
        last: last.get(name.as_str()).and_then(|at| time(*at)),
        name,
    });
    let mut asking: Vec<doma_keys::Asking> = Vec::new();
    // Its own question is among them, so that a window can show the code again.
    if let Ok(Access::Asking { computer, code }) = open.vault.access() {
        asking.push(doma_keys::Asking {
            name: computer,
            code,
        });
    }
    let others = open.vault.asking().map_err(refused)?.into_iter();
    asking.extend(others.map(|asking| doma_keys::Asking {
        name: asking.computer,
        code: asking.code,
    }));
    Ok(Reply::Computers {
        list: list.collect(),
        asking,
    })
}

fn look_inside(open: &Open, words: &RecoveryKey) -> Result<Reply, Refusal> {
    let Some(there) = open.vault.found() else {
        // These would be other words than those that open what is here.
        let own = open.vault.recovery_id().map_err(refused)?;
        return match own {
            Some(own) if own != words.id() => Err(Refusal::WrongWords),
            _ => Ok(Reply::Inside(None)),
        };
    };
    let set = Set::open(&there, words).map_err(from_words)?;
    let entries = set.count();
    let written = set.written;
    Ok(Reply::Inside(Some(Inside {
        by: written.as_ref().map(|at| at.by.clone()).unwrap_or_default(),
        at: written.and_then(|at| time(at.time)),
        entries,
        is_vouched: set.is_vouched,
        takes_a_place: set
            .computers
            .iter()
            .any(|name| name == open.vault.computer()),
        computers: set.computers,
    })))
}

/// The first time, on a new computer, or once more because somebody has to vouch for this set.
fn words_typed(open: &mut Open, words: &RecoveryKey, now: u64) -> Result<(), Refusal> {
    if let Some(there) = open.vault.found() {
        let entered = open.vault.enter(Some(words), &there, now);
        let notices = entered.map_err(from_words)?;
        open.here.travel.asks = false;
        note(open, notices);
        return Ok(());
    }
    match open.vault.access().map_err(refused)? {
        Access::NotSetUp => open.vault.set_words(words, now).map_err(refused),
        Access::Allowed { .. } => open.vault.vouch(words, now).map_err(from_words),
        _ => {
            let nobody =
                "Doma hasn't found your other computers yet. It needs the network for that.";
            Err(Refusal::Other(nobody.into()))
        }
    }
}

fn at_host(open: &Open) -> AtHost {
    let mark = open.vault.recovery_id().ok().flatten();
    let paper = open.vault.paper().map(|paper| Paper {
        by: paper.by,
        mark: mark.unwrap_or_default(),
        line: paper.line,
        is_at_host: paper.at_host,
    });
    let removed = open.vault.removed().into_iter();
    AtHost {
        paper,
        removed: removed
            .filter(|removed| removed.is_at_host)
            .map(|removed| GoneComputer {
                name: removed.name,
                at: time(removed.at),
                line: removed.line,
            })
            .collect(),
    }
}

/// What the setup of this computer has left for the first sign-in: the owner has typed the 24 words there. `password` is that of the
/// sign-in. After an error the file stays, and the owner types the words here.
pub fn arrive(open: &mut Open, file: &[u8], password: &[u8]) -> Result<(), Refusal> {
    open.vault.unpack(file, password, now()).map_err(refused)?;
    settle(open);
    Ok(())
}

/// How far the entries of this computer have come.
pub fn status(open: &Open) -> Travel {
    let access = open.vault.access().unwrap_or(Access::NotSetUp);
    let found = open.vault.found();
    if (found.is_some() || access == Access::Removed) && open.vault.was_in() {
        return Travel::OnlyHere { why: Why::Removed };
    }
    if let Some(there) = found {
        let list = there.get("secrets/keys.toml");
        let list = list.map(|list| String::from_utf8_lossy(list).into_owned());
        let computers = doma_vault::names_on(&list.unwrap_or_default());
        return Travel::Found {
            // Who has written it last, and when, only the words show.
            at: None,
            by: match &computers[..] {
                [only] => only.clone(),
                _ => String::new(),
            },
            computers,
        };
    }
    let carried = &open.here.travel;
    match (access, carried.why) {
        (Access::Allowed { .. }, Some(why)) => Travel::OnlyHere { why },
        (Access::Allowed { .. }, None) => Travel::Together {
            last: carried.last,
            waits: !open.vault.is_together().unwrap_or_default(),
        },
        _ => Travel::NoWords,
    }
}

/// For **To look at**, what has to do with the other computers. `core.rs` adds what [`status`] says.
pub fn hints(open: &Open) -> Vec<Hint> {
    let about = |about| Hint { id: None, about };
    let mut hints = open.here.travel.hints.clone();
    for removed in open.vault.removed() {
        if removed.is_at_host {
            hints.push(about(About::StillAtHost(removed.name.clone())));
        }
        let knew = removed.knew.iter().filter_map(|path| id(path));
        hints.extend(knew.map(|id| Hint {
            id: Some(id),
            about: About::KnownTo(removed.name.clone()),
        }));
    }
    if open.vault.took_a_place() {
        hints.push(about(About::TookAPlace(open.vault.computer().into())));
    }
    if open.vault.needs_words().unwrap_or_default() {
        hints.push(about(About::NoWords));
    }
    if let Ok(newer @ 1..) = u32::try_from(open.vault.newer()) {
        hints.push(about(About::Newer(newer)));
    }
    if let Ok(unreadable @ 1..) = u32::try_from(open.vault.unreadable()) {
        hints.push(about(About::Unreadable(unreadable)));
    }
    hints
}

/// What is ready for the repository while it is locked. Everything in it is sealed.
#[derive(Default)]
pub struct Held {
    /// The set that was there at the last look. Only that one can be replaced without opening anything.
    there: String,
    files: Option<doma_vault::Files>,
    only_i_read_it: bool,
}

/// It is about to be locked. Seals what the repository doesn't have yet for the way.
pub fn closing(open: &mut Open) -> Held {
    let is_done = open.vault.is_together().unwrap_or_default();
    let has_news = open.vault.has_news().unwrap_or(true);
    let files = match is_in(open) && !is_done && has_news {
        true => open.vault.whole(now()).unwrap_or_else(|error| {
            tracing::warn!("What is new here waits for the next sign-in: {error}");
            None
        }),
        false => None,
    };
    Held {
        there: open.vault.seen_there().to_owned(),
        files,
        only_i_read_it: open.here.only_i_read_it,
    }
}

impl Held {
    /// What the carrier hears while it is locked.
    pub fn answer(&mut self, request: Request) -> Result<Reply, Refusal> {
        match request {
            Request::Exchange { there } => {
                let ready = self.files.clone().ok_or(Refusal::Locked)?;
                // Another computer has sent something meanwhile, and that has to be taken in first.
                if doma_vault::checksum(&files(there)) != self.there {
                    return Err(Refusal::Locked);
                }
                Ok(Reply::Exchange {
                    files: Some(to_carry(ready)),
                    only_i_read_it: self.only_i_read_it,
                })
            }
            Request::Sent { files: sent } => {
                if self.files != Some(files(sent)) {
                    return Err(Refusal::Locked);
                }
                self.files = None;
                Ok(Reply::Done)
            }
            _ => Err(Refusal::Locked),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Here;
    use doma_vault::{Entry, InMemory, Vault};
    use std::sync::Arc;

    const DAY: u64 = 24 * 60 * 60 * 1000;

    fn begun() -> (tempfile::TempDir, Open) {
        let folder = tempfile::tempdir().unwrap();
        let own = Arc::<InMemory>::default();
        let vault = Vault::begin(&folder.path().join("set"), own, "pc").unwrap();
        let here = Here::default();
        (folder, Open { vault, here })
    }

    fn add(open: &mut Open, title: &str, time: u64) -> String {
        let at = Stamp {
            time,
            by: "pc".into(),
        };
        let mut entry = Entry::new("note", at.clone());
        entry.set("title", Some(title), at.clone());
        entry.set("note", Some("text"), at);
        open.vault.add(entry).unwrap()
    }

    /// The other computer was a year behind when it has deleted something.
    #[test]
    fn thirty_days_begin_when_this_computer_has_seen_it() {
        let (_folder, mut open) = begun();
        let today = now();
        let path = add(&mut open, "Old", today - 400 * DAY);
        let delete = |entry: &mut Entry, _: Stamp| {
            let by = "laptop".into();
            entry.delete(Stamp {
                time: today - 365 * DAY,
                by,
            });
        };
        open.vault.change(&path, today, delete).unwrap();
        tidy(&mut open, today);
        assert_eq!(open.here.deleted.len(), 1);
        for day in 1..30 {
            tidy(&mut open, today + day * DAY);
        }
        assert!(!open.vault.get(&path).unwrap().is_erased());
        tidy(&mut open, today + 31 * DAY);
        assert!(open.vault.get(&path).unwrap().is_erased());
        tidy(&mut open, today + 32 * DAY);
        assert!(open.here.deleted.is_empty());
    }

    /// The battery of the clock was empty, so it was another year until the network came.
    #[test]
    fn a_clock_that_is_put_right_takes_nothing_out_of_deleted() {
        let today = now();
        for wrong in [today - 5 * 365 * DAY, today + 5 * 365 * DAY] {
            let (_folder, mut open) = begun();
            let before = add(&mut open, "Before", today - 90 * DAY);
            let delete = |entry: &mut Entry, at: Stamp| entry.delete(at);
            open.vault
                .change(&before, today - 10 * DAY, delete)
                .unwrap();
            tidy(&mut open, today - 10 * DAY);
            tidy(&mut open, today);
            let path = add(&mut open, "New", today - 90 * DAY);
            open.vault.change(&path, wrong, delete).unwrap();
            tidy(&mut open, wrong);
            tidy(&mut open, today);
            for path in [&before, &path] {
                assert!(!open.vault.get(path).unwrap().is_erased());
            }
            // And the 30 days still end.
            for day in 1..=31 {
                tidy(&mut open, today + day * DAY);
            }
            assert!(open.vault.get(&before).unwrap().is_erased());
        }
    }

    #[test]
    fn a_copy_comes_back_with_the_words() {
        let (_folder, mut open) = begun();
        add(&mut open, "A", 1);
        assert!(
            open.vault.sealed_copy(now()).is_err(),
            "nobody could open it"
        );
        let words = || Secret::new("abandon ".repeat(23) + "art");
        more(&mut open, Request::Words { words: words() }).unwrap();
        let file = open.vault.sealed_copy(now()).unwrap();
        let (_other, mut other) = begun();
        let bring = |file: &[u8]| Request::BringCopy {
            file: Bytes(file.to_vec()),
            words: words(),
        };
        let took = more(&mut other, bring(&file)).unwrap();
        assert!(matches!(took, Reply::Imported { new: 1, .. }), "{took:?}");
        let took = more(&mut other, bring(&file)).unwrap();
        assert!(matches!(
            took,
            Reply::Imported {
                new: 0,
                same: 1,
                ..
            }
        ));
        // The words of a copy don't become those of this computer. The window asks for that by itself.
        assert_eq!(status(&other), Travel::NoWords);
        for end in [20, 1000, file.len() - 1] {
            let cut = more(&mut other, bring(&file[..end]));
            assert!(matches!(cut, Err(Refusal::Other(_))), "{end}: {cut:?}");
        }
        assert!(matches!(
            more(&mut other, bring(b"x")),
            Err(Refusal::Other(_))
        ));
    }
}
