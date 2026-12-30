//! What travels between the add-on in Firefox and the service, and the list that Doma shows at a field.
//!
//! ```text
//! page ─ add-on ─ doma-keys-firefox ─ /run/doma-keys/firefox/socket ─ service ─ doma-keys-desk ─ the owner's click
//! ```
//!
//! The add-on's messages have the length in front, as Firefox wants it, and are JSON. An add-on that Mozilla has signed stays in Firefox for
//! a long time, also with an older or newer service. So **only add fields,** and ignore what you don't know.
//!
//! **What a page types or gets is Base64** in both directions, see [`Secret`].

use crate::Secret;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};

/// `/run/doma-keys/firefox/socket`. The folder is what a room gets, and nothing else in there.
pub const FOLDER: &str = "/run/doma-keys/firefox";
pub const SOCKET: &str = "/run/doma-keys/firefox/socket";
/// Firefox itself ends a messenger that sends it more than this.
pub const LONGEST: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ask {
    /// Somebody clicked a field, or pressed Arrow Down in it: `at`, `fields`, `place`.
    Field,
    /// A key while the list is open: `key`.
    Key,
    /// Somebody has sent a form: `fields`, `values`.
    Sent,
    /// The key in Firefox's toolbar.
    Button,
    /// `passkey`, `mediation`, `options`. The page waits for an answer with the same number.
    GetPasskey,
    CreatePasskey,
    /// The page doesn't wait any more for the `passkey`.
    Enough,
    #[default]
    #[serde(other)]
    Other,
}

/// A message of the add-on. All in one, because an enum with a tag would keep copies of the values.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct FromPage {
    pub ask: Ask,
    pub number: u64,
    pub page: Page,
    /// Which of the fields it is about.
    pub at: usize,
    pub fields: Vec<Field>,
    /// Left, top, width and height inside of Firefox's window, in dots of the screen.
    pub place: [f64; 4],
    pub key: Option<Move>,
    /// One for each field.
    pub values: Vec<Secret>,
    pub passkey: String,
    pub mediation: String,
    /// As `PublicKeyCredentialRequestOptionsJSON` or `…CreationOptionsJSON`.
    pub options: Value,
}

/// Firefox says all of this, and no page can.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Page {
    pub tab: i64,
    /// One document. The next one in the same tab has another number.
    pub document: Option<String>,
    pub frame: i64,
    /// `https://github.com`. The site that gets something is this one, and never the one of the tab around it.
    pub origin: String,
    pub url: String,
    /// The address of the tab.
    pub top: String,
    pub private: bool,
}

/// A field as the page describes it, so none of it is true just because it says so. Only `seen` is the add-on's own word.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Field {
    pub r#type: String,
    pub autocomplete: String,
    pub name: String,
    pub id: String,
    pub label: String,
    pub filled: bool,
    pub seen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Move {
    ArrowDown,
    ArrowUp,
    Enter,
    Escape,
}

/// What the add-on is told.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum ToPage {
    /// The list is open, so the arrows and Enter go to Doma.
    Open { open: bool, page: Page },
    /// The number of each field with its value.
    Fill {
        page: Page,
        values: Vec<(usize, Secret)>,
    },
    /// Nothing is on its way if this was the last number, so the messenger can end.
    Rest { number: u64 },
    /// How many logins fit, at the key in the toolbar.
    Button { tab: i64, text: String },
    /// The answer to a passkey. Without a credential and not refused, Firefox asks for a security key.
    Answer {
        number: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        credential: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        refused: Option<String>,
    },
}

