//! What comes from the owner's other computers, and what goes there.

use crate::disk::{read, write};
use crate::entry::{Entry, Stamp};
use crate::keys::{Current, Written};
use crate::seal::is_newer;
use crate::set::{
    Files, KEY, KEYS, MARK, Mark, check_size, digest, digest_of_all, hash, is_entry, opened,
    sealed, text,
};
use crate::vault::{Kept, Standing};
use crate::{Error, Result, Vault};
use doma_secrets::Access;
use std::collections::BTreeMap;

/// What the owner should know about the set that came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// It is older than what was there before. It was put back by hand, or somebody else did that.
    WentBack { there: Option<Stamp> },
    /// Files are missing in it, or there are others than its writer put there.
    NotWhole,
    /// These don't open. They were left out, and what this computer has stays.
    Strange(Vec<String>),
    /// The key of the vault wasn't made by a computer that this one or the recovery key knows.
    KeyFromStranger,
    /// Another computer has taken this one off the list. It keeps what it has, and gets nothing new until the owner
    /// lets it in again.
    Removed,
    /// This computer isn't one of those that have this set. [`Vault::enter`] or [`Vault::ask`] is the way in.
    NotIn,
    /// Two entries were the same thing and are one now. `had_another`: they had two values for the same secret, and one of them is an
    /// earlier one.
    BecameOne { name: String, had_another: bool },
}

impl Vault {
    /// Takes in what the owner's other computers have done. Whatever comes, nothing that this computer has is lost.
    pub fn take_in(&mut self, there: &Files, now: u64) -> Result<Vec<Notice>> {
        check_size(there)?;
        // A computer that has to go never gets another set.
        self.go_on()?;
        self.standing = Standing::Outside;
        let notice = match self.access()? {
            Access::Allowed { .. } => None,
            Access::Removed => Some(Notice::Removed),
            _ => Some(Notice::NotIn),
        };
        let notice = notice.or_else(|| {
            self.standing = self.meets(there)?;
            Some(Notice::NotIn)
        });
        if let Some(notice) = notice {
            self.note_found(Some(there))?;
            return Ok(vec![notice]);
        }
        let notices = self.take(there, now)?;
        let is_outside = self.standing == Standing::Outside;
        self.note_found(is_outside.then_some(there))?;
        Ok(notices)
    }

