//! Passkeys: what an authenticator does for a site, for one kind of key, ECDSA with P-256, which every site has to take. The words
//! and the order of the bytes are from "Web Authentication, Level 3" (W3C). `none` is the only attestation: it says nothing about
//! which program made the key.
//!
//! **Whatever isn't for Doma goes on to Firefox** ([`NotOurs`]): a security key, another kind of key, the site of somebody else, a frame of
//! another site. Firefox then asks for a security key or gives the page the right error, as if Doma Keys weren't there. So a page never
//! hears from here why.

#[cfg(any(test, feature = "fake"))]
pub mod site;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use doma_keys::{Passkey, Secret};
use hmac::{Hmac, KeyInit, Mac};
use jiff::Timestamp;
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use p256::elliptic_curve::Generate;
use p256::pkcs8::EncodePublicKey;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::net::IpAddr;
use zeroize::Zeroizing;

/// ES256, in the numbers of COSE.
const ES256: i64 = -7;
/// The program that keeps the passkey, for the list of keys at a site. All zeros is "nobody says".
const AAGUID: [u8; 16] = [0; 16];

const PRESENT: u8 = 0x01;
const VERIFIED: u8 = 0x04;
/// It may be on several computers.
const TRAVELS: u8 = 0x08;
/// It is on another computer already. A site may offer to take the password away then, so this has to be true.
const BACKED_UP: u8 = 0x10;
const HAS_KEY: u8 = 0x40;

/// What a site calls an account, at most.
const LONGEST_USER: usize = 64;

/// Why Firefox gets the question. Only for tests, because nobody else hears it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotOurs {
    /// A page asks for the key of somebody else, or isn't sent encrypted. Firefox says no, or finds out that both sites belong together.
    OtherSite,
    /// Firefox tells the page what is wrong with it.
    Unreadable,
    /// It takes no key of this kind.
    Kind,
    /// It wants one that somebody plugs in.
    SecurityKey,
    /// It needs something that Doma doesn't have, such as a place for data in the key.
    Extension,
}

/// The question of a page, as `PublicKeyCredentialCreationOptionsJSON` or `PublicKeyCredentialRequestOptionsJSON`. Everything in it is the
/// page's own word.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    challenge: String,
    #[serde(default)]
    rp_id: Option<String>,
    #[serde(default)]
    rp: Option<Site>,
    #[serde(default)]
    user: Option<User>,
    #[serde(default)]
    pub_key_cred_params: Vec<Kind>,
    #[serde(default)]
    allow_credentials: Option<Vec<Known>>,
    #[serde(default)]
    exclude_credentials: Option<Vec<Known>>,
    #[serde(default)]
    authenticator_selection: Option<Selection>,
    #[serde(default)]
    extensions: Option<Extensions>,
}

