//! An inbox belongs to one account. A new account never inherits the old
//! selection, a late answer, or even a momentary view of the old message.

use crate::{
    preferences::{self, Preferences},
    reply::Reply,
    view,
    worker::{self, Action, Msg, News, Outbox, Request},
};
use doma_mail_core::{Cancel, Error, Header, Id, Inbox, Message};
use doma_toolkit::*;
use std::{
    rc::Rc,
    sync::{Arc, mpsc},
};
use zeroize::Zeroizing;
pub(crate) mod pictures;
mod search;

const PAGE: usize = 50;
const CHECK: std::time::Duration = std::time::Duration::from_secs(5 * 60);

#[derive(Default)]
pub struct Login {
    pub address: String,
    pub password: Zeroizing<String>,
    pub replacing: bool,
    pub google: bool,
    pub busy: bool,
    pub cancel: Option<Cancel>,
    cancelling: bool,
    pub error: Option<String>,
}

impl Drop for Login {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
    }
}

pub enum Dialog {
    Logos(bool),
    Pictures { remember: bool },
    Login(Login),
    Remove { busy: bool, error: Option<String> },
    Reply(Reply),
}

pub struct Preview {
    pub message: Arc<Message>,
    pub body: Rc<Paper>,
    pub attachment: usize,
    pub opening: bool,
    pub pictures: pictures::Pictures,
    pub rendered: Option<Arc<Picture>>,
}

impl Preview {
    fn new(letter: worker::Letter) -> Self {
        let body = Rc::new(Paper::of(letter.body));
        body.fix(true);
        body.go_to_line(0);
        Self {
            message: letter.message,
            body,
            attachment: 0,
            opening: false,
            pictures: Default::default(),
            rendered: None,
        }
    }
}

pub struct Window {
    pub search: search::Search,
    pub logos: crate::logos::Logos,
    pub downloads: Option<mpsc::Sender<pictures::Download>>,
    pub prefs: Preferences,
    pub outbox: Outbox,
    pub ready: bool,
    pub accounts: Vec<String>,
    pub account: usize,
    pub google: bool,
    pub inbox: Inbox,
    pub indexed: Option<(doma_mail_core::Result<doma_mail_core::SearchProgress>, bool)>,
    pub selected: Option<usize>,
    pub preview: Option<Preview>,
    // Let a viewer finish opening the temporary file after D-Bus replies.
    opened: std::collections::VecDeque<doma_mail_core::Attachment>,
    pub preview_error: Option<Error>,
    pub fetching: bool,
    pub fetch_error: Option<Error>,
    pub changing: Option<Action>,
    pub moved: Option<(Id, Action)>,
    pub note: Option<String>,
    pub warning: Option<String>,
    pub dialog: Option<Dialog>,
    pub width: f32,
    /// Distinguish repeated requests for the same account or draft.
    pub serial: u64,
    ticket: u64,
    limit: usize,
    /// A refreshed copy of a cached list opens the newest message unless
    /// somebody has already picked another one.
    picked: bool,
    check_scheduled: bool,
    check_pending: bool,
}

