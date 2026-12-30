//! Only ordinary Gmail activity schedules a sync. A slow initial download
//! must leave both interactive commands and local searches available.

use super::{Action, Msg, News, Receipt, Request, Sender, Write};
use doma_mail_core::{Error, MailSync};
use std::{
    sync::{
        Arc,
        mpsc::{self, SyncSender, TrySendError},
    },
    thread,
};

#[derive(Default)]
pub(super) struct Sync {
    account: String,
    task: Option<Task>,
    interrupted: bool,
}

struct Task {
    trigger: SyncSender<()>,
    control: Arc<MailSync>,
}

impl Drop for Task {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

impl Sync {
    pub(super) fn before(&mut self, request: &Request) {
        match request {
            Request::Profile(_) | Request::Remove(_) => *self = Self::default(),
            Request::Inbox { address, .. } if *address != self.account => {
                self.task = None;
                self.account.clone_from(address);
            }
            // Mail updates the local index on confirmation, including when a
            // reply marks its original as read. Stop its other writer first.
            Request::Change(id, action) if id.all_mail && *action != Action::Undo => {
                self.interrupted = self.task.take().is_some();
            }
            Request::Write {
                letter,
                how: Write::Send,
                ..
            } if letter.header.id.all_mail => self.interrupted = self.task.take().is_some(),
            _ => {}
        }
    }

    pub(super) fn after(&mut self, tell: &Sender<Msg>, news: &News) {
        if self.account.is_empty() {
            return;
        }
        let interrupted = std::mem::take(&mut self.interrupted);
        match news {
            News::Inbox(_, Ok(_)) => {}
            News::Change(id, _, Ok(())) if id.account == self.account => self.task = None,
            News::Written(_, _, Ok(Receipt::Sent(_))) => self.task = None,
            // A failed command must not strand an interrupted initial download.
            _ if interrupted => {}
            _ => return,
        }
        // Coalesce a burst of IDLE notifications into one follow-up pass.
        // An explicit change above interrupts a long download so that its
        // new flags and membership are visible on the next page.
        if let Some(task) = &self.task
            && !matches!(
                task.trigger.try_send(()),
                Err(TrySendError::Disconnected(_))
            )
        {
            return;
        }
        let (trigger, requests) = mpsc::sync_channel(1);
        let control = Arc::new(MailSync::default());
        let job = control.clone();
        let account = self.account.clone();
        let events = tell.clone();
        let started = thread::Builder::new()
            .name("Mail sync".into())
            .spawn(move || {
                let _ = rustix::process::nice(10);
                for () in requests {
                    let result = job.update(&account, |current| {
                        events.send(Msg::Indexed(account.clone(), Ok(current), false));
                    });
                    if result == Err(Error::Cancelled) {
                        break;
                    }
                    events.send(Msg::Indexed(account.clone(), result, true));
                }
            });
        if started.is_ok() && trigger.send(()).is_ok() {
            self.task = Some(Task { trigger, control });
        } else {
            tell.send(Msg::Indexed(
                self.account.clone(),
                Err(Error::Storage),
                true,
            ));
        }
    }
}