#[derive(Debug, Clone, Deserialize)]
struct Site {
    #[serde(default)]
    id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct User {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    display_name: String,
}

#[derive(Debug, Clone, Deserialize)]
struct Kind {
    alg: i64,
}

#[derive(Debug, Clone, Deserialize)]
struct Known {
    id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Selection {
    #[serde(default)]
    authenticator_attachment: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Extensions {
    cred_props: Option<bool>,
    prf: Option<Prf>,
    large_blob: Option<LargeBlob>,
    enforce_credential_protection_policy: Option<bool>,
    payment: Option<Value>,
}

/// A page gets a secret of its own that only this passkey can work out, for example to encrypt what it keeps.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Prf {
    eval: Option<Inputs>,
    eval_by_credential: Option<BTreeMap<String, Inputs>>,
}

#[derive(Debug, Clone, Deserialize)]
struct Inputs {
    first: String,
    #[serde(default)]
    second: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct LargeBlob {
    support: Option<String>,
}

fn bytes(text: &str) -> Result<Vec<u8>, NotOurs> {
    let text = text.trim_end_matches('=');
    BASE64.decode(text).map_err(|_| NotOurs::Unreadable)
}

/// `https://login.shop.example:8443`, taken apart. Only what Firefox says about a page goes in here.
fn host(origin: &str) -> Result<&str, NotOurs> {
    let (scheme, rest) = origin.split_once("://").ok_or(NotOurs::OtherSite)?;
    let host = rest.split_once(':').map_or(rest, |(host, _)| host);
    // A number isn't a name, and nobody can say to whom it will belong tomorrow.
    let is_a_name = !host.is_empty() && !host.starts_with('[') && host.parse::<IpAddr>().is_err();
    match scheme {
        "https" if is_a_name => Ok(host),
        "http" if host == "localhost" => Ok(host),
        _ => Err(NotOurs::OtherSite),
    }
}

/// Which site a key belongs to: the host of the page or a part of it above, but never one that many share, such as `co.uk`.
pub fn site(origin: &str, wanted: Option<&str>) -> Result<String, NotOurs> {
    let host = host(origin)?;
    let wanted = wanted.unwrap_or(host).to_ascii_lowercase();
    match wanted == host || is_below(host, &wanted) {
        true => Ok(wanted),
        false => Err(NotOurs::OtherSite),
    }
}

/// Whether `host` is a part of `above`, and somebody owns `above`.
fn is_below(host: &str, above: &str) -> bool {
    let below = host.strip_suffix(above);
    let own = psl::domain_str(host);
    below.is_some_and(|rest| rest.ends_with('.'))
        && own.is_some_and(|own| above == own || above.ends_with(&format!(".{own}")))
}

/// Whether a login for this address is for the same people as this site: the same host, or one of the two is a part of the other.
pub fn is_the_same(address: &str, site: &str) -> bool {
    let host = doma_keys::host(address).to_ascii_lowercase();
    let host = host.split_once(':').map_or(&host[..], |(host, _)| host);
    host == site || is_below(host, site) || is_below(site, host)
}

/// What gets signed about the page. A site reads it as JSON, and some compare it byte by byte in this order.
fn client_data(kind: &str, challenge: &str, origin: &str) -> Result<Vec<u8>, NotOurs> {
    let challenge = BASE64.encode(bytes(challenge)?);
    let [kind, challenge, origin] = [kind, &challenge, origin].map(|one| json!(one));
    // `true` would need the address around it, and such a frame goes on to Firefox.
    Ok(format!(
        r#"{{"type":{kind},"challenge":{challenge},"origin":{origin},"crossOrigin":false}}"#
    )
    .into_bytes())
}

fn about(site: &str, flags: u8, is_backed_up: bool) -> Vec<u8> {
    let mut all = Sha256::digest(site).to_vec();
    let backed_up = if is_backed_up { BACKED_UP } else { 0 };
    all.push(PRESENT | VERIFIED | TRAVELS | flags | backed_up);
    // How often it was used. A key on several computers can't count, so it stays at 0.
    all.extend([0; 4]);
    all
}

/// The start of an item in CBOR: its kind and its length.
fn cbor(kind: u8, length: usize) -> Vec<u8> {
    match length {
        0..24 => vec![kind << 5 | length as u8],
        24..256 => vec![kind << 5 | 24, length as u8],
        _ => [vec![kind << 5 | 25], (length as u16).to_be_bytes().to_vec()].concat(),
    }
}

fn hmac(key: &[u8], text: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut hmac = <Hmac<Sha256>>::new_from_slice(key).expect("any length is a key");
    hmac.update(text);
    Zeroizing::new(hmac.finalize().into_bytes().into())
}

/// The secret for these inputs of a page. It comes from the key itself, so both computers of the owner work out the same one. **It can never
/// change:** whatever a page has encrypted with it would be lost.
fn secrets(key: &SigningKey, inputs: &Inputs) -> Result<Value, NotOurs> {
    let number = Zeroizing::new(<[u8; 32]>::from(key.to_bytes()));
    let own = hmac(&number[..], b"os.doma keys, passkey, prf, 1");
    let one = |input: &str| {
        // The standard puts these words in front, so that no page can reach what the owner's system has made with the same key.
        let salt = Sha256::digest([&b"WebAuthn PRF\0"[..], &bytes(input)?].concat());
        Ok(json!(BASE64.encode(&hmac(&own[..], &salt)[..])))
    };
    let mut all = json!({ "first": one(&inputs.first)? });
    if let Some(second) = &inputs.second {
        all["second"] = one(second)?;
    }
    Ok(all)
}

impl Options {
    pub fn read(question: &Value) -> Result<Options, NotOurs> {
        Options::deserialize(question).map_err(|_| NotOurs::Unreadable)
    }

