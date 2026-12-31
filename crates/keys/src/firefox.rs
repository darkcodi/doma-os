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
//!
//! # What the service has to keep to
//!
//! Every program of the owner can put a messenger of its own into Firefox, or can start a Firefox with another profile. So:
//!
//! - It listens only to Doma's own `doma-keys-firefox` below a Firefox that is installed, and only while that has the window with the
//!   keyboard. [`crate::door::greet`] proves that each message is from there.
//! - **The list says for which site it is** ([`Offer::site`]), because that is all that the owner can compare with what is in front of them.
//! - No key and no message counts as a choice. Only a real click or key in the list itself does.
//! - [`Ask::Sent`] counts only for a document in which this messenger has just reported a field, and at most [`SAVES`] times an hour for each
//!   site. Whether a balloon comes says whether a password is right.
//! - From a balloon, a login changes at most once in [`CHANGES_AFTER`]. **Replace** opens a list that no program can click in.
//! - A number at the key in the toolbar only for the document in front.

use crate::Secret;
use crate::newer::or_newer;
use serde::de::{IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::fmt;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// `/run/doma-keys/firefox/socket`. The folder is what a room gets, and nothing else in there.
pub const FOLDER: &str = "/run/doma-keys/firefox";
pub const SOCKET: &str = "/run/doma-keys/firefox/socket";
/// Firefox itself ends a messenger that sends it more than this.
pub const LONGEST: usize = 1024 * 1024;
/// So many forms in an hour are looked at for each site.
pub const SAVES: usize = 5;
pub const CHANGES_AFTER: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ask {
    /// Somebody clicked a field, or pressed Arrow Down in it: `at`, `fields`, `place`, `by_key`.
    Field,
    /// The field isn't where the list is any more: somebody scrolls, or works elsewhere.
    Away,
    /// Somebody has sent a form: `form`, `fields`, `values`. The balloon waits for [`Ask::Gone`].
    Sent,
    /// No field for a password is there any more after this `form`, or the tab has another document: the site took it.
    Gone,
    /// There is one again, so the site didn't take it.
    Back,
    /// The key in Firefox's toolbar.
    Button,
    /// `passkey`, `mediation`, `options`. The page waits for an answer with the same number.
    ///
    /// **A page that waits for its passkey in the list at a field doesn't ask with this.** Such a page can stand there for days, and nothing
    /// may run for it. The add-on keeps the question, and [`Ask::Field`] brings it along in `passkey` and `options`.
    GetPasskey,
    CreatePasskey,
    /// The page doesn't wait any more for the `passkey`.
    Enough,
    /// Whether a page may promise passkeys. The answer is [`ToPage::Ready`].
    Ready,
    /// Firefox has just started, with the add-on.
    Begins,
    /// From a newer add-on.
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
    /// Of the add-on. An old one can stay in Firefox for a year.
    pub version: u32,
    pub page: Page,
    /// The number that the page has given to these fields, or to what somebody has sent. It only counts together with its document.
    pub form: u64,
    /// Which of the fields it is about.
    pub at: usize,
    #[serde(deserialize_with = "few")]
    pub fields: Vec<Field>,
    /// Left, top, width and height inside of Firefox's window, in dots of the screen.
    pub place: [f64; 4],
    /// Arrow Down, or the shortcut, and not a click. Then the list opens also if nothing fits.
    pub by_key: bool,
    /// Somebody types there without a click before. No list opens, but what they send can be saved.
    pub quiet: bool,
    /// One for each field.
    #[serde(deserialize_with = "few")]
    pub values: Vec<Secret>,
    /// A program controls this Firefox (`navigator.webdriver`). It gets nothing. The messenger looks at `MOZ_MARIONETTE` and
    /// `MOZ_REMOTE_AGENT` itself and says it in its [`crate::door::Greeting`].
    pub is_driven: bool,
    /// The number that the add-on has given to a question for a passkey. With [`Ask::Field`]: the page waits for one, so passkeys are in the
    /// list, and the answer is [`ToPage::Passkey`]. Otherwise it is empty.
    pub passkey: String,
    pub mediation: String,
    /// As `PublicKeyCredentialRequestOptionsJSON` or `…CreationOptionsJSON`.
    pub options: Value,
    /// With [`Ask::GetPasskey`] and [`Ask::CreatePasskey`]: somebody has clicked or typed in the page right before. Without that, a tab opens
    /// only a few windows in a minute.
    pub clicked: bool,
}

/// The first ones of a list. The add-on sends 30 fields at most, and whoever lies can't fill the memory of the service with more of them.
fn few<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Vec<T>, D::Error> {
    const MOST: usize = 60;
    struct Few<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Few<T> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a list")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<Vec<T>, A::Error> {
            let mut first = Vec::new();
            while first.len() < MOST {
                match list.next_element()? {
                    Some(one) => first.push(one),
                    None => return Ok(first),
                }
            }
            while list.next_element::<IgnoredAny>()?.is_some() {}
            Ok(first)
        }
    }
    from.deserialize_seq(Few(PhantomData))
}

