//! The export of 1Password, `1PUX` ([format](https://support.1password.com/1pux-format/), as of 17 August 2026): a ZIP
//! file with `export.data`, one large JSON text, and a folder with files. Nothing in it is encrypted.
//!
//! What the page doesn't say: passkeys aren't in it, an SSH key is in the field `sshKey`, and the numbers of the kinds.
//! Bitwarden and KeePassXC read the same ones.

use crate::found::{Found, Import};
use crate::ssh::ssh_key;
use serde::Deserialize;
use serde_json::{Map, Value};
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
        .map_err(|e| format!("This export is damaged: {e}."))?;
    let export: Export =
        serde_json::from_slice(&text).map_err(|e| format!("This export is damaged: {e}."))?;
    let mut import = Import::default();
    for vault in export
        .accounts
        .into_iter()
        .flat_map(|account| account.vaults)
    {
        let place = vault.attrs.get("name").and_then(Value::as_str);
        for item in vault.items {
            let title = item.pointer("/overview/title").and_then(Value::as_str);
            let title = short(title.unwrap_or("An entry"));
            match serde_json::from_value::<Item>(item) {
                Ok(item) => read(&item, place, &title, &mut import),
                Err(_) => import.left_out.push(format!("{title} can't be read.")),
            }
        }
    }
    Ok(import)
}

/// A name from a file for the screen. Whoever shows it cleans it, too.
pub(super) fn short(text: &str) -> String {
    let clean = text.chars().filter(|c| !c.is_control());
    clean.take(60).collect()
}

/// Which kind of Doma Keys, and the name of the kind in 1Password if Doma has none of its own.
fn kind(category: &str) -> (&'static str, &'static str) {
    match category {
        "001" => ("login", ""),
        "005" => ("login", "Password"),
        "102" => ("login", "Database"),
        "109" => ("login", "Wireless router"),
        "110" => ("login", "Server"),
        "111" => ("login", "Email account"),
        "112" => ("token", ""),
        "114" => ("ssh-key", ""),
        "003" => ("note", ""),
        "002" => ("note", "Credit card"),
        "004" => ("note", "Identity"),
        "006" => ("note", "Document"),
        "100" => ("note", "Software license"),
        "101" => ("note", "Bank account"),
        "103" => ("note", "Driver license"),
        "104" => ("note", "Outdoor license"),
        "105" => ("note", "Membership"),
        "106" => ("note", "Passport"),
        "107" => ("note", "Reward program"),
        "108" => ("note", "Social security number"),
        "113" => ("note", "Medical record"),
        "115" => ("note", "Crypto wallet"),
        _ => ("note", "Other"),
    }
}

fn read(item: &Item, place: Option<&str>, shown: &str, import: &mut Import) {
    let (kind, was) = kind(&item.category_uuid);
    let mut found = Found::new(kind, format!("1password:{}", item.uuid));
    (found.made, found.changed) = (item.created_at, item.updated_at);
    let (details, overview) = (&item.details, &item.overview);
    found.add("title", overview.title.as_deref().unwrap_or_default());
    found.add("was", was);
    if let Some(place) = place {
        found.add("tag", place);
    }
    for tag in overview.tags.iter().flatten() {
        found.add("tag", tag);
    }
    if item.state.as_deref() == Some("archived") {
        found.add("tag", "Archived");
    }
    if item.fav_index.is_some_and(|index| index > 0) {
        found.add("tag", "Favorite");
    }
    let more = overview.urls.iter().flatten().flatten();
    let mut sites: Vec<&str> = overview.url.as_deref().into_iter().collect();
    sites.extend(more.filter_map(|url| url.url.as_deref()));
    let mut known = std::collections::BTreeSet::new();
    for site in sites {
        if known.insert(site) {
            found.add("website", site);
        }
    }

    for field in details.login_fields.iter().flatten().flatten() {
        let value = field.value.as_deref().unwrap_or_default();
        match field.designation.as_deref() {
            Some("username") => found.add("user", value),
            Some("password") => found.add("password", value),
            _ => {
                // What else stood on the page: a hidden number, a box that was ticked.
                let name = field.name.as_deref().filter(|name| !name.is_empty());
                let name = name.or(field.id.as_deref()).unwrap_or("Field");
                match field.field_type.as_deref() {
                    Some("P") => found.add(&format!("hidden/{name}"), value),
                    Some("C" | "B" | "I") => {}
                    _ => found.add(&format!("more/{name}"), value),
                }
            }
        }
    }
    if !found.has("password") {
        found.add("password", details.password.as_deref().unwrap_or_default());
    }
    for section in details.sections.iter().flatten().flatten() {
        for field in section.fields.iter().flatten().flatten() {
            read_field(&mut found, section, field, shown, &mut import.left_out);
        }
    }
    if let Some(document) = &details.document_attributes {
        import.left_out.push(format!(
            "{shown}: the file {} isn't taken over.",
            short(&document.file_name)
        ));
    }
    found.add("note", details.notes_plain.as_deref().unwrap_or_default());
    for earlier in details.password_history.iter().flatten().flatten() {
        if let Some(value) = &earlier.value {
            let field = if kind == "token" { "token" } else { "password" };
            found
                .earlier
                .push((field.into(), Zeroizing::new(value.clone()), earlier.time));
        }
    }
    import.found.push(found);
}