    /// The same for a set that this computer belongs to.
    pub(crate) fn take(&mut self, there: &Files, now: u64) -> Result<Vec<Notice>> {
        self.standing = Standing::In;
        // With another file for the same key, this computer has had to write its own anew. It takes theirs again.
        let has_their_key = there.get(KEY) == read(&self.folder.join(KEY)).ok().as_ref();
        if has_their_key && digest_of_all(there) == self.seen.there {
            return self.took(there, Vec::new());
        }
        let mut notices = Vec::new();
        // Until the first set of this computer is there, it isn't on the list, and one that it can't open is no wonder.
        let was_there = self.secrets.is_listed(&self.seen.keys);
        let theirs = self.take_in_keys(there, &mut notices)?;
        let is_there = there
            .get(KEYS)
            .is_none_or(|list| self.secrets.is_listed(&text(list)));
        // It can't check that, because it can't open anything there any more. So nothing here changes.
        let is_gone = was_there && !is_there && notices.contains(&Notice::KeyFromStranger);
        if !self.is_allowed()? || is_gone {
            self.standing = Standing::Outside;
            return Ok(vec![Notice::Removed]);
        }

        let mark = self.mark_of(there, theirs.as_ref());
        let is_whole = mark
            .as_ref()
            .is_some_and(|mark| mark.entries == digest(there));
        let is_older = mark
            .as_ref()
            .is_some_and(|mark| mark.counter < self.seen.counter);
        match &mark {
            Some(mark) if mark.counter >= self.seen.counter => {
                if !is_whole {
                    notices.push(Notice::NotWhole);
                }
                self.seen.counter = mark.counter;
                self.seen.generation = self.seen.generation.max(match &theirs {
                    Some(theirs) => theirs.generation,
                    None => self.current.generation,
                });
            }
            mark if self.seen.counter > 0 => notices.push(Notice::WentBack {
                there: mark.as_ref().map(|mark| mark.at.clone()),
            }),
            _ => {}
        }
        if !was_there {
            let counter = Mark::counter_of(there, &[&self.current.key]);
            self.seen.counter = self.seen.counter.max(counter.unwrap_or_default());
            notices.clear();
        }

        // An earlier key counts only if a computer that this one trusts has made the whole set with it. The one that is being removed right
        // now has it, too.
        let theirs = theirs.filter(|theirs| {
            theirs.generation >= self.current.generation || is_whole && mark.is_some()
        });
        let mut keys = vec![&self.current.key];
        keys.extend(theirs.as_ref().map(|theirs| &theirs.key));
        let mut strange = Vec::new();
        let mut new = Vec::new();
        let mut newer = Files::new();
        let mut into = Vec::new();
        for (path, file) in there {
            if [KEYS, KEY, MARK].contains(&path.as_str()) {
                continue;
            }
            if self.file_of(path) == Some(file) || self.newer.get(path) == Some(file) {
                continue;
            }
            // Nobody here can open it, so only the computer that has signed the whole set says that it is from a newer Doma. Everybody with the
            // repository could write its first line, and then nobody could change this entry any more.
            if is_whole && is_entry(path) && is_newer(file) {
                if !(is_older && self.newer.contains_key(path)) {
                    newer.insert(path.clone(), file.clone());
                }
                continue;
            }
            let Some(theirs) = Some(path)
                .filter(|path| is_entry(path))
                .and_then(|path| opened(&keys, path, file).ok())
            else {
                strange.push(path.clone());
                continue;
            };
            let mine = self.get(path);
            let both = match mine {
                Some(mine) => mine.merge(&theirs),
                None => theirs.clone(),
            };
            if let (Some(target), Some(mine)) = (both.became(), mine)
                && both.is_erased()
                && !mine.is_erased()
            {
                into.push((path.clone(), target.to_owned(), mine.clone()));
            }
            // The file as it came, if it says the same. Then there is nothing to send.
            let is_theirs = both == theirs && self.current.key.open(path, file).is_ok();
            if mine == Some(&both) && !is_theirs {
                continue;
            }
            let sealed = match is_theirs {
                true => file.clone(),
                false => sealed(&self.current.key, path, &both)?,
            };
            let kept = Kept {
                entry: both,
                sealed,
            };
            new.push((path.clone(), kept));
        }
        self.put_kept(new)?;
        // Those that this computer can't read go on to the others as they are.
        for (path, file) in newer {
            self.put_newer(path, file)?;
        }
        for (path, target, content) in into {
            self.put_into(&path, &target, &content, now)?;
        }
        notices.extend(self.settle(now)?);
        if !strange.is_empty() && was_there {
            notices.push(Notice::Strange(strange));
        }
        self.took(there, notices)
    }

    fn took(&mut self, there: &Files, notices: Vec<Notice>) -> Result<Vec<Notice>> {
        self.seen.there = digest_of_all(there);
        self.seen.lies_there = self.says(there);
        let who = self.secrets.who_asks()?;
        let asks = &mut self.seen.asks;
        asks.retain(|one, _| who.contains(one));
        let now = asks.values().max().map_or(1, |last| last.saturating_add(1));
        for one in who {
            asks.entry(one).or_insert(now);
        }
        if self.is_like(there)? {
            self.seen.together = self.now_here()?;
        }
        self.remember()?;
        Ok(notices)
    }

    /// The first time that this computer and a set see each other, and each began by itself. `None` if this computer belongs to it.
    fn meets(&self, there: &Files) -> Option<Standing> {
        let (list, key) = (text(there.get(KEYS)?), there.get(KEY)?);
        let belongs = || {
            self.secrets.decrypt(KEY, key).is_ok()
                || Mark::counter_of(there, &[&self.current.key]).is_some()
        };
        if self.seen.counter > 0 || belongs() {
            return None;
        }
        Some(match self.secrets.has_same_words(&list) {
            true => Standing::Waits,
            false => Standing::Outside,
        })
    }

    /// Who has written a set, if this computer trusts them.
    fn mark_of(&self, there: &Files, theirs: Option<&Current>) -> Option<Mark> {
        let mut keys = vec![&self.current.key];
        keys.extend(theirs.map(|theirs| &theirs.key));
        Mark::of(there, &keys, |what, text, proof| {
            self.secrets.signer(what, text, proof).ok()?
        })
    }

