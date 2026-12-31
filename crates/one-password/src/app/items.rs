//! How the app of 1Password writes an item, and how a change of ours gets into it.
//!
//! **What isn't understood stays as it is:** an item that goes back is the very JSON that has come, with only those values changed that Doma was
//! told to change. So whatever a newer app writes in there comes back to it.

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use doma_keys::one_password::{At, Draft, Item, Key, MARK, Piece, Put, Sort};
use doma_keys::{Id, Secret};
use jiff::Timestamp;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// How `op` calls these. Both ways have to give the same entry.
const CATEGORIES: [(&str, &str); 23] = [
    ("Login", "LOGIN"),
    ("SecureNote", "SECURE_NOTE"),
    ("CreditCard", "CREDIT_CARD"),
    ("CryptoWallet", "CRYPTO_WALLET"),
    ("Identity", "IDENTITY"),
    ("Password", "PASSWORD"),
    ("Document", "DOCUMENT"),
    ("ApiCredentials", "API_CREDENTIAL"),
    ("BankAccount", "BANK_ACCOUNT"),
    ("Database", "DATABASE"),
    ("DriverLicense", "DRIVER_LICENSE"),
    ("Email", "EMAIL_ACCOUNT"),
    ("MedicalRecord", "MEDICAL_RECORD"),
    ("Membership", "MEMBERSHIP"),
    ("OutdoorLicense", "OUTDOOR_LICENSE"),
    ("Passport", "PASSPORT"),
    ("Rewards", "REWARD_PROGRAM"),
    ("Router", "WIRELESS_ROUTER"),
    ("Server", "SERVER"),
    ("SshKey", "SSH_KEY"),
    ("SocialSecurityNumber", "SOCIAL_SECURITY_NUMBER"),
    ("SoftwareLicense", "SOFTWARE_LICENSE"),
    ("Person", "PERSON"),
];

/// The note is no field for the app, and it is one for `op`, with this number.
const NOTE: &str = "notesPlain";

pub(super) fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or_default()
}

pub(super) fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    let list = value.get(name).and_then(Value::as_array);
    list.map_or(&[], Vec::as_slice)
}

pub(super) fn time(value: &Value, name: &str) -> Option<Timestamp> {
    text(value, name).parse().ok()
}

/// The version of an item. The app says it only here and not in its list.
pub(super) fn version(item: &Value) -> Option<u64> {
    item.get("version")?.as_u64().filter(|version| *version > 0)
}

/// A field for which the app has no value, or one in a form that Doma can't use. There is another way to ask for it: by an address.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unsaid {
    /// Its number, for the values of [`item`].
    pub field: String,
    pub address: String,
    /// Without it, the item is no use at all.
    pub is_needed: bool,
}

/// Which fields of this item have to be asked for once more.
pub(super) fn unsaid(item: &Value) -> Vec<Unsaid> {
    let of = |field: &Value| {
        let kind = text(field, "fieldType");
        let is_key = kind == "SshKey";
        let is_empty = text(field, "value").is_empty();
        if !(is_key && !is_empty || kind == "Unsupported" && is_empty) {
            return None;
        }
        // Numbers of 1Password, and so they fit into an address. Everything else could mean something else in there.
        let fits = |part: &str| {
            let mut letters = part.bytes();
            !part.is_empty() && letters.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        };
        let own = text(field, "id");
        let section = Some(text(field, "sectionId")).filter(|section| fits(section));
        let parts = [
            Some(text(item, "vaultId")),
            Some(text(item, "id")),
            section,
            Some(own),
        ];
        let parts: Vec<&str> = parts.into_iter().flatten().collect();
        let end = if is_key { "?ssh-format=openssh" } else { "" };
        parts.iter().all(|part| fits(part)).then(|| Unsaid {
            field: own.into(),
            address: format!("op://{}{end}", parts.join("/")),
            is_needed: is_key,
        })
    };
    list(item, "fields").iter().filter_map(of).collect()
}

