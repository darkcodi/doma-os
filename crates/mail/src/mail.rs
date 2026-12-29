//! One worker owns the accounts, their connections, and a few recent
//! messages. An operation reopens an expired session.

use crate::{
    Error, Google, Id, Inbox, Message, Result,
    gmail::{self, Change, Gmail},
    google::Access,
    message::account,
    storage::{self, Credential, Passwords, Storage},
};
use std::collections::{HashMap, VecDeque};

/// Use from a worker thread. Keep this instance when switching accounts.
/// A recent inbox is available before the first connection completes.
pub struct Mail {
    pub(crate) storage: Storage,
    passwords: Passwords,
    accounts: Vec<String>,
    /// Standalone use only. A profile supplies its own list and never reads
    /// or updates the account list left by an older version of Mail.
    local_accounts: bool,
    sessions: HashMap<String, Gmail>,
    watch: Option<(String, gmail::Watch)>,
    moved: HashMap<String, gmail::Moved>,
    recent: VecDeque<Message>,
    pub(crate) conflicts: HashMap<Id, gmail::Copy>,
}

impl Mail {
    pub fn open() -> Result<Self> {
        Self::at(Storage(storage::home()?), Passwords::default())
    }

    pub(crate) fn at(storage: Storage, passwords: Passwords) -> Result<Self> {
        Self::with_accounts(storage, passwords, None)
    }

    /// Restoring a profile is not an instruction to erase local credentials
    /// or drafts for accounts missing from it.
    pub fn in_profile(accounts: Vec<String>) -> Result<Self> {
        Self::with_accounts(
            Storage(storage::home()?),
            Passwords::default(),
            Some(accounts),
        )
    }

    pub(crate) fn with_accounts(
        storage: Storage,
        passwords: Passwords,
        profile: Option<Vec<String>>,
    ) -> Result<Self> {
        let local_accounts = profile.is_none();
        let accounts = if let Some(accounts) = profile {
            for address in &accounts {
                if account(address)? != *address {
                    return Err(Error::Address);
                }
            }
            accounts
        } else {
            storage.accounts()?
        };
        Ok(Self {
            accounts,
            local_accounts,
            storage,
            passwords,
            sessions: HashMap::new(),
            watch: None,
            moved: HashMap::new(),
            recent: VecDeque::new(),
            conflicts: HashMap::new(),
        })
    }

    pub fn accounts(&self) -> &[String] {
        &self.accounts
    }

    /// Adding an existing account replaces its sign-in without disturbing
    /// local drafts. A failed sign-in leaves the previous account in place.
    pub fn add(&mut self, address: &str, app_password: &str) -> Result<String> {
        let address = account(address)?;
        let credential = Credential::password(app_password)?;
        let access = credential.access()?;
        self.register(address, credential, access)
    }

    /// Wait for Google in the browser. Drop a pending sign-in without
    /// saving anything by calling Cancel::cancel from another thread.
    pub fn authorize(&mut self, google: Google) -> Result<String> {
        let (address, credential, access) = google.finish()?;
        self.register(address, credential, access)
    }

    fn register(
        &mut self,
        address: String,
        credential: Credential,
        access: Access,
    ) -> Result<String> {
        // The IMAP sign-in also verifies that the Google account chosen in
        // the browser is the one the user entered in Mail.
        let session = Gmail::connect(&address, access)?;
        self.register_session(address, credential, session)
    }

    pub(crate) fn register_session(
        &mut self,
        address: String,
        credential: Credential,
        session: Gmail,
    ) -> Result<String> {
        self.passwords.save(&address, &credential)?;
        if !self.accounts.contains(&address) {
            self.accounts.push(address.clone());
            if self.local_accounts
                && let Err(e) = self.storage.save_accounts(&self.accounts)
            {
                self.accounts.pop();
                let _ = self.passwords.forget(&address);
                return Err(e);
            }
        }
        self.sessions.insert(address.clone(), session);
        Ok(address)
    }

    pub(crate) fn known(&self, address: &str) -> Result<()> {
        if self.accounts.iter().any(|a| a == address) {
            Ok(())
        } else {
            Err(Error::Account)
        }
    }

    /// This is only a local removal. Leave Gmail and its drafts untouched.
    pub fn remove(&mut self, address: &str) -> Result<()> {
        self.known(address)?;
        self.passwords.forget(address)?;
        if self.watch.as_ref().is_some_and(|(a, _)| a == address) {
            self.stop_listening();
        }
        self.sessions.remove(address);
        self.moved.remove(address);
        self.recent.retain(|m| m.header.id.account != address);
        self.conflicts.retain(|id, _| id.account != address);
        self.storage.erase(address)?;
        let mut next = self.accounts.clone();
        next.retain(|a| a != address);
        if self.local_accounts {
            self.storage.save_accounts(&next)?;
        }
        self.accounts = next;
        Ok(())
    }

    pub(crate) fn session(&mut self, address: &str) -> Result<&mut Gmail> {
        self.known(address)?;
        if self.sessions.get(address).is_none_or(Gmail::expired) {
            let access = self.passwords.load(address)?.access()?;
            self.sessions
                .insert(address.to_string(), Gmail::connect(address, access)?);
        }
        self.sessions.get_mut(address).ok_or(Error::Offline)
    }

