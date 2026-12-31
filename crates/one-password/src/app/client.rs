//! What the app of 1Password does for a program: it lets it in (`init_client`), does something (`invoke`) and lets it go (`release_client`).
//! Each is one message on a connection of its own.

use super::wire::{Call, Ended};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use doma_keys::one_password::{AtApp, Trouble};
use serde::de::{SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};
use std::fmt;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// What 1Password shows when it asks the owner, beside the name of the program.
const NAME: &str = "Doma Keys";

/// How long somebody waits.
#[derive(Debug, Clone, Copy)]
pub struct Times {
    /// For the owner, who has to click or type a password.
    pub asks: Duration,
    /// After this, the window says that 1Password asks.
    pub waits: Duration,
    /// For everything else.
    pub call: Duration,
}

impl Default for Times {
    fn default() -> Times {
        Times {
            asks: Duration::from_secs(5 * 60),
            waits: Duration::from_secs(1),
            call: Duration::from_secs(60),
        }
    }
}

/// Why something didn't work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Failed {
    /// The permission has ended. The next request needs another one.
    Over,
    Trouble(Trouble),
    /// A sentence of 1Password about this one request. It can have a name of an item in it.
    Said(String),
}

impl From<Failed> for Trouble {
    fn from(why: Failed) -> Trouble {
        match why {
            // [`crate::serve`] makes a question for the service out of it.
            Failed::Over => Trouble::WrongSignIn,
            Failed::Trouble(why) => why,
            Failed::Said(text) => {
                let text = doma_guard::clean(&text, 160);
                Trouble::Other(format!("1Password says: {text}"))
            }
        }
    }
}

pub(super) fn at_app(at: AtApp) -> Failed {
    Failed::Trouble(Trouble::App(at))
}

/// Base64 when it goes there. What comes back is Base64 or a list of numbers, depending on the version of the app.
struct Bytes(Zeroizing<Vec<u8>>);

impl Serialize for Bytes {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let text = Zeroizing::new(BASE64_STANDARD.encode(&*self.0));
        to.serialize_str(&text)
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Bytes, D::Error> {
        struct Either;
        impl<'de> Visitor<'de> for Either {
            type Value = Bytes;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("Base64 or numbers")
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<Bytes, E> {
                let bytes = BASE64_STANDARD
                    .decode(text)
                    .map_err(|_| E::custom("no Base64"));
                Ok(Bytes(Zeroizing::new(bytes?)))
            }

            fn visit_unit<E>(self) -> Result<Bytes, E> {
                Ok(Bytes(Zeroizing::default()))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut all: A) -> Result<Bytes, A::Error> {
                let mut bytes = Zeroizing::new(Vec::new());
                while let Some(byte) = all.next_element()? {
                    if bytes.len() == bytes.capacity() {
                        // By hand, so that the smaller place is wiped.
                        let mut larger =
                            Zeroizing::new(Vec::with_capacity(4096.max(2 * bytes.len())));
                        larger.extend_from_slice(&bytes);
                        bytes = larger;
                    }
                    bytes.push(byte);
                }
                Ok(Bytes(bytes))
            }
        }
        from.deserialize_any(Either)
    }
}

#[derive(Serialize)]
struct Request<'a> {
    kind: &'a str,
    account_name: &'a str,
    payload: Bytes,
}

#[derive(Deserialize)]
struct Answer {
    success: bool,
    #[serde(default = "nothing")]
    payload: Bytes,
}

fn nothing() -> Bytes {
    Bytes(Zeroizing::default())
}

/// Makes a new connection to the app. [`doma_keys::link`] has looked who listens.
pub(super) type Connects<'a> = Box<dyn FnMut() -> Result<UnixStream, Trouble> + Send + 'a>;

pub(super) struct Client<'a> {
    pub connects: Connects<'a>,
    pub stops: Option<&'a UnixStream>,
    pub times: Times,
    /// The name of the account, as the owner has typed it.
    pub account: String,
    /// What the app knows this client by, while it lets it in.
    id: Option<u64>,
}

