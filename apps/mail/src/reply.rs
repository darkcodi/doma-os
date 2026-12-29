//! A reply belongs to its original message, even if the inbox changes while
//! the editor is open. Close waits for local storage. A failed transfer to
//! Gmail leaves that copy safe. Sending is always a separate, explicit action.

use crate::{
    app::{Dialog, Window},
    view,
    worker::{Action, Editing, Msg, Receipt, Request, Write},
};
use doma_mail_core::{Error, Message, Recipients, Result};
use doma_toolkit::{Cx, Event, Value, What, Words};
use std::{sync::Arc, time::Duration};

const PAUSE: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq)]
pub enum Phase {
    Checking,
    Ready,
    Conflict,
    Closing,
    Sending,
    Failed,
}

pub struct Reply {
    pub letter: Arc<Message>,
    pub text: Words,
    pub people: Recipients,
    pub other: Option<String>,
    pub other_people: Option<Recipients>,
    pub phase: Phase,
    pub status: &'static str,
    pub error: Option<String>,
    pub unconfirmed: bool,
    revision: u64,
    alarm: Option<u64>,
    edited: bool,
    quit: bool,
}

impl Reply {
    fn write(&self, how: Write) -> Request {
        Request::Write {
            revision: self.revision,
            letter: self.letter.clone(),
            people: self.people.clone(),
            text: self.text.clone(),
            how,
        }
    }

    fn after_typing(&mut self, cx: &mut Cx<Msg>) {
        if self.alarm.is_none() {
            self.alarm = Some(self.revision);
            cx.after(PAUSE, Msg::Pause(self.revision));
        }
    }

    pub fn can_send(&self) -> bool {
        self.phase == Phase::Ready
            && !self.unconfirmed
            && !self.text.trim().is_empty()
            && self.people.checked().is_ok()
    }

    pub fn empty(&self) -> bool {
        self.text.is_empty() && self.people == self.letter.recipients(false)
    }

    pub fn busy(&self) -> bool {
        matches!(
            self.phase,
            Phase::Checking | Phase::Closing | Phase::Sending
        )
    }
}

impl Window {
    pub fn begin_reply(&mut self, all: bool) {
        let Some(preview) = &self.preview else { return };
        self.serial += 1;
        let letter = preview.message.clone();
        self.dialog = Some(Dialog::Reply(Reply {
            letter: letter.clone(),
            text: Words::default(),
            people: letter.recipients(all),
            other: None,
            other_people: None,
            phase: Phase::Checking,
            status: "Looking for a draft in Gmail...",
            error: None,
            unconfirmed: false,
            revision: self.serial,
            alarm: None,
            edited: false,
            quit: false,
        }));
        self.ask(Request::Draft(letter));
    }

