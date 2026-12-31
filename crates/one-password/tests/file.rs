//! The same items out of a file of 1Password and over the network: one entry for each, whichever comes first. **The names of all fields have to
//! be the same for that,** and two crates have them: `names.rs` here, and `onepux.rs` in `crates/key-import`.

#[allow(dead_code)]
mod world;

use doma_keys::one_password::{Item, Sort};
use doma_keys::{Id, field};
use doma_vault::{InMemory, Vault};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;
use world::{OWN, Own, Pc, Phone, piece};

const CODE: &str = "otpauth://totp/GitHub:sam?secret=JBSWY3DP";
const LATER: u64 = 1_900_000_000_000;

/// What is on the phone.
fn phone() -> Phone {
    let mut phone = Phone::new();
    let github = phone.login("GitHub", "https://github.com/login", "sam", "pw 1");
    phone.change(&github, |thing| {
        let item = &mut thing.item;
        item.websites.push("https://gist.github.com".into());
        item.tags = vec!["work".into()];
        item.is_favorite = true;
        item.pieces[2] = piece("notesPlain", Sort::Note, "This is a *note*.");
        item.pieces.push(piece("TOTP_1", Sort::Code, CODE));
        item.pieces.push(piece("X", Sort::Hidden, "12345"));
        for (at, label) in [(3, "one-time password"), (4, "PIN")] {
            item.pieces[at].label = label.into();
            item.pieces[at].section = "Security".into();
        }
    });
    let card = vec![
        piece("ccnum", Sort::Hidden, "4111111111111111"),
        piece("expiry", Sort::Month, "12/2029"),
    ];
    let card = phone.add(OWN, "CREDIT_CARD", "Visa", card);
    phone.change(&card, |thing| {
        thing.item.pieces[0].label = "number".into();
        thing.item.pieces[1].label = "expiry date".into();
    });
    let npm = vec![
        piece("credential", Sort::Hidden, "npm_x"),
        piece("expires", Sort::Day, "2027-01-11"),
    ];
    phone.add(OWN, "API_CREDENTIAL", "npm", npm);
    let door = vec![piece("notesPlain", Sort::Note, "behind the door")];
    let door = phone.add(OWN, "SECURE_NOTE", "Wi-Fi", door);
    phone.archive(&door, true);
    phone
}

/// The same, as 1Password writes it into its file.
fn details(title: &str) -> (&'static str, Value) {
    let section =
        |title: &str, fields: Value| json!([{"title": title, "name": "s", "fields": fields}]);
    match title {
        "GitHub" => {
            let fields = json!([
                {"title": "one-time password", "id": "TOTP_1", "value": {"totp": CODE}},
                {"title": "PIN", "id": "X", "value": {"concealed": "12345"}},
            ]);
            let login = json!([
                {"value": "sam", "name": "username", "fieldType": "T", "designation": "username"},
                {"value": "pw 1", "name": "password", "fieldType": "P", "designation": "password"},
            ]);
            let sections = section("Security", fields);
            let details = json!({"loginFields": login, "notesPlain": "This is a *note*.", "sections": sections});
            ("001", details)
        }
        "Visa" => {
            let fields = json!([
                {"title": "number", "id": "ccnum", "value": {"creditCardNumber": "4111111111111111"}},
                {"title": "expiry date", "id": "expiry", "value": {"monthYear": 202_912}},
            ]);
            ("002", json!({"sections": section("", fields)}))
        }
        "npm" => {
            let fields = json!([
                {"title": "credential", "id": "credential", "value": {"concealed": "npm_x"}},
                {"title": "expires", "id": "expires", "value": {"date": 1_799_625_600}},
            ]);
            ("112", json!({"sections": section("", fields)}))
        }
        _ => ("003", json!({"notesPlain": "behind the door"})),
    }
}

fn file(phone: &Phone) -> Vec<u8> {
    let item = |item: &Item| {
        let (category, details) = details(&item.title);
        let urls: Vec<Value> = item
            .websites
            .iter()
            .map(|url| json!({"url": url}))
            .collect();
        json!({
            "uuid": item.key.item(), "favIndex": u8::from(item.is_favorite), "categoryUuid": category,
            "createdAt": item.made.as_second(), "updatedAt": item.changed.as_second(),
            "state": if item.is_archived { "archived" } else { "active" }, "details": details,
            "overview": {"title": item.title, "url": item.websites.first(), "urls": urls, "tags": item.tags},
        })
    };
    let items: Vec<Value> = phone
        .things
        .values()
        .map(|thing| item(&thing.item))
        .collect();
    let vault = json!({"attrs": {"uuid": OWN, "name": OWN}, "items": items});
    let data = json!({"accounts": [{"vaults": [vault]}]});
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    zip.start_file("export.data", options).unwrap();
    zip.write_all(data.to_string().as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

fn vault(folder: &tempfile::TempDir) -> Vault {
    Vault::new(
        &folder.path().join("set"),
        Arc::new(InMemory::default()),
        "pc",
    )
    .unwrap()
}

/// What each entry has now, and that nothing of it was another value before.
fn what_is_there(
    entries: impl Iterator<Item = doma_vault::Entry>,
) -> BTreeMap<String, Vec<String>> {
    let entries = entries.map(|entry| {
        let own = [field::FROM, field::TAG];
        let is_own = |name: &str| own.iter().any(|own| name.starts_with(own));
        let names: Vec<&str> = entry.names().filter(|name| !is_own(name)).collect();
        for name in &names {
            assert!(entry.earlier(name).is_empty(), "{name}");
        }
        let texts = names
            .iter()
            .map(|name| format!("{name}={}", entry.get(name).unwrap()));
        (entry.get(field::TITLE).unwrap().to_owned(), texts.collect())
    });
    entries.collect()
}

#[test]
fn a_file_and_the_network_give_the_same_entries() {
    let phone = &mut phone();
    let read = std::io::Cursor::new(file(phone));
    let read = doma_key_import::read_here(read, &Default::default()).unwrap();
    assert_eq!(read.entries.len(), 4);

    // First the file.
    let folder = tempfile::tempdir().unwrap();
    let mut from_file = vault(&folder);
    from_file.import(&read.entries, LATER).unwrap();
    let mut pc = Pc::new("pc");
    for (path, entry) in from_file.entries() {
        let id = Id::parse(&path.strip_prefix("entries/").unwrap().replace('/', "")).unwrap();
        let own = Own {
            entry: entry.clone(),
            notes: BTreeMap::new(),
            is_erased: false,
        };
        pc.entries.insert(id, own);
    }
    let before = what_is_there(pc.entries.values().map(|own| own.entry.clone()));
    pc.look(phone).unwrap();
    assert_eq!(pc.entries.len(), 4);
    assert!(phone.writes.is_empty());
    let mut both = pc.entries.values().map(|own| own.entry.clone());
    assert_eq!(what_is_there(&mut both), before);

    // First the network.
    let mut pc = Pc::new("pc");
    pc.look(phone).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let mut from_there = vault(&folder);
    let entries = pc.entries.iter().map(|(id, own)| {
        let id = id.as_str();
        let mut entry = own.entry.clone();
        for (name, (version, text)) in &own.notes {
            entry.note_elsewhere(name, *version, text);
        }
        (format!("entries/{}/{}", &id[..1], &id[1..]), entry)
    });
    from_there.put_all(entries.collect()).unwrap();
    let done = from_there.import(&read.entries, LATER).unwrap();
    assert_eq!((done.new, from_there.entries().count()), (0, 4));
    let both = from_there.entries().map(|(_, entry)| entry.clone());
    assert_eq!(what_is_there(both), before);
}