impl Window {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Self {
        let mut window = Self::start(start, worker::connect(cx.sender()));
        window.search.reader = Some(worker::search::Reader::connect(cx.sender()));
        window.downloads = Some(pictures::connect(cx.sender()));
        window.logos = crate::logos::Logos::connect(cx.sender());
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
            window.prefs.following = true;
            preferences::follow(cx);
        } else {
            window.open();
        }
        window
    }

    #[cfg(test)]
    pub fn with(start: Start, send: mpsc::Sender<Request>) -> Self {
        let mut window = Self::start(start, send);
        window.open();
        window
    }

    pub fn start(start: Start, send: mpsc::Sender<Request>) -> Self {
        let saved = start.saved.unwrap_or_default();
        Self {
            search: Default::default(),
            downloads: None,
            logos: Default::default(),
            prefs: Preferences::default(),
            outbox: Outbox::new(send),
            ready: false,
            accounts: Vec::new(),
            account: saved["account"].as_u64().unwrap_or_default() as usize,
            google: false,
            inbox: Inbox::default(),
            indexed: None,
            selected: None,
            preview: None,
            opened: Default::default(),
            preview_error: None,
            fetching: false,
            fetch_error: None,
            changing: None,
            moved: None,
            note: None,
            warning: None,
            dialog: None,
            width: saved["width"]
                .as_f64()
                .map(|n| n as f32)
                .unwrap_or(Look::built_in().size.mail.inbox),
            serial: 0,
            ticket: 0,
            limit: PAGE,
            picked: false,
            check_scheduled: false,
            check_pending: false,
        }
    }

    pub fn open(&mut self) {
        self.prefs.opening = true;
        self.ask(match &self.prefs.current {
            Some(settings) => Request::Profile(settings.accounts.clone()),
            None => Request::Open,
        });
    }

    pub fn ask(&mut self, request: Request) {
        if !self.outbox.post(request) {
            self.unavailable();
        }
    }

    fn unavailable(&mut self) {
        self.warning = Some("Mail stopped responding. Close it and open it again.".into());
        self.fetching = false;
        self.changing = None;
    }

    pub fn address(&self) -> Option<&str> {
        self.accounts.get(self.account).map(String::as_str)
    }

    pub fn header(&self) -> Option<&Header> {
        if self.search.active() {
            self.search.rows.messages.get(self.search.selected?)
        } else {
            self.inbox.messages.get(self.selected?)
        }
    }

    pub fn can_reply(&self) -> bool {
        self.changing.is_none()
            && self
                .preview
                .as_ref()
                .is_some_and(|p| !p.message.reply_to.is_empty())
    }

    pub fn can_change(&self, action: Action) -> bool {
        self.changing.is_none()
            && self
                .header()
                .is_some_and(|h| action != Action::Read || h.unread)
    }

    pub fn switch(&mut self, index: usize, cx: &mut Cx<Msg>) {
        self.logos.reset();
        self.moved = None;
        self.account = if index < self.accounts.len() {
            index
        } else {
            0
        };
        self.inbox = Inbox::default();
        self.search.reset();
        self.indexed = None;
        self.selected = None;
        self.picked = false;
        self.check_pending = false;
        self.preview = None;
        self.preview_error = None;
        self.note = None;
        self.warning = None;
        self.limit = PAGE;
        self.fetching = false;
        self.fetch_error = None;
        self.serial += 1;
        self.ticket = self.serial;
        if self.address().is_some() {
            if !self.check_scheduled {
                self.check_scheduled = true;
                cx.after(CHECK, Msg::Check);
            }
            self.refresh(true);
            self.find();
            cx.focus(view::MAIN, view::LIST);
        }
    }

    fn refresh(&mut self, cached: bool) {
        if self.fetching || self.changing.is_some() {
            return;
        }
        let Some(address) = self.address().map(str::to_string) else {
            return;
        };
        if !self.check_pending || self.fetch_error.is_some() {
            self.warning = None;
            self.note = None;
        }
        self.check_pending = false;
        self.fetching = true;
        self.fetch_error = None;
        self.serial += 1;
        self.ticket = self.serial;
        self.ask(Request::Inbox {
            address,
            ticket: self.ticket,
            limit: self.limit,
            cached,
        });
    }

    fn show(&mut self, inbox: Inbox, cx: &mut Cx<Msg>) {
        let previous = self
            .selected
            .and_then(|at| self.inbox.messages.get(at))
            .map(|h| h.id.clone());
        let old_index = self.selected;
        let keep = previous
            .as_ref()
            .filter(|_| self.picked)
            .and_then(|id| inbox.messages.iter().position(|h| h.id == *id));
        let index = keep.or_else(|| (!inbox.messages.is_empty()).then_some(0));
        self.inbox = inbox;
        let changed = index
            .and_then(|at| self.inbox.messages.get(at))
            .map(|h| &h.id)
            != previous.as_ref();
        if self.search.active() {
            self.selected = index;
            if changed {
                self.search.saved = None;
                self.search.error = None;
                self.search.needs_preview = self.selected.is_some();
            }
            return;
        }
        if changed || self.preview_error.is_some() {
            self.select(index);
        } else {
            self.selected = index;
        }
        if let Some(at) = index {
            if changed || old_index != index {
                cx.reveal(view::MAIN, view::LIST, at);
            }
            if changed && self.dialog.is_none() {
                cx.focus(view::MAIN, view::LIST);
            }
        }
    }

    fn select(&mut self, at: Option<usize>) {
        if matches!(self.dialog, Some(Dialog::Pictures { .. })) {
            self.dialog = None;
        }
        self.selected = at.filter(|i| *i < self.inbox.messages.len());
        if self.search.active() {
            self.search.saved = None;
            self.search.error = None;
            self.search.needs_preview = self.selected.is_some();
            return;
        }
        self.preview = None;
        self.preview_error = None;
        if let Some(header) = self.header().filter(|h| !h.id.all_mail) {
            self.ask(Request::Preview(header.id.clone()));
        }
    }

    fn change(&mut self, action: Action) {
        if self.can_change(action)
            && let Some(h) = self.header()
        {
            let id = h.id.clone();
            self.note = None;
            self.warning = None;
            self.changing = Some(action);
            self.ask(Request::Change(id, action));
        }
    }

    pub fn changed(&mut self, id: &Id, action: Action, cx: &mut Cx<Msg>) {
        if action == Action::Undo {
            self.moved = None;
            self.note = Some("Moved back to Inbox".into());
            self.check_pending = true;
            return;
        }
        if matches!(action, Action::Spam | Action::Trash) {
            self.moved = Some((id.clone(), action));
        }
        if id.all_mail {
            return self.change_result(id, action, cx);
        }
        let Some(index) = self.inbox.messages.iter().position(|h| &h.id == id) else {
            return;
        };
        if action == Action::Read {
            self.inbox.messages[index].unread = false;
            self.note = Some("Marked as read".into());
            return;
        }
        self.inbox.messages.remove(index);
        self.inbox.total = self.inbox.total.saturating_sub(1);
        self.note = Some(
            if action == Action::Spam {
                "Moved to Spam"
            } else {
                "Moved to Trash"
            }
            .into(),
        );
        match self.selected {
            Some(at) if at == index => {
                let next = self
                    .inbox
                    .messages
                    .len()
                    .checked_sub(1)
                    .map(|end| at.min(end));
                self.select(next);
                if let Some(at) = next {
                    cx.reveal(view::MAIN, view::LIST, at);
                } else if self.inbox.total > 0 {
                    self.refresh(false);
                }
            }
            Some(at) if at > index => self.selected = Some(at - 1),
            _ => {}
        }
    }

    fn login(&mut self, replacing: bool) {
        if self.ready && self.changing.is_none() {
            let mut login = Login::default();
            login.replacing = replacing;
            if replacing {
                login.address = self.address().unwrap_or_default().to_string();
            }
            self.dialog = Some(Dialog::Login(login));
        }
    }

    fn sign_in(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let Some(Dialog::Login(login)) = self.dialog.as_mut() else {
            return;
        };
        let id = event.id.as_str();
        match event.what {
            What::Close | What::Cancel | What::Activate if id == "mail.cancel" || id.is_empty() => {
                if let Some(cancel) = &login.cancel {
                    login.cancelling = true;
                    cancel.cancel();
                } else if !login.busy {
                    self.dialog = None;
                }
            }
            _ if login.busy => {}
            What::Change(Value::Text(value)) => {
                login.error = None;
                match id {
                    "mail.address" if !login.replacing => login.address = value,
                    "mail.password" => login.password = Zeroizing::new(value),
                    _ => {}
                }
            }
            What::Activate if id == "mail.use-other" => {
                login.password = Zeroizing::default();
                login.google = !login.google;
                login.error = None;
                cx.focus(
                    view::LOGIN,
                    if login.google {
                        "mail.sign-in"
                    } else {
                        "mail.password"
                    },
                );
            }
            What::Activate if id == "mail.passwords" => self.ask(Request::PasswordPage),
            What::Activate if id == "mail.sign-in" => {
                login.error = None;
                login.busy = true;
                let address = login.address.trim().to_string();
                let password = (!login.google).then(|| std::mem::take(&mut login.password));
                self.ask(Request::Add(address, password));
            }
            _ => {}
        }
    }

    fn remove(&mut self, event: Event) {
        let Some(Dialog::Remove { busy: false, .. }) = self.dialog else {
            return;
        };
        match (event.id.as_str(), event.what) {
            ("mail.confirm-remove", What::Activate) => {
                let Some(address) = self.address().map(str::to_string) else {
                    return;
                };
                self.dialog = Some(Dialog::Remove {
                    busy: true,
                    error: None,
                });
                self.search.cancel(true);
                self.logos.reset();
                self.ask(Request::Remove(address));
            }
            ("mail.cancel", What::Activate) | (_, What::Close | What::Cancel) => self.dialog = None,
            _ => {}
        }
    }

    fn command(&mut self, id: &str, cx: &mut Cx<Msg>) {
        match id {
            "mail.close" => self.quit(cx),
            "mail.add" | "mail.start" => self.login(false),
            "mail.again" | "mail.sign-in-again" | "mail.reconnect" if self.address().is_some() => {
                self.login(true)
            }
            "mail.remove" if self.address().is_some() && self.changing.is_none() => {
                self.dialog = Some(Dialog::Remove {
                    busy: false,
                    error: None,
                });
            }
            "mail.refresh" | "mail.refresh-inbox" => self.refresh(false),
            "mail.search" if self.address().is_some() => cx.focus(view::MAIN, view::FIND),
            "mail.clear" => self.clear_search(cx),
            "mail.more" if self.search.active() => self.search_more(),
            "mail.retry-search" => self.find(),
            "mail.retry-open" => {
                self.warning = None;
                if self.prefs.following && self.prefs.current.is_none() {
                    preferences::follow(cx);
                } else {
                    self.open();
                }
            }
            "mail.retry-read" if self.search.active() => self.select_result(self.search.selected),
            "mail.retry-read" => self.select(self.selected),
            "mail.once" => self.show_formatting(cx),
            "mail.logos" if self.address().is_some() && self.prefs.current.is_some() => {
                self.dialog = Some(Dialog::Logos(self.logos_enabled()));
            }
            "pictures.get" => self.request_pictures(),
            "pictures.retry" => self.retry_pictures(),
            "pictures.cancel" => self.cancel_pictures(),
            "pictures.always" if self.always() => self.remember_pictures(false, cx),
            "pictures.always" => self.request_pictures(),
            "mail.open-attachment" => {
                if let Some(preview) = self.preview.as_mut()
                    && !preview.opening
                    && preview.attachment < preview.message.attachments.len()
                {
                    preview.opening = true;
                    self.warning = None;
                    let request =
                        Request::Attachment(preview.message.header.id.clone(), preview.attachment);
                    self.ask(request);
                }
            }
            "mail.older" if !self.search.active() && !self.fetching && self.changing.is_none() => {
                self.limit = self
                    .limit
                    .max(self.inbox.messages.len())
                    .saturating_add(PAGE);
                self.refresh(false);
            }
            "mail.dismiss" => self.warning = None,
            "mail.mark" => self.change(Action::Read),
            "mail.spam" => self.change(Action::Spam),
            "mail.trash" => self.change(Action::Trash),
            "mail.undo" if self.changing.is_none() => {
                if let Some((id, _)) = self.moved.clone() {
                    self.changing = Some(Action::Undo);
                    self.warning = None;
                    self.ask(Request::Change(id, Action::Undo));
                }
            }
            "mail.reply" | "mail.reply-all" if self.can_reply() => {
                self.begin_reply(id == "mail.reply-all")
            }
            _ => {}
        }
    }

    fn received(&mut self, news: News, cx: &mut Cx<Msg>) {
        if matches!(news, News::Open(_)) {
            self.prefs.opening = false;
        }
        match news {
            News::Open(Ok((accounts, google))) => {
                self.ready = true;
                self.google = google;
                self.accounts = accounts;
                self.switch(self.account, cx);
                if self.accounts.is_empty() {
                    self.login(false);
                }
            }
            News::Open(Err(e)) => self.warning = Some(e.to_string()),
            News::Added(result) => match result {
                Ok(address) => {
                    self.dialog = None;
                    let at = self
                        .accounts
                        .iter()
                        .position(|a| *a == address)
                        .unwrap_or_else(|| {
                            self.accounts.push(address);
                            self.accounts.len() - 1
                        });
                    self.switch(at, cx);
                    self.save_choices(cx);
                }
                Err(_) if matches!(&self.dialog, Some(Dialog::Login(login)) if login.cancelling) => {
                    self.dialog = None;
                }
                Err(error) => {
                    if let Some(Dialog::Login(login)) = self.dialog.as_mut() {
                        login.busy = false;
                        login.cancel = None;
                        login.error = Some(error);
                        cx.focus(
                            view::LOGIN,
                            if login.google {
                                "mail.address"
                            } else {
                                "mail.password"
                            },
                        );
                    }
                }
            },
            News::PasswordPage(false) => {
                if let Some(Dialog::Login(login)) = self.dialog.as_mut() {
                    login.error = Some(format!(
                        "Mail couldn't open the browser. Go to {}.",
                        worker::PASSWORDS
                    ));
                }
            }
            News::Removed(result) => match result {
                Ok(()) => {
                    self.accounts.remove(self.account);
                    self.dialog = None;
                    self.switch(self.account, cx);
                    self.save_choices(cx);
                }
                Err(e) => {
                    self.find();
                    self.dialog = Some(Dialog::Remove {
                        busy: false,
                        error: Some(e.to_string()),
                    })
                }
            },
            News::Inbox(ticket, result) if ticket == self.ticket => {
                self.fetching = false;
                match result {
                    Ok(inbox) => {
                        self.show(inbox, cx);
                        // An incoming message must not replace the one open
                        // in the reading pane, even on the first row.
                        self.picked = true;
                    }
                    Err(e) => {
                        self.warning = Some(e.to_string());
                        self.fetch_error = Some(e);
                    }
                }
            }
            News::Preview(id, result)
                if !id.all_mail
                    && self
                        .selected
                        .and_then(|at| self.inbox.messages.get(at))
                        .is_some_and(|h| h.id == id) =>
            {
                if self.search.active() {
                    self.search.needs_preview = false;
                    match result {
                        Ok(letter) => self.search.saved = Some(Preview::new(letter)),
                        Err(error) => self.search.error = Some(error),
                    }
                    return;
                }
                match result {
                    Ok(letter) => {
                        self.preview_error = None;
                        self.preview = Some(Preview::new(letter));
                        self.show_formatting(cx);
                    }
                    Err(e) => self.preview_error = Some(e),
                }
            }
            News::Rendered(ticket, result) => self.formatted(ticket, result),
            News::Attachment(id, result) => {
                let current = self.preview.as_mut().filter(|p| p.message.header.id == id);
                if let Some(preview) = current {
                    preview.opening = false;
                    if let Err(error) = &result {
                        self.warning = Some(error.to_string());
                    }
                }
                if let Ok(file) = result {
                    if self.opened.len() == 4 {
                        self.opened.pop_front();
                    }
                    self.opened.push_back(file);
                }
            }
            News::Change(id, action, result) => {
                self.changing = None;
                match result {
                    Ok(()) => self.changed(&id, action, cx),
                    Err(Error::Changed) if action == Action::Undo => {
                        self.moved = None;
                        self.warning = Some("The message is no longer there. Check Gmail.".into());
                    }
                    Err(e) => self.warning = Some(e.to_string()),
                }
            }
            News::Draft(result) => self.draft_ready(result, cx),
            News::Written(revision, how, result) => self.written(revision, how, result, cx),
            _ => {}
        }
    }
}

