//! The owner's computers: the 24 words, coming in, letting in, and taking one off the list.

use crate::disk::{read, write};
use crate::entry::Entry;
use crate::keys::{Removing, SIGNED_AS};
use crate::set::{Files, KEY, KEYS, Set, check_size, digest_of_all, hash, text};
use crate::vault::{Seen, Standing, path_of};
use crate::{Error, Notice, Result, Vault};
use doma_keys::field;
use doma_secrets::{Asking, RecoveryKey, names_on};
use std::collections::BTreeSet;

/// What came of a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// [`Vault::enter`] is next.
    LetIn,
    /// Another computer has let this one in. Before that counts, the owner has to say here as well that both screens have shown this code.
    /// Otherwise somebody with the repository could have answered.
    Compare(String),
    /// The set with the question in it.
    Send(Files),
    /// The owner has to answer on another computer.
    Waits,
    Declined,
    /// The repository has no set any more.
    NobodyThere,
}

/// The set of others, in the folder of this computer. It is sealed like everything there.
const FOUND: &str = "found";

/// Entries that are only for the vault. They travel like all others, and no window shows them.
pub(crate) const REMOVED: &str = "removed-computer";
const COMPUTER: &str = "computer";
const PAPER: &str = "paper";
/// This computer has taken the place of one with the same name. That one had this key at the Git host, or nothing is known of it.
const BEFORE: &str = "before";
/// `yes` or `no`: whether the Git host knows a key.
const AT_HOST: &str = "at-host";

pub(crate) fn is_for_the_vault(entry: &Entry) -> bool {
    [REMOVED, COMPUTER, PAPER].contains(&entry.kind.as_str())
}

/// The paper with the 24 words.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Paper {
    /// The computer on which the owner has written it.
    pub by: String,
    /// The line for the Git host, with which the words alone can read the repository.
    pub line: String,
    /// Whether the host knows that line. `None` if nobody has said anything yet.
    pub at_host: Option<bool>,
}

/// A computer that isn't one of the owner's any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub name: String,
    /// Milliseconds since 1970.
    pub at: u64,
    /// The key with which it could write to the repository, if it has said so.
    pub line: Option<String>,
    /// The Git host still lets it in, as far as anybody knows.
    pub is_at_host: bool,
    /// The entries with a password or key that it knew and that is still in use.
    pub knew: Vec<String>,
}

/// Which key at the Git host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostKey<'a> {
    Paper,
    /// Of a computer that was removed.
    Computer(&'a str),
}

impl Vault {
    /// The owner has written the words down and typed them back. From now on they open everything here, and there is something to
    /// [send](Vault::to_send).
    ///
    /// Only if nobody has set the words yet. If the owner's repository has a set of another computer, [`Vault::enter`] is the way.
    pub fn set_words(&mut self, recovery: &RecoveryKey, now: u64) -> Result<()> {
        self.secrets.set_up(&self.computer, recovery)?;
        self.write_key(Some(recovery), BTreeSet::new())?;
        self.note_paper(recovery, now, true)
    }

    /// Types the same words again. They vouch for every computer and for the key of the vault, so a new computer that knows nothing but the
    /// words believes this set. See [`Vault::needs_words`].
    pub fn vouch(&mut self, recovery: &RecoveryKey, now: u64) -> Result<()> {
        self.secrets.recover(&self.computer, recovery)?;
        self.write_key(Some(recovery), self.proofs()?)?;
        self.note_paper(recovery, now, false)
    }

    /// Whether a new computer with nothing but the words would take this set for one of a stranger. That happens if every computer that the
    /// words have let in is gone, and those that are left were let in by them.
    pub fn needs_words(&self) -> Result<bool> {
        if !self.is_allowed()? {
            return Ok(false);
        }
        let Some(written) = self.written()? else {
            return Ok(true);
        };
        let list = text(&read(&self.folder.join(KEYS))?);
        let statement = written.statement();
        let mut proofs = written.proofs.iter();
        Ok(!proofs.any(|proof| {
            let follows = self
                .secrets
                .follows_from_words(&list, SIGNED_AS, &statement, proof);
            follows.unwrap_or_default()
        }))
    }

