//! One worker owns the connections. The window sends at most one request at a time.
//! While waiting for Gmail it keeps only the latest preview and the latest edit.

pub mod search;
mod sync;

use crate::app::pictures::{Frame, Images, Update};
use doma_bus::{SessionProxy, handler};
use doma_mail_core::{
    Cancel, Draft, Error, Google, Id, Inbox, Mail, Message, Recipients, Result, Sent,
};
use doma_toolkit::{Prepared, Sender, Words};
use std::{
    collections::VecDeque,
    sync::{Arc, mpsc},
    time::Duration,
};
use zeroize::Zeroizing;

pub const PASSWORDS: &str = "https://myaccount.google.com/apppasswords";

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Read,
    Spam,
    Trash,
    Undo,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Write {
    /// Store each edit locally, without waiting for a connection.
    Here,
    /// Update Gmail after a pause, or before the window closes.
    Sync,
    Close,
    Send,
}

/// No Debug on the requests, replies or window state. Dialogs and error logs must
/// never include app passwords, sign-in URLs or the text of a reply by accident.
pub enum Request {
    Profile(Vec<String>),
    Add(String, Option<Zeroizing<String>>),
    PasswordPage,
    Remove(String),
    Inbox {
        address: String,
        ticket: u64,
        limit: usize,
        cached: bool,
    },
    Preview(Id),
    Attachment(Id, usize),
    Render(u64, Arc<str>, crate::render::Pane, Images),
    Change(Id, Action),
    Draft(Arc<Message>),
    Choose(Arc<Message>, bool),
    Write {
        revision: u64,
        letter: Arc<Message>,
        people: Recipients,
        text: Words,
        how: Write,
    },
}

pub struct Letter {
    pub message: Arc<Message>,
    pub body: Prepared,
    pub pictures: Images,
}

impl Letter {
    pub fn new(message: Message) -> Self {
        let body = Prepared::new(&message.body);
        Self {
            message: Arc::new(message),
            body,
            pictures: Images::new(),
        }
    }
}

pub struct Editing {
    pub draft: Draft,
    pub offline: bool,
}

pub enum Receipt {
    Here,
    Synced,
    /// The edit is safe here. A further save to Gmail failed.
    HereOnly(Error),
    Sent(Sent),
}

pub enum News {
    Open(Result<(Vec<String>, bool)>),
    Added(std::result::Result<String, String>),
    PasswordPage(bool),
    Removed(Result<()>),
    Inbox(u64, Result<Inbox>),
    Preview(Id, Result<Letter>),
    Attachment(Id, Result<doma_mail_core::Attachment>),
    Rendered(u64, Result<Frame>),
    Change(Id, Action, Result<()>),
    Draft(Result<Editing>),
    Written(u64, Write, Result<Receipt>),
}

pub enum Msg {
    Local(search::Answer),
    Logo(crate::logos::Notice),
    Reflow,
    Picture(Update),
    Done(News),
    Profile(String, doma_profile::MailSettings),
    ProfileUnavailable,
    Stored(bool),
    /// Progress, without completing the current request.
    Cached(u64, Inbox),
    /// Account, committed coverage or failure, and whether this pass ended.
    Indexed(String, Result<doma_mail_core::SearchProgress>, bool),
    Browser(Cancel),
    /// An IMAP IDLE notification from one account, independent of requests.
    Changed(String),
    Check,
    /// A one-shot alarm for saving the draft to Gmail.
    Pause(u64),
}

pub struct Outbox {
    send: mpsc::Sender<Request>,
    pending: VecDeque<Request>,
    busy: bool,
}

impl Outbox {
    pub fn new(send: mpsc::Sender<Request>) -> Self {
        Self {
            send,
            pending: VecDeque::new(),
            busy: false,
        }
    }

    pub fn post(&mut self, request: Request) -> bool {
        match &request {
            // An account change supersedes requests for the previous inbox.
            Request::Inbox { cached: true, .. } => self.pending.retain(|r| {
                !matches!(
                    r,
                    Request::Preview(_) | Request::Inbox { .. } | Request::Render(..)
                )
            }),
            Request::Preview(_) => self
                .pending
                .retain(|r| !matches!(r, Request::Preview(_) | Request::Render(..))),
            // Every write includes the full text. A newer edit subsumes both
            // the local write and any queued save after an earlier pause.
            Request::Write { .. } => self.pending.retain(|r| {
                !matches!(
                    r,
                    Request::Write {
                        how: Write::Here | Write::Sync,
                        ..
                    }
                )
            }),
            _ => {}
        }
        self.pending.push_back(request);
        self.advance()
    }

    pub fn done(&mut self) -> bool {
        self.busy = false;
        self.advance()
    }

    fn advance(&mut self) -> bool {
        if !self.busy
            && let Some(request) = self.pending.pop_front()
        {
            self.busy = self.send.send(request).is_ok();
            return self.busy;
        }
        true
    }
}

pub fn connect(tell: Sender<Msg>) -> mpsc::Sender<Request> {
    let (send, receive) = mpsc::channel();
    // If the thread couldn't start the first send tells the window about it.
    let _ = std::thread::Builder::new()
        .name("Gmail".into())
        .spawn(move || {
            let mut mail = None;
            let mut sync = sync::Sync::default();
            for request in receive {
                sync.before(&request);
                let news = if let Request::Profile(accounts) = request {
                    // Drop every connection to the previous profile before
                    // opening the new one. Its keyring and drafts stay intact.
                    mail = None;
                    News::Open(Mail::in_profile(accounts).map(|new| {
                        let accounts = new.accounts().to_vec();
                        mail = Some(new);
                        (accounts, Google::configured())
                    }))
                } else if let Some(mail) = mail.as_mut() {
                    answer(mail, &tell, request)
                } else {
                    News::Open(Err(Error::Storage))
                };
                sync.after(&tell, &news);
                tell.send(Msg::Done(news));
            }
        });
    send
}

