//! One local draft per original message. A UID and UIDVALIDITY identify
//! the exact Gmail draft last seen on this computer. Concurrent edits never
//! overwrite one another without the user choosing which copy to keep.

use crate::{
    Draft, Error, Id, Mail, Message, Recipients, Result, Sent,
    gmail::{Change, Copy, Stamp},
    storage,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize)]
struct Saved {
    original: Message,
    draft: Copy,
    changed: bool,
    /// The replacement is already in Gmail. Keep the old UID across
    /// restarts until Gmail has confirmed removal of just that copy.
    #[serde(default)]
    previous: Option<Stamp>,
}

impl Saved {
    fn new(message: &Message, draft: Copy, changed: bool) -> Self {
        let mut original = message.clone();
        if original.body.len() > 1024 * 1024 {
            original
                .body
                .truncate(original.body.floor_char_boundary(1024 * 1024));
            original.body.push('…');
        }
        Self {
            original,
            draft,
            changed,
            previous: None,
        }
    }
}

impl Mail {
    fn path(&self, id: &Id) -> Result<PathBuf> {
        self.known(&id.account)?;
        let folder = if id.all_mail { "all-" } else { "" };
        Ok(self
            .storage
            .folder(&id.account)
            .join(format!("reply-{folder}{}-{}.json", id.validity, id.uid)))
    }

    fn saved(&self, id: &Id) -> Result<Option<Saved>> {
        let mut saved: Option<Saved> = storage::read(&self.path(id)?)?;
        if saved.as_ref().is_some_and(|s| s.original.header.id != *id) {
            return Err(Error::Storage);
        }
        // Older drafts had just one fixed recipient.
        if let Some(saved) = &mut saved
            && saved.draft.recipients.is_none()
            && !saved.draft.text.is_empty()
        {
            saved.draft.recipients = Some(saved.original.recipients(false));
        }
        Ok(saved)
    }

    pub(crate) fn original(&self, id: &Id) -> Result<Option<Message>> {
        Ok(self.saved(id)?.map(|s| s.original))
    }

    fn clear(&self, id: &Id) -> Result<()> {
        storage::ignore_missing(std::fs::remove_file(self.path(id)?))
    }

    fn keep(&self, saved: &Saved) -> Result<()> {
        let id = &saved.original.header.id;
        if saved.draft.stamp.is_none()
            && saved.draft.text.is_empty()
            && saved.draft.recipients.is_none()
        {
            return self.clear(id);
        }
        storage::write(&self.path(id)?, saved)
    }