impl<'a> Client<'a> {
    pub fn new(connects: Connects<'a>, stops: Option<&'a UnixStream>, times: Times) -> Client<'a> {
        Client {
            connects,
            stops,
            times,
            account: String::new(),
            id: None,
        }
    }

    pub fn is_in(&self) -> bool {
        self.id.is_some()
    }

    fn call(
        &mut self,
        kind: &str,
        payload: &Value,
        patience: Duration,
        waits: Option<(Instant, &mut dyn FnMut())>,
    ) -> Result<Zeroizing<Vec<u8>>, Failed> {
        let not_understood = |_| at_app(AtApp::NotUnderstood);
        let payload = serde_json::to_vec(payload).map_err(not_understood)?;
        let request = Request {
            kind,
            account_name: &self.account,
            payload: Bytes(Zeroizing::new(payload)),
        };
        let request = Zeroizing::new(serde_json::to_vec(&request).map_err(not_understood)?);
        let stream = (self.connects)().map_err(Failed::Trouble)?;
        let call = Call {
            stream,
            stops: self.stops,
            until: Instant::now() + patience,
            waits: waits.map(|(at, tell)| (at, tell as &mut dyn FnMut())),
        };
        let answer = call.ask(&request).map_err(|why| match why {
            Ended::Stopped => Failed::Trouble(Trouble::Stopped),
            Ended::Silent => at_app(AtApp::Silent),
            Ended::HungUp => at_app(AtApp::HungUp),
            Ended::Stranger => at_app(AtApp::Stranger("Another program".into())),
            Ended::Nonsense => at_app(AtApp::NotUnderstood),
        })?;
        let answer: Answer = serde_json::from_slice(&answer).map_err(not_understood)?;
        match answer.success {
            true => Ok(answer.payload.0),
            false => Err(what(&answer.payload.0)),
        }
    }

    /// **This brings up the question of 1Password,** so it is only called when somebody may be asked. `waits` is told once it is open.
    pub fn comes_in(&mut self, waits: &mut dyn FnMut()) -> Result<(), Failed> {
        self.id = None;
        let version = env!("CARGO_PKG_VERSION");
        let config = json!({
            "serviceAccountToken": "",
            "programmingLanguage": "Rust",
            "sdkVersion": "0050001",
            "integrationName": NAME,
            "integrationVersion": version,
            "requestLibraryName": "none",
            "requestLibraryVersion": version,
            "os": "linux",
            "osVersion": "0.0.0",
            "architecture": match std::env::consts::ARCH {
                "x86_64" => "amd64",
                "aarch64" => "arm64",
                other => other,
            },
            "account_name": self.account,
        });
        let mut has_waited = false;
        let mut tell = || {
            has_waited = true;
            waits();
        };
        let waits = (
            Instant::now() + self.times.waits,
            &mut tell as &mut dyn FnMut(),
        );
        let id = self.call("init_client", &config, self.times.asks, Some(waits));
        let id = id.map_err(|why| match why {
            // Somebody has closed the question.
            why if has_waited && why == at_app(AtApp::HungUp) => at_app(AtApp::SaidNo),
            // It says so about an account that it doesn't let in at all.
            Failed::Over => at_app(AtApp::NotUnderstood),
            why => why,
        })?;
        // Some write it as a number, and some as a text with it.
        let id = std::str::from_utf8(&id).unwrap_or_default();
        let id = id.trim().trim_matches('"').parse();
        self.id = Some(id.map_err(|_| at_app(AtApp::NotUnderstood))?);
        Ok(())
    }

    pub fn invoke(&mut self, method: &str, parameters: Value) -> Result<Value, Failed> {
        let id = self.id.ok_or(Failed::Over)?;
        let request = json!({
            "invocation": {
                "clientId": id,
                "parameters": { "name": method, "parameters": parameters },
            }
        });
        let answer = self.call("invoke", &request, self.times.call, None);
        let answer = answer.inspect_err(|why| {
            if *why == Failed::Over {
                self.id = None;
            }
        })?;
        // Something that changes nothing on this side answers with nothing.
        if answer.iter().all(u8::is_ascii_whitespace) {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&answer).map_err(|_| at_app(AtApp::NotUnderstood))
    }
}