impl Window {
    fn handle_event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match event.window.as_str() {
            crate::logos::DIALOG => return self.logo_dialog(event, cx),
            view::PICTURES => return self.picture_dialog(event, cx),
            view::LOGIN => return self.sign_in(event, cx),
            view::REMOVE => return self.remove(event),
            view::REPLY => return self.reply_event(event, cx),
            view::MAIN
                if matches!(event.what, What::Close)
                    && matches!(self.dialog, Some(Dialog::Reply(_))) =>
            {
                return self.close_reply(true, cx);
            }
            _ if self.dialog.is_some() => return,
            _ => {}
        }
        match (event.id.as_str(), event.what) {
            (_, What::Close) => self.quit(cx),
            (view::FIND, What::Change(Value::Text(text))) => self.edit_search(text),
            ("mail.scope", What::Change(Value::Choice(at))) => {
                self.search.inbox_only = at == 1;
                if self.search.active() {
                    self.edit_search(self.search.text.clone());
                }
                cx.focus(view::MAIN, view::FIND);
            }
            (_, What::Cancel) if !self.search.text.is_empty() => self.clear_search(cx),
            (_, What::Key(press)) if self.search.active() && press.mods.is_none() => {
                self.search_key(press.key, cx);
            }
            (view::FIND, What::Submit) if self.search.active() => {
                cx.focus(view::MAIN, view::RESULTS)
            }
            (view::RESULTS, What::Select(rows)) if self.search.active() => {
                if self.search.selected != rows.single() {
                    self.select_result(rows.single());
                }
            }
            (view::RESULTS, What::Open(_)) if self.preview.is_some() => {
                cx.focus(view::MAIN, "mail.body")
            }
            (view::LIST, What::Select(rows)) => {
                let at = rows.single();
                if at != self.selected {
                    self.picked = true;
                    self.note = None;
                    self.select(at);
                }
            }
            (view::LIST, What::Open(_)) if self.preview.is_some() => {
                cx.focus(view::MAIN, "mail.body")
            }
            ("mail.account", What::Change(Value::Choice(at))) if self.changing.is_none() => {
                if at != self.account {
                    self.switch(at, cx);
                    self.save_choices(cx);
                }
            }
            ("mail.split", What::Change(Value::Number(n))) => {
                self.width = n as f32;
                self.save_choices(cx);
            }
            ("mail.attachments", What::Change(Value::Choice(at))) => {
                if let Some(preview) = self.preview.as_mut()
                    && at < preview.message.attachments.len()
                {
                    preview.attachment = at;
                }
            }
            (id, What::Activate) => self.command(id, cx),
            _ => {}
        }
    }
}