/// Firefox says all of this, and no page can.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Page {
    pub tab: i64,
    /// One document. The next one in the same tab has another number.
    pub document: Option<String>,
    pub frame: i64,
    /// `https://github.com`. The site that gets something is this one, and never the one of the tab around it. A port belongs to it, also for
    /// `localhost`.
    pub origin: String,
    pub url: String,
    /// The address of the tab.
    pub top: String,
    pub private: bool,
}

impl Page {
    /// Whether the tab has another site around this frame. Only the add-on sees what is in between.
    pub fn is_in_another(&self) -> bool {
        let end = self.top.match_indices('/').nth(2).map(|(at, _)| at);
        let top = &self.top[..end.unwrap_or(self.top.len())];
        self.origin.is_empty() || !top.eq_ignore_ascii_case(&self.origin)
    }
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
    /// So many letters fit in there (`maxlength`). Less than 1 is a field that doesn't say.
    pub most: i32,
    pub filled: bool,
    pub seen: bool,
}

/// What the add-on is told.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum ToPage {
    /// The number of each field with its value. **A password that Doma has just made is saved before this leaves,** see
    /// [`crate::field::NEW_PASSWORD`].
    Fill {
        page: Page,
        /// See [`FromPage::form`].
        form: u64,
        values: Vec<(usize, Secret)>,
    },
    /// Somebody signs in with these fields. **Only after this,** the page says what they send.
    Watch { page: Page, form: u64 },
    /// Nothing is on its way if this was the last number, so the messenger can end.
    Rest { number: u64 },
    /// How many logins fit, at the key in the toolbar.
    Button { tab: i64, text: String },
    /// The answer to a passkey. Without a credential and not refused, Firefox asks for a security key.
    /// `refused` is the name of the error that the page gets, such as `NotAllowedError`.
    Answer {
        number: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        credential: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        refused: Option<String>,
    },
    /// Somebody has chosen a passkey in the list at a field, see [`FromPage::passkey`].
    Passkey {
        page: Page,
        passkey: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        credential: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        refused: Option<String>,
    },
    /// The answer to [`Ask::Ready`].
    Ready { number: u64, passkeys: bool },
}

/// A list that Doma shows, for the owner to click in. **The click is the consent.** No secret is in it.
///
/// It never takes the keyboard. While it is open, the compositor gives Arrow Up, Arrow Down, Enter and Escape from the real keyboard to it,
/// and all other keys to Firefox. Nothing counts in its first half second, and nothing that comes from another program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Offer {
    pub number: u64,
    pub place: Place,
    /// The Firefox that asks. The list opens only if the window with the keyboard belongs to it, or to a process that it has started.
    pub firefox: i32,
    /// `github.com`, in the first line: **For github.com**.
    pub site: String,
    /// `sam`, for the balloon.
    #[serde(default)]
    pub user: String,
    /// The owner uses 1Password on the phone, and it doesn't get what this is about, such as a passkey.
    #[serde(default)]
    pub isnt_on_phone: bool,
    /// Each keeps its place, also if somebody older doesn't know it and doesn't show it.
    pub choices: Vec<Choice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", remote = "Self")]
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
    /// From a newer Doma. It opens nowhere.
    Other,
}
or_newer!(Place, Place::Other);