    /// Another paper takes the place of the old one, because that was lost or somebody has seen it. What the old one could open is only in
    /// Git's history from then on.
    pub fn change_words(&mut self, recovery: &RecoveryKey, now: u64) -> Result<()> {
        if self.recovery_id()?.as_deref() == Some(&recovery.id()) {
            return self.vouch(recovery, now);
        }
        // First, so that the next start goes on if the power fails. Otherwise this computer would show the mark of a paper that opens nothing
        // in the repository.
        self.begin_removing("", now)?;
        if let Err(error) = self.secrets.change_recovery_key(recovery) {
            self.set_removing(None);
            self.keep_keys()?;
            return Err(error.into());
        }
        self.note_paper(recovery, now, true)?;
        self.finish_removing(Some(recovery))
    }

    /// Joins the owner's other computers. With the 24 words it is let in right away. Without them, another computer must have allowed it
    /// after [`Vault::ask`]. What was here before joins theirs.
    ///
    /// **Let the owner look at it first** ([`Set::open`]). This computer can't know whether all computers in there are still theirs.
    pub fn enter(
        &mut self,
        recovery: Option<&RecoveryKey>,
        there: &Files,
        now: u64,
    ) -> Result<Vec<Notice>> {
        self.come_in(recovery, there, true, now)
    }

    /// `is_another`: a computer with this name that is in there already isn't this one.
    pub(crate) fn come_in(
        &mut self,
        recovery: Option<&RecoveryKey>,
        there: &Files,
        is_another: bool,
        now: u64,
    ) -> Result<Vec<Notice>> {
        let (Some(list), Some(key)) = (there.get(KEYS), there.get(KEY)) else {
            return Err(Error::NothingThere);
        };
        let set = recovery.map(|words| Set::open(there, words)).transpose()?;
        let known = text(list);
        if recovery.is_none() && !self.secrets.is_in(&known)? {
            return Err(Error::Other(
                "No other computer has let this one in yet.".into(),
            ));
        }
        // One with the same name was here before, such as this one before a new installation, or one that was stolen. It still has the key.
        let takes_a_place = is_another
            && names_on(&known).contains(&self.computer)
            && !self.secrets.is_listed(&known);
        let is_strange = set.is_some_and(|set| !set.is_vouched);
        self.seen = Seen::default();
        self.remember()?;
        self.standing = Standing::In;
        for (path, file) in [(KEYS, list), (KEY, key)] {
            write(&self.folder.join(path), file)?;
        }
        if let Some(recovery) = recovery {
            self.secrets.recover(&self.computer, recovery)?;
        }
        let damaged = || Error::Other("The key of the vault is damaged.".into());
        let written = self.written()?.ok_or_else(damaged)?;
        let theirs = written.current().ok_or_else(damaged)?;
        let is_trusted = written.is_trusted(&self.secrets);
        if takes_a_place || is_strange || !is_trusted {
            self.begin_removing("", now)?;
        }
        let mut notices = Vec::new();
        if !theirs.is(&self.current) {
            self.take_key(theirs)?;
        }
        if is_trusted {
            // Whoever comes later may know only this computer.
            self.write_key(recovery, written.proofs)?;
        } else {
            notices.push(Notice::KeyFromStranger);
        }
        self.seal_all()?;
        // The list and the key are in here by now. What comes from there says nothing new about them.
        let mut without = there.clone();
        for path in [KEYS, KEY] {
            without.insert(path.into(), read(&self.folder.join(path))?);
        }
        notices.extend(self.take(&without, now)?);
        if takes_a_place {
            self.note_place(&self.computer.clone(), now)?;
        }
        self.seen.there = digest_of_all(there);
        self.remember()?;
        self.note_found(None)?;
        if let Some(recovery) = recovery {
            self.note_paper(recovery, now, false)?;
        }
        self.finish_removing(recovery)?;
        Ok(notices)
    }

    /// Another computer has this name from now on. What is known of the one before is noted right away, because the key of the new one comes into
    /// the same entry.
    fn note_place(&mut self, name: &str, now: u64) -> Result<()> {
        self.note(COMPUTER, name, now, |entry, at| {
            // The second one after a power cut in the middle.
            let line = entry.get(field::PUBLIC_KEY).or(entry.get(BEFORE));
            let line = line.unwrap_or_default().to_owned();
            entry.set(field::TITLE, Some(name), at.clone());
            entry.set(field::PUBLIC_KEY, None, at.clone());
            entry.set(BEFORE, Some(&line), at);
        })
    }

