//! Gmail's IMAP and SMTP services. Both require TLS from the first byte.
//! https://developers.google.com/workspace/gmail/imap/imap-smtp
//! https://developers.google.com/workspace/gmail/imap/imap-extensions

use crate::{Error, Id, Inbox, Message, Result, google::Access, message};
use imap::types::Flag;
use imap_proto::{NameAttribute, UidSetMember};
use lettre::{
    SmtpTransport, Transport,
    transport::smtp::authentication::{Credentials, Mechanism},
};
use rustls_platform_verifier::BuilderVerifierExt;
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

mod sync;
pub use sync::MailSync;
mod idle;
pub(crate) use idle::Watch;
mod undo;
pub(crate) use undo::Moved;

const WAIT: Duration = Duration::from_secs(25);
const MAX_MESSAGE: usize = 64 * 1024 * 1024;
const MAX_DRAFT: usize = 4 * 1024 * 1024;
const BATCH: u32 = 100;
const HEADERS: &str = "(UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM DATE SUBJECT)])";
const PARENTS: &str = "(UID FLAGS BODY.PEEK[HEADER.FIELDS (X-DOMA-PARENT IN-REPLY-TO)])";

fn connection() -> Result<Wire> {
    if cfg!(test) {
        return Err(Error::Offline);
    }
    const HOST: &str = "imap.gmail.com";
    let mut addresses = (HOST, 993).to_socket_addrs().map_err(|_| Error::Offline)?;
    let deadline = Instant::now() + WAIT;
    let mut socket = addresses
        .find_map(|host| {
            let left = deadline.checked_duration_since(Instant::now())?;
            TcpStream::connect_timeout(&host, left.min(Duration::from_secs(6))).ok()
        })
        .ok_or(Error::Offline)?;
    socket
        .set_read_timeout(Some(WAIT))
        .map_err(|_| Error::Offline)?;
    socket
        .set_write_timeout(Some(WAIT))
        .map_err(|_| Error::Offline)?;
    let config = rustls::ClientConfig::builder_with_provider(
        rustls::crypto::aws_lc_rs::default_provider().into(),
    )
    .with_safe_default_protocol_versions()
    .map_err(|_| Error::Secure)?
    .with_platform_verifier()
    .map_err(|_| Error::Secure)?
    .with_no_client_auth();
    let mut tls =
        rustls::ClientConnection::new(config.into(), HOST.try_into().map_err(|_| Error::Secure)?)
            .map_err(|_| Error::Secure)?;
    tls.complete_io(&mut socket).map_err(|e| {
        if e.kind() == io::ErrorKind::InvalidData {
            Error::Secure
        } else {
            Error::Offline
        }
    })?;
    Ok(Wire::new(rustls::StreamOwned::new(tls, socket)))
}

trait Stream: Read + Write + Send {
    fn socket(&self) -> &TcpStream;
}

impl Stream for rustls::StreamOwned<rustls::ClientConnection, TcpStream> {
    fn socket(&self) -> &TcpStream {
        self.get_ref()
    }
}

#[cfg(test)]
impl Stream for TcpStream {
    fn socket(&self) -> &TcpStream {
        self
    }
}

/// Bound each server response independently, including unsolicited replies.
struct Wire {
    inner: Box<dyn Stream>,
    left: usize,
}

impl Wire {
    fn new(inner: impl Stream + 'static) -> Self {
        Self {
            inner: Box::new(inner),
            left: MAX_MESSAGE + 1024 * 1024,
        }
    }
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "Gmail reply too large",
            ));
        }
        let limit = self.left.min(buf.len());
        let n = self.inner.read(&mut buf[..limit])?;
        self.left -= n;
        Ok(n)
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.left = MAX_MESSAGE + 1024 * 1024;
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl From<imap::Error> for Error {
    fn from(e: imap::Error) -> Self {
        match e {
            imap::Error::Io(e) if e.kind() == io::ErrorKind::FileTooLarge => Error::TooLarge,
            imap::Error::Io(_) | imap::Error::ConnectionLost | imap::Error::Bye(_) => {
                Error::Offline
            }
            imap::Error::Bad(_) | imap::Error::No(_) => Error::Rejected,
            _ => Error::Message,
        }
    }
}