/// A list that Doma shows, for the owner to click in. **The click is the consent.** No secret is in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Offer {
    pub number: u64,
    pub place: Place,
    /// The Firefox that asks. The list opens only if the window with the keyboard belongs to it, or to a process that it has started.
    pub firefox: i32,
    /// `github.com`. The list at a field doesn't repeat it, the others have it at the top.
    pub site: String,
    /// `sam`, for the balloon.
    #[serde(default)]
    pub user: String,
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Place {
    /// Below this field, see [`FromPage::place`].
    Field([f64; 4]),
    /// At the pointer: for the key in the toolbar, and where Firefox doesn't say where a field is.
    Pointer,
    /// A small window in front of Firefox: a page wants a passkey, or wants to make one.
    Window,
    /// A balloon in the corner, after a sign-in. **Any program of the owner can fake a click in it,** because balloons go over the session
    /// bus. So it only saves what has just been typed, and never gives anything away.
    Balloon,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Choice {
    /// Fills in this account. Its user name, or the title without one.
    Login(String),
    /// Signs in with it.
    Passkey(String),
    /// Makes a passkey for this account.
    NewPasskey(String),
    NewPassword,
    /// Fills in the code of this account.
    Code(String),
    Open,
    Unlock,
    /// A security key, which Firefox asks for itself.
    AnotherWay,
    // The buttons of the balloon.
    Save,
    /// There is another password for this account.
    Replace,
    NotForThisSite,
}

impl Offer {
    /// With a number that no other one has.
    pub fn new(place: Place, firefox: i32, site: &str, choices: Vec<Choice>) -> Offer {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Offer {
            number: LAST.fetch_add(1, Ordering::Relaxed) + 1,
            place,
            firefox,
            site: site.into(),
            user: String::new(),
            choices,
        }
    }
}

impl Choice {
    pub fn words(&self) -> String {
        match self {
            Choice::Login(name) => name.clone(),
            Choice::Passkey(name) => format!("Passkey: {name}"),
            Choice::NewPasskey(name) => format!("Make a passkey for {name}"),
            Choice::NewPassword => "New password...".into(),
            Choice::Code(name) => format!("Code: {name}"),
            Choice::Open => "Open Doma Keys".into(),
            Choice::Unlock => "Unlock Doma Keys...".into(),
            Choice::AnotherWay => "Use a security key".into(),
            Choice::Save => "Save".into(),
            Choice::Replace => "Replace".into(),
            Choice::NotForThisSite => "Not for this site".into(),
        }
    }

    /// The picture in front.
    pub fn icon(&self) -> Option<&'static str> {
        match self {
            Choice::Login(_) | Choice::Code(_) => Some("key"),
            Choice::Passkey(_) | Choice::NewPasskey(_) => Some("fingerprint"),
            Choice::Unlock => Some("lock"),
            _ => None,
        }
    }

    /// It stands below the line, with what isn't an account.
    pub fn is_below(&self) -> bool {
        matches!(
            self,
            Choice::NewPassword | Choice::Open | Choice::AnotherWay
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn it_reads_what_the_add_on_says() {
        let message = json!({
            "ask": "sent", "number": 7,
            "page": { "tab": 2, "document": "d-1", "frame": 0, "origin": "https://npmjs.com", "url": "https://npmjs.com/login",
                "top": "https://npmjs.com/login", "private": false },
            "fields": [{ "type": "text", "autocomplete": "username", "name": "u", "id": "", "label": "User", "filled": true, "seen": true }],
            "values": ["c2Ft"], "hologram": true,
        });
        let read: FromPage = serde_json::from_value(message).unwrap();
        assert_eq!((read.ask, read.number), (Ask::Sent, 7));
        assert_eq!(read.values[0].reveal(), "sam");
        assert_eq!(read.page.origin, "https://npmjs.com");
        let newer: FromPage = serde_json::from_str(r#"{"ask":"dance","page":{"tab":1}}"#).unwrap();
        assert_eq!(newer.ask, Ask::Other);
        let key: FromPage = serde_json::from_str(r#"{"ask":"key","key":"ArrowDown"}"#).unwrap();
        assert_eq!(key.key, Some(Move::ArrowDown));
    }

    #[test]
    fn the_add_on_gets_what_it_expects() {
        let page = Page {
            tab: 3,
            ..Page::default()
        };
        let fill = ToPage::Fill {
            page,
            values: vec![(1, Secret::new("x"))],
        };
        let fill = serde_json::to_value(fill).unwrap();
        assert_eq!(
            (&fill["do"], &fill["page"]["tab"]),
            (&json!("fill"), &json!(3))
        );
        assert_eq!(fill["values"], json!([[1, "eA=="]]));
        let not_ours = ToPage::Answer {
            number: 4,
            credential: None,
            refused: None,
        };
        assert_eq!(
            serde_json::to_value(not_ours).unwrap(),
            json!({ "do": "answer", "number": 4 })
        );
    }
}
