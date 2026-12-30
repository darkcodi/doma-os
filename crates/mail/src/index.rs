//! The local, per-account All Mail index. A complete UID/flag snapshot and
//! immutable batches of cached text are published by one atomic rename.
//! A reader can finish its query on the previous snapshot during a sync.
//! No method here has access to a Gmail connection or the keyring.
mod pack;
mod query;
#[cfg(test)]
mod tests;

use crate::{
    Error, Header, Id, Mail, Message, Result, message,
    storage::{self, Storage},
};
use pack::Pack;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufWriter, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
};

/// Names and other readable headers supplement the canonical addresses
/// used for replies. The body has already been extracted from all text
/// alternatives. Message's serde implementation omits active markup.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchRecord {
    pub message: Message,
    pub number: u64,
    pub inbox: bool,
    pub from: String,
    pub to: String,
    pub cc: String,
    pub other: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchState {
    pub uid: u32,
    pub number: u64,
    pub inbox: bool,
    pub unread: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchHit {
    pub header: Header,
    pub number: u64,
    pub inbox: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub hits: Vec<SearchHit>,
    pub total: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchProgress {
    pub indexed: usize,
    pub total: usize,
}

#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Manifest {
    account: String,
    validity: u32,
    snapshot: u64,
    batches: Vec<u64>,
}

fn storage_error<T>(_: T) -> Error {
    Error::Storage
}

fn unique() -> Result<u64> {
    let mut id = [0u8; 8];
    getrandom::fill(&mut id).map_err(storage_error)?;
    Ok(u64::from_ne_bytes(id))
}

fn path(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("{id:016x}"))
}

struct Lock(File);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

type Members = HashMap<u32, SearchState>;

fn members(live: impl IntoIterator<Item = SearchState>) -> Result<Members> {
    let mut seen = HashSet::new();
    let mut result = HashMap::new();
    for state in live {
        if state.uid == 0 || state.number == 0 {
            return Err(Error::Changed);
        }
        if seen.insert(state.number) && result.insert(state.uid, state).is_some() {
            return Err(Error::Changed);
        }
    }
    Ok(result)
}

pub struct MailIndex {
    dir: PathBuf,
    folder: File,
    manifest: Manifest,
    live: Members,
    batches: Vec<Arc<Pack>>,
    /// All Mail UID to batch and row. Only live, fully cached messages.
    lookup: HashMap<u32, (usize, usize)>,
}

impl Mail {
    pub fn index(&self, address: &str) -> Result<MailIndex> {
        self.known(address)?;
        MailIndex::at(&self.storage, address)
    }

    /// Gmail has confirmed a change to an All Mail UID. Resolve it in the
    /// existing snapshot before another connection or mailbox scan is needed.
    pub(crate) fn change_index(&self, id: &Id, unread: Option<bool>) -> Result<()> {
        if id.all_mail
            && let Some(mut index) = MailIndex::existing(&self.storage, &id.account)?
            && index.manifest.validity == id.validity
            && let Some(state) = index.live.get(&id.uid)
        {
            index.change(state.number, unread)?;
        }
        Ok(())
    }
}

impl MailIndex {
    pub fn open(account: &str) -> Result<Self> {
        Self::at(&Storage(storage::home()?), account)
    }

    /// Opening search results must never create a folder, even if account
    /// removal raced a queued request or the first sync hasn't started.
    pub fn reader(account: &str) -> Result<Option<Self>> {
        Self::existing(&Storage(storage::home()?), account)
    }

