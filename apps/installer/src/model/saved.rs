//! What survives a restart of the window. Never a password, and never an answer to the last question.

use super::*;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    pub page: Page,
    pub source: Source,
    /// The keyboard layout that was chosen, as a profile writes it.
    pub layout: Option<String>,
    pub time_zone: Option<String>,
    pub address: String,
    pub version: Option<String>,
    pub known: Option<String>,
    /// Only if the owner typed it.
    pub computer_name: Option<String>,
    pub without: Vec<String>,
    pub full_name: String,
    pub login: Option<String>,
    pub unencrypted: bool,
    pub not_pushed: bool,
    /// The disk that isn't what it was any more.
    pub erased: Option<String>,
    /// Steps 5 to 7 were under way.
    pub working: bool,
}

impl Saved {
    /// Takes what it understands. An older or newer version may have written the rest.
    pub fn read(value: &Value) -> Saved {
        fn field<T: DeserializeOwned + Default>(value: &Value, key: &str) -> T {
            value
                .get(key)
                .and_then(|v| T::deserialize(v).ok())
                .unwrap_or_default()
        }
        Saved {
            page: field(value, "page"),
            source: field(value, "source"),
            layout: field(value, "layout"),
            time_zone: field(value, "time-zone"),
            address: field(value, "address"),
            version: field(value, "version"),
            known: field(value, "known"),
            computer_name: field(value, "computer-name"),
            without: field(value, "without"),
            full_name: field(value, "full-name"),
            login: field(value, "login"),
            unencrypted: field(value, "unencrypted"),
            not_pushed: field(value, "not-pushed"),
            erased: field(value, "erased"),
            working: field(value, "working"),
        }
    }
}

impl Model {
    pub fn save(&self) -> Saved {
        if self.installed.is_some() {
            // Whoever opens the installer again starts over. The disk stays erased.
            return Saved {
                erased: self.erased.clone(),
                ..Saved::default()
            };
        }
        let typed = |field: &Typed| field.by_owner.then(|| field.text.clone());
        Saved {
            page: self.came_from.unwrap_or(self.page),
            source: self.source,
            layout: self.layout.as_ref().map(ToString::to_string),
            time_zone: self.time_zone.clone(),
            address: self.address.clone(),
            version: self.version.clone(),
            known: self.known.clone(),
            computer_name: typed(&self.computer_name),
            without: self.without.iter().cloned().collect(),
            full_name: self.full_name.clone(),
            login: typed(&self.login),
            unencrypted: self.unencrypted,
            not_pushed: self.not_pushed,
            erased: self.erased.clone(),
            working: self.work.as_ref().is_some_and(Work::is_running),
        }
    }

    /// Brings back what was typed. Everything that has to be read is read again, so the window opens on a page that
    /// needs none of it.
    pub(super) fn restore(&mut self, saved: Saved) {
        self.source = saved.source;
        self.time_zone = saved
            .time_zone
            .filter(|zone| jiff::tz::TimeZone::get(zone).is_ok());
        let layout = saved.layout.as_deref().map(doma_layouts::Layout::read_all);
        self.layout = layout.and_then(|all| all.into_iter().next());
        self.address = saved.address;
        self.version = saved.version;
        self.known = saved.known;
        self.without = saved.without.into_iter().collect();
        self.full_name = saved.full_name;
        self.login.text = words::suggested_login(&self.full_name);
        for (field, typed) in [
            (&mut self.computer_name, saved.computer_name),
            (&mut self.login, saved.login),
        ] {
            if let Some(text) = typed {
                *field = Typed {
                    text,
                    by_owner: true,
                };
            }
        }
        self.unencrypted = saved.unencrypted;
        self.not_pushed = saved.not_pushed;
        self.erased = saved.erased;
        // Passwords have to be typed again, and lists have to be read again.
        self.page = saved.page.min(match self.source {
            Source::Drive if self.time_zone.is_none() => Page::TimeZone,
            Source::Drive => Page::Account,
            Source::Repository => Page::Repository,
        });
        if saved.working {
            let disk = match &self.erased {
                Some(disk) => {
                    format!("{disk} has been erased, and there is no complete system on it.")
                }
                None => words::UNTOUCHED.into(),
            };
            self.notice = Some(Notice {
                text: format!(
                    "The installation was interrupted. {disk} You can start again from here."
                ),
                about: None,
            });
        }
    }
}