    /// The list of computers and the key of the vault. Returns the key that the set was sealed with, if it may count.
    fn take_in_keys(
        &mut self,
        there: &Files,
        notices: &mut Vec<Notice>,
    ) -> Result<Option<Current>> {
        let mine = self.list()?;
        let theirs = there.get(KEYS).map(|file| text(file));
        // Everybody who can write to the repository can write to the list. So at first, it can only add computers, and
        // those count only if somebody has signed them whom this computer trusts.
        if let Some(theirs) = theirs.as_ref().filter(|theirs| **theirs != mine) {
            match self.secrets.with_added(theirs) {
                Ok(both) if both == mine => {}
                Ok(both) => self.put_list(&both)?,
                Err(error @ doma_secrets::Error::Newer) => return Err(error.into()),
                // Somebody has damaged it. Ours takes its place.
                Err(_) => notices.push(Notice::NotWhole),
            }
        }
        let key = self.take_in_key(there, notices)?;
        // Who has sealed and signed the mark is one of the owner's computers. Now the list can also take computers away.
        if let (Some(mark), Some(theirs)) = (self.mark_of(there, key.as_ref()), theirs)
            && mark.keys == hash(theirs.as_bytes())
            && mark.counter >= self.seen.counter
        {
            let mine = self.list()?;
            if theirs != mine {
                self.put_list(&doma_secrets::merge_keys(&self.seen.keys, &mine, &theirs)?)?;
            }
            self.seen.keys = theirs;
        }
        Ok(key)
    }

    fn list(&self) -> Result<String> {
        Ok(text(&read(&self.folder.join(KEYS))?))
    }

    fn put_list(&self, list: &str) -> Result<()> {
        write(&self.folder.join(KEYS), list.as_bytes())?;
        if self.is_allowed()? {
            // Finishes the list, and encrypts the key of the vault for whoever is on it now.
            self.secrets.refresh()?;
        }
        Ok(())
    }

    fn take_in_key(&mut self, there: &Files, notices: &mut Vec<Notice>) -> Result<Option<Current>> {
        let Some(file) = there.get(KEY) else {
            return Ok(None);
        };
        if *file == read(&self.folder.join(KEY))? {
            return Ok(None);
        }
        let content = self.secrets.decrypt(KEY, file).ok();
        let theirs = content.and_then(|content| Written::parse(&content));
        let theirs = theirs.filter(|theirs| theirs.is_trusted(&self.secrets));
        let Some((theirs, mut proofs)) =
            theirs.and_then(|theirs| Some((theirs.current()?, theirs.proofs)))
        else {
            // A computer that has just come in can't open the file from before, which wasn't for it. It has the key from
            // the recovery key, though, and then the rest opens with it.
            if self.mark_of(there, None).is_none() {
                notices.push(Notice::KeyFromStranger);
            }
            return Ok(None);
        };
        // A computer that was removed still has the old key. What it writes with that doesn't count any more, once the
        // new key was there.
        if theirs.generation < self.seen.generation {
            return Ok(None);
        }
        if theirs.is(&self.current) {
            let mine = self.proofs()?;
            if proofs.is_superset(&mine) {
                // Two files for the same key. Take theirs, or both sides would send their own for ever.
                write(&self.folder.join(KEY), file)?;
                self.secrets.refresh()?;
            } else {
                proofs.extend(mine);
                self.write_key(None, proofs)?;
            }
        } else if theirs.wins_over(&self.current) {
            self.take_key(theirs.clone())?;
            self.write_key(None, proofs)?;
            self.seal_all()?;
        }
        Ok(Some(theirs))
    }

    // ---- The same thing twice ----

    /// Makes one entry of two that are the same thing, always the one with the smaller number, and puts into it what came later. So it
    /// doesn't matter which computer does that first.
    pub(crate) fn settle(&mut self, now: u64) -> Result<Vec<Notice>> {
        let mut notices = Vec::new();
        // What another computer has put into one that has become another one meanwhile.
        let became = self.all().filter(|(_, entry)| !entry.is_erased());
        let became = became.filter_map(|(path, entry)| {
            Some((path.to_owned(), entry.became()?.to_owned(), entry.clone()))
        });
        for (path, target, content) in became.collect::<Vec<_>>() {
            self.put_into(&path, &target, &content, now)?;
        }
        let mut first: BTreeMap<String, String> = BTreeMap::new();
        let mut pairs = Vec::new();
        for (path, entry) in self
            .entries()
            .filter(|(path, entry)| entry.deleted().is_none() && !self.newer.contains_key(*path))
        {
            let keys = keys_of(entry);
            let twin = keys
                .iter()
                .filter_map(|key| first.get(key))
                .find(|twin| self.get(twin).is_some_and(|twin| twin.is_same_as(entry)));
            match twin.cloned() {
                Some(twin) => pairs.push((twin, path.to_owned())),
                None => {
                    for key in keys {
                        first.entry(key).or_insert_with(|| path.to_owned());
                    }
                }
            }
        }
        for (stays, goes) in pairs {
            let (Some(one), Some(other)) = (self.get(&stays), self.get(&goes)) else {
                continue;
            };
            // It may have got another number from the one before.
            if !one.is_same_as(other) {
                continue;
            }
            let had_another = one.has_another_secret(other);
            let (both, mut gone) = (one.with_content_of(other), other.clone());
            let at = gone.next(now, &self.computer);
            gone.becomes(&stays, at);
            // First where everything is, and then that the other one is gone.
            self.keep(stays.clone(), both)?;
            self.keep(goes, gone)?;
            notices.push(Notice::BecameOne {
                name: stays,
                had_another,
            });
        }
        Ok(notices)
    }

