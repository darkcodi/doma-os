//! Only choices cross the profile boundary. Messages, unfinished replies and
//! credentials remain with the local worker. Read the profile before opening
//! any inbox so a restored computer cannot briefly show the previous account.

use crate::{
    app::{Dialog, Window},
    worker::Msg,
};
use doma_profile::MailSettings;
use doma_toolkit::{Cx, Look};

pub fn follow(cx: &mut Cx<Msg>) {
    cx.listen(|tell| async move {
        let result = doma_bus::preferences::watch("mail", |result| {
            tell.send(match result {
                Ok((target, mail)) => Msg::Profile(target, mail),
                Err(_) => Msg::ProfileUnavailable,
            });
        })
        .await;
        if result.is_err() {
            tell.send(Msg::ProfileUnavailable);
        }
    });
}

type Save = Box<dyn Fn(&mut Cx<Msg>, String, MailSettings, MailSettings)>;

pub struct Preferences {
    pub current: Option<MailSettings>,
    target: String,
    loaded: MailSettings,
    pub opening: bool,
    pub save: Save,
    // A modal editor must finish saving into the account in which it opened.
    incoming: Option<(String, MailSettings)>,
    // One write at a time, with all later changes folded into the next one.
    writing: Option<MailSettings>,
    quitting: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            current: None,
            target: String::new(),
            loaded: MailSettings::default(),
            opening: false,
            save: Box::new(|cx, target, before, settings| {
                cx.spawn(async move {
                    Msg::Stored(
                        doma_bus::preferences::write("mail", &target, &before, &settings)
                            .await
                            .is_ok(),
                    )
                });
            }),
            incoming: None,
            writing: None,
            quitting: false,
        }
    }
}

impl Preferences {
    pub fn changing(&self) -> bool {
        self.incoming.is_some()
    }

    pub fn receive(&mut self, target: String, mut settings: MailSettings) {
        for address in &mut settings.accounts {
            address.make_ascii_lowercase();
        }
        if let Some(selected) = &mut settings.selected {
            selected.make_ascii_lowercase();
        }
        // Compare effective choices, including on an echo of our own write.
        // Older profiles can omit either of these even after an unrelated edit.
        settings
            .width
            .get_or_insert(Look::built_in().size.mail.inbox);
        if settings
            .selected
            .as_ref()
            .is_none_or(|selected| !settings.accounts.contains(selected))
        {
            settings.selected = settings.accounts.first().cloned();
        }
        for account in &mut settings.logos {
            account.make_ascii_lowercase();
        }
        settings.pictures = settings
            .pictures
            .into_iter()
            .map(|(account, mut senders)| {
                for sender in &mut senders {
                    sender.make_ascii_lowercase();
                }
                (account.to_ascii_lowercase(), senders)
            })
            .collect();
        // The observer can trail a completed save. Each new snapshot supersedes
        // the pending one, even when the new snapshot confirms our own write.
        self.incoming = (self.target != target
            || self.writing.as_ref() != Some(&settings)
                && self.current.as_ref() != Some(&settings))
        .then_some((target, settings));
    }

    fn write(&mut self, cx: &mut Cx<Msg>) {
        if self.writing.is_none()
            && let Some(value) = self.current.clone()
        {
            self.writing = Some(value.clone());
            (self.save)(cx, self.target.clone(), self.loaded.clone(), value);
        }
    }
}

impl Window {
    pub fn apply_profile(&mut self, cx: &mut Cx<Msg>) {
        if self.prefs.opening
            || self.changing.is_some()
            || self.prefs.writing.is_some()
            || self.prefs.incoming.is_none()
        {
            return;
        }
        match &self.dialog {
            Some(Dialog::Login(login))
                if !login.busy && login.address.is_empty() && login.password.is_empty() =>
            {
                self.dialog = None;
            }
            Some(_) => return,
            None => {}
        }
        let Some((target, settings)) = self.prefs.incoming.take() else {
            return;
        };
        let index = settings
            .selected
            .as_ref()
            .and_then(|selected| {
                settings
                    .accounts
                    .iter()
                    .position(|account| account == selected)
            })
            .unwrap_or(0);
        self.width = settings.width.unwrap_or(Look::built_in().size.mail.inbox);
        let reopen = !self.ready || self.accounts != settings.accounts;
        self.prefs.target = target;
        self.prefs.loaded = settings.clone();
        self.prefs.current = Some(settings);
        if reopen {
            self.ready = false;
            self.accounts.clear();
            self.switch(0, cx);
            self.account = index;
            self.open();
        } else if self.account != index {
            self.switch(index, cx);
        }
    }

    pub fn always(&self) -> bool {
        let Some(message) = self.preview.as_ref().map(|p| &p.message) else {
            return false;
        };
        let Some(sender) = message.render_sender() else {
            return false;
        };
        self.prefs
            .current
            .as_ref()
            .and_then(|settings| settings.pictures.get(&message.header.id.account))
            .is_some_and(|addresses| addresses.contains(&sender))
    }

    pub fn remember_pictures(&mut self, allow: bool, cx: &mut Cx<Msg>) {
        let Some(message) = self.preview.as_ref().map(|p| &p.message) else {
            return;
        };
        let Some(sender) = message.render_sender() else {
            return;
        };
        let Some(settings) = &mut self.prefs.current else {
            return;
        };
        let senders = settings
            .pictures
            .entry(message.header.id.account.clone())
            .or_default();
        if !allow {
            senders.retain(|entry| entry != &sender);
            self.cancel_pictures();
        } else if !senders.contains(&sender) {
            senders.push(sender);
        }
        self.save_choices(cx);
    }

    pub fn save_choices(&mut self, cx: &mut Cx<Msg>) {
        if self.prefs.incoming.is_some() {
            return;
        }
        let Some(settings) = &mut self.prefs.current else {
            return;
        };
        settings.accounts.clone_from(&self.accounts);
        settings.selected = self.accounts.get(self.account).cloned();
        settings.width = Some(self.width);
        settings
            .logos
            .retain(|account| self.accounts.contains(account));
        settings
            .render
            .retain(|account, senders| !senders.is_empty() && self.accounts.contains(account));
        settings
            .pictures
            .retain(|account, senders| !senders.is_empty() && self.accounts.contains(account));
        self.prefs.write(cx);
    }

    pub fn stored(&mut self, ok: bool, cx: &mut Cx<Msg>) {
        let written = self.prefs.writing.take();
        if ok && let Some(value) = &written {
            self.prefs.loaded.clone_from(value);
        }
        if self.prefs.current != written && self.prefs.incoming.is_none() {
            self.prefs.write(cx);
        } else if !ok {
            self.prefs.quitting = false;
            self.warning = Some("Mail couldn't save your settings in the profile.".into());
        } else if self.prefs.quitting {
            cx.quit();
        }
    }

    pub fn quit(&mut self, cx: &mut Cx<Msg>) {
        if self.prefs.writing.is_some() {
            self.prefs.quitting = true;
        } else {
            cx.quit();
        }
    }
}
