//! A reader of the local index, independent of the Gmail command queue.
//! A new edit cancels a running search between batches. The ticket is checked
//! again at delivery, including when returning to the same account or query.

use super::{Letter, Msg};
use doma_mail_core::{Error, Id, Inbox, MailIndex, Result, SearchProgress};
use doma_toolkit::Sender;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering::Relaxed},
    mpsc,
};

pub struct Query {
    pub account: String,
    pub text: String,
    pub inbox_only: bool,
    pub limit: usize,
}

pub enum Work {
    Find(u64, Query),
    Read(u64, Id),
    Close,
}

#[derive(Default)]
pub struct Found {
    pub coverage: Option<SearchProgress>,
    pub rows: Inbox,
}

pub enum Answer {
    Found(u64, Result<Found>),
    Read(u64, Id, Result<Letter>),
}

#[derive(Default)]
struct Latest {
    query: AtomicU64,
    read: AtomicU64,
}

pub struct Reader {
    latest: Arc<Latest>,
    send: mpsc::Sender<Work>,
}

impl Reader {
    pub fn channel() -> (Self, mpsc::Receiver<Work>) {
        let (send, receive) = mpsc::channel();
        (
            Self {
                latest: Arc::default(),
                send,
            },
            receive,
        )
    }

    pub fn connect(tell: Sender<Msg>) -> Self {
        let (reader, receive) = Self::channel();
        let latest = reader.latest.clone();
        let _ = std::thread::Builder::new()
            .name("Mail search".into())
            .spawn(move || {
                let mut index: Option<(String, MailIndex)> = None;
                for work in receive {
                    let answer = match work {
                        Work::Close => {
                            index = None;
                            continue;
                        }
                        Work::Find(ticket, query) => {
                            let current = || latest.query.load(Relaxed) == ticket;
                            if !current() {
                                continue;
                            }
                            let found = find(&mut index, &query, current);
                            if !current() {
                                continue;
                            }
                            Answer::Found(ticket, found)
                        }
                        Work::Read(ticket, id) => {
                            if ticket != latest.read.load(Relaxed) {
                                continue;
                            }
                            let result = index
                                .as_ref()
                                .filter(|(account, _)| *account == id.account && id.all_mail)
                                .ok_or(Error::Changed)
                                .and_then(|(_, index)| index.read(&id))
                                .map(Letter::new);
                            if ticket != latest.read.load(Relaxed) {
                                continue;
                            }
                            Answer::Read(ticket, id, result)
                        }
                    };
                    tell.send(Msg::Local(answer));
                }
            });
        reader
    }

    pub fn cancel(&self, close: bool) {
        self.latest.query.store(0, Relaxed);
        self.latest.read.store(0, Relaxed);
        if close {
            let _ = self.send.send(Work::Close);
        }
    }

    pub fn find(&self, ticket: u64, query: Query) -> bool {
        self.latest.query.store(ticket, Relaxed);
        self.send.send(Work::Find(ticket, query)).is_ok()
    }

    pub fn read(&self, ticket: u64, id: Id) -> bool {
        self.latest.read.store(ticket, Relaxed);
        self.send.send(Work::Read(ticket, id)).is_ok()
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        self.cancel(false);
    }
}

fn find(
    index: &mut Option<(String, MailIndex)>,
    query: &Query,
    current: impl Fn() -> bool,
) -> Result<Found> {
    if let Some((account, reader)) = index
        && account == &query.account
    {
        if let Err(error) = reader.reload() {
            *index = None;
            return Err(error);
        }
    } else {
        *index = MailIndex::reader(&query.account)?.map(|reader| (query.account.clone(), reader));
    }
    let Some((_, reader)) = index else {
        return Ok(Found::default());
    };
    let mut found = Found {
        coverage: Some(reader.progress()),
        rows: Inbox::default(),
    };
    if !query.text.trim().is_empty() {
        let results =
            reader.search_while(&query.text, query.inbox_only, 0, query.limit, current)?;
        found.rows = Inbox {
            total: results.total,
            messages: results.hits.into_iter().map(|hit| hit.header).collect(),
        };
    }
    Ok(found)
}