    fn retire(&mut self, saved: &mut Saved) -> Result<()> {
        if let Some(previous) = saved.previous.take() {
            let address = &saved.original.header.id.account;
            match self.update(address, |s| s.remove_draft(previous)) {
                // A renumbered folder no longer has that UID.
                Ok(()) | Err(Error::Changed) => self.keep(saved)?,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn confirmed(&mut self, message: &Message, draft: Copy, previous: Option<Stamp>) -> Result<()> {
        let mut saved = Saved::new(message, draft, false);
        saved.previous = previous.filter(|old| {
            saved
                .draft
                .stamp
                .is_some_and(|new| new.validity == old.validity && new.uid > old.uid)
        });
        self.keep(&saved)?;
        self.retire(&mut saved)
    }

    pub fn local_draft(&self, message: &Message) -> Result<String> {
        Ok(self.local_reply(message)?.text)
    }

    pub fn local_reply(&self, message: &Message) -> Result<Draft> {
        let copy = self
            .saved(&message.header.id)?
            .map(|s| s.draft)
            .unwrap_or_default();
        Ok(Draft {
            text: copy.text,
            recipients: copy.recipients,
            ..Draft::default()
        })
    }

    /// Durable before a network request. Saving an empty edit records the
    /// intent to clear the specific draft that was being edited.
    pub fn remember(&self, message: &Message, text: &str) -> Result<()> {
        self.remember_reply(message, text, &message.recipients(false))
    }

    pub fn remember_reply(&self, message: &Message, text: &str, people: &Recipients) -> Result<()> {
        self.stage(message, text, people, false)
    }

    fn stage(
        &self,
        message: &Message,
        text: &str,
        people: &Recipients,
        sending: bool,
    ) -> Result<()> {
        if text.len() > crate::message::MAX_REPLY || people.to.len() + people.cc.len() > 256 * 1024
        {
            return Err(Error::TooLarge);
        }
        // Preserve partially typed addresses locally. A network operation
        // requires a fully validated list before submission or APPEND.
        let recipients = if text.is_empty() && *people == message.recipients(false) {
            None
        } else {
            Some(people.checked().unwrap_or_else(|_| people.clone()))
        };
        let mut edit = self
            .saved(&message.header.id)?
            .unwrap_or_else(|| Saved::new(message, Copy::default(), true));
        if !sending && edit.draft.text == text && edit.draft.recipients == recipients {
            return Ok(());
        }
        edit.draft.text = text.to_owned();
        edit.draft.recipients = recipients;
        edit.changed = true;
        self.keep(&edit)
    }

    pub fn draft(&mut self, message: &Message) -> Result<Draft> {
        let id = &message.header.id;
        let mut saved = self.saved(id)?;
        if let Some(saved) = &mut saved {
            self.retire(saved)?;
        }
        let remote = self.query(&id.account, |s| s.draft(message))?;
        self.conflicts.remove(id);
        let mut previous = None;
        if let Some(saved) = saved {
            if saved.draft == remote && !saved.changed {
                return Ok(Draft {
                    text: remote.text,
                    recipients: remote.recipients,
                    ..Draft::default()
                });
            }
            if saved.changed
                && saved.draft.text.is_empty()
                && saved.draft.recipients.is_none()
                && saved.draft.stamp == remote.stamp
            {
                // An offline deletion has no text to prompt a later autosave.
                // Only remove the very draft the user erased.
                if let Some(stamp) = remote.stamp {
                    self.update(&id.account, |s| s.remove_draft(stamp))?;
                }
                self.clear(id)?;
                return Ok(Draft::default());
            }
            if saved.changed
                && (saved.draft.text != remote.text || saved.draft.recipients != remote.recipients)
            {
                let other_recipients = remote.recipients.clone();
                let conflict = if saved.draft.stamp != remote.stamp {
                    let text = remote.text.clone();
                    self.conflicts.insert(id.clone(), remote);
                    Some(text)
                } else {
                    None
                };
                return Ok(Draft {
                    text: saved.draft.text,
                    recipients: saved.draft.recipients,
                    conflict,
                    other_recipients,
                });
            }
            if saved.changed {
                // The connection may have failed after Gmail stored APPEND
                // but before we received its UID. The texts match.
                previous = saved.draft.stamp;
            }
        }
        self.confirmed(message, remote.clone(), previous)?;
        Ok(Draft {
            text: remote.text,
            recipients: remote.recipients,
            ..Draft::default()
        })
    }

    /// Resolve the specific conflict shown to the user. Another remote
    /// change after this point will raise a new conflict on the next save.
    pub fn choose_draft(&mut self, message: &Message, use_google: bool) -> Result<()> {
        let id = &message.header.id;
        let mut remote = self.conflicts.get(id).cloned().ok_or(Error::Conflict)?;
        if !use_google {
            let local = self.local_reply(message)?;
            remote.text = local.text;
            remote.recipients = local.recipients;
        }
        self.keep(&Saved::new(message, remote, !use_google))?;
        self.conflicts.remove(id);
        Ok(())
    }

    /// Check the base again just before appending. If the connection broke
    /// after a previous append, a matching remote text counts as saved.
    pub fn sync_draft(&mut self, message: &Message) -> Result<()> {
        let id = &message.header.id;
        if !self
            .saved(id)?
            .is_some_and(|s| s.changed || s.previous.is_some())
        {
            return Ok(());
        }
        if self.draft(message)?.conflict.is_some() {
            return Err(Error::Conflict);
        }
        let Some(saved) = self.saved(id)?.filter(|s| s.changed) else {
            return Ok(());
        };
        let mut next = saved.draft;
        let previous = next.stamp.take();
        let bytes = match &next.recipients {
            Some(people) => message.reply_to_people(&next.text, true, people)?,
            None => message.reply(&next.text, true)?,
        }
        .formatted();
        next.stamp = Some(self.update(&id.account, |s| s.append(&bytes))?);
        self.confirmed(message, next, previous)
    }

    /// An accepted SMTP transaction is the point of no return. A later
    /// housekeeping problem is a warning, never an invitation to resend.
    pub fn send(&mut self, message: &Message, text: &str) -> Result<Sent> {
        self.send_reply(message, text, &message.recipients(false))
    }

    pub fn send_reply(
        &mut self,
        message: &Message,
        text: &str,
        people: &Recipients,
    ) -> Result<Sent> {
        let id = &message.header.id;
        let reply = message.reply_to_people(text, false, people)?;
        // Sending is an edit even when nothing was typed after reopening a
        // saved draft. Another computer may have changed it in the meantime.
        self.stage(message, text, people, true)?;
        if self.draft(message)?.conflict.is_some() {
            return Err(Error::Conflict);
        }
        let saved = self.saved(id)?.ok_or(Error::Storage)?;
        self.session(&id.account)?.send(&reply)?;
        let mut warnings = Vec::new();
        if self.clear(id).is_err() {
            warnings.push("Mail couldn't remove the local draft.");
        }
        let read_failed = self.change(id, Change::Answered).is_err();
        if read_failed {
            warnings.push("Mail couldn't mark the original as read.");
        }
        if let Some(stamp) = saved.draft.stamp
            && self.update(&id.account, |s| s.remove_draft(stamp)).is_err()
        {
            warnings.push("The draft might still be in Gmail.");
        }
        Ok(Sent {
            read_failed,
            warning: (!warnings.is_empty()).then(|| warnings.join(" ")),
        })
    }
}