    pub fn reply_event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let Some(Dialog::Reply(reply)) = self.dialog.as_mut() else {
            return;
        };
        if reply.busy() {
            return;
        }
        let request = match (event.id.as_str(), event.what) {
            (field, What::Change(Value::Text(text))) if reply.phase == Phase::Ready => {
                match field {
                    "mail.edit" if text != reply.text.as_ref() => reply.text = text.into(),
                    "mail.recipient" if text != reply.people.to => reply.people.to = text,
                    "mail.cc" if text != reply.people.cc => reply.people.cc = text,
                    _ => return,
                };
                self.serial += 1;
                reply.revision = self.serial;
                reply.edited = true;
                if !reply.unconfirmed {
                    reply.error = None;
                }
                reply.status = "Saving draft...";
                reply.after_typing(cx);
                reply.write(Write::Here)
            }
            ("mail.send", What::Activate) if reply.can_send() => {
                reply.alarm = None;
                reply.phase = Phase::Sending;
                reply.error = None;
                reply.status = "Sending reply...";
                reply.write(Write::Send)
            }
            ("mail.local" | "mail.google", What::Activate) if reply.phase == Phase::Conflict => {
                reply.phase = Phase::Checking;
                // Keeping an empty local copy is also a decision that has to
                // reach Gmail before the editor closes.
                reply.edited = true;
                reply.status = "Getting your draft...";
                Request::Choose(reply.letter.clone(), event.id == "mail.google")
            }
            ("mail.close-reply", What::Activate) | (_, What::Close | What::Cancel) => {
                return self.close_reply(false, cx);
            }
            _ => return,
        };
        self.ask(request);
    }

    /// Closing the parent from the taskbar has the same durability guarantee
    /// as closing the editor. Do not race an in-flight save or submission.
    pub fn close_reply(&mut self, quit: bool, cx: &mut Cx<Msg>) {
        let Some(Dialog::Reply(reply)) = self.dialog.as_mut() else {
            return;
        };
        reply.quit |= quit;
        if reply.busy() {
            return;
        }
        if reply.phase != Phase::Ready || (!reply.edited && reply.text.is_empty()) {
            if reply.quit {
                self.quit(cx);
            }
            self.dialog = None;
            return;
        }
        reply.phase = Phase::Closing;
        reply.alarm = None;
        reply.status = "Saving draft...";
        let request = reply.write(Write::Close);
        self.ask(request);
    }

    pub fn draft_ready(&mut self, result: Result<Editing>, cx: &mut Cx<Msg>) {
        let Some(Dialog::Reply(reply)) = self.dialog.as_mut() else {
            return;
        };
        reply.alarm = None;
        reply.error = None;
        reply.status = "";
        match result {
            Ok(Editing { draft, offline }) => {
                reply.text = draft.text.into();
                if let Some(people) = draft.recipients {
                    reply.people = people;
                }
                reply.other_people = draft.other_recipients;
                reply.other = draft.conflict;
                if reply.other.is_some() {
                    reply.phase = Phase::Conflict;
                    reply.quit = false;
                    cx.focus(view::REPLY, "mail.close-reply");
                    return;
                }
                reply.phase = Phase::Ready;
                if reply.quit {
                    return self.close_reply(true, cx);
                }
                if offline {
                    reply.status = "Offline. Mail saves your draft on this computer.";
                } else if !reply.text.is_empty() || reply.edited {
                    // A draft saved offline may still need its first upload.
                    // Mail checks the saved state and skips unchanged copies.
                    reply.after_typing(cx);
                }
                cx.focus(view::REPLY, "mail.edit");
            }
            Err(e) => {
                reply.quit = false;
                reply.phase = if reply.other.is_some() {
                    Phase::Conflict
                } else {
                    Phase::Failed
                };
                reply.error = Some(e.to_string());
            }
        }
    }

    /// At most one outstanding alarm. A stale alarm never writes to a newer editor.
    pub fn pause(&mut self, revision: u64, cx: &mut Cx<Msg>) {
        let Some(Dialog::Reply(reply)) = self.dialog.as_mut() else {
            return;
        };
        if reply.phase != Phase::Ready || reply.alarm != Some(revision) {
            return;
        }
        reply.alarm = None;
        if revision != reply.revision {
            reply.after_typing(cx);
            return;
        }
        let request = reply.write(Write::Sync);
        self.ask(request);
    }

    pub fn written(
        &mut self,
        revision: u64,
        how: Write,
        result: Result<Receipt>,
        cx: &mut Cx<Msg>,
    ) {
        let Some(Dialog::Reply(reply)) = self.dialog.as_mut() else {
            return;
        };
        let expected = match how {
            Write::Send => Phase::Sending,
            Write::Close => Phase::Closing,
            Write::Here | Write::Sync => Phase::Ready,
        };
        if revision != reply.revision || reply.phase != expected {
            return;
        }
        let quit = reply.quit;
        match result {
            Ok(Receipt::Sent(sent)) => {
                let id = reply.letter.header.id.clone();
                self.dialog = None;
                if !sent.read_failed {
                    self.changed(&id, Action::Read, cx);
                }
                self.note = Some("Reply sent".into());
                self.warning = sent.warning.map(|w| format!("Reply sent. {w}"));
            }
            Ok(Receipt::Here) => reply.status = "Draft saved on this computer",
            Ok(Receipt::Synced) if how == Write::Close => {
                self.note = Some(
                    if reply.empty() {
                        "Draft removed"
                    } else {
                        "Draft saved in Gmail"
                    }
                    .into(),
                );
                self.dialog = None;
            }
            Ok(Receipt::Synced) => {
                reply.status = if reply.empty() {
                    "Draft removed"
                } else {
                    "Draft saved in Gmail"
                };
            }
            Ok(Receipt::HereOnly(error)) => {
                let warning = format!("Draft saved on this computer. {error}");
                if how == Write::Close {
                    self.warning = Some(warning);
                    self.dialog = None;
                } else {
                    reply.error = Some(warning);
                    reply.status = "";
                }
            }
            Err(Error::Conflict) => {
                reply.quit = false;
                reply.phase = Phase::Checking;
                reply.status = "Checking both drafts...";
                let request = Request::Draft(reply.letter.clone());
                self.ask(request);
            }
            Err(e) => {
                reply.quit = false;
                reply.phase = Phase::Ready;
                reply.unconfirmed |= e == Error::Unconfirmed;
                reply.status = "";
                reply.error = Some(e.to_string());
                cx.focus(view::REPLY, "mail.edit");
            }
        }
        if quit && self.dialog.is_none() {
            self.quit(cx);
        }
    }
}
