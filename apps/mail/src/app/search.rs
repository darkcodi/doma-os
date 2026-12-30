//! A search has its own list and selection. Gmail still delivers new Inbox
//! headers, but only the private reader may supply a result or its text.
use super::{Action, Msg, PAGE, Preview, Window};
use crate::{
    view::{self, MAIN, RESULTS},
    worker::search::{Answer, Found, Query, Reader},
};
use doma_mail_core::{Error, Id, Inbox, Result, SearchProgress};
use doma_toolkit::{Cx, Key};
use std::cell::Cell;

#[derive(Default)]
pub struct Search {
    pub reader: Option<Reader>,
    pub text: String,
    pub inbox_only: bool,
    pub rows: Inbox,
    pub selected: Option<usize>,
    pub coverage: Option<SearchProgress>,
    pub failed: bool,
    pub pending: bool,
    pub scroll: Cell<Option<f32>>,
    query: u64,
    read: u64,
    limit: usize,
    refresh: bool,
    // Leave the Inbox preview in memory while viewing local results.
    pub saved: Option<Preview>,
    pub error: Option<Error>,
    pub needs_preview: bool,
}

impl Search {
    pub fn active(&self) -> bool {
        !self.text.trim().is_empty()
    }

    pub fn reset(&mut self) {
        self.cancel(true);
        *self = Self {
            reader: self.reader.take(),
            ..Self::default()
        };
    }

    pub fn cancel(&mut self, close: bool) {
        if let Some(reader) = &self.reader {
            reader.cancel(close);
        }
        self.query = 0;
        self.read = 0;
        self.pending = false;
        self.refresh = false;
    }
}

impl Window {
    /// An empty request on account switch gets cached progress even if the
    /// first connection to Gmail fails or is still opening.
    pub fn find(&mut self) {
        let Some(account) = self.address().map(str::to_owned) else {
            return;
        };
        let s = &mut self.search;
        self.serial += 1;
        s.query = self.serial;
        let query = Query {
            account,
            text: s.text.clone(),
            inbox_only: s.inbox_only,
            limit: s.limit,
        };
        s.pending = s.reader.as_ref().is_some_and(|r| r.find(s.query, query));
        s.failed = !s.pending && s.active();
    }

    pub fn edit_search(&mut self, text: String) {
        let active = self.search.active();
        self.search.text = text;
        self.search.cancel(false);
        self.search.rows = Inbox::default();
        self.search.selected = None;
        self.search.failed = false;
        self.search.limit = PAGE;
        self.note = None;
        if self.search.active() {
            if !active {
                self.logos.reset();
                self.cancel_pictures();
                self.search.saved = self.preview.take();
                self.search.error = self.preview_error.take();
            }
            self.preview = None;
            self.preview_error = None;
            self.find();
        } else if active {
            self.preview = self.search.saved.take();
            self.preview_error = self.search.error.take();
            // The Inbox may have changed while it was hidden.
            if std::mem::take(&mut self.search.needs_preview) {
                self.select(self.selected);
            } else if let Some(preview) = &mut self.preview
                && preview.pictures.rendering.take().is_some()
            {
                self.draw_message();
            }
        }
    }

    pub fn clear_search(&mut self, cx: &mut Cx<Msg>) {
        self.edit_search(String::new());
        cx.focus(MAIN, view::LIST);
    }

    pub fn search_more(&mut self) {
        if !self.search.pending && self.search.rows.messages.len() < self.search.rows.total {
            self.search.limit = self.search.limit.saturating_add(PAGE);
            self.find();
        }
    }

    pub fn updated_index(&mut self, result: Result<SearchProgress>, done: bool) {
        let committed = result.is_ok();
        if let Ok(progress) = result {
            self.search.coverage = Some(progress);
        }
        self.indexed = Some((result, done));
        if committed && self.search.active() {
            // Keep an already running search useful during the first download.
            // Multiple committed batches ask for at most one extra query.
            if self.search.pending {
                self.search.refresh = true;
            } else {
                self.find();
            }
        }
    }