/// An item of the app in the words of Doma. `said` has the values of [`unsaid`] fields. `None` if it can't be one.
pub(super) fn item(json: &Value, vault: &str, said: &BTreeMap<String, Secret>) -> Option<Item> {
    let category = text(json, "category");
    let known = CATEGORIES.iter().find(|(own, _)| *own == category);
    let is_login = ["Login", "Password"].contains(&category);
    let sections = list(json, "sections").iter();
    let sections: BTreeMap<&str, &str> = sections
        .map(|section| (text(section, "id"), text(section, "title")))
        .collect();
    let mut pieces = Vec::new();
    for field in list(json, "fields") {
        let (id, kind, value) = (
            text(field, "id"),
            text(field, "fieldType"),
            text(field, "value"),
        );
        let sort = match (kind, id) {
            ("Text", "username") if is_login => Sort::User,
            ("Concealed", "password") if is_login => Sort::Password,
            ("Concealed" | "CreditCardNumber", _) => Sort::Hidden,
            ("Text" | "CreditCardType" | "Phone" | "Url" | "Email" | "Reference" | "Menu", _) => {
                Sort::Text
            }
            ("Totp", _) => Sort::Code,
            ("Date", _) => Sort::Day,
            ("MonthYear", _) => Sort::Month,
            ("Address", _) => Sort::Address,
            ("SshKey", _) => Sort::PrivateKey,
            _ => Sort::Other,
        };
        let value = match sort {
            Sort::PrivateKey => said.get(id).cloned(),
            Sort::Other => said.get(id).cloned().or_else(|| {
                // Empty can mean that there is something which the app can't show.
                Some(Secret::new(value)).filter(|value| !value.is_empty())
            }),
            Sort::Address if value.trim().is_empty() => Some(Secret::new(address(field))),
            _ => Some(Secret::new(value)),
        };
        // A card that somebody has changed in the app: it can be read by its address, and still not changed.
        let sort = match &value {
            Some(value) if sort == Sort::Other && is_month(value.reveal()) => Sort::Month,
            _ => sort,
        };
        pieces.push(Piece {
            id: id.into(),
            section: sections
                .get(text(field, "sectionId"))
                .copied()
                .unwrap_or_default()
                .into(),
            label: text(field, "title").into(),
            sort,
            value,
        });
        let public = field.pointer("/details/content/publicKey");
        if let (Sort::PrivateKey, Some(public)) = (sort, public.and_then(Value::as_str)) {
            pieces.push(Piece {
                id: "public_key".into(),
                section: String::new(),
                label: "public key".into(),
                sort: Sort::PublicKey,
                value: Some(Secret::new(public)),
            });
        }
    }
    pieces.push(Piece {
        id: NOTE.into(),
        section: String::new(),
        label: NOTE.into(),
        sort: Sort::Note,
        value: Some(Secret::new(text(json, "notes"))),
    });
    let files = list(json, "files").iter();
    let files = files.filter_map(|file| file.get("attributes"));
    let files = files.chain(json.get("document").filter(|file| file.is_object()));
    let strings = |name: &str| {
        let all = list(json, name).iter().filter_map(Value::as_str);
        all.map(str::to_owned).collect()
    };
    Some(Item {
        key: Key::new(text(json, "vaultId"), text(json, "id"))?,
        version: version(json)?,
        made: time(json, "createdAt")?,
        changed: time(json, "updatedAt")?,
        is_archived: false,
        is_favorite: false,
        is_from_app: true,
        vault: vault.into(),
        category: known.map_or("CUSTOM", |(_, name)| name).into(),
        title: text(json, "title").into(),
        websites: list(json, "websites")
            .iter()
            .map(|site| text(site, "url").to_owned())
            .filter(|site| !site.is_empty())
            .collect(),
        tags: strings("tags"),
        pieces,
        // The app says nothing about earlier passwords.
        earlier: Vec::new(),
        files: files.map(|file| text(file, "name").to_owned()).collect(),
    })
}

fn is_month(text: &str) -> bool {
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    text.split_once('/').is_some_and(|(month, year)| {
        month.len() == 2 && year.len() == 4 && is_number(month) && is_number(year)
    })
}

/// One line for people, as `op` has it.
fn address(field: &Value) -> String {
    let Some(parts) = field.pointer("/details/content") else {
        return String::new();
    };
    let parts = ["street", "city", "zip", "state", "country"].map(|name| text(parts, name));
    let parts = parts.into_iter().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(", ")
}

/// Puts these values into an item. `false` if there is one that has no place in it.
///
/// **Not the main website:** the app keeps the old one beside the new one, and shows both when somebody edits the item.
pub(super) fn change(item: &mut Value, puts: &[Put]) -> bool {
    puts.iter().all(|put| {
        let value = put.value.as_ref().map(Secret::reveal).unwrap_or_default();
        match &put.at {
            At::Title => set(item, "title", json!(value)),
            At::Tags => set(item, "tags", json!(value.lines().collect::<Vec<_>>())),
            At::Piece(id) if id == NOTE => set(item, "notes", json!(value)),
            At::Piece(id) => piece(item, id, put.sort, value),
            At::New(name) => new(item, name, put.sort, value),
            At::Website => false,
        }
    })
}