struct Bearer<'a>(&'a str, &'a str);

impl imap::Authenticator for Bearer<'_> {
    type Response = String;

    fn process(&self, challenge: &[u8]) -> String {
        if challenge.is_empty() {
            format!("user={}\x01auth=Bearer {}\x01\x01", self.0, self.1)
        } else {
            // Google's second challenge carries an error. SASL requires
            // an empty response, never another copy of the access token.
            String::new()
        }
    }
}

#[derive(Default)]
struct Folders {
    all: Option<String>,
    drafts: Option<String>,
    junk: Option<String>,
    trash: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Stamp {
    pub(crate) validity: u32,
    pub(crate) uid: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Copy {
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) recipients: Option<crate::Recipients>,
    pub(crate) stamp: Option<Stamp>,
}

#[derive(Clone, Copy)]
pub(crate) enum Change {
    Read,
    Answered,
    Spam,
    Trash,
}

pub(crate) struct Gmail {
    address: String,
    access: Access,
    session: imap::Session<Wire>,
    folders: Option<Folders>,
    selected: Option<(bool, u32)>,
    #[cfg(test)]
    pub(crate) test_smtp: Option<u16>,
}

impl Gmail {
    pub(crate) fn connect(address: &str, access: Access) -> Result<Self> {
        Self::login(address, access, connection()?)
    }

