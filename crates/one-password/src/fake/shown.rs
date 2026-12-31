//! What `op` makes of an entry: the JSON of `op item get` and `op item list`.

use super::{Item, World};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Map, Value, json};

/// The numbers of the kinds, and their names. In JSON a kind is `API_CREDENTIAL`.
pub(super) const KINDS: [(&str, &str); 22] = [
    ("001", "Login"),
    ("002", "Credit Card"),
    ("003", "Secure Note"),
    ("004", "Identity"),
    ("005", "Password"),
    ("006", "Document"),
    ("100", "Software License"),
    ("101", "Bank Account"),
    ("102", "Database"),
    ("103", "Driver License"),
    ("104", "Outdoor License"),
    ("105", "Membership"),
    ("106", "Passport"),
    ("107", "Reward Program"),
    ("108", "Social Security Number"),
    ("109", "Wireless Router"),
    ("110", "Server"),
    ("111", "Email Account"),
    ("112", "API Credential"),
    ("113", "Medical Record"),
    ("114", "SSH Key"),
    ("115", "Crypto Wallet"),
];

/// How 1Password calls a kind of field, and how `op` does. Everything else is `UNKNOWN`.
pub(super) const TYPES: [(&str, &str); 13] = [
    ("concealed", "CONCEALED"),
    ("string", "STRING"),
    ("email", "EMAIL"),
    ("URL", "URL"),
    ("date", "DATE"),
    ("monthYear", "MONTH_YEAR"),
    ("phone", "PHONE"),
    ("address", "ADDRESS"),
    ("menu", "MENU"),
    ("gender", "GENDER"),
    ("cctype", "CREDIT_CARD_TYPE"),
    ("reference", "REFERENCE"),
    ("sshKey", "SSHKEY"),
];

pub(super) fn category(template: &str) -> String {
    let kind = KINDS.iter().find(|(number, _)| *number == template);
    let name = kind.map_or("Custom", |(_, name)| name);
    name.to_uppercase().replace(' ', "_")
}

pub(super) fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or_default()
}

pub(super) fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    let list = value.get(name).and_then(Value::as_array);
    list.map_or(&[], Vec::as_slice)
}

/// Leaves out what is empty, as `op` does.
fn put(into: &mut Map<String, Value>, name: &str, value: Value) {
    let empty = match &value {
        Value::Null | Value::Bool(false) => true,
        Value::String(text) => text.is_empty(),
        Value::Array(list) => list.is_empty(),
        _ => false,
    };
    if !empty {
        into.insert(name.into(), value);
    }
}

/// A line of `op item list`.
pub(super) fn row(world: &World, item: &Item) -> Value {
    let vault = world.vault(&item.vault);
    let name = vault.map_or("", |vault| vault.name.as_str());
    let mut row = Map::new();
    row.insert("id".into(), json!(item.uuid));
    row.insert("title".into(), json!(text(&item.overview, "title")));
    put(&mut row, "favorite", json!(item.fave_index > 0));
    put(&mut row, "tags", json!(list(&item.overview, "tags")));
    row.insert("version".into(), json!(item.item_version));
    if item.trashed == "Y" {
        row.insert("state".into(), json!("ARCHIVED"));
    }
    row.insert("vault".into(), json!({"id": item.vault, "name": name}));
    row.insert("category".into(), json!(category(&item.template_uuid)));
    row.insert("last_edited_by".into(), json!(world.user));
    row.insert("created_at".into(), json!(item.created_at));
    row.insert("updated_at".into(), json!(item.updated_at));
    let more = text(&item.overview, "ainfo");
    put(&mut row, "additional_information", json!(more));
    // Without the list, there is only one address, and `op` keeps quiet about it.
    let mut first = true;
    let sites = list(&item.overview, "URLs").iter().map(|site| {
        let mut shown = Map::new();
        put(&mut shown, "label", json!(text(site, "l")));
        put(&mut shown, "primary", json!(std::mem::take(&mut first)));
        shown.insert("href".into(), json!(text(site, "u")));
        Value::Object(shown)
    });
    let sites: Vec<Value> = sites.collect();
    put(&mut row, "urls", json!(sites));
    Value::Object(row)
}