    /// The set in the repository that this computer doesn't belong to, as it was at the last look.
    pub fn found(&self) -> Option<Files> {
        let copy = std::fs::read(self.folder.join(FOUND)).ok()?;
        crate::export::files_of(&copy).ok()
    }

    /// Without this file, there is none.
    pub(crate) fn note_found(&self, there: Option<&Files>) -> Result<()> {
        let path = self.folder.join(FOUND);
        let there = there.filter(|there| there.contains_key(KEYS) && there.contains_key(KEY));
        match (there, path.exists()) {
            (None, false) => Ok(()),
            (None, true) => std::fs::remove_file(&path).map_err(crate::disk::io(&path)),
            (Some(there), true) if self.found().as_ref() == Some(there) => Ok(()),
            (Some(there), _) => write(&path, &crate::export::copy_of(there.clone())),
        }
    }

    /// This computer has asked to be let in. What has come of it, and what to send if the others can't see the question yet.
    ///
    /// `compared` is the code of which the owner has said that both screens show it.
    pub fn asked(&mut self, there: &Files, compared: Option<&str>) -> Result<Asked> {
        check_size(there)?;
        let Some(list) = there.get(KEYS).map(|list| text(list)) else {
            return Ok(Asked::NobodyThere);
        };
        if let Some(code) = self.secrets.let_in_with(&list)? {
            if compared != Some(code.as_str()) {
                return Ok(Asked::Compare(code));
            }
            // Whom it believes first, as always.
            self.secrets.believe(&list)?;
            write(&self.folder.join(KEYS), list.as_bytes())?;
            return Ok(Asked::LetIn);
        }
        let mine = text(&read(&self.folder.join(KEYS))?);
        // Its question isn't there yet, or it is and somebody has turned it away. Everything else comes from there each time, or this list would
        // only ever grow.
        let both = doma_secrets::add_keys(&list, &self.secrets.own_question(&mine)?)?;
        write(&self.folder.join(KEYS), both.as_bytes())?;
        if !matches!(self.access()?, doma_secrets::Access::Asking { .. }) {
            return Ok(Asked::Declined);
        }
        if both == list {
            return Ok(Asked::Waits);
        }
        let mut files = there.clone();
        files.insert(KEYS.into(), both.into_bytes());
        Ok(Asked::Send(files))
    }

    /// Asks the owner's other computers to be let in, and says what to send. The [code](Vault::code) is for both screens.
    pub fn ask(&mut self, there: &Files) -> Result<(Asking, Files)> {
        let list = there.get(KEYS).ok_or(Error::NothingThere)?;
        // Nobody could read one that is far too long.
        self.secrets.let_in_with(&text(list))?;
        write(&self.folder.join(KEYS), list)?;
        if let Some(key) = there.get(KEY) {
            write(&self.folder.join(KEY), key)?;
        }
        let asking = self.secrets.ask(&self.computer)?;
        let mut files = there.clone();
        files.insert(KEYS.into(), read(&self.folder.join(KEYS))?);
        Ok((asking, files))
    }

    /// Lets a computer in, after the owner has compared the code on both screens.
    pub fn allow(&mut self, asking: &Asking, now: u64) -> Result<()> {
        let name = &asking.computer;
        if !self.secrets.follows_without(name)? {
            return Err(Error::Other(format!(
                "Type your 24 words on {name} instead. It couldn't tell that this computer is yours, because those are gone that you have let in \
                 with the words."
            )));
        }
        let takes_a_place = self.computers()?.contains(&asking.computer);
        if takes_a_place {
            // First, so that the one before doesn't keep a key that still counts if the power fails.
            self.begin_removing("", now)?;
        }
        if let Err(error) = self.secrets.allow(asking) {
            self.set_removing(None);
            self.keep_keys()?;
            return Err(error.into());
        }
        self.write_key(None, self.proofs()?)?;
        if takes_a_place {
            self.note_place(&asking.computer, now)?;
            self.finish_removing(None)?;
        }
        Ok(())
    }

    /// Turns a computer away.
    pub fn decline(&self, asking: &Asking) -> Result<()> {
        self.secrets.decline(asking)?;
        Ok(())
    }