    fn login(address: &str, access: Access, wire: Wire) -> Result<Self> {
        let mut client = imap::Client::new(wire);
        client.read_greeting()?;
        let session = if access.oauth {
            client.authenticate("XOAUTH2", &Bearer(address, &access.value))
        } else {
            client.login(address, access.value.as_str())
        }
        .map_err(|(e, _)| match e {
            imap::Error::No(_) | imap::Error::Bad(_) => Error::SignIn,
            _ => e.into(),
        })?;
        Ok(Self {
            address: address.into(),
            access,
            session,
            folders: None,
            selected: None,
            #[cfg(test)]
            test_smtp: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn fake(address: &str, access: Access, socket: TcpStream) -> Result<Self> {
        Self::login(address, access, Wire::new(socket))
    }

    pub(crate) fn expired(&self) -> bool {
        Instant::now() >= self.access.until
    }

    /// Gmail gives localized names to these folders. The attributes in
    /// LIST identify them independently of the language of the account.
    fn folders(&mut self) -> Result<&Folders> {
        if self.folders.is_none() {
            let mut folders = Folders::default();
            let names = self.session.list(None, Some("\"*\""))?;
            for folder in names.iter() {
                let name = folder.name();
                if name.contains(['"', '\\', '\r', '\n', '\0']) {
                    continue;
                }
                for attribute in folder.attributes() {
                    match attribute {
                        NameAttribute::All => folders.all = Some(name.to_owned()),
                        NameAttribute::Drafts => folders.drafts = Some(name.to_owned()),
                        NameAttribute::Junk => folders.junk = Some(name.to_owned()),
                        NameAttribute::Trash => folders.trash = Some(name.to_owned()),
                        _ => {}
                    }
                }
            }
            self.folders = Some(folders);
        }
        self.folders.as_ref().ok_or(Error::Rejected)
    }

    fn select(&mut self) -> Result<(u32, u32)> {
        self.select_folder(false)
    }

    fn select_folder(&mut self, all_mail: bool) -> Result<(u32, u32)> {
        self.selected = None;
        let name = if all_mail {
            self.folders()?.all.clone().ok_or(Error::Rejected)?
        } else {
            "INBOX".to_owned()
        };
        let folder = self.session.select(name)?;
        let validity = folder
            .uid_validity
            .filter(|v| *v != 0)
            .ok_or(Error::Changed)?;
        self.selected = Some((all_mail, validity));
        Ok((validity, folder.exists))
    }

    fn check(&mut self, id: &Id) -> Result<()> {
        if id.account != self.address || id.uid == 0 || id.validity == 0 {
            return Err(Error::Changed);
        }
        if self.selected.is_none_or(|(all, _)| all != id.all_mail) {
            self.select_folder(id.all_mail)?;
        }
        if self.selected != Some((id.all_mail, id.validity)) {
            return Err(Error::Changed);
        }
        Ok(())
    }

    pub(crate) fn inbox(&mut self, limit: usize) -> Result<Inbox> {
        let (validity, total) = self.select()?;
        let mut messages = Vec::new();
        let mut last = total;
        let skip = total.saturating_sub(u32::try_from(limit).unwrap_or(u32::MAX));
        while last > skip {
            let first = last.saturating_sub(BATCH).max(skip) + 1;
            let page = self.session.fetch(format!("{first}:{last}"), HEADERS)?;
            for mail in page.iter() {
                let (Some(uid), Some(header)) = (mail.uid, mail.header()) else {
                    continue;
                };
                if mail.flags().contains(&Flag::Deleted) {
                    continue;
                }
                let id = Id {
                    all_mail: false,
                    account: self.address.clone(),
                    validity,
                    uid,
                };
                messages.push(message::header(
                    header,
                    id,
                    !mail.flags().contains(&Flag::Seen),
                    mail.internal_date().map_or(0, |d| d.timestamp()),
                ));
            }
            last = first - 1;
        }
        messages.sort_unstable_by_key(|m| std::cmp::Reverse((m.date, m.id.uid)));
        messages.dedup_by_key(|m| m.id.uid);
        Ok(Inbox {
            messages,
            total: total as usize,
        })
    }

    pub(crate) fn read(&mut self, id: &Id) -> Result<Message> {
        self.fetch(id, |raw, unread, date| {
            message::parse(raw, id.clone(), unread, date)
        })
    }

    pub(crate) fn fetch<T>(
        &mut self,
        id: &Id,
        decode: impl FnOnce(&[u8], bool, i64) -> Result<T>,
    ) -> Result<T> {
        self.check(id)?;
        let fetches = self.session.uid_fetch(
            id.uid.to_string(),
            format!("(UID FLAGS RFC822.SIZE INTERNALDATE BODY.PEEK[]<0.{MAX_MESSAGE}>)"),
        )?;
        let mail = fetches
            .iter()
            .find(|m| m.uid == Some(id.uid) && m.body().is_some())
            .ok_or(Error::Changed)?;
        if mail.size.is_some_and(|size| size as usize > MAX_MESSAGE) {
            return Err(Error::TooLarge);
        }
        decode(
            mail.body().ok_or(Error::Message)?,
            !mail.flags().contains(&Flag::Seen),
            mail.internal_date().map_or(0, |d| d.timestamp()),
        )
    }

    pub(crate) fn change(&mut self, id: &Id, action: Change) -> Result<Option<Moved>> {
        self.check(id)?;
        let uid = id.uid.to_string();
        match action {
            Change::Read | Change::Answered => {
                let flags = if matches!(action, Change::Read) {
                    r"+FLAGS (\Seen)"
                } else {
                    r"+FLAGS (\Seen \Answered)"
                };
                let changed = self.session.uid_store(uid, flags)?;
                if !changed
                    .iter()
                    .any(|m| m.uid == Some(id.uid) && m.flags().contains(&Flag::Seen))
                {
                    return Err(Error::Changed);
                }
            }
            Change::Spam | Change::Trash => {
                return self.move_out(id, action).map(Some);
            }
        }
        Ok(None)
    }

    pub(crate) fn draft(&mut self, original: &Message) -> Result<Copy> {
        self.check(&original.header.id)?;
        let name = self.folders()?.drafts.clone().ok_or(Error::Rejected)?;
        self.selected = None;
        let drafts = self.session.select(name)?;
        let validity = drafts.uid_validity.ok_or(Error::Changed)?;
        // Gmail's search index can be behind a just-appended draft. Inspect
        // the (usually few) parent headers, newest batch first, instead.
        let mut last = drafts.exists;
        while last != 0 {
            let first = last.saturating_sub(BATCH) + 1;
            let headers = self.session.fetch(format!("{first}:{last}"), PARENTS)?;
            let candidate = headers
                .iter()
                .filter(|m| {
                    !m.flags().contains(&Flag::Deleted)
                        && m.header().is_some_and(|h| original.belongs(h))
                })
                .filter_map(|m| m.uid)
                .max();
            if let Some(uid) = candidate {
                let found = self.session.uid_fetch(
                    uid.to_string(),
                    format!("(UID RFC822.SIZE BODY.PEEK[]<0.{MAX_DRAFT}>)"),
                )?;
                let mail = found
                    .iter()
                    .find(|m| m.uid == Some(uid) && m.body().is_some())
                    .ok_or(Error::Conflict)?;
                if mail.size.is_some_and(|size| size as usize > MAX_DRAFT) {
                    return Err(Error::TooLarge);
                }
                let (text, recipients) =
                    original.draft_parts(mail.body().ok_or(Error::Message)?)?;
                return Ok(Copy {
                    text,
                    recipients: Some(recipients),
                    stamp: Some(Stamp { uid, validity }),
                });
            }
            last = first - 1;
        }
        Ok(Copy::default())
    }

    /// The caller has just checked the current draft, leaving Drafts
    /// selected. Append the replacement before retiring the old UID.
    pub(crate) fn append(&mut self, bytes: &[u8]) -> Result<Stamp> {
        let name = self.folders()?.drafts.clone().ok_or(Error::Rejected)?;
        let written = self
            .session
            .append(&name, bytes)
            .flags([Flag::Draft, Flag::Seen])
            .finish()?;
        let Some([UidSetMember::Uid(uid)]) = written.uids.as_deref() else {
            return Err(Error::Rejected);
        };
        Ok(Stamp {
            validity: written.uid_validity.ok_or(Error::Rejected)?,
            uid: *uid,
        })
    }

    pub(crate) fn remove_draft(&mut self, stamp: Stamp) -> Result<()> {
        self.selected = None;
        let name = self.folders()?.drafts.clone().ok_or(Error::Rejected)?;
        if self.session.select(name)?.uid_validity != Some(stamp.validity) || stamp.uid == 0 {
            return Err(Error::Changed);
        }
        let uid = stamp.uid.to_string();
        self.session.uid_store(&uid, r"+FLAGS.SILENT (\Deleted)")?;
        // Never EXPUNGE other drafts the user may still be editing.
        self.session.uid_expunge(uid)?;
        Ok(())
    }

    pub(crate) fn send(&self, reply: &lettre::Message) -> Result<()> {
        #[cfg(not(test))]
        let builder = SmtpTransport::relay("smtp.gmail.com").map_err(|_| Error::Secure)?;
        #[cfg(test)]
        let builder = SmtpTransport::builder_dangerous("127.0.0.1")
            .port(self.test_smtp.ok_or(Error::Refused)?);
        let method = if self.access.oauth {
            Mechanism::Xoauth2
        } else {
            Mechanism::Plain
        };
        let smtp = builder
            .credentials(Credentials::new(
                self.address.clone(),
                self.access.value.to_string(),
            ))
            .authentication(vec![method])
            .timeout(Some(WAIT))
            .build();
        smtp.send(reply).map_err(|e| {
            if e.is_tls() {
                Error::Secure
            } else if e.is_permanent() || e.is_transient() || e.is_client() {
                Error::Refused
            } else {
                // A broken connection can mean that Gmail accepted DATA
                // and we missed its acknowledgement. Never replay the send.
                Error::Unconfirmed
            }
        })?;
        Ok(())
    }
}
