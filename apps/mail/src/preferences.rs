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
        let mut last = None;
        let result = doma_bus::preferences::follow(|setup| {
            let mail = setup.mail.unwrap_or_default();
            if last.as_ref() != Some(&mail) {
                last = Some(mail.clone());
                tell.send(Msg::Profile(mail));
            }
        })
        .await;
        if result.is_err() {
            tell.send(Msg::ProfileUnavailable);
        }
    });
}

type Save = Box<dyn Fn(&mut Cx<Msg>, MailSettings)>;

pub struct Preferences {
    pub current: Option<MailSettings>,
    pub following: bool,
    pub opening: bool,
    pub save: Save,
    // A modal editor must finish saving into the account in which it opened.
    incoming: Option<MailSettings>,
    // One write at a time, with all later changes folded into the next one.
    writing: Option<MailSettings>,
    quitting: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            current: None,
            following: false,
            opening: false,
            save: Box::new(|cx, settings| {
                cx.spawn(async move {
                    Msg::Stored(doma_bus::preferences::save("mail", &settings).await.is_ok())
                });
            }),
            incoming: None,
            writing: None,
            quitting: false,
        }
    }
}

impl Preferences {
    pub fn receive(&mut self, mut settings: MailSettings) {
        for address in &mut settings.accounts {
            address.make_ascii_lowercase();
        }
        if let Some(selected) = &mut settings.selected {
            selected.make_ascii_lowercase();
        }
        settings.render = settings
            .render
            .into_iter()
            .map(|(account, mut senders)| {
                for sender in &mut senders {
                    sender.make_ascii_lowercase();
                }
                (account.to_ascii_lowercase(), senders)
            })
            .collect();
        // Notifications of our own changes must not start another load or
        // undo a newer choice made before the service finished the first one.
        if self.writing.as_ref() == Some(&settings) {
            return;
        }
        self.incoming = (self.current.as_ref() != Some(&settings)).then_some(settings);
    }

    fn write(&mut self, cx: &mut Cx<Msg>) {
        if self.writing.is_none()
            && let Some(value) = self.current.clone()
        {
            self.writing = Some(value.clone());
            (self.save)(cx, value);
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
        let Some(settings) = self.prefs.incoming.take() else {
            return;
        };
        let was_always = self.always();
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
        self.prefs.current = Some(settings);
        if reopen {
            self.ready = false;
            self.accounts.clear();
            self.switch(0, cx);
            self.account = index;
            self.open();
        } else if self.account != index {
            self.switch(index, cx);
        } else if self.always() != was_always {
            self.apply_render_choice();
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
            .and_then(|settings| settings.render.get(&message.header.id.account))
            .is_some_and(|addresses| addresses.contains(&sender))
    }

    pub fn toggle_sender(&mut self, cx: &mut Cx<Msg>) {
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
            .render
            .entry(message.header.id.account.clone())
            .or_default();
        if senders.contains(&sender) {
            senders.retain(|entry| entry != &sender);
        } else {
            senders.push(sender);
        }
        self.save_choices(cx);
        self.apply_render_choice();
    }

    fn apply_render_choice(&mut self) {
        if self.always() {
            if self
                .preview
                .as_ref()
                .is_some_and(|p| !p.rendering && p.rendered.is_none())
            {
                self.render();
            }
        } else if let Some(preview) = &mut self.preview {
            preview.rendered = None;
            preview.rendering = false;
        }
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
            .render
            .retain(|account, senders| !senders.is_empty() && self.accounts.contains(account));
        self.prefs.write(cx);
    }

    pub fn stored(&mut self, ok: bool, cx: &mut Cx<Msg>) {
        let written = self.prefs.writing.take();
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