    /// Takes a computer off the list, because it was lost or sold. It has read everything, so [`Vault::removed`] says what to change. From
    /// now on there is another key, so it can neither read nor write what comes after this.
    ///
    /// It goes on without the words. [`Vault::needs_words`] says whether they are missing then.
    pub fn remove_computer(
        &mut self,
        computer: &str,
        recovery: Option<&RecoveryKey>,
        now: u64,
    ) -> Result<()> {
        if computer == self.computer || !self.computers()?.iter().any(|known| known == computer) {
            return Err(Error::Other(format!(
                "{computer} isn't one of your other computers."
            )));
        }
        if let Some(recovery) = recovery {
            self.vouch(recovery, now)?;
        }
        self.begin_removing(computer, now)?;
        self.finish_removing(recovery)
    }

    /// Writes down that there has to be another key, so that a power cut doesn't end it in the middle. With an empty name, nobody goes.
    fn begin_removing(&mut self, computer: &str, now: u64) -> Result<()> {
        let before = self.removing().cloned();
        self.set_removing(Some(Removing {
            computer: computer.into(),
            at: now,
            has_new_key: false,
        }));
        let kept = self.keep_keys();
        if kept.is_err() {
            // Somebody hears that it hasn't worked, and then it doesn't happen later either.
            self.set_removing(before);
        }
        kept
    }

    pub(crate) fn finish_removing(&mut self, recovery: Option<&RecoveryKey>) -> Result<()> {
        let Some(removing) = self.removing().cloned() else {
            return Ok(());
        };
        if !self.is_allowed()? {
            // The power has failed before this computer was let in itself.
            self.set_removing(None);
            return self.seal_all();
        }
        // The list is behind what this computer believes if the power has failed in between.
        self.secrets.refresh()?;
        if !removing.has_new_key {
            let new = self.current.next()?;
            self.set_removing(Some(Removing {
                has_new_key: true,
                ..removing.clone()
            }));
            if let Err(error) = self.take_key(new) {
                // Otherwise the computer that goes would keep a key that counts.
                self.set_removing(Some(removing));
                return Err(error);
            }
        }
        let name = &removing.computer;
        if !name.is_empty() {
            // Also if it isn't there any more. The list for the others may still have it.
            self.secrets.remove_computer(name)?;
            self.note_removed(name, removing.at)?;
        }
        self.write_key(recovery, BTreeSet::new())?;
        self.set_removing(None);
        self.seal_all()
    }

    /// Whether this computer has taken the place of one with the same name, and nobody has said yet that this one was lost.
    pub fn took_a_place(&self) -> bool {
        let entry = self.get(&own_path(COMPUTER, &self.computer));
        entry.is_some_and(|entry| entry.get(BEFORE).is_some())
    }

    /// The computer was lost whose place this one has taken. Nobody can take it off the list any more, but there is something to change.
    pub fn was_lost(&mut self, now: u64) -> Result<()> {
        let name = self.computer.clone();
        let before = self.get(&own_path(COMPUTER, &name));
        let Some(line) = before.and_then(|entry| entry.get(BEFORE)) else {
            return Err(Error::Gone);
        };
        let line = Some(line.to_owned()).filter(|line| !line.is_empty());
        self.note_gone(&name, line, now)?;
        self.note(COMPUTER, &name, now, |entry, at| {
            entry.set(BEFORE, None, at)
        })
    }

    fn note_removed(&mut self, computer: &str, at: u64) -> Result<()> {
        self.note_gone(computer, self.key_of(computer), at)
    }

    fn note_gone(&mut self, computer: &str, line: Option<String>, at: u64) -> Result<()> {
        let path = own_path(REMOVED, &format!("{computer}\n{at}"));
        let mut entry = Entry::new(REMOVED, self.stamp(at));
        entry.set(field::TITLE, Some(computer), self.stamp(at));
        entry.set(field::PUBLIC_KEY, line.as_deref(), self.stamp(at));
        match self.get(&path) {
            Some(_) => Ok(()),
            None => self.keep(path, entry),
        }
    }

    /// The computers that were removed, the last one first.
    pub fn removed(&self) -> Vec<Removed> {
        let removed = self.all().filter(|(_, entry)| entry.kind == REMOVED);
        let mut removed: Vec<Removed> = removed
            .map(|(_, entry)| {
                let at = entry.made.time;
                let name = entry.get(field::TITLE).unwrap_or_default();
                let knew = self
                    .entries()
                    .filter(|(_, own)| was_known_to(name, own, at));
                Removed {
                    name: name.into(),
                    at,
                    line: entry.get(field::PUBLIC_KEY).map(Into::into),
                    is_at_host: entry.get(AT_HOST) != Some("no"),
                    knew: knew.map(|(name, _)| name.to_owned()).collect(),
                }
            })
            .collect();
        removed.sort_by(|a, b| (b.at, &a.name).cmp(&(a.at, &b.name)));
        removed
    }