fn set(item: &mut Value, name: &str, value: Value) -> bool {
    let item = item.as_object_mut();
    item.map(|item| item.insert(name.into(), value)).is_some()
}

fn fields(item: &mut Value) -> Option<&mut Vec<Value>> {
    let item = item.as_object_mut()?;
    let fields = item.entry("fields").or_insert_with(|| json!([]));
    fields.as_array_mut()
}

fn piece(item: &mut Value, id: &str, sort: Sort, value: &str) -> bool {
    let Some(fields) = fields(item) else {
        return false;
    };
    let mut at = fields
        .iter()
        .enumerate()
        .filter(|(_, field)| text(field, "id") == id);
    let (first, second) = (at.next().map(|(at, _)| at), at.next());
    match first {
        // Two with one number, and nobody can say which one is meant.
        Some(_) if second.is_some() => false,
        // An empty day or code is none. An empty text can be there.
        Some(at)
            if value.is_empty()
                && !matches!(
                    sort,
                    Sort::User | Sort::Password | Sort::Hidden | Sort::Text
                ) =>
        {
            fields.remove(at);
            true
        }
        Some(at) => {
            let field = &mut fields[at];
            // The digits of this moment, and what else belongs to the old value.
            if let Some(field) = field.as_object_mut() {
                field.remove("details");
            }
            set(field, "value", json!(value))
        }
        // The three of a login are only there if they have a value.
        None => {
            if !value.is_empty() {
                fields.push(field(id, id, sort, None, value));
            }
            true
        }
    }
}

fn new(item: &mut Value, name: &str, sort: Sort, value: &str) -> bool {
    if value.is_empty() {
        return true;
    }
    let (section, label) = match name.split_once('/') {
        Some((section, label)) if !section.is_empty() && !label.is_empty() => (section, label),
        _ => ("", name),
    };
    let number = number(&[text(item, "id"), name]);
    let of_section = match section {
        "" => None,
        section => {
            let known = list(item, "sections").iter();
            let mut known = known.filter(|one| text(one, "title") == section);
            let known = known.next().map(|one| text(one, "id").to_owned());
            let id = known.unwrap_or_else(|| {
                let id = self::number(&[text(item, "id"), "section", section]);
                let own = json!({ "id": id, "title": section });
                let sections = item.as_object_mut();
                let sections =
                    sections.map(|item| item.entry("sections").or_insert_with(|| json!([])));
                if let Some(sections) = sections.and_then(Value::as_array_mut) {
                    sections.push(own);
                }
                id
            });
            Some(id)
        }
    };
    let Some(fields) = fields(item) else {
        return false;
    };
    fields.push(field(&number, label, sort, of_section, value));
    true
}

/// 26 letters and digits, as 1Password makes them. Always the same for the same field, so that a second try makes no second one.
fn number(parts: &[&str]) -> String {
    let sum = Sha256::digest(format!("os.doma field\n{}", parts.join("\n")));
    let text = BASE64_URL_SAFE_NO_PAD.encode(sum).to_ascii_lowercase();
    let letters = text.chars().filter(char::is_ascii_alphanumeric);
    letters.chain(std::iter::repeat('0')).take(26).collect()
}

fn field(id: &str, title: &str, sort: Sort, section: Option<String>, value: &str) -> Value {
    let kind = match sort {
        Sort::Password | Sort::Hidden => "Concealed",
        Sort::Code => "Totp",
        Sort::Day => "Date",
        Sort::Month => "MonthYear",
        _ => "Text",
    };
    let mut field = json!({ "id": id, "title": title, "fieldType": kind, "value": value });
    if let (Some(section), Some(field)) = (section, field.as_object_mut()) {
        // Without one, the app puts it into a section without a name.
        field.insert("sectionId".into(), json!(section));
    }
    field
}

