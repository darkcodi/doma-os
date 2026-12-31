//! The app of 1Password between a look and the phone. It keeps the phone of the tests and a made-up app the same, in both directions.

use super::{Between, OWN, Phone, Thing as OfPhone, time, value};
use doma_keys::Secret;
use doma_keys::one_password::{Changes, Fate, Got, Item, Key, Line, List, Sort, Trouble, Write};
use doma_one_password::app::App;
use doma_one_password::app::fake::{MadeUp, Thing, Vault, What};
use doma_one_password::{Account, There};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};

static LAST: AtomicUsize = AtomicUsize::new(0);

pub fn between() -> Box<dyn Between + Send> {
    let number = LAST.fetch_add(1, Ordering::Relaxed);
    let app = MadeUp::new(&format!("look-{number}"));
    app.opens();
    app.world().vaults.clear();
    let account = app.app();
    Box::new(Through {
        app,
        account,
        known: BTreeMap::new(),
    })
}

struct Through {
    app: MadeUp,
    account: App<'static>,
    known: BTreeMap<Key, (u64, bool, bool)>,
}

fn stamp(version: u64, thing: (bool, bool)) -> (u64, bool, bool) {
    (version, thing.0, thing.1)
}

/// An item as the app has it.
fn as_the_app_has_it(thing: &OfPhone) -> Thing {
    let item = &thing.item;
    let category = match item.category.as_str() {
        "LOGIN" => "Login",
        "SECURE_NOTE" => "SecureNote",
        "API_CREDENTIAL" => "ApiCredentials",
        "SSH_KEY" => "SshKey",
        "CREDIT_CARD" => "CreditCard",
        "IDENTITY" => "Identity",
        "DATABASE" => "Database",
        "SERVER" => "Server",
        "DOCUMENT" => "Document",
        other => panic!("{other}"),
    };
    let (mut fields, mut sections, mut notes) = (Vec::new(), Vec::new(), String::new());
    let mut by_address = BTreeMap::new();
    let public = item
        .pieces
        .iter()
        .find(|piece| piece.sort == Sort::PublicKey);
    for piece in &item.pieces {
        let value = piece.value.as_ref().map(Secret::reveal);
        let kind = match piece.sort {
            Sort::Note => {
                notes = value.unwrap_or_default().into();
                continue;
            }
            Sort::PublicKey => continue,
            _ if value.is_none() => "Unsupported",
            Sort::User | Sort::Text => "Text",
            Sort::Password | Sort::Hidden => "Concealed",
            Sort::Code => "Totp",
            Sort::Day => "Date",
            Sort::Month => "MonthYear",
            Sort::Address => "Address",
            Sort::PrivateKey => "SshKey",
            Sort::Other => "Unsupported",
        };
        let mut field = json!({
            "id": piece.id, "title": piece.label, "fieldType": kind, "value": value.unwrap_or_default(),
        });
        if piece.sort == Sort::PrivateKey {
            by_address.insert(piece.id.clone(), value.unwrap_or_default().to_owned());
            field["value"] = json!("-----BEGIN PRIVATE KEY-----");
            let public = public.and_then(|piece| piece.value.as_ref());
            let public = public.map(Secret::reveal).unwrap_or_default();
            field["details"] = json!({ "type": "SshKey", "content": { "publicKey": public } });
        }
        if !piece.section.is_empty() {
            field["sectionId"] = json!(piece.section);
            sections.push(json!({ "id": piece.section, "title": piece.section }));
        }
        fields.push(field);
    }
    let website = |url: &String| json!({ "url": url, "label": "", "autofillBehavior": "Never" });
    let file =
        |name: &String| json!({ "attributes": { "name": name }, "sectionId": "", "fieldId": "" });
    Thing {
        json: json!({
            "id": item.key.item(), "vaultId": item.key.vault(), "title": item.title,
            "category": category, "fields": fields, "sections": sections, "notes": notes,
            "tags": item.tags, "websites": item.websites.iter().map(website).collect::<Value>(),
            "version": item.version, "files": item.files.iter().map(file).collect::<Value>(),
            "createdAt": item.made, "updatedAt": item.changed,
        }),
        is_archived: item.is_archived,
        is_deleted: thing.is_deleted,
        passkey: thing.passkey.clone(),
        by_address,
        history: Vec::new(),
    }
}