    /// Puts the content of an entry into the one that it has become. If that isn't possible, it is an entry of its own again.
    fn put_into(&mut self, path: &str, target: &str, content: &Entry, now: u64) -> Result<()> {
        let mut target = target.to_owned();
        // Always to a smaller number, so it ends.
        while let Some(next) = self.get(&target).and_then(Entry::became)
            && next < target.as_str()
        {
            target = next.to_owned();
        }
        match self.get(&target) {
            Some(there) if !there.is_another_item(content) => {
                let both = there.with_content_of(content);
                self.keep(target, both)
            }
            _ => {
                let at = content.next(now, &self.computer);
                let mut again = content.clone();
                again.bring_back(at);
                self.keep(path.into(), again)
            }
        }
    }

    // ---- What goes there ----

    /// The whole set without its mark. `None` if nobody else could open it.
    fn bare_set(&self) -> Result<Option<Files>> {
        if !self.is_allowed()? {
            return Ok(None);
        }
        let entries = self.files().chain(&self.newer);
        let mut files: Files = entries
            .map(|(path, file)| (path.clone(), file.clone()))
            .collect();
        for path in [KEYS, KEY] {
            files.insert(path.into(), read(&self.folder.join(path))?);
        }
        Ok(Some(files))
    }

    /// The whole set as this computer would send it. `None` before the 24 words are typed.
    pub(crate) fn set(&self, now: u64) -> Result<Option<Files>> {
        let Some(mut files) = self.bare_set()? else {
            return Ok(None);
        };
        let counter = self.seen.counter.saturating_add(1);
        let mark = Mark::new(&files, counter, self.stamp(now), |what, text| {
            self.secrets.sign(what, text)
        });
        let mark = self.current.key.seal(MARK, &crate::disk::json(&mark)?)?;
        files.insert(MARK.into(), mark);
        Ok(Some(files))
    }

    /// The whole set for later, when nothing is open any more. It fits only as long as the repository has what was [there last](Vault::seen_there).
    pub fn whole(&self, now: u64) -> Result<Option<Files>> {
        match self.standing {
            Standing::In if self.removing().is_none() => self.set(now),
            _ => Ok(None),
        }
    }

    /// Whether a set is exactly what this computer has.
    fn is_like(&self, there: &Files) -> Result<bool> {
        let Some(files) = self.bare_set()? else {
            return Ok(false);
        };
        let same = there.len() == files.len() + 1
            && files
                .iter()
                .all(|(path, file)| there.get(path) == Some(file));
        Ok(same
            && self.mark_of(there, None).is_some_and(|mark| {
                mark.entries == digest(there)
                    && mark.keys == hash(&there[KEYS])
                    && mark.counter >= self.seen.counter
            }))
    }

    /// Everything that travels, by its checksum. Empty if nothing does.
    fn now_here(&self) -> Result<String> {
        let files = self.bare_set()?;
        Ok(files.map(|files| digest_of_all(&files)).unwrap_or_default())
    }

    /// Whether the set in the repository had everything of this computer when it was last seen, and nothing has changed since.
    pub fn is_together(&self) -> Result<bool> {
        let here = self.now_here()?;
        Ok(self.standing == Standing::In && !here.is_empty() && here == self.seen.together)
    }

    /// Whether this computer was one of those that have the set, at the last time that it could look into it. If it isn't any more, somebody has
    /// taken it off the list.
    pub fn was_in(&self) -> bool {
        self.secrets.is_listed(&self.seen.keys)
    }

    /// Both know the same 24 words, and another computer still has to encrypt its key for this one. That happens by itself.
    pub fn waits_for_another(&self) -> bool {
        self.standing == Standing::Waits
    }

