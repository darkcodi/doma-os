//! One local draft per original message. A UID and UIDVALIDITY identify
//! the exact Gmail draft last seen on this computer. Concurrent edits never
//! overwrite one another without the user choosing which copy to keep.

use crate::{
    Draft, Error, Id, Mail, Message, Result, Sent,
    gmail::{Change, Copy},
    storage,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize)]
struct Saved {
    original: Message,
    draft: Copy,
    changed: bool,
}

impl Mail {
    fn path(&self, id: &Id) -> Result<PathBuf> {
        self.known(&id.account)?;
        Ok(self
            .storage
            .folder(&id.account)
            .join(format!("reply-{}-{}.json", id.validity, id.uid)))
    }

    fn saved(&self, id: &Id) -> Result<Option<Saved>> {
        let saved: Option<Saved> = storage::read(&self.path(id)?)?;
        if saved.as_ref().is_some_and(|s| s.original.header.id != *id) {
            return Err(Error::Storage);
        }
        Ok(saved)
    }

    pub(crate) fn original(&self, id: &Id) -> Result<Option<Message>> {
        Ok(self.saved(id)?.map(|s| s.original))
    }

    fn clear(&self, id: &Id) -> Result<()> {
        storage::ignore_missing(std::fs::remove_file(self.path(id)?))
    }

    fn keep(&self, message: &Message, draft: Copy, changed: bool) -> Result<()> {
        if draft.stamp.is_none() && draft.text.is_empty() {
            return self.clear(&message.header.id);
        }
        let mut original = message.clone();
        if original.body.len() > 1024 * 1024 {
            original
                .body
                .truncate(original.body.floor_char_boundary(1024 * 1024));
            original.body.push('…');
        }
        storage::write(
            &self.path(&original.header.id)?,
            &Saved {
                original,
                draft,
                changed,
            },
        )
    }

    pub fn local_draft(&self, message: &Message) -> Result<String> {
        Ok(self
            .saved(&message.header.id)?
            .map(|s| s.draft.text)
            .unwrap_or_default())
    }

    /// Durable before a network request. Saving an empty edit records the
    /// intent to clear the specific draft that was being edited.
    pub fn remember(&self, message: &Message, text: &str) -> Result<()> {
        self.stage(message, text, false)
    }

    fn stage(&self, message: &Message, text: &str, sending: bool) -> Result<()> {
        if text.len() > crate::message::MAX_REPLY {
            return Err(Error::TooLarge);
        }
        let mut edit = self
            .saved(&message.header.id)?
            .map(|s| s.draft)
            .unwrap_or_default();
        if !sending && edit.text == text {
            return Ok(());
        }
        edit.text = text.to_owned();
        self.keep(message, edit, true)
    }

    pub fn draft(&mut self, message: &Message) -> Result<Draft> {
        let id = &message.header.id;
        let saved = self.saved(id)?;
        let remote = self.query(&id.account, |s| s.draft(message))?;
        self.conflicts.remove(id);
        if let Some(saved) = saved {
            if saved.draft == remote && !saved.changed {
                return Ok(Draft {
                    text: remote.text,
                    conflict: None,
                });
            }
            if saved.changed && saved.draft.text != remote.text {
                let conflict = if saved.draft.stamp != remote.stamp {
                    let text = remote.text.clone();
                    self.conflicts.insert(id.clone(), remote);
                    Some(text)
                } else {
                    None
                };
                return Ok(Draft {
                    text: saved.draft.text,
                    conflict,
                });
            }
        }
        self.keep(message, remote.clone(), false)?;
        Ok(Draft {
            text: remote.text,
            conflict: None,
        })
    }

    /// Resolve the specific conflict shown to the user. Another remote
    /// change after this point will raise a new conflict on the next save.
    pub fn choose_draft(&mut self, message: &Message, use_google: bool) -> Result<()> {
        let id = &message.header.id;
        let mut remote = self.conflicts.get(id).cloned().ok_or(Error::Conflict)?;
        if !use_google {
            remote.text = self.local_draft(message)?;
        }
        self.keep(message, remote, !use_google)?;
        self.conflicts.remove(id);
        Ok(())
    }

    /// Check the base again just before appending. If the connection broke
    /// after a previous append, a matching remote text counts as saved.
    pub fn sync_draft(&mut self, message: &Message) -> Result<()> {
        let id = &message.header.id;
        if !self.saved(id)?.is_some_and(|s| s.changed) {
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
        let empty = next.text.is_empty();
        if !empty {
            let bytes = message.reply(&next.text, true)?.formatted();
            next.stamp = Some(self.session(&id.account)?.append(&bytes)?);
            // Save the UID before attempting to remove the previous copy.
            self.keep(message, next, false)?;
        }
        if let Some(stamp) = previous {
            self.session(&id.account)?.remove_draft(stamp)?;
        }
        if empty {
            self.clear(id)?;
        }
        Ok(())
    }

    /// An accepted SMTP transaction is the point of no return. A later
    /// housekeeping problem is a warning, never an invitation to resend.
    pub fn send(&mut self, message: &Message, text: &str) -> Result<Sent> {
        let id = &message.header.id;
        let reply = message.reply(text, false)?;
        // Sending is an edit even when nothing was typed after reopening a
        // saved draft. Another computer may have changed it in the meantime.
        self.stage(message, text, true)?;
        if self.draft(message)?.conflict.is_some() {
            return Err(Error::Conflict);
        }
        let saved = self.saved(id)?.ok_or(Error::Storage)?;
        self.session(&id.account)?.send(&reply)?;
        let mut warnings = Vec::new();
        if self.clear(id).is_err() {
            warnings.push("Mail couldn't remove the local draft.");
        }
        if self.change(id, Change::Answered).is_err() {
            warnings.push("Mail couldn't mark the original as read.");
        }
        if let Some(stamp) = saved.draft.stamp
            && self
                .session(&id.account)
                .and_then(|s| s.remove_draft(stamp))
                .is_err()
        {
            warnings.push("The draft might still be in Gmail.");
        }
        Ok(Sent {
            warning: (!warnings.is_empty()).then(|| warnings.join(" ")),
        })
    }
}