/// A login for the app that isn't there yet.
pub(super) fn draft(vault: &str, mark: &Id, draft: &Draft) -> Value {
    let mut item = Map::new();
    item.insert("category".into(), json!("Login"));
    item.insert("vaultId".into(), json!(vault));
    item.insert("title".into(), json!(draft.title));
    item.insert("tags".into(), json!(draft.tags));
    let websites = draft.websites.iter().map(
        |url| json!({ "url": url, "label": "website", "autofillBehavior": "AnywhereOnWebsite" }),
    );
    item.insert("websites".into(), websites.collect());
    let mut item = Value::Object(item);
    for one in &draft.pieces {
        let value = one.value.as_ref().map(Secret::reveal).unwrap_or_default();
        match one.sort {
            Sort::User => piece(&mut item, "username", one.sort, value),
            Sort::Password => piece(&mut item, "password", one.sort, value),
            Sort::Note => set(&mut item, "notes", json!(value)),
            sort => new(&mut item, &one.label, sort, value),
        };
    }
    new(&mut item, MARK, Sort::Text, mark.as_str());
    item
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login() -> Value {
        json!({
            "id": "i1", "title": "Shop", "category": "Login", "vaultId": "v1",
            "fields": [
                { "id": "username", "title": "username", "fieldType": "Text", "value": "sam" },
                { "id": "password", "title": "password", "fieldType": "Concealed", "value": "one" },
                { "id": "c1", "title": "code", "sectionId": "add more", "fieldType": "Totp",
                  "value": "otpauth://totp/a?secret=JBSWY3DP",
                  "details": { "type": "Otp", "content": { "code": "123456" } } },
                { "id": "c2", "title": "PIN", "sectionId": "s1", "fieldType": "Concealed", "value": "77",
                  "hologram": 3 },
            ],
            "sections": [{ "id": "add more", "title": "" }, { "id": "s1", "title": "Card" }],
            "notes": "quiet", "tags": ["home"],
            "websites": [
                { "url": "https://shop.example", "label": "website", "autofillBehavior": "ExactDomain" },
                { "url": "https://two.example", "label": "", "autofillBehavior": "Never" },
            ],
            "version": 3, "files": [{ "attributes": { "name": "plan.pdf", "id": "f", "size": 3 },
                                      "sectionId": "s1", "fieldId": "x" }],
            "document": null,
            "createdAt": "2025-07-14T20:06:30.000Z", "updatedAt": "2025-12-24T13:29:23Z",
            "newer": { "than": "Doma" },
        })
    }

    fn put(at: At, sort: Sort, value: &str) -> Put {
        let value = Some(Secret::new(value)).filter(|value| !value.is_empty());
        Put { at, sort, value }
    }

    #[test]
    fn an_item_is_read() {
        let item = item(&login(), "Personal", &BTreeMap::new()).unwrap();
        assert_eq!((item.version, item.category.as_str()), (3, "LOGIN"));
        assert_eq!(
            item.websites,
            ["https://shop.example", "https://two.example"]
        );
        assert_eq!((item.files.len(), item.tags.len()), (1, 1));
        let pieces = item.pieces.iter().map(|piece| {
            let value = piece.value.as_ref().unwrap().reveal();
            (piece.section.as_str(), piece.sort, value)
        });
        let pieces = pieces.collect::<Vec<_>>();
        assert_eq!(
            pieces[..2],
            [("", Sort::User, "sam"), ("", Sort::Password, "one")]
        );
        assert_eq!(pieces[2].1, Sort::Code);
        assert_eq!(
            pieces[3..],
            [("Card", Sort::Hidden, "77"), ("", Sort::Note, "quiet")]
        );
    }

    #[test]
    fn what_no_item_can_be_is_none() {
        for (name, value) in [
            ("version", json!(0)),
            ("version", json!("3")),
            ("id", json!("../x")),
            ("vaultId", json!("")),
            ("updatedAt", json!("yesterday")),
        ] {
            let mut odd = login();
            odd[name] = value;
            assert!(item(&odd, "", &BTreeMap::new()).is_none(), "{name}");
        }
        assert!(item(&json!([]), "", &BTreeMap::new()).is_none());
    }

    #[test]
    fn a_change_touches_nothing_else() {
        let mut own = login();
        let puts = [
            put(At::Piece("password".into()), Sort::Password, "two"),
            put(At::Piece("c2".into()), Sort::Hidden, "78"),
            put(At::Piece(NOTE.into()), Sort::Note, "loud"),
            put(At::Title, Sort::Text, "The shop"),
        ];
        assert!(change(&mut own, &puts));
        let mut meant = login();
        meant["fields"][1]["value"] = json!("two");
        meant["fields"][3]["value"] = json!("78");
        meant["notes"] = json!("loud");
        meant["title"] = json!("The shop");
        assert_eq!(own, meant, "what nobody here knows is still in there");
        assert!(!change(
            &mut own,
            &[put(At::Website, Sort::Text, "https://evil.example")]
        ));
        assert_eq!(own, meant);
    }

    #[test]
    fn new_fields_find_their_section_and_a_second_try_makes_the_same() {
        let mut own = login();
        let puts = [
            put(At::New("Card/Name".into()), Sort::Text, "Sam"),
            put(At::New("Other/Day".into()), Sort::Day, "2027-01-11"),
            put(At::New("one-time password".into()), Sort::Code, "JBSWY3DP"),
        ];
        assert!(change(&mut own, &puts));
        let fields = list(&own, "fields");
        assert_eq!(text(&fields[4], "sectionId"), "s1");
        assert_eq!(
            (text(&fields[5], "fieldType"), list(&own, "sections").len()),
            ("Date", 3)
        );
        assert_eq!(
            text(&fields[5], "sectionId"),
            text(&list(&own, "sections")[2], "id")
        );
        assert!(fields[6].get("sectionId").is_none() && text(&fields[6], "id").len() == 26);
        let mut again = login();
        assert!(change(&mut again, &puts) && again == own);
        // Two fields with one number.
        let double = own["fields"][3].clone();
        own["fields"].as_array_mut().unwrap().push(double);
        assert!(!change(
            &mut own,
            &[put(At::Piece("c2".into()), Sort::Hidden, "1")]
        ));
    }

    #[test]
    fn what_goes_away_is_empty_or_gone() {
        let mut own = login();
        let puts = [
            put(At::Piece("username".into()), Sort::User, ""),
            put(At::Piece("c1".into()), Sort::Code, ""),
            put(At::Piece("never-there".into()), Sort::Hidden, ""),
        ];
        assert!(change(&mut own, &puts));
        let fields = list(&own, "fields");
        assert_eq!((fields.len(), text(&fields[0], "value")), (3, ""));
    }

    #[test]
    fn what_the_app_does_not_say_has_an_address() {
        let mut own = login();
        own["fields"] = json!([
            { "id": "private_key", "title": "private key", "fieldType": "SshKey", "value": "-----BEGIN PRIVATE KEY",
              "details": { "type": "SshKey", "content": { "publicKey": "ssh-ed25519 AAAA", "fingerprint": "", "keyType": "" } } },
            { "id": "expiry", "title": "expiry date", "sectionId": "s1", "fieldType": "Unsupported", "value": "" },
            { "id": "a?attribute=otp", "title": "", "fieldType": "Unsupported", "value": "" },
            { "id": "other", "title": "", "fieldType": "Hologram", "value": "x" },
        ]);
        let all = unsaid(&own);
        let addresses: Vec<&str> = all.iter().map(|one| one.address.as_str()).collect();
        assert_eq!(
            addresses,
            [
                "op://v1/i1/private_key?ssh-format=openssh",
                "op://v1/i1/s1/expiry"
            ]
        );
        assert_eq!((all[0].is_needed, all[1].is_needed), (true, false));
        let said = [("private_key", "OPENSSH"), ("expiry", "02/2030")];
        let said = said.map(|(id, text)| (id.to_owned(), Secret::new(text)));
        let read = item(&own, "", &said.into()).unwrap();
        let sorts: Vec<Sort> = read.pieces.iter().map(|piece| piece.sort).collect();
        assert_eq!(
            sorts,
            [
                Sort::PrivateKey,
                Sort::PublicKey,
                Sort::Month,
                Sort::Other,
                Sort::Other,
                Sort::Note
            ]
        );
        assert_eq!(read.pieces[0].value, Some(Secret::new("OPENSSH")));
        // Something is there, and nobody says what.
        assert_eq!(read.pieces[3].value, None);
    }

    #[test]
    fn a_new_login_has_its_mark() {
        let mark = Id::parse("0123456789abcdef0123456789abcdef").unwrap();
        let piece = |label: &str, sort, value: &str| Piece {
            id: String::new(),
            section: String::new(),
            label: label.into(),
            sort,
            value: Some(Secret::new(value)),
        };
        let own = Draft {
            title: "Shop".into(),
            websites: vec!["https://shop.example".into()],
            tags: vec!["home".into()],
            pieces: vec![
                piece("user", Sort::User, "sam"),
                piece("password", Sort::Password, "one"),
                piece("note", Sort::Note, "quiet"),
                piece("PIN", Sort::Hidden, "1"),
            ],
        };
        let json = draft("v1", &mark, &own);
        let ids: Vec<&str> = list(&json, "fields")
            .iter()
            .map(|f| text(f, "id"))
            .collect();
        assert_eq!(ids[..2], ["username", "password"]);
        let last = list(&json, "fields").last().unwrap();
        assert_eq!(
            (text(last, "title"), text(last, "value")),
            (MARK, mark.as_str())
        );
        assert_eq!(
            (text(&json, "notes"), text(&json, "category")),
            ("quiet", "Login")
        );
    }
}