fn answer(mail: &mut Mail, tell: &Sender<Msg>, request: Request) -> News {
    match request {
        Request::Profile(_) => unreachable!(),
        Request::PasswordPage => News::PasswordPage(browse(PASSWORDS)),
        Request::Add(address, Some(password)) => {
            News::Added(mail.add(&address, &password).map_err(|e| e.to_string()))
        }
        Request::Add(address, None) => News::Added(authorize(mail, tell, &address)),
        Request::Remove(address) => News::Removed(mail.remove(&address)),
        Request::Inbox {
            address,
            ticket,
            limit,
            cached,
        } => {
            let mut limit = limit;
            if cached {
                mail.stop_listening();
            }
            if cached
                && let Ok(inbox) = mail.cached_inbox(&address)
                && !inbox.messages.is_empty()
            {
                // Keep an older page that was loaded on the last visit.
                limit = limit.max(inbox.messages.len());
                tell.send(Msg::Cached(ticket, inbox));
            }
            let result = mail.inbox(&address, limit);
            if let Ok(inbox) = &result {
                let tell = tell.clone();
                let account = address.clone();
                mail.listen(&address, inbox.total, move || {
                    tell.send(Msg::Changed(account.clone()));
                });
            }
            News::Inbox(ticket, result)
        }
        Request::Preview(id) => {
            let result = mail.read(&id).map(|message| {
                let mut letter = Letter::new(message);
                if letter.message.html.is_some()
                    && let Some(cache) = doma_mail_core::PictureCache::open(&id)
                {
                    letter.pictures = crate::app::pictures::cached(&letter.message, &cache);
                }
                letter
            });
            News::Preview(id, result)
        }
        Request::Render(ticket, html, pane, images) => {
            let picture =
                crate::render::render(std::path::Path::new("/proc/self/exe"), &html, pane, &images)
                    .map_err(|_| Error::Render);
            News::Rendered(ticket, picture)
        }
        Request::Attachment(id, index) => {
            let result = mail.attachment(&id, index).and_then(|file| {
                let app = handler::find_for_file(file.kind).ok_or(Error::UnsupportedAttachment)?;
                let path = file.path().to_str().ok_or(Error::Storage)?;
                if open(&app, path) {
                    Ok(file)
                } else {
                    Err(Error::UnsupportedAttachment)
                }
            });
            News::Attachment(id, result)
        }
        Request::Change(id, action) => {
            let result = match action {
                Action::Read => mail.mark_read(&id),
                Action::Spam => mail.spam(&id),
                Action::Trash => mail.trash(&id),
                Action::Undo => mail.undo(&id),
            };
            News::Change(id, action, result)
        }
        Request::Draft(letter) => News::Draft(draft(mail, &letter)),
        Request::Choose(letter, google) => News::Draft(
            mail.choose_draft(&letter, google)
                .and_then(|()| local(mail, &letter, false)),
        ),
        Request::Write {
            revision,
            letter,
            people,
            text,
            how,
        } => News::Written(revision, how, write(mail, &letter, &text, &people, how)),
    }
}

fn authorize(
    mail: &mut Mail,
    tell: &Sender<Msg>,
    address: &str,
) -> std::result::Result<String, String> {
    let google = Google::start(address).map_err(|e| e.to_string())?;
    tell.send(Msg::Browser(google.cancel_handle()));
    if !browse(google.url()) {
        return Err("Mail couldn't open the browser. Try an app password instead.".into());
    }
    mail.authorize(google).map_err(|e| e.to_string())
}

/// Use the same chosen browser as Explorer. Only the two fixed Google sites
/// above are ever opened. A message can't make Mail contact a web server.
fn browse(url: &str) -> bool {
    let Some(browser) = handler::find(handler::WEB) else {
        return false;
    };
    open(&browser, url)
}

fn open(app: &str, target: &str) -> bool {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    runtime.block_on(async {
        let open = async {
            let bus = zbus::Connection::session().await?;
            SessionProxy::new(&bus)
                .await?
                .open(app, &[target], "")
                .await
        };
        matches!(
            tokio::time::timeout(Duration::from_secs(6), open).await,
            Ok(Ok(_))
        )
    })
}

fn local(mail: &Mail, letter: &Message, offline: bool) -> Result<Editing> {
    let draft = mail.local_reply(letter)?;
    Ok(Editing { draft, offline })
}

fn draft(mail: &mut Mail, letter: &Message) -> Result<Editing> {
    match mail.draft(letter) {
        Ok(draft) => Ok(Editing {
            draft,
            offline: false,
        }),
        Err(Error::Offline) => local(mail, letter, true),
        Err(e) => Err(e),
    }
}

fn write(
    mail: &mut Mail,
    letter: &Message,
    text: &str,
    people: &Recipients,
    how: Write,
) -> Result<Receipt> {
    if how == Write::Send {
        return mail.send_reply(letter, text, people).map(Receipt::Sent);
    }
    mail.remember_reply(letter, text, people)?;
    if how == Write::Here {
        return Ok(Receipt::Here);
    }
    match mail.sync_draft(letter) {
        Ok(()) => Ok(Receipt::Synced),
        Err(Error::Conflict) => Err(Error::Conflict),
        Err(e) => Ok(Receipt::HereOnly(e)),
    }
}
