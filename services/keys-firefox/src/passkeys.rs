//! Passkeys: what an authenticator does for a site, for one kind of key, ECDSA with P-256, which every site has to take. The words
//! and the order of the bytes are from "Web Authentication, Level 3" (W3C). `none` is the only attestation: it says nothing about
//! which program made the key.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use p256::elliptic_curve::Generate;
use p256::pkcs8::EncodePublicKey;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// ES256, in the numbers of COSE.
const ES256: i64 = -7;
/// The program that keeps the passkey, for the list of keys at a site. All zeros would be "nobody says".
const AAGUID: [u8; 16] = [0; 16];

const PRESENT: u8 = 0x01;
const VERIFIED: u8 = 0x04;
/// It may be on several computers, and is.
const BACKED_UP: u8 = 0x08 | 0x10;
const HAS_KEY: u8 = 0x40;

pub struct Passkey {
    pub id: Vec<u8>,
    pub site: String,
    pub user: Vec<u8>,
    pub name: String,
    pub key: SigningKey,
}

/// Why a page gets nothing. The page hears only that it was refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    /// A page asks for the key of somebody else.
    OtherSite,
    Unreadable,
    /// It takes no key of this kind.
    Kind,
}

/// The question of a page, as `PublicKeyCredentialCreationOptionsJSON` or `PublicKeyCredentialRequestOptionsJSON`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    pub challenge: String,
    #[serde(default)]
    pub rp_id: Option<String>,
    #[serde(default)]
    pub rp: Option<Site>,
    #[serde(default)]
    pub user: Option<User>,
    #[serde(default)]
    pub pub_key_cred_params: Vec<Kind>,
    #[serde(default)]
    pub allow_credentials: Vec<Known>,
    #[serde(default)]
    pub exclude_credentials: Vec<Known>,
}

#[derive(Debug, Deserialize)]
pub struct Site {
    #[serde(default)]
    pub id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct User {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct Kind {
    pub alg: i64,
}

#[derive(Debug, Deserialize)]
pub struct Known {
    pub id: String,
}

/// `https://login.shop.example:8443`, taken apart. Only what Firefox says about a page goes in here.
fn host(origin: &str) -> Result<&str, Refused> {
    let (scheme, rest) = origin.split_once("://").ok_or(Refused::OtherSite)?;
    let host = rest.split_once(':').map_or(rest, |(host, _)| host);
    match scheme {
        "https" => Ok(host),
        "http" if host == "localhost" => Ok(host),
        _ => Err(Refused::OtherSite),
    }
}

/// Which site a key belongs to: the host of the page or a part of it above, but never one that many share, such as `co.uk`.
pub fn site(origin: &str, wanted: Option<&str>) -> Result<String, Refused> {
    let host = host(origin)?;
    let wanted = wanted.unwrap_or(host).to_ascii_lowercase();
    if wanted == host {
        return Ok(wanted);
    }
    let above = host
        .strip_suffix(&wanted)
        .is_some_and(|rest| rest.ends_with('.'));
    let own = psl::domain_str(host)
        .is_some_and(|own| wanted == own || wanted.ends_with(&format!(".{own}")));
    if above && own {
        Ok(wanted)
    } else {
        Err(Refused::OtherSite)
    }
}

/// What gets signed about the page. A site reads it as JSON, and some compare it byte by byte in this order.
fn client_data(kind: &str, challenge: &str, origin: &str) -> Result<Vec<u8>, Refused> {
    let challenge = BASE64.decode(challenge).map_err(|_| Refused::Unreadable)?;
    let [kind, challenge, origin] = [kind, &BASE64.encode(challenge), origin].map(|one| json!(one));
    Ok(format!(
        r#"{{"type":{kind},"challenge":{challenge},"origin":{origin},"crossOrigin":false}}"#
    )
    .into_bytes())
}

fn about(site: &str, flags: u8) -> Vec<u8> {
    let mut all = Sha256::digest(site).to_vec();
    all.push(flags);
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

/// Makes a passkey for the site, and its answer.
pub fn create(options: &Options, origin: &str) -> Result<(Passkey, Value), Refused> {
    let site = site(
        origin,
        options.rp.as_ref().and_then(|site| site.id.as_deref()),
    )?;
    let user = options.user.as_ref().ok_or(Refused::Unreadable)?;
    let kinds = &options.pub_key_cred_params;
    if !kinds.is_empty() && !kinds.iter().any(|kind| kind.alg == ES256) {
        return Err(Refused::Kind);
    }
    let key = SigningKey::generate();
    let id: [u8; 32] = Sha256::digest(SigningKey::generate().to_bytes()).into();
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
    let mut data = about(&site, PRESENT | VERIFIED | BACKED_UP | HAS_KEY);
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
    let spki = key
        .verifying_key()
        .to_public_key_der()
        .map_err(|_| Refused::Unreadable)?;
    let answer = json!({
        "id": BASE64.encode(id),
        "rawId": BASE64.encode(id),
        "type": "public-key",
        "authenticatorAttachment": "platform",
        "clientExtensionResults": { "credProps": { "rk": true } },
        "response": {
            "clientDataJSON": BASE64.encode(client),
            "attestationObject": BASE64.encode(attestation),
            "authenticatorData": BASE64.encode(data),
            "publicKey": BASE64.encode(spki.as_bytes()),
            "publicKeyAlgorithm": ES256,
            "transports": ["internal", "hybrid"],
        },
    });
    let user_id = BASE64.decode(&user.id).map_err(|_| Refused::Unreadable)?;
    let made = Passkey {
        id: id.to_vec(),
        site,
        user: user_id,
        name: user.name.clone(),
        key,
    };
    Ok((made, answer))
}

/// Which of these a page may use.
pub fn fitting<'a>(
    options: &Options,
    origin: &str,
    all: &'a [Passkey],
) -> Result<Vec<&'a Passkey>, Refused> {
    let site = site(origin, options.rp_id.as_deref())?;
    let allowed = |key: &&Passkey| {
        let allowed = &options.allow_credentials;
        allowed.is_empty()
            || allowed
                .iter()
                .any(|one| BASE64.decode(&one.id).is_ok_and(|id| id == key.id))
    };
    Ok(all
        .iter()
        .filter(|key| key.site == site)
        .filter(allowed)
        .collect())
}

/// Signs in with a passkey.
pub fn get(options: &Options, origin: &str, passkey: &Passkey) -> Result<Value, Refused> {
    if site(origin, options.rp_id.as_deref())? != passkey.site {
        return Err(Refused::OtherSite);
    }
    let client = client_data("webauthn.get", &options.challenge, origin)?;
    let data = about(&passkey.site, PRESENT | VERIFIED | BACKED_UP);
    let signed = [&data[..], &Sha256::digest(&client)].concat();
    let signature: Signature = passkey.key.sign(&signed);
    let id = BASE64.encode(&passkey.id);
    Ok(json!({
        "id": id,
        "rawId": id,
        "type": "public-key",
        "authenticatorAttachment": "platform",
        "clientExtensionResults": {},
        "response": {
            "clientDataJSON": BASE64.encode(client),
            "authenticatorData": BASE64.encode(data),
            "signature": BASE64.encode(signature.to_der().as_bytes()),
            "userHandle": BASE64.encode(&passkey.user),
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
            ("https://mine.github.io", "github.io"),
            ("http://shop.example", "shop.example"),
            ("null", "shop.example"),
            ("moz-extension://abc", "abc"),
        ] {
            assert_eq!(ask(origin, Some(wanted)), None, "{origin} {wanted}");
        }
    }
}