    // ---- What the Git host knows ----

    fn note(
        &mut self,
        kind: &str,
        key: &str,
        now: u64,
        change: impl FnOnce(&mut Entry, crate::Stamp),
    ) -> Result<()> {
        let path = own_path(kind, key);
        let entry = self.get(&path).cloned();
        let mut entry = entry.unwrap_or_else(|| Entry::new(kind, self.stamp(now)));
        let at = entry.next(now, &self.computer);
        change(&mut entry, at);
        self.keep(path, entry)
    }

    fn note_paper(&mut self, recovery: &RecoveryKey, now: u64, is_new: bool) -> Result<()> {
        self.seconds_follow();
        let (line, by) = (recovery.git_key().public(), self.computer.clone());
        self.note(PAPER, "", now, |entry, at| {
            let is_other = entry.get(field::PUBLIC_KEY) != Some(&line);
            if is_new || is_other {
                entry.set(field::TITLE, Some(&by), at.clone());
            }
            if is_other {
                entry.set(AT_HOST, None, at.clone());
            }
            entry.set(field::PUBLIC_KEY, Some(&line), at);
        })
    }

    /// `None` before the words are typed.
    pub fn paper(&self) -> Option<Paper> {
        let entry = self.get(&own_path(PAPER, ""))?;
        let get = |name: &str| entry.get(name).unwrap_or_default().to_owned();
        Some(Paper {
            by: get(field::TITLE),
            line: get(field::PUBLIC_KEY),
            at_host: entry.get(AT_HOST).map(|text| text == "yes"),
        })
    }

    /// The key with which this computer reads and writes the repository, so that the others can take it away at the host when this one is
    /// lost.
    pub fn note_own_key(&mut self, line: &str, now: u64) -> Result<()> {
        let name = self.computer.clone();
        if line.is_empty() || self.key_of(&name).as_deref() == Some(line) {
            return Ok(());
        }
        self.note(COMPUTER, &name, now, |entry, at| {
            entry.set(field::TITLE, Some(&name), at.clone());
            entry.set(field::PUBLIC_KEY, Some(line), at);
        })
    }

    /// The key that this computer has at the Git host.
    pub fn key_of(&self, computer: &str) -> Option<String> {
        let entry = self.get(&own_path(COMPUTER, computer))?;
        entry.get(field::PUBLIC_KEY).map(Into::into)
    }

    /// The owner says whether the Git host knows this key.
    pub fn note_at_host(&mut self, key: HostKey, yes: bool, now: u64) -> Result<()> {
        let (yes, computer) = (if yes { "yes" } else { "no" }, self.computer.clone());
        let is_meant = |entry: &Entry| match key {
            HostKey::Paper => entry.kind == PAPER,
            HostKey::Computer(name) => {
                entry.kind == REMOVED && entry.get(field::TITLE) == Some(name)
            }
        };
        let meant = self.all().filter(|(_, entry)| is_meant(entry));
        let meant: Vec<_> = meant
            .map(|(path, entry)| (path.to_owned(), entry.clone()))
            .collect();
        for (path, mut entry) in meant {
            let at = entry.next(now, &computer);
            entry.set(AT_HOST, Some(yes), at);
            self.keep(path, entry)?;
        }
        Ok(())
    }
}

/// Always the same for the same thing, so that two computers that write it down at the same time have one entry.
fn own_path(kind: &str, key: &str) -> String {
    let digits = hash(format!("os.doma keys, {kind}, 1\n{key}").as_bytes());
    path_of(&digits[..32])
}

/// Whether a computer that had everything at this time still knows a secret in this entry. What it has written itself, it knows, also if its
/// clock was ahead.
fn was_known_to(computer: &str, entry: &Entry, time: u64) -> bool {
    const DAY: u64 = 24 * 60 * 60 * 1000;
    let kind = doma_keys::Kind::parse(&entry.kind);
    let secret = |name: &&str| doma_keys::is_secret(&kind, name);
    entry.deleted().is_none()
        && entry.names().filter(secret).any(|name| {
            entry.since(name).is_some_and(|at| {
                at.time <= time || at.by == computer && at.time <= time.saturating_add(DAY)
            })
        })
}