/// An error of the app: a name with a sentence, or only a sentence. **Most of them have no name,** so the words have to do.
fn what(payload: &[u8]) -> Failed {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Named {
        name: String,
        message: String,
    }
    let named: Named = serde_json::from_slice(payload).unwrap_or_default();
    let text = match named.message.is_empty() {
        true => String::from_utf8_lossy(payload).into_owned(),
        false => named.message,
    };
    let has = |words: &str| text.to_lowercase().contains(words);
    match named.name.as_str() {
        "DesktopSessionExpired" | "AuthExpired" => Failed::Over,
        "RateLimitExceeded" => Failed::Trouble(Trouble::TooMany),
        // After a lock, or if it was started again.
        _ if has("invalid client id") => Failed::Over,
        _ if has("denied authorization") => at_app(AtApp::SaidNo),
        _ if has("account not found") => at_app(AtApp::NoSuchAccount),
        _ => Failed::Said(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_forms_of_an_answer_are_read() {
        for text in [
            r#"{"success":true,"payload":"aGk="}"#,
            r#"{"success":true,"payload":[104,105]}"#,
        ] {
            let answer: Answer = serde_json::from_str(text).unwrap();
            assert_eq!(&**answer.payload.0, b"hi");
        }
        for text in [
            r#"{"success":false,"payload":null}"#,
            r#"{"success":false}"#,
        ] {
            let answer: Answer = serde_json::from_str(text).unwrap();
            assert!(answer.payload.0.is_empty() && !answer.success);
        }
        for text in [
            "",
            "[]",
            r#"{"payload":"aGk="}"#,
            r#"{"success":true,"payload":"!"}"#,
            r#"{"success":true,"payload":[300]}"#,
            r#"{"success":true,"payload":{"a":1}}"#,
        ] {
            assert!(serde_json::from_str::<Answer>(text).is_err(), "{text}");
        }
        let long: Vec<u8> = (0..10_000).map(|at| (at % 256) as u8).collect();
        let text = json!({ "success": true, "payload": long }).to_string();
        let answer: Answer = serde_json::from_str(&text).unwrap();
        assert!(*answer.payload.0 == long);
    }

    #[test]
    fn errors_are_known_by_name_or_by_their_words() {
        let named = |name: &str| format!(r#"{{"name":"{name}","message":"Something."}}"#);
        let sdk = |words: &str| {
            format!(
                "An error occurred when processing SDK request: Error {{ msg: {words}, inner: None }}"
            )
        };
        for (text, meant) in [
            (named("DesktopSessionExpired"), Failed::Over),
            (named("AuthExpired"), Failed::Over),
            ("invalid client id".into(), Failed::Over),
            (
                named("RateLimitExceeded"),
                Failed::Trouble(Trouble::TooMany),
            ),
            (
                sdk("Denied authorization for SDK client"),
                at_app(AtApp::SaidNo),
            ),
            (sdk("Account not found"), at_app(AtApp::NoSuchAccount)),
            (named("Hologram"), Failed::Said("Something.".into())),
            ("Something".into(), Failed::Said("Something".into())),
        ] {
            assert_eq!(what(text.as_bytes()), meant, "{text}");
        }
        let odd = Trouble::from(Failed::Said("a\u{202e}b\n".repeat(200)));
        let text = odd.to_string();
        assert!(
            !text.contains(['\u{202e}', '\n']) && text.len() < 400,
            "{text}"
        );
    }
}
