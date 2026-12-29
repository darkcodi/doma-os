//! An IMAP UID is local to a folder. Gmail's message number stays the
//! same across moves, even if the original had no Message-ID header.
use super::{Change, Gmail};
use crate::{Error, Id, Result};
use imap_proto::{AttributeValue, Response};

#[derive(Clone)]
pub(crate) struct Moved {
    pub original: Id,
    folder: Change,
    number: u64,
}

impl Gmail {
    fn message_number(&mut self, uid: u32) -> Result<u64> {
        let bytes = self
            .session
            .run_command_and_read_response(format!("UID FETCH {uid} (UID X-GM-MSGID)"))?;
        let mut input = bytes.as_slice();
        while !input.is_empty() {
            let (rest, response) = Response::from_bytes(input).map_err(|_| Error::Message)?;
            input = rest;
            if let Response::Fetch(_, attrs) = response
                && attrs.contains(&AttributeValue::Uid(uid))
                && let Some(number) = attrs.iter().find_map(|value| match value {
                    AttributeValue::GmailMsgId(number) if *number != 0 => Some(*number),
                    _ => None,
                })
            {
                return Ok(number);
            }
        }
        Err(Error::Changed)
    }

    fn destination(&mut self, action: Change) -> Result<String> {
        let folders = self.folders()?;
        match action {
            Change::Spam => folders.junk.clone(),
            Change::Trash => folders.trash.clone(),
            _ => None,
        }
        .ok_or(Error::Rejected)
    }

    pub(super) fn move_out(&mut self, id: &Id, folder: Change) -> Result<Moved> {
        let name = self.destination(folder)?;
        let number = self.message_number(id.uid)?;
        self.session.uid_mv(id.uid.to_string(), name)?;
        Ok(Moved {
            original: id.clone(),
            folder,
            number,
        })
    }

    pub(crate) fn undo(&mut self, moved: &Moved) -> Result<()> {
        if moved.original.account != self.address {
            return Err(Error::Account);
        }
        let name = self.destination(moved.folder)?;
        self.inbox_validity = None;
        self.session.select(name)?;
        let found = self
            .session
            .uid_search(format!("X-GM-MSGID {}", moved.number))?;
        let mut found = found.iter();
        let uid = found.next().ok_or(Error::Changed)?;
        if found.next().is_some() || *uid == 0 {
            return Err(Error::Changed);
        }
        self.session.uid_mv(uid.to_string(), "INBOX")?;
        Ok(())
    }
}