impl Place {
    pub fn is_balloon(self) -> bool {
        self == Place::Balloon
    }

    /// Then it closes by itself, and whoever waits hears `None`. So a password that somebody has typed isn't kept in memory for hours.
    pub fn patience(self) -> Duration {
        Duration::from_secs(if self.is_balloon() { 5 * 60 } else { 2 * 60 })
    }
}

/// One row of a list, or one button of a balloon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Choice {
    pub what: What,
    /// The user name of the account, or the title without one.
    #[serde(default)]
    pub name: String,
    /// Only if the entry belongs to another host than the page, such as `example.org` for `shop.example.org`.
    #[serde(default)]
    pub at: String,
    /// The vault at 1Password that others can write to, too. Whoever does that has chosen the site and the name of this entry.
    #[serde(default)]
    pub shared: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum What {
    /// Fills in this account.
    Login,
    /// Signs in with it.
    Passkey,
    /// Makes a passkey for this account.
    NewPasskey,
    /// There is one for this account already, and the page doesn't want a second one.
    HasPasskey,
    NewPassword,
    /// Fills in the code of this account.
    Code,
    Open,
    Unlock,
    /// Nothing fits here, and 1Password is being asked. Nobody can click it, and what comes stands below it. Once something has come, or
    /// nothing more does ([`crate::Core::add_rows`]), the list has [`Choice::looked`] in its place.
    Looks,
    /// There is an entry for this site from 1Password, and it has neither a password nor a passkey here. There may be a passkey at 1Password.
    /// It opens the entry.
    OnlyThere,
    /// A security key, which Firefox asks for itself.
    AnotherWay,
    // The buttons of the balloon.
    Save,
    /// There is another password for this account.
    Replace,
    NotForThisSite,
    /// Takes [`What::NotForThisSite`] back.
    SaveAgain,
    /// In the list that comes after [`What::Replace`].
    ReplaceIt,
    /// Escape. No row for it shows. After that, the list stays away from this field until the page is loaded again.
    NotNow,
    /// From a newer Doma. Nobody shows it.
    #[serde(other)]
    Other,
}

/// Whether a list opens at all. A click in a field where nothing fits opens nothing, or it would be in the way at every field for a name or a
/// search. The key in the toolbar always opens it, and so does Arrow Down in a field to sign in with. `is_new` is a field for a new password.
///
/// After Escape, it stays away in this field until the page is loaded again. The service remembers that by document and field.
pub fn opens(choices: &[Choice], by_key: bool, is_new: bool) -> bool {
    let fits = |choice: &Choice| match choice.what {
        What::Login | What::Passkey | What::NewPasskey | What::Code | What::Unlock => true,
        // Somebody looks for the login here, and hears where it is, or that Doma is just asking.
        What::Looks | What::OnlyThere => true,
        What::NewPassword => is_new,
        _ => false,
    };
    by_key || choices.iter().any(fits)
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
            isnt_on_phone: false,
            choices,
        }
    }

    /// The first line of a list, which nobody can click.
    pub fn head(&self) -> String {
        format!("For {}", doma_guard::clean(&self.site, 80))
    }
}

impl Choice {
    pub fn new(what: What) -> Choice {
        Choice {
            what,
            name: String::new(),
            at: String::new(),
            shared: String::new(),
        }
    }

    pub fn of(what: What, name: &str) -> Choice {
        Choice {
            name: name.into(),
            ..Choice::new(what)
        }
    }

