//! The export of 1Password, `1PUX` ([format](https://support.1password.com/1pux-format/), as of 17 August 2026): a ZIP
//! file with `export.data`, one large JSON text, and a folder with files. Nothing in it is encrypted.
//!
//! What the page doesn't say: passkeys aren't in it, an SSH key is in the field `sshKey`, and the numbers of the kinds.
//! Bitwarden and KeePassXC read the same ones.

use crate::found::{Found, short};
use crate::ssh::ssh_key;
use crate::{Import, Source};
use doma_keys::{Kind, field};
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::io::{Read, Seek};
use zeroize::Zeroizing;

/// Thousands of entries fit many times over.
const LARGEST: u64 = 64 << 20;

#[derive(Deserialize)]
struct Export {
    #[serde(default)]
    accounts: Vec<Account>,
}

#[derive(Deserialize)]
struct Account {
    #[serde(default)]
    vaults: Vec<InVault>,
}

#[derive(Deserialize)]
struct InVault {
    #[serde(default)]
    attrs: Map<String, Value>,
    // Each on its own, so that one that Doma can't read doesn't stop the others.
    #[serde(default)]
    items: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    uuid: String,
    #[serde(default)]
    created_at: u64,
    #[serde(default)]
    updated_at: u64,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    fav_index: Option<i64>,
    category_uuid: String,
    #[serde(default)]
    details: Details,
    #[serde(default)]
    overview: Overview,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Details {
    login_fields: Option<Vec<Option<LoginField>>>,
    notes_plain: Option<String>,
    sections: Option<Vec<Option<Section>>>,
    password_history: Option<Vec<Option<Earlier>>>,
    document_attributes: Option<Document>,
    password: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct LoginField {
    value: Option<String>,
    name: Option<String>,
    id: Option<String>,
    field_type: Option<String>,
    designation: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Section {
    title: Option<String>,
    fields: Option<Vec<Option<Field>>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Field {
    title: Option<String>,
    id: Option<String>,
    /// One key, which is the kind of the value.
    value: Map<String, Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Earlier {
    value: Option<String>,
    time: u64,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Document {
    file_name: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Overview {
    title: Option<String>,
    url: Option<String>,
    urls: Option<Vec<Option<Url>>>,
    tags: Option<Vec<String>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Url {
    url: Option<String>,
}

/// Reads an export. `Err` says in words why it can't be one.
pub fn onepux(file: impl Read + Seek) -> Result<Import, String> {
    let no = |_| "This isn't an export of 1Password.".to_owned();
    let mut zip = zip::ZipArchive::new(file).map_err(no)?;
    let data = zip.by_name("export.data").map_err(no)?;
    if data.size() > LARGEST {
        return Err("This export is too large.".into());
    }
    let mut text = Zeroizing::new(Vec::with_capacity(
        usize::try_from(data.size()).unwrap_or_default(),
    ));
    // The size above is only what the file says of itself.
    data.take(LARGEST + 1)
        .read_to_end(&mut text)
        .map_err(damaged)?;
    let export: Export = serde_json::from_slice(&text).map_err(damaged)?;
    drop(text);
    let mut import = Import {
        source: Source::OnePassword,
        ..Import::default()
    };
    let mut known = BTreeSet::new();
    for vault in export
        .accounts
        .into_iter()
        .flat_map(|account| account.vaults)
    {
        let about = |name| vault.attrs.get(name).and_then(Value::as_str);
        let place = Place {
            name: about("name").unwrap_or_default(),
            number: about("uuid").unwrap_or_default(),
        };
        for item in vault.items {
            let title = item.pointer("/overview/title").and_then(Value::as_str);
            let title = short(title.unwrap_or("An entry"));
            match serde_json::from_value::<Item>(item) {
                Ok(item) => read(&item, &place, &title, &mut known, &mut import),
                Err(_) => import.left_out.push(format!("{title} can't be read.")),
            }
        }
    }
    Ok(import)
}

/// Without the reason, because that repeats a part of the file, and it could be a password.
fn damaged<E>(_: E) -> String {
    "This export is damaged.".into()
}

/// Which kind of Doma Keys, and the name of the kind in 1Password if Doma has none of its own.
fn kind(category: &str) -> (Kind, &'static str) {
    match category {
        "001" => (Kind::Login, ""),
        "005" => (Kind::Login, "Password"),
        "102" => (Kind::Login, "Database"),
        "109" => (Kind::Login, "Wireless router"),
        "110" => (Kind::Login, "Server"),
        "111" => (Kind::Login, "Email account"),
        "112" => (Kind::Token, ""),
        "114" => (Kind::SshKey, ""),
        "003" => (Kind::Note, ""),
        "002" => (Kind::Note, "Credit card"),
        "004" => (Kind::Note, "Identity"),
        "006" => (Kind::Note, "Document"),
        "100" => (Kind::Note, "Software license"),
        "101" => (Kind::Note, "Bank account"),
        "103" => (Kind::Note, "Driver license"),
        "104" => (Kind::Note, "Outdoor license"),
        "105" => (Kind::Note, "Membership"),
        "106" => (Kind::Note, "Passport"),
        "107" => (Kind::Note, "Reward program"),
        "108" => (Kind::Note, "Social security number"),
        "113" => (Kind::Note, "Medical record"),
        "115" => (Kind::Note, "Crypto wallet"),
        _ => (Kind::Note, "Other"),
    }
}

/// A vault of 1Password.
struct Place<'a> {
    name: &'a str,
    number: &'a str,
}

fn read(
    item: &Item,
    place: &Place,
    shown: &str,
    known: &mut BTreeSet<String>,
    import: &mut Import,
) {
    let (kind, was) = kind(&item.category_uuid);
    let is_token = kind == Kind::Token;
    // 1Password promises that a number is there once in a vault, and says nothing about two of them.
    let mut from = format!("1password:{}", item.uuid);
    if !known.insert(from.clone()) {
        from = format!("1password:{}/{}", place.number, item.uuid);
    }
    let mut found = Found::new(kind, from);
    (found.made, found.changed) = (item.created_at, item.updated_at);
    let (details, overview) = (&item.details, &item.overview);
    let title = overview.title.as_deref().filter(|title| !title.is_empty());
    found.add(field::TITLE, title.unwrap_or("Without a name"));
    found.add(field::WAS, was);
    found.add(field::TAG, place.name);
    for tag in overview.tags.iter().flatten() {
        found.add(field::TAG, tag);
    }
    if item.state.as_deref() == Some("archived") {
        found.add(field::TAG, "Archived");
    }
    if item.fav_index.is_some_and(|index| index > 0) {
        found.add(field::TAG, "Favorite");
    }
    let more = overview.urls.iter().flatten().flatten();
    let mut sites: Vec<&str> = overview.url.as_deref().into_iter().collect();
    sites.extend(more.filter_map(|url| url.url.as_deref()));
    let mut own = BTreeSet::new();
    for site in sites {
        if own.insert(site) {
            found.add(field::WEBSITE, site);
        }
    }

    for field in details.login_fields.iter().flatten().flatten() {
        let value = field.value.as_deref().unwrap_or_default();
        match field.designation.as_deref() {
            Some("username") => found.add(field::USER, value),
            Some("password") => found.add(field::PASSWORD, value),
            _ => {
                // What else stood on the page: a hidden number, a box that was ticked.
                let name = field.name.as_deref().filter(|name| !name.is_empty());
                let name = name.or(field.id.as_deref()).unwrap_or("Field");
                match field.field_type.as_deref() {
                    Some("P") => found.add(&format!("{}{name}", field::HIDDEN), value),
                    Some("C" | "B" | "I") => {}
                    _ => found.add(&format!("{}{name}", field::MORE), value),
                }
            }
        }
    }
    if !found.has(field::PASSWORD) {
        found.add(
            field::PASSWORD,
            details.password.as_deref().unwrap_or_default(),
        );
    }
    for section in details.sections.iter().flatten().flatten() {
        for field in section.fields.iter().flatten().flatten() {
            read_field(&mut found, section, field, shown, import);
        }
    }
    if let Some(document) = &details.document_attributes {
        without_file(&mut found, &document.file_name, shown, &mut import.left_out);
    }
    found.add(
        field::NOTE,
        details.notes_plain.as_deref().unwrap_or_default(),
    );
    for earlier in details.password_history.iter().flatten().flatten() {
        if let Some(value) = &earlier.value {
            let field = match is_token {
                true => field::TOKEN,
                false => field::PASSWORD,
            };
            found
                .earlier
                .push((field.into(), Zeroizing::new(value.clone()), earlier.time));
        }
    }
    import.entries.push(found.entry());
}

/// The sorts of values that 1Password shows without a click. Every other one stays hidden here, too.
const OPEN: &[&str] = &[
    "string",
    "url",
    "email",
    "phone",
    "address",
    "date",
    "monthYear",
    "gender",
    "menu",
    "creditCardType",
    "reference",
];

fn read_field(
    found: &mut Found,
    section: &Section,
    field: &Field,
    shown: &str,
    import: &mut Import,
) {
    let left_out = &mut import.left_out;
    let Some((what, value)) = field.value.iter().next() else {
        return;
    };
    let title = [field.title.as_deref(), field.id.as_deref()];
    let title = title.into_iter().flatten().find(|title| !title.is_empty());
    let name = match section.title.as_deref().filter(|title| !title.is_empty()) {
        Some(section) => format!("{section}/{}", title.unwrap_or("Field")),
        None => title.unwrap_or("Field").to_owned(),
    };
    let text = match (what.as_str(), value) {
        (_, Value::Null) => return,
        ("sshKey", key) => {
            // Doma and Bitwarden take this one of the two, because the other one comes in different forms.
            let private = key
                .pointer("/metadata/privateKey")
                .or(key.get("privateKey"));
            let private = private.and_then(Value::as_str).unwrap_or_default();
            let public = key.pointer("/metadata/publicKey").and_then(Value::as_str);
            match ssh_key(private, None) {
                Ok(read) => {
                    if public.is_some_and(|theirs| !theirs.starts_with(&read.public)) {
                        left_out.push(format!("{shown}: its two halves don't belong together."));
                        return;
                    }
                    // The same key is the same entry, wherever it comes from.
                    found.from = read.origin();
                    found.add(field::PRIVATE_KEY, read.file.reveal());
                    found.add(field::PUBLIC_KEY, &read.public);
                }
                Err(why) => left_out.push(format!("{shown}: {why}")),
            }
            return;
        }
        ("file", file) => {
            let name = file.get("fileName").and_then(Value::as_str);
            without_file(found, name.unwrap_or("without a name"), shown, left_out);
            return;
        }
        ("email", Value::Object(email)) => email
            .get("email_address")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        ("address", Value::Object(address)) => {
            let part = |name| {
                address
                    .get(name)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            };
            let lines = [
                part("street").to_owned(),
                format!("{} {} {}", part("zip"), part("city"), part("state")),
                part("country").to_owned(),
            ];
            let lines = lines.iter().map(|line| line.trim());
            lines
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        }
        ("date", Value::Number(seconds)) => seconds.as_i64().map(day).unwrap_or_default(),
        // 202912 is December 2029.
        ("monthYear", Value::Number(number)) => match number.as_u64() {
            Some(number) if number > 0 => format!("{:02}/{}", number % 100, number / 100),
            _ => String::new(),
        },
        (_, Value::String(text)) => text.clone(),
        (_, other) => other.to_string(),
    };
    let text = Zeroizing::new(text);
    if what == "totp" {
        found.add_code(&text, shown, &mut import.remarks);
        return;
    }
    let known = match (what.as_str(), field.id.as_deref()) {
        (_, Some("username" | "pop_username")) => Some(field::USER),
        (_, Some("password" | "wireless_password" | "pop_password")) => Some(field::PASSWORD),
        (_, Some("credential")) => Some(field::TOKEN),
        (_, Some("hostname" | "url")) => Some(field::WEBSITE),
        ("date", Some("expires")) => Some(field::ENDS),
        _ => None,
    };
    match known {
        Some(known) if !found.has(known) => found.add(known, &text),
        _ if OPEN.contains(&what.as_str()) => {
            found.add(&format!("{}{name}", field::MORE), &text);
        }
        _ => found.add(&format!("{}{name}", field::HIDDEN), &text),
    }
}

/// Doma Keys keeps no files. The entry at least says that there is one, so that somebody can go and get it.
fn without_file(found: &mut Found, name: &str, shown: &str, left_out: &mut Vec<String>) {
    let name = short(name);
    found.add(&format!("{}File in 1Password", field::MORE), &name);
    left_out.push(format!("{shown}: the file {name} isn't taken over."));
}

/// The day of a second since 1970, such as 2029-12-31.
fn day(seconds: i64) -> String {
    let time = Timestamp::from_second(seconds).ok();
    let day = time.map(|time| time.to_zoned_datetime(jiff::tz::TimeZone::UTC).date());
    day.map(|day| day.to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::tests::of_1password;
    use serde_json::json;
    use std::io::{Cursor, Write};

    #[test]
    fn days() {
        for (seconds, shown) in [
            (0, "1970-01-01"),
            (951_782_400, "2000-02-29"),
            (1_798_675_200, "2026-12-31"),
            (-1, "1969-12-31"),
            (i64::MAX, ""),
        ] {
            assert_eq!(day(seconds), shown);
        }
    }

    fn packed(items: &[Value]) -> Cursor<Vec<u8>> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("export.attributes", options).unwrap();
        let about = json!({"version": 3, "description": "1Password Unencrypted Export", "createdAt": 1_798_000_000});
        zip.write_all(about.to_string().as_bytes()).unwrap();
        zip.start_file("export.data", options).unwrap();
        let data = json!({"accounts": [{
            "attrs": {"accountName": "Sam Example", "name": "Sam Example", "avatar": "", "email": "sam@example.org",
                "uuid": "D4RI47B7BJDT25C2LWA7LEJLHZ", "domain": "https://my.1password.com/"},
            "vaults": [{
                "attrs": {"uuid": "rr3lr6c2opoggvrete23q72ahi", "desc": "", "avatar": "", "name": "Personal", "type": "P"},
                "items": items,
            }],
        }]});
        zip.write_all(data.to_string().as_bytes()).unwrap();
        zip.start_file("files/doc1__plan.pdf", options).unwrap();
        zip.write_all(b"%PDF").unwrap();
        zip.finish().unwrap()
    }

    fn item(category: &str, title: &str, details: Value) -> Value {
        json!({
            "uuid": format!("uuid-{category}-{title}"), "favIndex": 0, "createdAt": 1_614_298_956,
            "updatedAt": 1_635_346_445, "state": "active", "categoryUuid": category, "details": details,
            "overview": {"subtitle": "", "title": title, "url": "", "ps": 0, "pbe": 0.0, "pgrng": false},
        })
    }

    fn section(fields: Value) -> Value {
        json!({"loginFields": [], "notesPlain": "", "sections": [{"title": "", "name": "add", "fields": fields}],
            "passwordHistory": []})
    }

    fn field(id: &str, title: &str, value: Value) -> Value {
        json!({"title": title, "id": id, "value": value, "indexAtSource": 0, "guarded": false, "multiline": false,
            "dontGenerate": false, "inputTraits": {"keyboard": "default", "correction": "default",
            "capitalization": "default"}})
    }

    /// One of every kind that 1Password has.
    fn every_kind() -> Vec<Value> {
        let mut login = item(
            "001",
            "GitHub",
            json!({
                "loginFields": [
                    {"value": "sam", "id": "", "name": "username", "fieldType": "T", "designation": "username"},
                    {"value": "pw 1", "id": "", "name": "password", "fieldType": "P", "designation": "password"},
                    {"value": "✓", "id": "remember", "name": "remember", "fieldType": "C"},
                ],
                "notesPlain": "This is a *note*.",
                "sections": [{"title": "Security", "name": "Section_1", "fields": [
                    field("TOTP_1", "one-time password", json!({"totp": "otpauth://totp/GitHub:sam?secret=JBSWY3DP"})),
                    field("X", "PIN", json!({"concealed": "12345"})),
                    field("F", "plan", json!({"file": {"fileName": "plan.pdf", "documentId": "doc1", "decryptedSize": 4}})),
                ]}],
                "passwordHistory": [{"value": "old pw", "time": 1_620_000_000}],
            }),
        );
        login["favIndex"] = json!(1);
        login["overview"]["url"] = json!("https://github.com/login");
        login["overview"]["urls"] = json!([{"label": "", "url": "https://github.com/login"},
            {"label": "", "url": "https://gist.github.com"}]);
        login["overview"]["tags"] = json!(["work"]);
        let private = of_1password(&[9; 32]);
        let public = ssh_key(&private, None).unwrap().public;
        let ssh = json!({"sshKey": {"privateKey": private, "metadata": {"privateKey": private, "publicKey": public,
            "fingerprint": "SHA256:x", "keyType": "ed25519"}}});
        let mut archived = item(
            "005",
            "Old password",
            json!({"password": "alone", "sections": null}),
        );
        archived["state"] = json!("archived");
        vec![
            login,
            item(
                "002",
                "Visa",
                section(json!([
                    field(
                        "ccnum",
                        "number",
                        json!({"creditCardNumber": "4111111111111111"})
                    ),
                    field("expiry", "expiry date", json!({"monthYear": 202_912})),
                    field("type", "type", json!({"creditCardType": "visa"}))
                ])),
            ),
            item(
                "003",
                "Wi-Fi at home",
                json!({"notesPlain": "behind the door"}),
            ),
            item(
                "004",
                "Me",
                section(json!([
                    field(
                        "address",
                        "address",
                        json!({"address": {"street": "Main 1",
                "city": "Vienna", "country": "at", "zip": "1010", "state": ""}})
                    ),
                    field("birthdate", "birth date", json!({"date": 951_782_400}))
                ])),
            ),
            archived,
            item(
                "006",
                "Plan",
                json!({"documentAttributes": {"fileName": "plan.pdf", "documentId": "doc1", "decryptedSize": 4}}),
            ),
            item(
                "100",
                "Editor",
                section(json!([field(
                    "reg_code",
                    "license key",
                    json!({"string": "ABC-1"})
                )])),
            ),
            item(
                "101",
                "Bank",
                section(json!([
                    field("iban", "IBAN", json!({"string": "AT1"})),
                    field("telephonePin", "PIN", json!({"concealed": "9"}))
                ])),
            ),
            item(
                "102",
                "Shop database",
                section(json!([
                    field("hostname", "server", json!({"string": "db.example"})),
                    field("username", "username", json!({"string": "shop"})),
                    field("password", "password", json!({"concealed": "dbpw"}))
                ])),
            ),
            item(
                "103",
                "License",
                section(json!([field("number", "number", json!({"string": "1"}))])),
            ),
            item(
                "104",
                "Fishing",
                section(json!([field("state", "state", json!({"string": "T"}))])),
            ),
            item(
                "105",
                "Library",
                section(json!([field("pin", "PIN", json!({"concealed": "77"}))])),
            ),
            item(
                "106",
                "Passport",
                section(json!([field("sex", "sex", json!({"gender": "x"}))])),
            ),
            item(
                "107",
                "Miles",
                section(json!([field(
                    "membership_no",
                    "member ID",
                    json!({"string": "5"})
                )])),
            ),
            item(
                "108",
                "Number",
                section(json!([field(
                    "number",
                    "number",
                    json!({"concealed": "123"})
                )])),
            ),
            item(
                "109",
                "Router",
                section(json!([
                    field("network_name", "network name", json!({"string": "home"})),
                    field(
                        "wireless_password",
                        "wireless network password",
                        json!({"concealed": "wifi"})
                    )
                ])),
            ),
            item(
                "110",
                "Server",
                section(json!([
                    field("url", "URL", json!({"string": "10.0.0.4"})),
                    field("username", "username", json!({"string": "root"})),
                    field("password", "password", json!({"concealed": "srv"}))
                ])),
            ),
            item(
                "111",
                "Post",
                section(json!([
                    field(
                        "pop_username",
                        "username",
                        json!({"string": "sam@example.org"})
                    ),
                    field("pop_password", "password", json!({"concealed": "mail"})),
                    field(
                        "provider_email",
                        "email",
                        json!({"email": {"email_address": "s@e.org", "provider": null}})
                    )
                ])),
            ),
            item(
                "112",
                "crates.io",
                section(json!([
                    field("username", "username", json!({"string": "sam"})),
                    field("credential", "credential", json!({"concealed": "cio123"})),
                    field("expires", "expires", json!({"date": 1_798_675_200}))
                ])),
            ),
            item(
                "113",
                "Doctor",
                section(json!([
                    field("date", "date", json!({"date": 0})),
                    field("p", "phone", json!({"phone": "1"}))
                ])),
            ),
            item(
                "114",
                "PC",
                section(json!([field("private_key", "private key", ssh)])),
            ),
            item(
                "115",
                "Wallet",
                section(json!([field(
                    "recoveryPhrase",
                    "recovery phrase",
                    json!({"concealed": "a b c"})
                )])),
            ),
            item(
                "999",
                "From the future",
                section(json!([field("x", "x", json!({"hologram": {"a": 1}}))])),
            ),
            json!({"uuid": 5, "overview": {"title": "Broken\u{7}"}}),
        ]
    }

    #[test]
    fn every_kind_comes_over() {
        let import = onepux(packed(&every_kind())).unwrap();
        assert_eq!(import.entries.len(), 23);
        let get = |title: &str, field: &str| {
            let mut entries = import.entries.iter();
            let entry = entries.find(|entry| entry.plain(super::field::TITLE) == title);
            let entry = entry.unwrap_or_else(|| panic!("{title}"));
            entry.get(field).map(|text| text.reveal().to_owned())
        };
        for (title, field, value) in [
            ("GitHub", "user", "sam"),
            ("GitHub", "password", "pw 1"),
            (
                "GitHub",
                "code",
                "otpauth://totp/GitHub:sam?secret=JBSWY3DP",
            ),
            ("GitHub", "website", "https://github.com/login"),
            ("GitHub", "website 2", "https://gist.github.com"),
            ("GitHub", "hidden/Security/PIN", "12345"),
            ("GitHub", "note", "This is a *note*."),
            ("GitHub", "tag 2", "work"),
            ("GitHub", "tag 3", "Favorite"),
            ("GitHub", "more/File in 1Password", "plan.pdf"),
            ("Plan", "more/File in 1Password", "plan.pdf"),
            ("Visa", "hidden/number", "4111111111111111"),
            ("Visa", "more/expiry date", "12/2029"),
            ("Me", "more/address", "Main 1\n1010 Vienna\nat"),
            ("Me", "more/birth date", "2000-02-29"),
            ("Old password", "password", "alone"),
            ("Old password", "tag 2", "Archived"),
            ("Shop database", "website", "db.example"),
            ("Shop database", "user", "shop"),
            ("Shop database", "password", "dbpw"),
            ("Router", "password", "wifi"),
            ("Router", "was", "Wireless router"),
            ("Post", "more/email", "s@e.org"),
            ("crates.io", "token", "cio123"),
            ("crates.io", "ends", "2026-12-31"),
            ("Wallet", "hidden/recovery phrase", "a b c"),
            ("From the future", "hidden/x", "{\"a\":1}"),
        ] {
            assert_eq!(
                get(title, field).as_deref(),
                Some(value),
                "{title}, {field}"
            );
        }
        assert!(
            get("PC", "public-key")
                .unwrap()
                .starts_with("ssh-ed25519 AAAA")
        );
        assert!(
            get("PC", "private-key")
                .unwrap()
                .contains("OPENSSH PRIVATE KEY")
        );
        assert!(get("PC", "from").unwrap().starts_with("ssh:SHA256:"));
        assert_eq!(get("Me", "from").as_deref(), Some("1password:uuid-004-Me"));
        assert_eq!(
            import.left_out,
            [
                "GitHub: the file plan.pdf isn't taken over.",
                "Plan: the file plan.pdf isn't taken over.",
                "Broken can't be read.",
            ]
        );
    }

    #[test]
    fn the_same_number_twice_is_still_two_entries() {
        let twice = [
            item("001", "One", json!({"password": "a"})),
            item("001", "One", json!({"password": "b"})),
        ];
        let import = onepux(packed(&twice)).unwrap();
        let from = |at: usize| import.entries[at].plain(super::field::FROM).to_owned();
        assert_eq!(from(0), "1password:uuid-001-One");
        assert_eq!(from(1), "1password:rr3lr6c2opoggvrete23q72ahi/uuid-001-One");
    }

    #[test]
    fn what_isnt_an_export_is_refused() {
        assert!(onepux(Cursor::new(b"PK nonsense".to_vec())).is_err());
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("other", zip::write::SimpleFileOptions::default())
            .unwrap();
        assert!(onepux(zip.finish().unwrap()).is_err());
    }
}