fn read_field(
    found: &mut Found,
    section: &Section,
    field: &Field,
    shown: &str,
    left_out: &mut Vec<String>,
) {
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
            match ssh_key(private) {
                Some(read) => {
                    if let (Some(ours), Some(theirs)) = (&read.public, public)
                        && !theirs.starts_with(ours.as_str())
                    {
                        left_out.push(format!("{shown}: its two halves don't belong together."));
                        return;
                    }
                    found.add("private-key", private);
                    found.add(
                        "public-key",
                        read.public.as_deref().or(public).unwrap_or_default(),
                    );
                }
                None => left_out.push(format!("{shown}: its key can't be read.")),
            }
            return;
        }
        ("file", file) => {
            let name = file.get("fileName").and_then(Value::as_str);
            left_out.push(format!(
                "{shown}: the file {} isn't taken over.",
                short(name.unwrap_or_default())
            ));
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
    let known = match (what.as_str(), field.id.as_deref()) {
        ("totp", _) => Some("code"),
        (_, Some("username" | "pop_username")) => Some("user"),
        (_, Some("password" | "wireless_password" | "pop_password")) => Some("password"),
        (_, Some("credential")) => Some("token"),
        (_, Some("hostname" | "url")) => Some("website"),
        (_, Some("expires")) => Some("expires"),
        _ => None,
    };
    match known {
        Some(known) if !found.has(known) => found.add(known, &text),
        _ if matches!(what.as_str(), "concealed" | "creditCardNumber" | "totp") => {
            found.add(&format!("hidden/{name}"), &text);
        }
        _ => found.add(&format!("more/{name}"), &text),
    }
}

/// The day of a second since 1970, such as 2029-12-31.
fn day(seconds: i64) -> String {
    // Counted from March, so that the day that isn't always there comes last.
    let days = seconds.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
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
        ] {
            assert_eq!(day(seconds), shown);
        }
    }

    pub(super) fn packed(items: &[Value]) -> Cursor<Vec<u8>> {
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
        let public = ssh_key(&private).unwrap().public.unwrap();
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
        assert_eq!(import.found.len(), 23);
        let get = |title: &str, field: &str| {
            let found = import.found.iter().find(|f| f.get("title") == Some(title));
            found
                .unwrap_or_else(|| panic!("{title}"))
                .get(field)
                .map(str::to_owned)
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
            ("crates.io", "expires", "2026-12-31"),
            ("Wallet", "hidden/recovery phrase", "a b c"),
            ("From the future", "more/x", "{\"a\":1}"),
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
        assert!(get("PC", "private-key").unwrap().contains("PRIVATE KEY"));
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
    fn what_isnt_an_export_is_refused() {
        assert!(onepux(Cursor::new(b"PK nonsense".to_vec())).is_err());
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("other", zip::write::SimpleFileOptions::default())
            .unwrap();
        assert!(onepux(zip.finish().unwrap()).is_err());
    }
}