    /// `None` for one that isn't shown.
    pub fn words(&self) -> Option<String> {
        let name = doma_guard::clean(&self.name, 60);
        let name = match self.at.is_empty() {
            true => name,
            false => format!("{name} ({})", doma_guard::clean(&self.at, 60)),
        };
        let name = match self.shared.is_empty() {
            true => name,
            false => format!("{name}, shared in {}", doma_guard::clean(&self.shared, 40)),
        };
        Some(match self.what {
            What::Login => name,
            What::Passkey => format!("Passkey: {name}"),
            What::NewPasskey => format!("Make a passkey for {name}"),
            What::HasPasskey => format!("There is a passkey for {name}"),
            What::NewPassword => "New password...".into(),
            What::Code => format!("Code: {name}"),
            What::Open => "Open Doma Keys".into(),
            What::Unlock => "Unlock Doma Keys...".into(),
            What::AnotherWay => "Use a security key".into(),
            What::Save => "Save".into(),
            What::Looks => "Looking in 1Password...".into(),
            What::OnlyThere => format!("{name}: no password, maybe a passkey on your phone"),
            What::Replace => "Replace...".into(),
            What::NotForThisSite => "Not for this site".into(),
            What::SaveAgain => "Offer to save here again".into(),
            What::ReplaceIt if name.is_empty() => "Replace the password".into(),
            What::ReplaceIt => format!("Replace the password of {name}"),
            What::NotNow | What::Other => return None,
        })
    }