    /// What a set says, by its checksum. The mark and the key of the vault are other files each time that somebody writes the same ones again.
    fn says(&self, files: &Files) -> String {
        let mut files = files.clone();
        files.remove(MARK);
        if let Some(key) = files.get_mut(KEY)
            && let Some(readers) = doma_secrets::readers_of(key)
        {
            let content = self.secrets.decrypt(KEY, key).unwrap_or_default();
            let readers: Vec<String> = readers.into_iter().collect();
            *key = format!("{}\n{}", readers.join(" "), hash(&content)).into_bytes();
        }
        digest_of_all(&files)
    }

    /// Whether this computer has something to say that the repository hasn't heard. **Two computers that don't trust each other would send in turns for
    /// ever:** each finds the set of the other one there, and puts its own back. Neither can know who of them the owner believes.
    ///
    /// So one that has nothing new puts the same thing back over the same other thing only once. That is enough if somebody has brought an old
    /// set, or has taken files away. After that it waits for a change, here or there. Each only counts for itself, and no clock does.
    pub fn has_news(&self) -> Result<bool> {
        let Some(own) = self.bare_set()? else {
            return Ok(false);
        };
        let has_said = self.says(&own) == self.seen.said;
        Ok(!has_said || !self.seen.put_over.contains(&self.seen.lies_there))
    }

    /// The whole set as it should be there, or `None` if it is like that already. After [`Vault::take_in`] of the same set.
    pub fn to_send(&self, there: &Files, now: u64) -> Result<Option<Files>> {
        match self.standing {
            Standing::Outside => return Ok(None),
            Standing::Waits => {
                let (Some(list), mine) = (there.get(KEYS), self.list()?) else {
                    return Ok(None);
                };
                let list = text(list);
                let both = doma_secrets::add_keys(&list, &mine)?;
                if self.secrets.is_listed(&list) || both == list {
                    return Ok(None);
                }
                let mut files = there.clone();
                files.insert(KEYS.into(), both.into_bytes());
                return Ok(Some(files));
            }
            Standing::In => {}
        }
        match self.is_like(there)? || !self.has_news()? {
            true => Ok(None),
            false => self.set(now),
        }
    }

    /// Everybody has taken this set over by now. Only call it once the repository has said so. **One that this computer hasn't made, or not
    /// just now, says nothing.** With an old one, it wouldn't notice any more that the repository goes back.
    pub fn sent(&mut self, files: &Files) -> Result<()> {
        if self.standing != Standing::In {
            return Ok(());
        }
        let mark = self.mark_of(files, None).ok_or(Error::NothingThere)?;
        let is_own =
            matches!(self.access()?, Access::Allowed { computer } if computer == mark.at.by);
        if !is_own || mark.counter <= self.seen.counter {
            return Ok(());
        }
        /// Nobody but these computers writes there, so more of them can only be nonsense.
        const MOST: usize = 100;
        let says = self.says(files);
        if self.seen.said != says {
            self.seen.said = says;
            self.seen.put_over.clear();
        } else {
            self.seen.put_over.insert(self.seen.lies_there.clone());
            while self.seen.put_over.len() > MOST {
                self.seen.put_over.pop_first();
            }
        }
        self.seen.counter = mark.counter;
        self.seen.generation = self.current.generation;
        self.seen.keys = text(files.get(KEYS).ok_or(Error::NothingThere)?);
        self.remember()
    }

    /// The set that was there when this computer has looked last, by its checksum.
    pub fn seen_there(&self) -> &str {
        &self.seen.there
    }

    /// Who has written the set last, and when. For the owner, before a new computer believes it.
    pub fn written_by(&self, there: &Files) -> Option<Stamp> {
        self.mark_of(there, None).map(|mark| mark.at)
    }
}

/// By these, two entries that are the same thing find each other.
fn keys_of(entry: &Entry) -> Vec<String> {
    use doma_keys::field::{FROM, PASSWORD, PUBLIC_KEY, USER, WEBSITE};
    let get = |name: &str| entry.get(name);
    let mut keys = Vec::new();
    let item = entry.elsewhere(crate::ITEM);
    keys.extend(item.map(|item| format!("item {} {}", entry.kind, item.text)));
    keys.extend(get(FROM).map(|from| format!("from {} {from}", entry.kind)));
    keys.extend(get(PUBLIC_KEY).map(|line| format!("key {} {line}", entry.kind)));
    if let (Some(site), Some(user), Some(password)) = (get(WEBSITE), get(USER), get(PASSWORD)) {
        // Only the checksum, so that no password lies around.
        keys.push(hash(format!("login {site}\n{user}\n{password}").as_bytes()));
    }
    keys
}