    fn extensions(&self) -> Extensions {
        self.extensions.clone().unwrap_or_default()
    }

    /// The site for which this page may make a passkey here.
    pub fn makes_for(&self, origin: &str) -> Result<String, NotOurs> {
        let wanted = self.rp.as_ref().ok_or(NotOurs::Unreadable)?;
        let site = site(origin, wanted.id.as_deref())?;
        bytes(&self.challenge)?;
        let user = bytes(&self.user.as_ref().ok_or(NotOurs::Unreadable)?.id)?;
        if user.is_empty() || user.len() > LONGEST_USER {
            return Err(NotOurs::Unreadable);
        }
        let kinds = &self.pub_key_cred_params;
        if !kinds.is_empty() && !kinds.iter().any(|kind| kind.alg == ES256) {
            return Err(NotOurs::Kind);
        }
        let selection = self.authenticator_selection.as_ref();
        let attachment = selection.and_then(|one| one.authenticator_attachment.as_deref());
        if attachment == Some("cross-platform") {
            return Err(NotOurs::SecurityKey);
        }
        let wants = self.extensions();
        let blob = wants.large_blob.unwrap_or_default().support;
        let by_credential = wants.prf.and_then(|prf| prf.eval_by_credential);
        if blob.as_deref() == Some("required")
            || wants.enforce_credential_protection_policy == Some(true)
            || wants.payment.is_some()
            || by_credential.is_some()
        {
            return Err(NotOurs::Extension);
        }
        Ok(site)
    }

    /// The site whose passkeys this page may use.
    pub fn signs_in_at(&self, origin: &str) -> Result<String, NotOurs> {
        let site = site(origin, self.rp_id.as_deref())?;
        bytes(&self.challenge)?;
        let wants = self.extensions();
        if wants.payment.is_some() {
            return Err(NotOurs::Extension);
        }
        let by_credential = wants.prf.and_then(|prf| prf.eval_by_credential);
        for number in by_credential.unwrap_or_default().keys() {
            let is_allowed = self.allow_credentials.iter().flatten();
            let number = bytes(number)?;
            if !is_allowed
                .into_iter()
                .any(|one| bytes(&one.id).as_ref() == Ok(&number))
            {
                return Err(NotOurs::Unreadable);
            }
        }
        Ok(site)
    }

    /// What people call the account for which the page wants a passkey. It is only the page's word.
    pub fn account(&self) -> &str {
        let user = self.user.as_ref();
        user.map_or("", |user| match user.name.trim() {
            "" => user.display_name.trim(),
            name => name,
        })
    }

    /// What the site calls that account, as [`Passkey::user`] has it.
    pub fn user(&self) -> String {
        let id = self.user.as_ref().and_then(|user| bytes(&user.id).ok());
        id.map(|id| BASE64.encode(id)).unwrap_or_default()
    }

    /// Whether the page takes this passkey for a sign-in. Without a list, it takes all of its site.
    pub fn takes(&self, number: &str) -> bool {
        let is_any = self.allow_credentials.as_ref().is_none_or(Vec::is_empty);
        is_any || self.names(number)
    }

