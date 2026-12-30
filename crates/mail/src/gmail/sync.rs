//! A read-only connection to All Mail, independent of opening an inbox,
//! previewing a result or editing a draft. Only the message list and flags
//! are revisited on refresh. Committed text survives a lost connection.

mod parts;

use super::{Gmail, MAX_MESSAGE, Wire, connection};
use crate::{
    Error, Id, MailIndex, Result, SearchProgress, SearchRecord, SearchState, message,
    storage::Passwords,
};
use imap_proto::{AttributeValue, Response, SectionPath};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::{Shutdown, TcpStream},
    sync::Mutex,
};

const LIST: u32 = 4096;
const LETTERS: usize = 160;
const BODY_BYTES: usize = 4 * 1024 * 1024;
const HEAD: &str = "(UID INTERNALDATE BODYSTRUCTURE BODY.PEEK[HEADER.FIELDS (FROM SENDER TO CC BCC REPLY-TO RESENT-FROM RESENT-SENDER RESENT-TO RESENT-CC RESENT-BCC DELIVERED-TO LIST-ID DATE SUBJECT MESSAGE-ID REFERENCES)])";

#[derive(Default)]
struct Job {
    cancelled: bool,
    socket: Option<TcpStream>,
}

/// One per visit to an account. Cancellation interrupts a blocking IMAP
/// command and finishes any local write before the account can be erased.
#[derive(Default)]
pub struct MailSync {
    job: Mutex<Job>,
}