    pub fn local(&mut self, answer: Answer, cx: &mut Cx<Msg>) {
        match answer {
            Answer::Found(ticket, found) if ticket == self.search.query => {
                self.search.pending = false;
                match found {
                    Ok(Found { coverage, rows }) => {
                        if self.indexed.as_ref().is_none_or(|(r, _)| r.is_err()) {
                            self.search.coverage = coverage;
                        }
                        if self.search.active() {
                            self.search.failed = false;
                            self.show_results(rows, cx);
                        }
                    }
                    Err(_) => {
                        self.search.failed = true;
                        if self.search.active() {
                            self.show_results(Inbox::default(), cx);
                        }
                    }
                }
                if std::mem::take(&mut self.search.refresh) {
                    self.find();
                }
            }
            Answer::Read(ticket, id, result)
                if self.search.active()
                    && ticket == self.search.read
                    && self.header().is_some_and(|h| h.id == id) =>
            {
                match result {
                    Ok(letter) if letter.message.header.id == id => {
                        self.preview = Some(Preview::new(letter));
                        self.preview_error = None;
                    }
                    Err(error) => self.preview_error = Some(error),
                    _ => self.preview_error = Some(Error::Changed),
                }
            }
            _ => {}
        }
    }

    fn show_results(&mut self, mut rows: Inbox, cx: &mut Cx<Msg>) {
        let previous = self.header().map(|h| h.id.clone());
        let old = self.search.selected;
        rows.messages
            .retain(|h| h.id.all_mail && Some(h.id.account.as_str()) == self.address());
        let keep = previous
            .as_ref()
            .and_then(|id| rows.messages.iter().position(|h| h.id == *id));
        let at = keep.or_else(|| (!rows.messages.is_empty()).then_some(0));
        self.search.rows = rows;
        self.search.selected = at;
        if keep.is_none() || self.preview_error.is_some() {
            self.select_result(at);
        }
        if let Some(at) = at
            && (keep.is_none() || old != Some(at))
        {
            cx.reveal(MAIN, RESULTS, at);
        }
    }

    pub fn select_result(&mut self, at: Option<usize>) {
        self.preview = None;
        self.preview_error = None;
        self.search.selected = at.filter(|&i| i < self.search.rows.messages.len());
        let Some(id) = self.header().map(|h| h.id.clone()) else {
            return;
        };
        self.serial += 1;
        self.search.read = self.serial;
        if !self
            .search
            .reader
            .as_ref()
            .is_some_and(|r| r.read(self.serial, id))
        {
            self.preview_error = Some(Error::Storage);
        }
    }

    pub fn search_key(&mut self, key: Key, cx: &mut Cx<Msg>) {
        let Some(last) = self.search.rows.messages.len().checked_sub(1) else {
            return;
        };
        let old = self.search.selected.unwrap_or(0);
        let at = match key {
            Key::Down => (old + 1).min(last),
            Key::Up => old.saturating_sub(1),
            _ => return,
        };
        if Some(at) != self.search.selected {
            self.select_result(Some(at));
            cx.reveal(MAIN, RESULTS, at);
        }
    }

    pub fn change_result(&mut self, id: &Id, action: Action, cx: &mut Cx<Msg>) {
        // The same message can have a different UID in Inbox. Ask for new
        // Inbox headers instead of guessing which one to update.
        self.check_pending = true;
        let Some(index) = self.search.rows.messages.iter().position(|h| h.id == *id) else {
            // A different query may still be reading the pre-command snapshot.
            if self.search.active() && self.search.pending {
                self.find();
            }
            return;
        };
        // A query against the snapshot before this action must not put a
        // moved message back on screen. A committed update will run it again.
        self.search.query = 0;
        self.search.pending = false;
        self.search.refresh = false;
        if action == Action::Read {
            self.search.rows.messages[index].unread = false;
            self.note = Some("Marked as read".into());
            return;
        }
        self.search.rows.messages.remove(index);
        self.search.rows.total = self.search.rows.total.saturating_sub(1);
        self.note = Some(
            if action == Action::Spam {
                "Moved to Spam"
            } else {
                "Moved to Trash"
            }
            .into(),
        );
        match self.search.selected {
            Some(at) if at == index => {
                let next = self
                    .search
                    .rows
                    .messages
                    .len()
                    .checked_sub(1)
                    .map(|end| at.min(end));
                self.select_result(next);
                if let Some(at) = next {
                    cx.reveal(MAIN, RESULTS, at);
                }
            }
            Some(at) if at > index => self.search.selected = Some(at - 1),
            _ => {}
        }
    }
}