    fn existing(store: &Storage, account: &str) -> Result<Option<Self>> {
        if message::account(account)? != account {
            return Err(Error::Address);
        }
        let account_dir = store.folder(account);
        let dir = account_dir.join("search-v1");
        for folder in [&account_dir, &dir] {
            match fs::symlink_metadata(folder) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Ok(metadata) if metadata.is_dir() => {}
                _ => return Err(Error::Storage),
            }
        }
        let index = Self::load(account, dir)?;
        Ok((index.manifest.validity != 0).then_some(index))
    }

    fn at(store: &Storage, account: &str) -> Result<Self> {
        if message::account(account)? != account {
            return Err(Error::Address);
        }
        let account_dir = store.folder(account);
        let dir = account_dir.join("search-v1");
        for folder in [&account_dir, &dir] {
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(folder)
                .map_err(storage_error)?;
            if !fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
                return Err(Error::Storage);
            }
            fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
                .map_err(storage_error)?;
        }
        Self::load(account, dir)
    }

    fn load(account: &str, dir: PathBuf) -> Result<Self> {
        let mut index = Self {
            folder: File::open(&dir).map_err(storage_error)?,
            dir,
            manifest: Manifest {
                account: account.to_owned(),
                ..Manifest::default()
            },
            live: HashMap::new(),
            batches: Vec::new(),
            lookup: HashMap::new(),
        };
        index.reload()?;
        Ok(index)
    }

    fn check_folder(&self) -> Result<()> {
        let here = self.folder.metadata().map_err(storage_error)?;
        let now = fs::symlink_metadata(&self.dir).map_err(|_| Error::Account)?;
        if !now.is_dir() || (here.dev(), here.ino()) != (now.dev(), now.ino()) {
            return Err(Error::Account);
        }
        Ok(())
    }

    fn manifest(&self) -> Result<Manifest> {
        self.check_folder()?;
        let Some(m): Option<Manifest> = storage::read(&self.dir.join("current"))? else {
            return Ok(Manifest {
                account: self.manifest.account.clone(),
                ..Manifest::default()
            });
        };
        if m.account != self.manifest.account || m.validity == 0 {
            return Err(Error::Storage);
        }
        Ok(m)
    }

    fn writer(&self) -> Result<Lock> {
        let lock = Lock(self.folder.try_clone().map_err(storage_error)?);
        lock.0.lock().map_err(storage_error)?;
        if self.manifest()? != self.manifest {
            return Err(Error::Changed);
        }
        Ok(lock)
    }

    /// Refresh the small directory and only open batches that have changed.
    pub fn reload(&mut self) -> Result<()> {
        let _lock = Lock(self.folder.try_clone().map_err(storage_error)?);
        _lock.0.lock_shared().map_err(storage_error)?;
        let m = self.manifest()?;
        if m == self.manifest {
            return Ok(());
        }
        let live = if m.snapshot != self.manifest.snapshot {
            let states: Vec<SearchState> =
                storage::read(&path(&self.dir, m.snapshot))?.ok_or(Error::Storage)?;
            Some(members(states)?)
        } else {
            None
        };
        let old: HashMap<_, _> = self.batches.iter().map(|p| (p.id, p)).collect();
        let mut batches = Vec::new();
        for &id in &m.batches {
            batches.push(match old.get(&id) {
                Some(p) => Arc::clone(p),
                None => Arc::new(Pack::open(&self.dir, id, &m)?),
            });
        }
        self.install(m, live, batches);
        Ok(())
    }

    fn install(&mut self, m: Manifest, live: Option<Members>, batches: Vec<Arc<Pack>>) {
        self.manifest = m;
        if let Some(live) = live {
            self.live = live;
        }
        self.batches = batches;
        self.lookup.clear();
        for (i, p) in self.batches.iter().enumerate() {
            for (j, row) in p.rows().iter().enumerate() {
                if self
                    .live
                    .get(&row.uid)
                    .is_some_and(|s| s.number == row.number)
                {
                    self.lookup.insert(row.uid, (i, j));
                }
            }
        }
    }

    // Never recreate a removed account. Write a snapshot in one buffered
    // pass even when it has tens of thousands of UIDs.
    fn write(&self, target: &Path, value: &(impl Serialize + ?Sized)) -> Result<()> {
        let file = tempfile::NamedTempFile::new_in(&self.dir).map_err(storage_error)?;
        let mut out = BufWriter::new(file.as_file());
        serde_json::to_writer(&mut out, value).map_err(storage_error)?;
        out.flush().map_err(storage_error)?;
        drop(out);
        file.as_file().sync_all().map_err(storage_error)?;
        file.persist(target).map_err(storage_error)?;
        self.folder.sync_all().map_err(storage_error)
    }

    fn publish(
        &mut self,
        mut m: Manifest,
        live: Option<Members>,
        batches: Vec<Arc<Pack>>,
    ) -> Result<()> {
        m.batches = batches.iter().map(|p| p.id).collect();
        self.check_folder()?;
        self.folder.sync_all().map_err(storage_error)?;
        self.write(&self.dir.join("current"), &m)?;
        let old = std::mem::take(&mut self.manifest);
        self.install(m, live, batches);
        let kept: HashSet<_> = self
            .manifest
            .batches
            .iter()
            .copied()
            .chain([self.manifest.snapshot])
            .collect();
        for id in old.batches.into_iter().chain([old.snapshot]) {
            if !kept.contains(&id) {
                let _ = fs::remove_file(path(&self.dir, id));
            }
        }
        Ok(())
    }

    /// Only call with a complete list of eligible messages. A broken
    /// connection midway through listing must leave previous results intact.
    pub fn reconcile(&mut self, validity: u32, live: &[SearchState]) -> Result<()> {
        if validity == 0 {
            return Err(Error::Changed);
        }
        let next = members(live.iter().copied())?;
        let _writer = self.writer()?;
        let mut m = self.manifest.clone();
        if validity == m.validity && next == self.live {
            return Ok(());
        }
        let mut batches = Vec::new();
        if validity == m.validity {
            for pack in &self.batches {
                let keep = |r: &pack::Row| next.get(&r.uid).is_some_and(|s| s.number == r.number);
                if pack.rows().iter().all(keep) {
                    batches.push(pack.clone());
                } else {
                    // A move to Trash or Spam also removes the cached text.
                    let remaining: Vec<_> = pack
                        .rows()
                        .iter()
                        .filter(|r| keep(r))
                        .map(|r| pack.record(r, &m))
                        .collect::<Result<_>>()?;
                    if !remaining.is_empty() {
                        batches.push(Arc::new(Pack::create(&self.dir, &m, remaining.iter())?));
                    }
                }
            }
        }
        m.validity = validity;
        m.snapshot = unique()?;
        self.write(&path(&self.dir, m.snapshot), live)?;
        self.publish(m, Some(next), batches)
    }

    pub fn contains(&self, state: &SearchState) -> bool {
        self.lookup.contains_key(&state.uid) && self.live[&state.uid].number == state.number
    }

    pub fn progress(&self) -> SearchProgress {
        SearchProgress {
            indexed: self.lookup.len(),
            total: self.live.len(),
        }
    }

    /// Already committed UIDs are immutable within one UIDVALIDITY.
    /// Retrying a completed batch therefore does not rewrite any message.
    pub fn commit(&mut self, records: &[SearchRecord]) -> Result<()> {
        let mut seen = HashSet::new();
        let mut fresh = Vec::new();
        for record in records {
            let id = &record.message.header.id;
            if !id.all_mail
                || id.account != self.manifest.account
                || id.validity != self.manifest.validity
                || self
                    .live
                    .get(&id.uid)
                    .is_none_or(|s| s.number != record.number)
            {
                return Err(Error::Changed);
            }
            if !self.lookup.contains_key(&id.uid) && seen.insert(id.uid) {
                fresh.push(record);
            }
        }
        if fresh.is_empty() {
            return Ok(());
        }
        let _writer = self.writer()?;
        let mut batches = self.batches.clone();
        // Coalesce similarly sized batches. Even single-message deliveries
        // should neither require one file each nor rewrite a whole mailbox.
        let mut merged = Vec::new();
        let mut bytes = fresh
            .iter()
            .map(|r| r.message.body.len() as u64)
            .sum::<u64>();
        while let Some(last) = batches.last() {
            let incoming = fresh.len() + merged.len();
            if last.rows().len() > incoming
                || incoming + last.rows().len() > 1024
                || bytes + last.bytes > 8 * 1024 * 1024
            {
                break;
            }
            bytes += last.bytes;
            for row in last.rows() {
                merged.push(last.record(row, &self.manifest)?);
            }
            batches.pop();
        }
        fresh.extend(merged.iter());
        batches.push(Arc::new(Pack::create(
            &self.dir,
            &self.manifest,
            fresh.into_iter(),
        )?));
        self.publish(self.manifest.clone(), None, batches)
    }

    pub fn change(&mut self, number: u64, unread: Option<bool>) -> Result<()> {
        let mut states = Vec::with_capacity(self.live.len());
        for mut entry in self.live.values().copied() {
            if entry.number == number {
                let Some(flag) = unread else { continue };
                entry.unread = flag;
            }
            states.push(entry);
        }
        self.reconcile(self.manifest.validity, &states)
    }

    pub fn read(&self, id: &Id) -> Result<Message> {
        self.check_folder()?;
        if !id.all_mail
            || id.account != self.manifest.account
            || id.validity != self.manifest.validity
        {
            return Err(Error::Changed);
        }
        let &(i, j) = self.lookup.get(&id.uid).ok_or(Error::Changed)?;
        let p = &self.batches[i];
        let mut message = p.record(&p.rows()[j], &self.manifest)?.message;
        message.header.unread = self.live[&id.uid].unread;
        Ok(message)
    }

    pub fn search(
        &self,
        query: &str,
        inbox_only: bool,
        offset: usize,
        limit: usize,
    ) -> Result<SearchResults> {
        self.search_while(query, inbox_only, offset, limit, || true)
    }

    pub fn search_while(
        &self,
        query: &str,
        inbox_only: bool,
        offset: usize,
        limit: usize,
        current: impl Fn() -> bool,
    ) -> Result<SearchResults> {
        self.check_folder()?;
        let clauses = query::parse(query);
        let mut found = Vec::new();
        for (i, pack) in self.batches.iter().enumerate() {
            if !current() {
                return Err(Error::Cancelled);
            }
            let matches = pack.matches(&clauses, &current)?;
            for (j, r) in pack.rows().iter().enumerate() {
                if matches[j]
                    && self.lookup.get(&r.uid) == Some(&(i, j))
                    && (!inbox_only || self.live[&r.uid].inbox)
                {
                    found.push((r.date, r.uid, i, j));
                }
            }
        }
        found.sort_unstable_by(|a, b| b.cmp(a));
        let total = found.len();
        let mut hits = Vec::new();
        for (_, uid, i, j) in found.into_iter().skip(offset).take(limit) {
            if !current() {
                return Err(Error::Cancelled);
            }
            let pack = &self.batches[i];
            let state = self.live[&uid];
            let mut header = pack.header(&pack.rows()[j], &self.manifest)?;
            header.unread = state.unread;
            hits.push(SearchHit {
                header,
                number: state.number,
                inbox: state.inbox,
            });
        }
        Ok(SearchResults { hits, total })
    }
}