impl App for Window {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        view::windows(self)
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        view::show(self, window, cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        self.handle_event(event, cx);
        self.apply_profile(cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Local(answer) => self.local(answer, cx),
            Msg::Picture(update) => self.downloaded(update),
            Msg::Logo(event) => self.logos.received(event),
            Msg::Reflow => self.draw_message(),
            Msg::Profile(settings) => {
                self.prefs.receive(settings);
                if self.prefs.changing() {
                    self.logos.reset();
                    self.cancel_pictures();
                    if matches!(
                        self.dialog,
                        Some(Dialog::Pictures { .. } | Dialog::Logos(_))
                    ) {
                        self.dialog = None;
                    }
                }
            }
            Msg::ProfileUnavailable => {
                // A temporary failure is never a reason to display accounts
                // from an earlier profile on this computer.
                self.warning = Some("Mail couldn't read your profile.".into());
            }
            Msg::Stored(ok) => self.stored(ok, cx),
            Msg::Done(news) => {
                self.received(news, cx);
                if !self.outbox.done() {
                    self.unavailable();
                }
            }
            Msg::Cached(ticket, inbox) if ticket == self.ticket => {
                self.limit = self.limit.max(inbox.messages.len());
                self.show(inbox, cx);
            }
            Msg::Cached(..) => {}
            Msg::Indexed(account, result, done) => {
                if self.address() == Some(&account) {
                    self.updated_index(result, done);
                }
            }
            Msg::Check => {
                self.check_scheduled = self.address().is_some();
                if self.check_scheduled {
                    cx.after(CHECK, Msg::Check);
                    self.check_pending = true;
                }
            }
            Msg::Changed(account) => {
                self.check_pending |= self.address() == Some(&account);
            }
            Msg::Browser(cancel) => {
                if let Some(Dialog::Login(login)) = self.dialog.as_mut() {
                    login.cancel = Some(cancel);
                } else {
                    cancel.cancel();
                }
            }
            Msg::Pause(revision) => self.pause(revision, cx),
        }
        self.apply_profile(cx);
        if self.check_pending {
            self.refresh(false);
        }
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        let rows = match list {
            view::LIST => &self.inbox,
            view::RESULTS => &self.search.rows,
            _ => return None,
        };
        rows.messages.iter().position(|h| h.subject == name)
    }

    fn menu(&self, _: &str, id: &str) -> Vec<MenuItem> {
        if id == "mail.reply" {
            view::replies(self).into()
        } else {
            view::actions(self)
        }
    }

    fn save(&self) -> serde_json::Value {
        // Never save passwords, the reply or even message subjects in session state.
        if self.prefs.following || self.prefs.current.is_some() {
            serde_json::Value::Null
        } else {
            serde_json::json!({ "account": self.account, "width": self.width })
        }
    }
}