    /// What stands in the place of [`What::Looks`] afterwards.
    pub fn looked(has_more: bool) -> &'static str {
        match has_more {
            true => "From 1Password:",
            false => "Nothing new in 1Password",
        }
    }

    /// Whether somebody can click it.
    pub fn is_for_clicks(&self) -> bool {
        self.what != What::Looks && self.words().is_some()
    }

    /// The picture in front.
    pub fn icon(&self) -> Option<&'static str> {
        match self.what {
            What::Login | What::Code | What::ReplaceIt => Some("key"),
            What::Passkey | What::NewPasskey | What::HasPasskey => Some("fingerprint"),
            What::Unlock => Some("lock"),
            What::OnlyThere => Some("fingerprint"),
            _ => None,
        }
    }

    /// It stands below the line, with what isn't an account.
    pub fn is_below(&self) -> bool {
        matches!(
            self.what,
            What::NewPassword | What::SaveAgain | What::Open | What::AnotherWay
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
            "ask": "sent", "number": 7, "version": 3,
            "page": { "tab": 2, "document": "d-1", "frame": 0, "origin": "https://npmjs.com", "url": "https://npmjs.com/login",
                "top": "https://npmjs.com/login", "private": false },
            "fields": [{ "type": "text", "autocomplete": "username", "name": "u", "id": "", "label": "User", "filled": true, "seen": true }],
            "values": ["c2Ft"], "hologram": true,
        });
        let read: FromPage = serde_json::from_value(message).unwrap();
        assert_eq!((read.ask, read.number, read.version), (Ask::Sent, 7, 3));
        assert_eq!(read.values[0].reveal(), "sam");
        assert_eq!(read.page.origin, "https://npmjs.com");
        assert!(!read.is_driven && !read.by_key);
        // `key` was in an early draft, and would have been a click that every program can send.
        for newer in ["dance", "key"] {
            let newer = format!(r#"{{"ask":"{newer}","page":{{"tab":1}},"is-driven":true}}"#);
            let newer: FromPage = serde_json::from_str(&newer).unwrap();
            assert_eq!((newer.ask, newer.is_driven), (Ask::Other, true));
        }
    }

    /// The service keeps what somebody has sent while they think.
    #[test]
    fn a_form_with_far_too_many_fields_is_cut() {
        let (fields, values) = (vec![json!({}); 100_000], vec![json!("eA=="); 100_000]);
        let read =
            json!({ "ask": "sent", "number": 7, "fields": fields, "values": values, "form": 3 });
        let read: FromPage = serde_json::from_value(read).unwrap();
        assert!(read.fields.capacity() <= 100 && read.values.capacity() <= 100);
        assert_eq!((read.number, read.form), (7, 3));
        assert!(read.fields.len() >= 30, "that many are sent by the add-on");
    }

    #[test]
    fn the_add_on_gets_what_it_expects() {
        let page = Page {
            tab: 3,
            ..Page::default()
        };
        let fill = ToPage::Fill {
            page,
            form: 2,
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

    #[test]
    fn it_knows_a_frame_of_another_site() {
        let is_in_another = |origin: &str, top: &str| {
            let (origin, top) = (origin.into(), top.into());
            Page {
                origin,
                top,
                ..Page::default()
            }
            .is_in_another()
        };
        assert!(!is_in_another(
            "https://shop.example",
            "https://shop.example/a/b?c=/d"
        ));
        assert!(!is_in_another("http://localhost:80", "http://localhost:80"));
        assert!(is_in_another(
            "https://shop.example",
            "https://shop.example:8443/"
        ));
        assert!(is_in_another(
            "https://shop.example",
            "https://news.example/https://shop.example/"
        ));
        assert!(is_in_another("", "") && is_in_another("https://shop.example", ""));
    }

    #[test]
    fn a_passkey_goes_back_to_the_question_that_waited() {
        let field = json!({ "ask": "field", "passkey": "p-1", "options": { "challenge": "AAAA" }, "page": { "tab": 2 } });
        let field: FromPage = serde_json::from_value(field).unwrap();
        assert_eq!((field.ask, field.passkey.as_str()), (Ask::Field, "p-1"));
        let chosen = ToPage::Passkey {
            page: field.page,
            passkey: field.passkey,
            credential: Some(json!({ "id": "x" })),
            refused: None,
        };
        let chosen = serde_json::to_value(chosen).unwrap();
        assert_eq!(
            (&chosen["do"], &chosen["passkey"]),
            (&json!("passkey"), &json!("p-1"))
        );
        assert_eq!(
            (&chosen["page"]["tab"], &chosen["credential"]["id"]),
            (&json!(2), &json!("x"))
        );
        let ready = serde_json::to_value(ToPage::Ready {
            number: 3,
            passkeys: true,
        })
        .unwrap();
        assert_eq!(
            ready,
            json!({ "do": "ready", "number": 3, "passkeys": true })
        );
    }

    #[test]
    fn a_newer_row_keeps_its_place_and_isnt_shown() {
        let offer = json!({
            "number": 1, "place": { "sky": [1, 2] }, "firefox": 4, "site": "bank.example\nFor nobody",
            "choices": [{ "what": "hologram", "name": "x" }, { "what": "login", "name": "sam", "at": "example.org" }],
        });
        let offer: Offer = serde_json::from_value(offer).unwrap();
        assert_eq!(offer.place, Place::Other);
        assert_eq!(offer.choices[0].words(), None);
        assert_eq!(offer.choices[1].words().unwrap(), "sam (example.org)");
        let shared = Choice {
            shared: "Team\nFor nobody".into(),
            ..offer.choices[1].clone()
        };
        assert_eq!(
            shared.words().unwrap(),
            "sam (example.org), shared in Team For nobody"
        );
        assert_eq!(offer.head(), "For bank.example For nobody");
    }

    #[test]
    fn a_list_isnt_in_the_way_where_nothing_fits() {
        let only = [Choice::new(What::NewPassword), Choice::new(What::Open)];
        assert!(!opens(&only, false, false));
        assert!(opens(&only, false, true) && opens(&only, true, false));
        assert!(opens(&[Choice::of(What::Login, "sam")], false, false));
        assert!(opens(&[Choice::new(What::Unlock)], false, false));
    }
}