impl MailSync {
    pub fn cancel(&self) {
        if let Ok(mut job) = self.job.lock() {
            job.cancelled = true;
            if let Some(socket) = job.socket.take() {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
    }

    fn active<T>(&self, work: impl FnOnce(&mut Job) -> Result<T>) -> Result<T> {
        let mut job = self.job.lock().map_err(|_| Error::Cancelled)?;
        if job.cancelled {
            return Err(Error::Cancelled);
        }
        work(&mut job)
    }

    fn check(&self) -> Result<()> {
        self.active(|_| Ok(()))
    }

    /// Run on the account's background thread after an inbox update. No
    /// part of this API accepts a search expression or a selected message.
    pub fn update(
        &self,
        address: &str,
        progress: impl Fn(SearchProgress),
    ) -> Result<SearchProgress> {
        self.check()?;
        if message::account(address)? != address {
            return Err(Error::Address);
        }
        let access = Passwords::default().load(address)?.access()?;
        self.check()?;
        let wire = connection()?;
        self.attach(&wire)?;
        let result = (|| {
            let mut gmail = Gmail::login(address, access, wire)?;
            let mut index = self.active(|_| MailIndex::open(address))?;
            gmail.synchronize(&mut index, self, progress)
        })();
        self.active(|job| {
            job.socket = None;
            result
        })
    }

    fn attach(&self, wire: &Wire) -> Result<()> {
        self.active(|job| {
            job.socket = Some(
                wire.inner
                    .socket()
                    .try_clone()
                    .map_err(|_| Error::Offline)?,
            );
            Ok(())
        })
    }
}

impl Gmail {
    pub(crate) fn synchronize(
        &mut self,
        index: &mut MailIndex,
        job: &MailSync,
        progress: impl Fn(SearchProgress),
    ) -> Result<SearchProgress> {
        job.check()?;
        self.selected = None;
        let name = self.folders()?.all.clone().ok_or(Error::Rejected)?;
        let all = self.session.examine(name)?;
        let validity = all.uid_validity.filter(|v| *v > 0).ok_or(Error::Changed)?;
        let mut live = self.snapshot(all.exists, job)?;
        // Never remove cached letters on an incomplete scan. Retain one
        // occurrence of a Gmail number, even if several labels match it.
        live.reverse();
        let mut seen = HashSet::new();
        live.retain(|m| seen.insert(m.number));
        job.active(|_| index.reconcile(validity, &live))?;
        progress(index.progress());
        live.retain(|m| !index.contains(m));
        for missing in live.chunks(LETTERS) {
            job.check()?;
            self.letters(missing, validity, job, |records| {
                if !records.is_empty() {
                    job.active(|_| index.commit(&records))?;
                    progress(index.progress());
                }
                Ok(())
            })?;
        }
        Ok(index.progress())
    }

    fn snapshot(&mut self, total: u32, job: &MailSync) -> Result<Vec<SearchState>> {
        let mut live = Vec::new();
        let mut previous = 0;
        for first in (1..=total).step_by(LIST as usize) {
            job.check()?;
            let last = first.saturating_add(LIST - 1).min(total);
            let bytes = self.session.run_command_and_read_response(format!(
                "FETCH {first}:{last} (UID FLAGS X-GM-MSGID X-GM-LABELS)"
            ))?;
            let mut input = bytes.as_slice();
            let mut rows = BTreeMap::new();
            while !input.is_empty() {
                let (rest, response) = Response::from_bytes(input).map_err(|_| Error::Message)?;
                input = rest;
                match response {
                    Response::Fetch(sequence, attrs) => {
                        if let Some(row) = metadata(&attrs)
                            && (!(first..=last).contains(&sequence)
                                || rows.insert(sequence, row).is_some())
                        {
                            return Err(Error::Changed);
                        }
                    }
                    Response::Expunge(_) | Response::Vanished { .. } => return Err(Error::Changed),
                    _ => {}
                }
            }
            if rows.len() != (last - first + 1) as usize {
                return Err(Error::Changed);
            }
            for (state, eligible) in rows.into_values() {
                if state.uid <= previous || state.number == 0 {
                    return Err(Error::Changed);
                }
                previous = state.uid;
                if eligible {
                    live.push(state);
                }
            }
        }
        Ok(live)
    }

    fn letters(
        &mut self,
        missing: &[SearchState],
        validity: u32,
        job: &MailSync,
        mut commit: impl FnMut(Vec<SearchRecord>) -> Result<()>,
    ) -> Result<()> {
        let heads = self
            .session
            .uid_fetch(uids(missing.iter().map(|s| s.uid)), HEAD)?;
        let mut groups: BTreeMap<String, Vec<Letter>> = BTreeMap::new();
        let mut pending = 0;
        for state in missing {
            let Some(head) = heads
                .iter()
                .find(|m| m.uid == Some(state.uid) && m.bodystructure().is_some())
            else {
                // Expunged between EXAMINE and UID FETCH. Leave it pending
                // until the next complete snapshot accounts for the change.
                continue;
            };
            let parts = parts::sections(head.bodystructure().ok_or(Error::Message)?);
            let size: usize = parts.iter().map(|p| p.size).sum();
            if size > MAX_MESSAGE {
                continue;
            }
            let query = parts
                .iter()
                .map(|p| {
                    let path = p
                        .path
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(".");
                    format!(" BODY.PEEK[{path}]")
                })
                .collect::<String>();
            if query.len() > 16 * 1024 {
                continue;
            }
            let id = Id {
                account: self.address.clone(),
                all_mail: true,
                validity,
                uid: state.uid,
            };
            let Some(headers) = head.header() else {
                continue;
            };
            let date = head.internal_date().map_or(0, |d| d.timestamp());
            let record = parts::record(headers, id, *state, date);
            if size + pending > BODY_BYTES && !groups.is_empty() {
                commit(self.text(std::mem::take(&mut groups), job)?)?;
                pending = 0;
            }
            pending += size;
            groups
                .entry(query)
                .or_default()
                .push(Letter { record, parts });
        }
        commit(self.text(groups, job)?)
    }

    fn text(
        &mut self,
        groups: BTreeMap<String, Vec<Letter>>,
        job: &MailSync,
    ) -> Result<Vec<SearchRecord>> {
        let mut result = Vec::new();
        // Group by the exact section paths so a shared FETCH cannot
        // request a file from another message with a different structure.
        for (query, mut group) in groups {
            if !query.is_empty() {
                self.bodies(&query, &mut group, job)?;
            }
            result.extend(
                group
                    .into_iter()
                    .filter(|item| item.parts.is_empty())
                    .map(|item| item.record),
            );
        }
        result.sort_unstable_by_key(|r| std::cmp::Reverse(r.message.header.id.uid));
        Ok(result)
    }

    fn bodies(&mut self, query: &str, group: &mut [Letter], job: &MailSync) -> Result<()> {
        job.check()?;
        let ids = uids(group.iter().map(|item| item.record.message.header.id.uid));
        let fetches = self.session.uid_fetch(ids, format!("(UID{query})"))?;
        let mut by_uid: HashMap<_, _> = group
            .iter_mut()
            .map(|item| (item.record.message.header.id.uid, item))
            .collect();
        for fetch in fetches.iter() {
            let Some(item) = fetch.uid.and_then(|uid| by_uid.get_mut(&uid)) else {
                continue;
            };
            let mut body = String::new();
            let mut complete = true;
            for part in &item.parts {
                let Some(bytes) = fetch.section(&SectionPath::Part(part.path.clone(), None)) else {
                    complete = false;
                    break;
                };
                let text = part.text(bytes);
                let text = text.trim();
                if !text.is_empty() && !body.split_whitespace().eq(text.split_whitespace()) {
                    if !body.is_empty() {
                        body.push_str("\n\n");
                    }
                    body.push_str(text);
                }
            }
            if complete && !item.parts.is_empty() {
                item.record.message.body = body;
                item.parts.clear();
            }
        }
        Ok(())
    }
}

struct Letter {
    record: SearchRecord,
    parts: Vec<parts::Part>,
}

fn uids(values: impl Iterator<Item = u32>) -> String {
    values
        .map(|uid| uid.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

/// Flag-only unsolicited updates never count as a row in a snapshot.
fn metadata(attrs: &[AttributeValue<'_>]) -> Option<(SearchState, bool)> {
    let mut uid = None;
    let mut number = None;
    let mut flags = None;
    let mut labels = None;
    for attr in attrs {
        match attr {
            AttributeValue::Uid(n) => uid = Some(*n),
            AttributeValue::GmailMsgId(n) => number = Some(*n),
            AttributeValue::Flags(values) => flags = Some(values),
            AttributeValue::GmailLabels(values) => labels = Some(values),
            _ => {}
        }
    }
    let (flags, labels) = (flags?, labels?);
    let has = |name: &str| {
        flags
            .iter()
            .chain(labels)
            .any(|s| s.eq_ignore_ascii_case(name))
    };
    let state = SearchState {
        uid: uid?,
        number: number?,
        inbox: has(r"\Inbox"),
        unread: !has(r"\Seen"),
    };
    let excluded = [
        r"\Deleted",
        r"\Draft",
        r"\Drafts",
        r"\Spam",
        r"\Junk",
        r"\Trash",
    ];
    Some((state, !excluded.iter().any(|name| has(name))))
}