    /// One retry for an idle connection closed by Google. Only use this for
    /// read-only commands. In particular, never retry an SMTP submission.
    pub(crate) fn query<T>(
        &mut self,
        address: &str,
        request: impl Fn(&mut Gmail) -> Result<T>,
    ) -> Result<T> {
        let was_open = self.sessions.get(address).is_some_and(|s| !s.expired());
        let result = request(self.session(address)?);
        match result {
            Err(Error::Offline) if was_open => {
                self.sessions.remove(address);
                request(self.session(address)?)
            }
            Err(e) => {
                if matches!(
                    e,
                    Error::Offline | Error::Secure | Error::Message | Error::TooLarge
                ) {
                    self.sessions.remove(address);
                }
                Err(e)
            }
            ok => ok,
        }
    }

    pub fn cached_inbox(&self, address: &str) -> Result<Inbox> {
        self.known(address)?;
        self.storage.inbox(address)
    }

    /// Start after a successful inbox fetch. IDLE is optional; the regular
    /// refresh still works if a server refuses a second connection.
    pub fn listen(&mut self, address: &str, total: usize, changed: impl Fn() + Send + 'static) {
        let Some(session) = self.sessions.get(address) else {
            return;
        };
        if self
            .watch
            .as_ref()
            .is_some_and(|(a, w)| a == address && w.current(session))
        {
            return;
        }
        self.watch = gmail::Watch::start(session, total, changed)
            .ok()
            .map(|w| (address.to_owned(), w));
    }

    pub fn stop_listening(&mut self) {
        self.watch = None;
    }

    /// Retrieve the latest 'limit' messages as one sorted list. Headers
    /// only. A caller can request more without downloading anyone's body.
    pub fn inbox(&mut self, address: &str, limit: usize) -> Result<Inbox> {
        let inbox = self.query(address, |s| s.inbox(limit))?;
        self.recent.retain_mut(|message| {
            if message.header.id.account != address {
                return true;
            }
            if let Some(header) = inbox.messages.iter().find(|m| m.id == message.header.id) {
                message.header.unread = header.unread;
                true
            } else {
                false
            }
        });
        // A failed cache write should never hide the actual inbox.
        let _ = self.storage.save_inbox(address, &inbox);
        Ok(inbox)
    }

    /// Never changes a message's flags. Open messages live in memory,
    /// except for an unfinished reply's original, needed for recovery.
    pub fn read(&mut self, id: &Id) -> Result<Message> {
        self.known(&id.account)?;
        if let Some(msg) = self.recent.iter().find(|m| m.header.id == *id) {
            return Ok(msg.clone());
        }
        let msg = match self.query(&id.account, |s| s.read(id)) {
            Ok(msg) => msg,
            Err(Error::Offline) => return self.original(id)?.ok_or(Error::Offline),
            Err(e) => return Err(e),
        };
        if msg.body.len() + msg.html.as_ref().map_or(0, |html| html.len()) <= 512 * 1024 {
            if self.recent.len() == 16 {
                self.recent.pop_front();
            }
            self.recent.push_back(msg.clone());
        }
        Ok(msg)
    }

    pub fn mark_read(&mut self, id: &Id) -> Result<()> {
        self.change(id, Change::Read)
    }

    pub fn spam(&mut self, id: &Id) -> Result<()> {
        self.change(id, Change::Spam)
    }

    pub fn trash(&mut self, id: &Id) -> Result<()> {
        self.change(id, Change::Trash)
    }

    /// Recheck the last move in this account before touching the mailbox.
    pub fn undo(&mut self, id: &Id) -> Result<()> {
        let moved = self
            .moved
            .get(&id.account)
            .filter(|m| m.original == *id)
            .cloned()
            .ok_or(Error::Changed)?;
        self.update(&id.account, |session| session.undo(&moved))?;
        self.moved.remove(&id.account);
        Ok(())
    }

    /// An interrupted write may have succeeded. Drop the connection so
    /// the next action can check Gmail again, without replaying this one.
    pub(crate) fn update<T>(
        &mut self,
        address: &str,
        request: impl FnOnce(&mut Gmail) -> Result<T>,
    ) -> Result<T> {
        let result = request(self.session(address)?);
        if result.is_err() {
            self.sessions.remove(address);
        }
        result
    }

    pub(crate) fn change(&mut self, id: &Id, action: Change) -> Result<()> {
        let remove = matches!(action, Change::Spam | Change::Trash);
        if remove && let Some(original) = self.original(id)? {
            // A local reply can only be reopened from the inbox. Leave its
            // original here until the reply is safe in Gmail Drafts.
            self.sync_draft(&original)?;
        }
        if let Some(moved) = self.update(&id.account, |s| s.change(id, action))? {
            self.moved.insert(id.account.clone(), moved);
        }
        self.recent.retain_mut(|msg| {
            if msg.header.id == *id {
                msg.header.unread = false;
                !remove
            } else {
                true
            }
        });
        if let Ok(mut inbox) = self.cached_inbox(&id.account)
            && let Some(index) = inbox.messages.iter().position(|h| h.id == *id)
        {
            if remove {
                inbox.messages.remove(index);
                inbox.total = inbox.total.saturating_sub(1);
            } else {
                inbox.messages[index].unread = false;
            }
            let _ = self.storage.save_inbox(&id.account, &inbox);
        }
        Ok(())
    }
}
