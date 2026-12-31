//! A made-up website that takes passkeys, for tests. It checks each of them by the steps in the standard (7.1 and 7.2), reads all the bytes
//! by itself, and shares nothing with what made them.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use p256::pkcs8::DecodePublicKey;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub struct Website {
    pub origin: String,
    site: String,
    /// The last question. Each of them is good for one answer.
    challenge: Option<[u8; 32]>,
    asked: u8,
    keys: Vec<Key>,
}

struct Key {
    id: String,
    user: String,
    public: VerifyingKey,
}

type Right<T> = Result<T, &'static str>;

fn is(right: bool, otherwise: &'static str) -> Right<()> {
    if right { Ok(()) } else { Err(otherwise) }
}

/// What the standard calls the start of everything: the site, flags and a counter.
struct Data<'a> {
    flags: u8,
    rest: &'a [u8],
}

const PRESENT_AND_VERIFIED: u8 = 0x05;
const HAS_KEY: u8 = 0x40;
const TRAVELS: u8 = 0x08;
const BACKED_UP: u8 = 0x10;

impl Website {
    pub fn new(origin: &str, site: &str) -> Website {
        Website {
            origin: origin.into(),
            site: site.into(),
            challenge: None,
            asked: 0,
            keys: Vec::new(),
        }
    }

    fn challenge(&mut self) -> String {
        self.asked += 1;
        let new = [self.asked; 32];
        self.challenge = Some(new);
        BASE64.encode(new)
    }

    /// The question for a new passkey of the account with the number 1, 2, 3.
    pub fn wants_one(&mut self, name: &str) -> Value {
        json!({
            "rp": { "id": self.site, "name": "Shop" },
            "user": { "id": BASE64.encode([1, 2, 3]), "name": name, "displayName": "Sam" },
            "challenge": self.challenge(),
            "pubKeyCredParams": [{ "type": "public-key", "alg": -7 }, { "type": "public-key", "alg": -257 }],
            "excludeCredentials": [],
            "authenticatorSelection": { "residentKey": "required", "userVerification": "required" },
            "extensions": {},
        })
    }

    /// The question for a sign-in, with one of these or with any.
    pub fn asks(&mut self, numbers: &[&str]) -> Value {
        let one = |number: &&str| json!({ "type": "public-key", "id": number });
        json!({
            "rpId": self.site,
            "challenge": self.challenge(),
            "allowCredentials": numbers.iter().map(one).collect::<Vec<Value>>(),
            "userVerification": "required",
            "extensions": {},
        })
    }

    /// Checks what the browser has signed about the page, and gives its checksum.
    fn client(&mut self, response: &Value, kind: &str) -> Right<[u8; 32]> {
        let client = bytes(response, "clientDataJSON")?;
        let said: Value = serde_json::from_slice(&client).map_err(|_| "no client data")?;
        is(said["type"] == json!(kind), "it is for something else")?;
        let asked = self.challenge.take().ok_or("nobody has asked")?;
        is(
            said["challenge"] == json!(BASE64.encode(asked)),
            "it is for another question",
        )?;
        is(
            said["origin"] == json!(self.origin),
            "it is for another page",
        )?;
        is(said["crossOrigin"] == json!(false), "it is from a frame")?;
        Ok(Sha256::digest(&client).into())
    }

    fn data<'a>(&self, data: &'a [u8]) -> Right<Data<'a>> {
        is(data.len() >= 37, "too short")?;
        is(
            data[..32] == Sha256::digest(&self.site)[..],
            "it is for another site",
        )?;
        let flags = data[32];
        is(
            flags & PRESENT_AND_VERIFIED == PRESENT_AND_VERIFIED,
            "nobody was there",
        )?;
        is(
            flags & BACKED_UP == 0 || flags & TRAVELS != 0,
            "a copy that can't be",
        )?;
        is(data[33..37] == [0; 4], "it counts")?;
        Ok(Data {
            flags,
            rest: &data[37..],
        })
    }

    pub fn registers(&mut self, credential: &Value) -> Right<()> {
        let response = &credential["response"];
        self.client(response, "webauthn.create")?;
        let attestation = bytes(response, "attestationObject")?;
        // {"fmt": "none", "attStmt": {}, "authData": …}, in the shortest form.
        let start = b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData\x58";
        let rest = attestation
            .strip_prefix(&start[..])
            .ok_or("another attestation")?;
        let (length, data) = rest.split_first().ok_or("nothing in it")?;
        is(data.len() == usize::from(*length), "another length")?;
        is(
            bytes(response, "authenticatorData")? == data,
            "two kinds of data",
        )?;
        let data = self.data(data)?;
        is(data.flags & HAS_KEY != 0 && data.rest.len() > 18, "no key")?;
        let length = usize::from(u16::from_be_bytes([data.rest[16], data.rest[17]]));
        is(
            data.rest.len() == 18 + length + 77,
            "another length of the key",
        )?;
        let (number, cose) = data.rest[18..].split_at(length);
        let id = credential["id"].as_str().ok_or("no number")?;
        is(
            BASE64.encode(number) == id && credential["rawId"] == json!(id),
            "another number",
        )?;
        is(
            cose[..10] == [0xa5, 1, 2, 3, 0x26, 0x20, 1, 0x21, 0x58, 0x20],
            "another kind of key",
        )?;
        let point = [&[4], &cose[10..42], &cose[45..77]].concat();
        let public = VerifyingKey::from_sec1_bytes(&point).map_err(|_| "no point")?;
        let same = VerifyingKey::from_public_key_der(&bytes(response, "publicKey")?);
        is(same.is_ok_and(|same| same == public), "two keys")?;
        is(
            response["publicKeyAlgorithm"] == json!(-7),
            "another kind of key",
        )?;
        is(
            !self.keys.iter().any(|key| key.id == id),
            "it knows this one",
        )?;
        self.keys.push(Key {
            id: id.into(),
            user: BASE64.encode([1, 2, 3]),
            public,
        });
        Ok(())
    }

    /// Who has signed in.
    pub fn signs_in(&mut self, credential: &Value) -> Right<String> {
        let response = &credential["response"];
        let client = self.client(response, "webauthn.get")?;
        let all = bytes(response, "authenticatorData")?;
        let data = self.data(&all)?;
        is(
            data.flags & HAS_KEY == 0 && data.rest.is_empty(),
            "too much",
        )?;
        let known = self
            .keys
            .iter()
            .find(|key| credential["id"] == json!(key.id));
        let known = known.ok_or("it doesn't know this one")?;
        is(
            response["userHandle"] == json!(known.user),
            "somebody else's",
        )?;
        let signature = Signature::from_der(&bytes(response, "signature")?);
        let signature = signature.map_err(|_| "no signature")?;
        let signed = [&all[..], &client].concat();
        let right = known.public.verify(&signed, &signature);
        right.map_err(|_| "it is signed by somebody else")?;
        Ok(known.user.clone())
    }
}

fn bytes(of: &Value, name: &str) -> Right<Vec<u8>> {
    let text = of[name].as_str().ok_or("something is missing")?;
    BASE64.decode(text).map_err(|_| "no Base64")
}