    /// Whether the page wants this very passkey, among others that it names.
    pub fn names(&self, number: &str) -> bool {
        names(
            self.allow_credentials.as_deref().unwrap_or_default(),
            number,
        )
    }

    /// The page knows this passkey already and doesn't want another one from the same place.
    pub fn knows(&self, number: &str) -> bool {
        names(
            self.exclude_credentials.as_deref().unwrap_or_default(),
            number,
        )
    }
}

fn names(list: &[Known], number: &str) -> bool {
    let number = bytes(number);
    number.is_ok() && list.iter().any(|one| bytes(&one.id) == number)
}

/// Makes a passkey for the site: its number, what gets kept, and the answer for the page. **The page hears of it only once it is on the disk.**
/// `account` is what people call it. It never says that there is a copy elsewhere, because nothing of it has left this computer yet.
pub fn create(
    options: &Options,
    origin: &str,
    account: &str,
) -> Result<(String, Passkey, Value), NotOurs> {
    let site = options.makes_for(origin)?;
    let key = SigningKey::generate();
    let id = <[u8; 32]>::generate();
    let client = client_data("webauthn.create", &options.challenge, origin)?;
    let point = key.verifying_key().to_sec1_point(false);
    // A map in COSE: 1 (kind) = 2, 3 (algorithm) = -7, -1 (curve) = 1, -2 = x, -3 = y.
    let public = [
        &[0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20],
        &point.as_bytes()[1..33],
        &[0x22, 0x58, 0x20],
        &point.as_bytes()[33..],
    ]
    .concat();
    let mut data = about(&site, HAS_KEY, false);
    data.extend(AAGUID);
    data.extend((id.len() as u16).to_be_bytes());
    data.extend(id);
    data.extend(public);
    let attestation = [
        &b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData"[..],
        &cbor(2, data.len()),
        &data,
    ]
    .concat();
    let spki = key.verifying_key().to_public_key_der();
    let spki = spki.map_err(|_| NotOurs::Unreadable)?;

    let wants = options.extensions();
    let mut says = json!({});
    if wants.cred_props == Some(true) {
        says["credProps"] = json!({ "rk": true });
    }
    if wants.large_blob.is_some() {
        says["largeBlob"] = json!({ "supported": false });
    }
    if let Some(prf) = wants.prf {
        says["prf"] = json!({ "enabled": true });
        if let Some(inputs) = prf.eval {
            says["prf"]["results"] = secrets(&key, &inputs)?;
        }
    }
    let number = BASE64.encode(id);
    let answer = json!({
        "id": number,
        "rawId": number,
        "type": "public-key",
        "authenticatorAttachment": "platform",
        "clientExtensionResults": says,
        "response": {
            "clientDataJSON": BASE64.encode(client),
            "attestationObject": BASE64.encode(attestation),
            "authenticatorData": BASE64.encode(data),
            "publicKey": BASE64.encode(spki.as_bytes()),
            "publicKeyAlgorithm": ES256,
            // Not `hybrid`, or the site would look for a phone that has it.
            "transports": ["internal"],
        },
    });
    let private = Zeroizing::new(<[u8; 32]>::from(key.to_bytes()));
    let made = Passkey {
        site,
        user: options.user(),
        name: account.into(),
        key: Secret::from(Zeroizing::new(BASE64.encode(&private[..]))),
        made: Timestamp::now(),
    };
    Ok((number, made, answer))
}

/// Signs in with a passkey.
pub fn get(
    options: &Options,
    origin: &str,
    number: &str,
    passkey: &Passkey,
    is_backed_up: bool,
) -> Result<Value, NotOurs> {
    if options.signs_in_at(origin)? != passkey.site || !options.takes(number) {
        return Err(NotOurs::OtherSite);
    }
    let private = Zeroizing::new(bytes(passkey.key.reveal())?);
    let key = SigningKey::from_slice(&private).map_err(|_| NotOurs::Unreadable)?;
    let client = client_data("webauthn.get", &options.challenge, origin)?;
    let data = about(&passkey.site, 0, is_backed_up);
    let signed = [&data[..], &Sha256::digest(&client)].concat();
    let signature: Signature = key.sign(&signed);

    let mut says = json!({});
    if let Some(prf) = options.extensions().prf {
        let own = |(id, inputs): (String, Inputs)| (bytes(&id) == bytes(number)).then_some(inputs);
        let own = prf.eval_by_credential.into_iter().flatten().find_map(own);
        says["prf"] = json!({});
        if let Some(inputs) = own.or(prf.eval) {
            says["prf"]["results"] = secrets(&key, &inputs)?;
        }
    }
    Ok(json!({
        "id": number,
        "rawId": number,
        "type": "public-key",
        "authenticatorAttachment": "platform",
        "clientExtensionResults": says,
        "response": {
            "clientDataJSON": BASE64.encode(client),
            "authenticatorData": BASE64.encode(data),
            "signature": BASE64.encode(signature.to_der().as_bytes()),
            "userHandle": passkey.user,
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_only_gets_its_own_keys() {
        let ask = |origin: &str, wanted: Option<&str>| site(origin, wanted).ok();
        let some = |site: &str| Some(site.to_owned());
        assert_eq!(
            ask("https://login.shop.example", None),
            some("login.shop.example")
        );
        assert_eq!(
            ask("https://login.shop.example:8443", Some("shop.example")),
            some("shop.example")
        );
        assert_eq!(
            ask("http://localhost:8080", Some("localhost")),
            some("localhost")
        );
        for (origin, wanted) in [
            ("https://evil.example", "shop.example"),
            ("https://evilshop.example", "shop.example"),
            ("https://shop.co.uk", "co.uk"),
            ("https://shop.example", "login.shop.example"),
            ("https://shop.example", "example"),
            ("https://shop.example", ""),
            ("https://mine.github.io", "github.io"),
            ("http://shop.example", "shop.example"),
            ("https://10.0.0.4", "10.0.0.4"),
            ("https://10.0.0.4", "0.0.4"),
            ("https://[::1]:8443", "["),
            ("https://", ""),
            ("null", "shop.example"),
            ("", ""),
            ("moz-extension://abc", "abc"),
        ] {
            assert_eq!(ask(origin, Some(wanted)), None, "{origin} {wanted}");
        }
    }

    #[test]
    fn a_login_gets_the_passkey_of_its_own_site() {
        for (address, site) in [
            ("https://shop.example/login", "shop.example"),
            ("https://login.Shop.example:8443", "shop.example"),
            ("shop.example", "login.shop.example"),
            ("http://localhost:8080/x", "localhost"),
        ] {
            assert!(is_the_same(address, site), "{address} {site}");
        }
        for (address, site) in [
            ("https://evilshop.example", "shop.example"),
            ("https://co.uk", "shop.co.uk"),
            ("https://github.io", "mine.github.io"),
            ("https://yours.github.io", "mine.github.io"),
            ("", "shop.example"),
            ("example", "shop.example"),
        ] {
            assert!(!is_the_same(address, site), "{address} {site}");
        }
    }

    fn shop() -> site::Website {
        site::Website::new("https://login.shop.example", "shop.example")
    }

    fn read(question: Value) -> Options {
        Options::read(&question).unwrap()
    }

    #[test]
    fn a_website_takes_what_was_made() {
        let mut shop = shop();
        let origin = shop.origin.clone();
        let question = read(shop.wants_one("sam"));
        assert_eq!(
            (question.account(), question.user().as_str()),
            ("sam", "AQID")
        );
        let (number, passkey, answer) = create(&question, &origin, "sam").unwrap();
        shop.registers(&answer).unwrap();
        assert_eq!(
            (passkey.site.as_str(), passkey.name.as_str()),
            ("shop.example", "sam")
        );
        assert!(!format!("{passkey:?}").contains(passkey.key.reveal()));

        let question = read(shop.asks(&[]));
        let answer = get(&question, &origin, &number, &passkey, true).unwrap();
        assert_eq!(shop.signs_in(&answer).unwrap(), "AQID");
        // Another page has it, and wants to sign in with it here.
        let elsewhere = read(shop.asks(&[]));
        let other = get(&elsewhere, "https://news.example", &number, &passkey, true);
        assert_eq!(other.unwrap_err(), NotOurs::OtherSite);
        let other = Passkey {
            site: "login.shop.example".into(),
            ..passkey.clone()
        };
        let other = get(&elsewhere, &origin, &number, &other, true);
        assert_eq!(other.unwrap_err(), NotOurs::OtherSite);
        // The same answer again is worth nothing.
        shop.asks(&[]);
        assert!(shop.signs_in(&answer).is_err());
        // Nor one that somebody has changed.
        let question = read(shop.asks(&[]));
        let mut answer = get(&question, &origin, &number, &passkey, true).unwrap();
        let mut data = bytes(answer["response"]["authenticatorData"].as_str().unwrap()).unwrap();
        data[32] ^= BACKED_UP;
        answer["response"]["authenticatorData"] = json!(BASE64.encode(data));
        assert_eq!(shop.signs_in(&answer), Err("it is signed by somebody else"));
    }

    #[test]
    fn a_site_hears_whether_it_is_on_another_computer() {
        let mut shop = shop();
        let flags = |answer: &Value| {
            let data = answer["response"]["authenticatorData"].as_str();
            bytes(data.unwrap()).unwrap()[32]
        };
        let question = read(shop.wants_one("sam"));
        let (number, passkey, answer) = create(&question, &shop.origin, "sam").unwrap();
        assert_eq!(flags(&answer), 0x4d);
        let question = read(shop.asks(&[]));
        for (is_backed_up, says) in [(true, 0x1d), (false, 0x0d)] {
            let answer = get(&question, &shop.origin, &number, &passkey, is_backed_up).unwrap();
            assert_eq!(flags(&answer), says);
        }
    }

    #[test]
    fn what_doma_doesnt_have_goes_on_to_firefox() {
        let mut shop = shop();
        let origin = shop.origin.clone();
        let mut makes = |path: &str, value: Value, why: NotOurs| {
            let mut question = shop.wants_one("sam");
            *question.pointer_mut(path).unwrap() = value.clone();
            let answer = Options::read(&question).and_then(|one| one.makes_for(&origin));
            assert_eq!(answer, Err(why), "{path} {value}");
        };
        makes("/rp/id", json!("bank.example"), NotOurs::OtherSite);
        makes(
            "/pubKeyCredParams",
            json!([{ "type": "public-key", "alg": -257 }]),
            NotOurs::Kind,
        );
        makes("/user/id", json!(""), NotOurs::Unreadable);
        makes(
            "/user/id",
            json!(BASE64.encode([7; 65])),
            NotOurs::Unreadable,
        );
        makes("/challenge", json!("not Base64"), NotOurs::Unreadable);
        makes("/challenge", json!({ "a": 1 }), NotOurs::Unreadable);
        let key = json!({ "authenticatorAttachment": "cross-platform" });
        makes("/authenticatorSelection", key, NotOurs::SecurityKey);
        let secrets = json!({ "prf": { "evalByCredential": { "AQID": { "first": "AQ" } } } });
        makes("/extensions", secrets, NotOurs::Extension);
        makes(
            "/extensions",
            json!({ "largeBlob": { "support": "required" } }),
            NotOurs::Extension,
        );
        makes(
            "/extensions",
            json!({ "payment": { "isPayment": true } }),
            NotOurs::Extension,
        );

        let mut question = shop.asks(&["AQID"]);
        for (number, fits) in [("AQID", true), ("BAUG", false), ("", false), ("?", false)] {
            question["extensions"]["prf"] =
                json!({ "evalByCredential": { number: { "first": "AQ" } } });
            let answer = read(question.clone()).signs_in_at(&origin);
            assert_eq!(answer.is_ok(), fits, "{number}");
        }
    }

    #[test]
    fn a_page_gets_the_same_secret_each_time_and_on_each_computer() {
        let passkey = Passkey {
            site: "shop.example".into(),
            user: "AQID".into(),
            name: "sam".into(),
            key: Secret::new(BASE64.encode([7; 32])),
            made: Timestamp::UNIX_EPOCH,
        };
        let mut shop = shop();
        let mut secret = |prf: Value| {
            let mut question = shop.asks(&["AQID", "BAUG"]);
            question["extensions"] = json!({ "prf": prf });
            let question = read(question);
            let answer = get(&question, &shop.origin, "AQID", &passkey, true).unwrap();
            answer["clientExtensionResults"]["prf"].clone()
        };
        let one = secret(
            json!({ "eval": { "first": BASE64.encode("a"), "second": BASE64.encode("b") } }),
        );
        // **These never change.** Whatever a page has encrypted with them would be lost.
        assert_eq!(
            one["results"]["first"],
            json!("8ODkuUbyp9IP-1EIohwBlZkZ_fGuG7Ysd2eEisanwwo")
        );
        assert_eq!(
            one["results"]["second"],
            json!("bHjzhCFj-l3oKdwaq4NlUpW8TXm03uVpLvemFlvuRzA")
        );
        let own = json!({ "first": BASE64.encode("b") });
        let other =
            json!({ "eval": { "first": BASE64.encode("a") }, "evalByCredential": { "AQID": own } });
        let other = secret(other);
        assert_eq!(
            other["results"],
            json!({ "first": one["results"]["second"] })
        );
        assert_eq!(secret(json!({})), json!({}));
    }

    #[test]
    fn a_page_hears_what_a_new_one_can_do() {
        let mut shop = shop();
        let mut question = shop.wants_one("sam");
        question["extensions"] = json!({ "credProps": true, "largeBlob": { "support": "preferred" },
            "prf": { "eval": { "first": "AQ" } } });
        let (number, passkey, answer) = create(&read(question), &shop.origin, "sam").unwrap();
        let says = &answer["clientExtensionResults"];
        assert_eq!(says["credProps"], json!({ "rk": true }));
        assert_eq!(says["largeBlob"], json!({ "supported": false }));
        assert_eq!(says["prf"]["enabled"], json!(true));
        let mut question = shop.asks(&[]);
        question["extensions"] = json!({ "prf": { "eval": { "first": "AQ" } } });
        let again = get(&read(question), &shop.origin, &number, &passkey, true).unwrap();
        assert_eq!(
            again["clientExtensionResults"]["prf"]["results"],
            says["prf"]["results"]
        );
        // Who asks for nothing hears nothing.
        let plain = read(shop.wants_one("sam"));
        let (_, _, answer) = create(&plain, &shop.origin, "sam").unwrap();
        assert_eq!(answer["clientExtensionResults"], json!({}));
    }

    #[test]
    fn it_knows_which_ones_a_page_means() {
        let mut shop = shop();
        let all = read(shop.asks(&[]));
        assert!(all.takes("AQID") && !all.names("AQID"));
        let one = read(shop.asks(&["AQID", "BAUG"]));
        assert!(one.takes("AQID") && one.takes("BAUG=") && !one.takes("BwgJ") && !one.takes("?"));
        let mut new = shop.wants_one("sam");
        assert!(!read(new.clone()).knows("AQID"));
        new["excludeCredentials"] = json!([{ "type": "public-key", "id": "AQID" }]);
        assert!(read(new.clone()).knows("AQID") && !read(new.clone()).knows("BAUG"));
        // Some pages write that there is none.
        new["excludeCredentials"] = json!(null);
        assert!(!read(new).knows("AQID"));
    }
}