impl Through {
    /// What the phone did.
    fn push(&mut self, phone: &Phone) {
        let mut world = self.app.world();
        world.last = world.last.max(u64::from(phone.last));
        world.clock = time(phone.clock);
        let old = std::mem::take(&mut world.vaults);
        let vault = |id: &String| Vault {
            id: id.clone(),
            title: id.clone(),
            kind: if id == OWN { "personal" } else { "userCreated" }.into(),
            changes: old
                .iter()
                .find(|one| one.id == *id)
                .map_or(1, |one| one.changes),
            is_shared: !phone.own.contains(id),
            is_closed: false,
            is_read_only: phone.read_only.contains(id),
        };
        world.vaults = phone.vaults.iter().map(vault).collect();
        for (key, thing) in &phone.things {
            let now = stamp(
                thing.item.version,
                (thing.is_deleted, thing.item.is_archived),
            );
            if self.known.insert(key.clone(), now) != Some(now) {
                world.things.insert(key.clone(), as_the_app_has_it(thing));
                let mut vaults = world.vaults.iter_mut();
                if let Some(vault) = vaults.find(|vault| vault.id == key.vault()) {
                    vault.changes += 1;
                }
            }
        }
    }

    /// What Doma did.
    fn pull(&mut self, phone: &mut Phone) {
        let world = self.app.world();
        phone.last = u32::try_from(world.last).unwrap();
        phone.clock = phone
            .clock
            .max(world.clock.as_second() - time(0).as_second());
        for (key, thing) in &world.things {
            let version = thing.json["version"].as_u64().unwrap();
            let now = stamp(version, (thing.is_deleted, thing.is_archived));
            if self.known.insert(key.clone(), now) == Some(now) {
                continue;
            }
            let item = thing.item(key.vault()).unwrap();
            let item = Item {
                is_from_app: false,
                ..item
            };
            let mut new = OfPhone {
                item,
                is_deleted: thing.is_deleted,
                passkey: thing.passkey.clone(),
                history: Vec::new(),
            };
            if let Some(old) = phone.things.remove(key) {
                // What 1Password knows and its app doesn't say.
                let before = value(&old.item, "password");
                let is_new = before != value(&new.item, "password");
                new.item.earlier.clone_from(&old.item.earlier);
                if is_new && !before.is_empty() {
                    new.item.earlier.insert(0, Secret::new(before));
                }
                new.item.is_favorite = old.item.is_favorite;
                new.history = old.history;
                new.history.push(old.item);
            }
            phone.things.insert(key.clone(), new);
        }
    }

    fn asks<T>(
        &mut self,
        phone: &mut Phone,
        how: impl FnOnce(&mut App<'static>) -> Result<T, Trouble>,
    ) -> Result<T, Trouble> {
        self.push(phone);
        if !self.account.is_signed_in() {
            let sign_in = MadeUp::sign_in(Changes::All);
            self.account.sign_in(sign_in, &mut |_| {})?;
        }
        how(&mut self.account)
    }
}

impl Between for Through {
    fn list(&mut self, phone: &mut Phone) -> Result<List, Trouble> {
        let mut list = self.asks(phone, There::list)?;
        if let Some(old) = phone.old_list.take() {
            // Nobody knows when that was.
            let lines = old
                .lines
                .into_iter()
                .map(|line| Line { version: 0, ..line });
            list.lines = lines.collect();
        }
        list.account = phone.account.clone();
        // The app always knows its own vault, and some tests want nobody to know anything.
        list.own.retain(|own| phone.own.contains(own));
        Ok(list)
    }

    fn get(&mut self, phone: &mut Phone, keys: &[Key]) -> Result<Vec<Got>, Trouble> {
        self.asks(phone, |account| account.get(keys))
    }

    fn check(&mut self, phone: &mut Phone, keys: &[Key]) -> Result<Vec<Fate>, Trouble> {
        self.asks(phone, |account| account.check(keys))
    }

    fn write(&mut self, phone: &mut Phone, write: &Write) -> Result<Item, Trouble> {
        let method = match write {
            Write::Change { .. } => "ItemsPut",
            Write::New { .. } => "ItemsCreate",
            Write::Archive { .. } => "ItemsArchive",
        };
        let loses_answer = std::mem::take(&mut phone.loses_answer);
        {
            let mut world = self.app.world();
            if loses_answer {
                world.happens.push((method, What::LosesAnswer));
            }
            if let Some((key, password)) = phone.is_faster.take() {
                world
                    .happens
                    .push((method, What::PhoneIsFaster(key, password)));
            }
            world.makes_of_it = match (phone.breaks_more, phone.shouts, phone.sleeps) {
                (true, ..) => Some(|new, _| new["files"] = json!([])),
                (_, true, _) => Some(|new, _| {
                    let text = new["notes"].as_str().unwrap().to_uppercase();
                    new["notes"] = json!(text);
                }),
                (.., true) => Some(|new, before| new["notes"] = before["notes"].clone()),
                _ => None,
            };
        }
        let done = self.asks(phone, |account| account.write(write));
        self.pull(phone);
        if done.is_ok() || loses_answer {
            phone.writes.push(write.clone());
        }
        match loses_answer {
            true => Err(Trouble::NoNetwork),
            false => done,
        }
    }
}