/// The answer to `op item get`.
pub(super) fn whole(world: &World, item: &Item) -> Value {
    let Value::Object(mut shown) = row(world, item) else {
        unreachable!("a row is an object");
    };
    let title = text(&item.overview, "title");
    let vault = world.vault(&item.vault).map_or("", |v| v.name.as_str());
    let place = format!(
        "op://{}/{}",
        named(vault, &item.vault),
        named(title, &item.uuid)
    );
    let details = &item.details;
    let mut fields = Vec::new();
    let mut sections = Vec::new();
    let mut files = Vec::new();

    let earlier = list(details, "passwordHistory");
    let earlier: Vec<&str> = earlier.iter().map(|one| text(one, "value")).collect();
    let password = |label: &str, value: &str| {
        let mut field = field(&place, "password", "CONCEALED", label, value);
        field["purpose"] = json!("PASSWORD");
        field["password_details"] = match earlier.is_empty() {
            true => json!({}),
            false => json!({"history": earlier}),
        };
        field
    };
    match item.template_uuid.as_str() {
        "001" => {
            let own = list(details, "fields");
            let known = |what: &str| own.iter().find(|field| text(field, "designation") == what);
            let label = |of: Option<&Value>, or: &str| {
                let name = of.map(|field| text(field, "name")).unwrap_or_default();
                if name.is_empty() { or } else { name }.to_owned()
            };
            let user = known("username");
            let value = user.map_or("", |field| text(field, "value"));
            let mut shown = field(
                &place,
                "username",
                "STRING",
                &label(user, "username"),
                value,
            );
            shown["purpose"] = json!("USERNAME");
            fields.push(shown);
            let secret = known("password");
            let value = secret.map_or("", |field| text(field, "value"));
            fields.push(password(&label(secret, "password"), value));
            let more = own
                .iter()
                .filter(|field| text(field, "designation").is_empty());
            fields.extend(more.map(|one| {
                let kind = if text(one, "type") == "P" {
                    "CONCEALED"
                } else {
                    "STRING"
                };
                field(&place, "", kind, text(one, "name"), text(one, "value"))
            }));
        }
        "005" => fields.push(password("password", text(details, "password"))),
        _ => {}
    }
    let mut note = field(
        &place,
        "notesPlain",
        "STRING",
        "notesPlain",
        text(details, "notesPlain"),
    );
    note["purpose"] = json!("NOTES");
    let is_key = item.template_uuid == "114";
    if !is_key {
        fields.push(note.clone());
    }
    for section in list(details, "sections") {
        let (id, label) = (text(section, "name"), text(section, "title"));
        let mut about = Map::new();
        put(&mut about, "id", json!(id));
        put(&mut about, "label", json!(label));
        let place = match (label.is_empty(), id.is_empty()) {
            (true, true) => place.clone(),
            _ => format!("{place}/{}", named(label, id)),
        };
        if !about.is_empty() {
            sections.push(Value::Object(about.clone()));
        }
        for one in list(section, "fields") {
            match text(one, "k") {
                "file" => files.push(file(item, &one["v"], text(one, "t"), &about)),
                "sshKey" => fields.extend(ssh_key(&place, one)),
                kind => {
                    let mut shown = in_section(&place, kind, one);
                    if !about.is_empty() {
                        shown["section"] = Value::Object(about.clone());
                    }
                    fields.push(shown);
                }
            }
        }
    }
    if is_key {
        fields.push(note);
    }
    if details["documentAttributes"].is_object() {
        let document = &details["documentAttributes"];
        files.push(file(
            item,
            document,
            text(document, "fileName"),
            &Map::new(),
        ));
    }
    put(&mut shown, "sections", json!(sections));
    put(&mut shown, "fields", json!(fields));
    put(&mut shown, "files", json!(files));
    Value::Object(shown)
}

/// A name stands in a reference only if everybody can type it. Otherwise it is the number.
fn named<'a>(name: &'a str, id: &'a str) -> &'a str {
    let easy = |c: char| c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.');
    if name.is_empty() || !id.is_empty() && !name.chars().all(easy) {
        id
    } else {
        name
    }
}

fn field(place: &str, id: &str, kind: &str, label: &str, value: &str) -> Value {
    let mut field = Map::new();
    field.insert("id".into(), json!(id));
    field.insert("type".into(), json!(kind));
    put(&mut field, "label", json!(label));
    put(&mut field, "value", json!(value));
    field.insert(
        "reference".into(),
        json!(format!("{place}/{}", named(label, id))),
    );
    Value::Object(field)
}

fn in_section(place: &str, kind: &str, one: &Value) -> Value {
    let id = text(one, "n");
    let is_code = kind == "concealed" && id.starts_with("TOTP_");
    let shown = TYPES.iter().find(|(own, _)| *own == kind);
    let shown = match shown {
        _ if is_code => "OTP",
        _ if id == "ccnum" => "CREDIT_CARD_NUMBER",
        Some((_, shown)) => shown,
        None => "UNKNOWN",
    };
    // Also a day: the seconds since 1970, though it takes 2027-01-02 for a new one.
    let value = match &one["v"] {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Object(_) if kind == "address" => address(&one["v"]),
        _ => String::new(),
    };
    let mut field = field(place, id, shown, text(one, "t"), &value);
    if is_code && !value.is_empty() {
        // The real one works it out. Doma does that by itself.
        field["totp"] = json!("000000");
    }
    field
}

/// One line for people. It can't be turned back, so `op` refuses an entry with an address in JSON.
fn address(value: &Value) -> String {
    let country = match text(value, "country") {
        "ca" => "Canada",
        "us" => "United States",
        other => other,
    };
    let parts = ["street", "city", "state", "zip"].map(|part| text(value, part));
    let parts = parts.into_iter().chain([country]);
    parts
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn file(item: &Item, about: &Value, name: &str, section: &Map<String, Value>) -> Value {
    let id = text(about, "documentId");
    let path = format!(
        "/v1/vaults/{}/items/{}/files/{id}/content",
        item.vault, item.uuid
    );
    let size = &about["unencryptedSize"];
    let mut file = json!({"id": id, "name": name, "size": size, "content_path": path});
    if !section.is_empty() {
        file["section"] = Value::Object(section.clone());
    }
    file
}

/// Four fields from one.
fn ssh_key(place: &str, one: &Value) -> [Value; 4] {
    let about = &one["a"]["sshKeyAttributes"];
    let (private, public) = (text(about, "privateKey"), text(about, "publicKey"));
    let mut key = field(place, "private_key", "SSHKEY", text(one, "t"), private);
    let reference = format!("{}?ssh-format=openssh", text(&key, "reference"));
    let openssh = openssh(private, public).unwrap_or_default();
    key["ssh_formats"] = json!({"openssh": {"reference": reference, "value": openssh}});
    [
        field(place, "public_key", "STRING", "public key", public),
        field(
            place,
            "fingerprint",
            "STRING",
            "fingerprint",
            text(about, "fingerprint"),
        ),
        key,
        field(
            place,
            "key_type",
            "STRING",
            "key type",
            text(&about["keyType"], "t"),
        ),
    ]
}

/// A file of OpenSSH from the one that 1Password keeps. Ed25519 only.
fn openssh(private: &str, public: &str) -> Option<String> {
    let middle: String = private
        .lines()
        .filter(|line| !line.starts_with('-'))
        .collect();
    let bytes = BASE64_STANDARD.decode(middle).ok()?;
    let seed = bytes.last_chunk::<32>()?;
    let line = public.strip_prefix("ssh-ed25519 ")?;
    let blob = BASE64_STANDARD.decode(line.split(' ').next()?).ok()?;
    let half = blob.last_chunk::<32>()?;
    let string = |into: &mut Vec<u8>, bytes: &[u8]| {
        into.extend(u32::try_from(bytes.len()).unwrap_or_default().to_be_bytes());
        into.extend(bytes);
    };
    let mut inside = vec![7; 8];
    string(&mut inside, b"ssh-ed25519");
    string(&mut inside, half);
    string(&mut inside, &[&seed[..], &half[..]].concat());
    string(&mut inside, b"");
    inside.extend((1..=8).take((8 - inside.len() % 8) % 8));
    let mut file = b"openssh-key-v1\0".to_vec();
    string(&mut file, b"none");
    string(&mut file, b"none");
    string(&mut file, b"");
    file.extend(1u32.to_be_bytes());
    string(&mut file, &blob);
    string(&mut file, &inside);
    let text = BASE64_STANDARD.encode(file);
    let lines = text.as_bytes().chunks(70).map(String::from_utf8_lossy);
    let lines: Vec<_> = lines.collect();
    let (begin, end) = ("-----BEGIN OPENSSH", "-----END OPENSSH");
    Some(format!(
        "{begin} PRIVATE KEY-----\n{}\n{end} PRIVATE KEY-----\n",
        lines.join("\n")
    ))
}
