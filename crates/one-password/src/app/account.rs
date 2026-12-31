//! The app of 1Password as an [`Account`].

use super::client::{Client, Connects, Failed, Times, at_app};
use super::items::{Unsaid, change, draft, item, list, text, time, unsaid, version};
use crate::{Account, There};
use doma_keys::door::{LONGEST, receive, send};
use doma_keys::one_password::{
    AtApp, Changes, Fate, Got, Item, Job, Key, Line, List, Said, SignIn, TRIAL, Trouble, Write,
};
use doma_keys::{Id, Secret};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::os::unix::net::UnixStream;

/// What a vault had when it was listed last. **Only its number of changes says whether it has to be listed again,** so most looks are one short
/// request.
struct Seen {
    changes: u64,
    name: String,
    lines: Vec<Line>,
}

struct Vault {
    id: String,
    name: String,
    changes: Option<u64>,
    /// `personal` for the built-in one.
    kind: String,
}

/// The rights to make and to change an item, as the library of 1Password names them (`CreateItems`, `UpdateItems`).
const WRITES: u64 = 128 | 64;

/// It lives as long as Doma Keys is open. What it remembers only saves requests.
pub struct App<'a> {
    client: Client<'a>,
    changes: Changes,
    /// The number of the owner's own vault. New ones go there.
    own: Option<String>,
    /// Whether nobody else can write to a vault. It is asked once for each.
    alone: BTreeMap<String, bool>,
    vaults: BTreeMap<String, Seen>,
    /// The version in which somebody has read an item last. A change is only written if it is still that one.
    read: BTreeMap<Key, u64>,
}

/// Nothing at all, or the reason.
type Tried<T> = Result<T, Failed>;

impl<'a> App<'a> {
    /// `service` is the connection to the service. Each connection to the app comes from there, and once it ends, everything here does.
    pub fn new(service: &'a UnixStream) -> App<'a> {
        let connects = move || {
            let gone = |_| Trouble::Stopped;
            send(service, &Said::WantsApp, &[]).map_err(gone)?;
            match receive::<Job>(service, LONGEST).map_err(gone)? {
                Some((Job::App { why_not: None }, mut files)) if files.len() == 1 => {
                    let file = files.pop().map(UnixStream::from);
                    file.ok_or(Trouble::App(AtApp::NotUnderstood))
                }
                Some((Job::App { why_not: Some(why) }, _)) => Err(why),
                _ => Err(Trouble::Stopped),
            }
        };
        App::with(Box::new(connects), Some(service), Times::default())
    }

    /// With connections from somewhere else, and other times. For tests.
    pub fn with(connects: Connects<'a>, stops: Option<&'a UnixStream>, times: Times) -> App<'a> {
        App {
            client: Client::new(connects, stops, times),
            changes: Changes::default(),
            own: None,
            alone: BTreeMap::new(),
            vaults: BTreeMap::new(),
            read: BTreeMap::new(),
        }
    }

    fn all_vaults(&mut self) -> Tried<Vec<Vault>> {
        // Without this, every vault is called `[Encrypted]`.
        let details = json!({ "params": { "decryptDetails": true } });
        let answer = self.client.invoke("VaultsList", details)?;
        let vaults = answer.as_array().ok_or(at_app(AtApp::NotUnderstood))?;
        let vault = |vault: &Value| {
            let id = text(vault, "id");
            // It has to be one, because it gets into addresses and into the number of an item.
            Key::new(id, "x")?;
            let kind = vault.get("vaultType")?.as_str()?;
            Some(Vault {
                id: id.into(),
                name: text(vault, "title").into(),
                changes: vault.get("contentVersion").and_then(Value::as_u64),
                kind: kind.into(),
            })
        };
        let all: Option<Vec<Vault>> = vaults.iter().map(vault).collect();
        all.ok_or(at_app(AtApp::NotUnderstood))
    }

    /// Whether nobody else can write to this vault. **If nobody says so, somebody can.**
    fn is_alone(&mut self, vault: &Vault) -> Tried<bool> {
        match vault.kind.as_str() {
            "personal" => return Ok(true),
            "userCreated" => {}
            _ => return Ok(false),
        }
        if let Some(known) = self.alone.get(&vault.id) {
            return Ok(*known);
        }
        let parameters = json!({ "vault_id": vault.id, "vault_params": { "accessors": true } });
        let is_alone = match self.client.invoke("VaultsGet", parameters) {
            Ok(answer) => {
                let all = list(&answer, "access").iter();
                let may_write = |one: &&Value| {
                    let rights = one.get("permissions").and_then(Value::as_u64);
                    rights.is_none_or(|rights| rights & WRITES != 0)
                };
                let writers: Vec<&Value> = all.filter(may_write).collect();
                // The owner is the one. A group could have anybody in it.
                matches!(&writers[..], [one] if text(one, "accessorType") == "user")
            }
            Err(Failed::Said(_)) => false,
            Err(why) => return Err(why),
        };
        self.alone.insert(vault.id.clone(), is_alone);
        Ok(is_alone)
    }

    fn lines(&mut self, vault: &Vault) -> Tried<Vec<Line>> {
        let parameters = json!({
            "vault_id": vault.id,
            "filters": [{ "type": "ByState", "content": { "active": true, "archived": true } }],
        });
        let answer = self.client.invoke("ItemsList", parameters)?;
        let all = answer.as_array().ok_or(at_app(AtApp::NotUnderstood))?;
        let line = |line: &Value| {
            let is_archived = match text(line, "state") {
                "active" => false,
                "archived" => true,
                // Another state could be anything, also deleted.
                _ => return None,
            };
            Some(Line {
                key: Key::new(&vault.id, text(line, "id"))?,
                version: 0,
                vault: vault.name.clone(),
                title: text(line, "title").into(),
                is_archived,
                changed: Some(time(line, "updatedAt")?),
                is_unsure: false,
            })
        };
        let lines: Option<Vec<Line>> = all.iter().map(line).collect();
        lines.ok_or(at_app(AtApp::NotUnderstood))
    }

    fn everything(&mut self) -> Tried<List> {
        let vaults = self.all_vaults()?;
        self.own = own_vault(&vaults);
        let mut all = List {
            account: account(&vaults, &self.client.account),
            ..List::default()
        };
        self.vaults
            .retain(|id, _| vaults.iter().any(|vault| vault.id == *id));
        let mut last = None;
        for vault in &vaults {
            if self.is_alone(vault)? {
                all.own.push(vault.id.clone());
            }
            let known = self.vaults.get(&vault.id);
            let is_same = known
                .is_some_and(|seen| Some(seen.changes) == vault.changes && seen.name == vault.name);
            if !is_same {
                let lines = match self.lines(vault) {
                    Ok(lines) => lines,
                    // Something about this vault alone, such as one that this account may not look into.
                    Err(Failed::Said(why)) => {
                        self.vaults.remove(&vault.id);
                        all.unread.push(vault.id.clone());
                        last = Some(Failed::Said(why));
                        continue;
                    }
                    Err(why) => return Err(why),
                };
                // The number is from before the list, so a change in between is seen the next time.
                let newest = lines.iter().filter_map(|line| line.changed).max();
                all.lines.extend(lines.iter().cloned().map(|line| Line {
                    is_unsure: line.changed == newest,
                    ..line
                }));
                match vault.changes {
                    Some(changes) => {
                        let seen = Seen {
                            changes,
                            name: vault.name.clone(),
                            lines,
                        };
                        self.vaults.insert(vault.id.clone(), seen);
                    }
                    None => drop(self.vaults.remove(&vault.id)),
                }
            } else if let Some(seen) = known {
                all.lines.extend(seen.lines.iter().cloned());
            }
        }
        match last {
            Some(why) if all.unread.len() == vaults.len() => Err(why),
            _ => Ok(all),
        }
    }

    fn name_of(&self, vault: &str) -> String {
        let seen = self.vaults.get(vault);
        seen.map(|seen| seen.name.clone()).unwrap_or_default()
    }

    fn is_archived(&self, key: &Key) -> bool {
        let seen = self.vaults.get(key.vault());
        let mut lines = seen.iter().flat_map(|seen| &seen.lines);
        lines.any(|line| line.key == *key && line.is_archived)
    }

    /// One item as the app has written it, right now.
    fn one(&mut self, key: &Key) -> Tried<Value> {
        let parameters = json!({ "vault_id": key.vault(), "item_id": key.item() });
        let answer = self.client.invoke("ItemsGet", parameters)?;
        match text(&answer, "id") == key.item() && text(&answer, "vaultId") == key.vault() {
            true => Ok(answer),
            false => Err(at_app(AtApp::NotUnderstood)),
        }
    }

    /// In the same order. An `Err` inside is about one item alone.
    fn some(&mut self, vault: &str, keys: &[&Key]) -> Tried<Vec<Tried<Value>>> {
        let numbers: Vec<&str> = keys.iter().map(|key| key.item()).collect();
        let parameters = json!({ "vault_id": vault, "item_ids": numbers });
        match self.client.invoke("ItemsGetAll", parameters) {
            Ok(answer) => {
                let answers = list(&answer, "individualResponses");
                if answers.len() == keys.len() {
                    let one = |(key, answer): (&&Key, &Value)| match answer.get("content") {
                        Some(item) if text(item, "id") == key.item() => Ok(item.clone()),
                        _ => Err(said(answer)),
                    };
                    return Ok(keys.iter().zip(answers).map(one).collect());
                }
            }
            // One of them spoils it for all.
            Err(Failed::Said(_)) => {}
            Err(why) => return Err(why),
        }
        let mut all = Vec::new();
        for key in keys {
            match self.one(key) {
                Err(why) if !matches!(why, Failed::Said(_)) => return Err(why),
                one => all.push(one),
            }
        }
        Ok(all)
    }

    /// The item in the words of Doma. For some values, it has to ask once more.
    fn read(&mut self, json: &Value, vault: &str) -> Tried<Result<Item, String>> {
        let mut said = BTreeMap::new();
        for Unsaid {
            field,
            address,
            is_needed,
        } in unsaid(json)
        {
            let answer = self
                .client
                .invoke("SecretsResolve", json!({ "secret_reference": address }));
            match answer {
                Ok(Value::String(text)) if !text.is_empty() => {
                    said.insert(field, Secret::new(text));
                }
                Ok(_) | Err(Failed::Said(_)) if is_needed => {
                    return Ok(Err("1Password doesn’t give this key away.".into()));
                }
                Ok(_) | Err(Failed::Said(_)) => {}
                Err(why) => return Err(why),
            }
        }
        Ok(item(json, vault, &said).ok_or_else(|| "It isn’t like any other item.".into()))
    }

    fn items(&mut self, keys: &[Key]) -> Tried<Vec<Got>> {
        let mut got: BTreeMap<&Key, Got> = BTreeMap::new();
        let mut vaults: BTreeMap<&str, Vec<&Key>> = BTreeMap::new();
        for key in keys {
            match self.is_archived(key) {
                // It would spoil the others.
                true => drop(got.insert(key, Got::Not("It is in the archive.".into()))),
                false => vaults.entry(key.vault()).or_default().push(key),
            }
        }
        for (vault, keys) in vaults {
            let name = self.name_of(vault);
            let answers = self.some(vault, &keys)?;
            for (key, answer) in keys.into_iter().zip(answers) {
                let one = match answer {
                    Ok(json) => self.read(&json, &name)?.map_err(Got::Not),
                    Err(_) => Err(Got::Not("1Password doesn’t give it away.".into())),
                };
                got.insert(
                    key,
                    match one {
                        Ok(item) => {
                            self.read.insert(key.clone(), item.version);
                            Got::Item(Box::new(item))
                        }
                        Err(not) => {
                            self.read.remove(key);
                            not
                        }
                    },
                );
            }
        }
        let get = |key| got.get(key).cloned().unwrap_or(Got::Not(String::new()));
        Ok(keys.iter().map(get).collect())
    }

    fn fates(&mut self, keys: &[Key]) -> Tried<Vec<Fate>> {
        let vaults: BTreeSet<String> = self
            .all_vaults()?
            .into_iter()
            .map(|vault| vault.id)
            .collect();
        let mut fates = BTreeMap::new();
        let mut by_vault: BTreeMap<&str, Vec<&Key>> = BTreeMap::new();
        for key in keys {
            by_vault.entry(key.vault()).or_default().push(key);
        }
        for (vault, keys) in by_vault {
            if !vaults.contains(vault) {
                fates.extend(keys.into_iter().map(|key| (key, Fate::NoVault)));
                continue;
            }
            // One after the other, and only this one way. In a request for many, a mistake with one could be told about another.
            for key in keys {
                let parameters = json!({ "vault_id": vault, "item_ids": [key.item()] });
                let fate = match self.client.invoke("ItemsGetAll", parameters) {
                    Ok(answer) => match list(&answer, "individualResponses") {
                        [one] if one.get("content").is_some_and(Value::is_object) => Fate::There,
                        // **Only this word is a deletion.**
                        [one] if one.pointer("/error/type") == Some(&json!("itemNotFound")) => {
                            Fate::Gone
                        }
                        _ => Fate::Unknown,
                    },
                    Err(Failed::Said(_)) => Fate::Unknown,
                    Err(why) => return Err(why),
                };
                fates.insert(key, fate);
            }
        }
        let fate = |key| fates.get(key).cloned().unwrap_or(Fate::Unknown);
        Ok(keys.iter().map(fate).collect())
    }

    /// The item right before a change. Somebody can have been faster since it was read.
    fn fresh(&mut self, key: &Key) -> Tried<Value> {
        let json = self.one(key)?;
        let now = version(&json).ok_or(at_app(AtApp::NotUnderstood))?;
        match self.read.get(key) {
            Some(read) if *read != now => Err(Failed::Trouble(Trouble::Faster)),
            _ => Ok(json),
        }
    }

    fn does(&mut self, write: &Write) -> Tried<Item> {
        let (answer, vault) = match write {
            Write::Change { key, fields } => {
                let mut json = self.fresh(key)?;
                let is_trial = text(&json, "title").starts_with(TRIAL);
                let mut fields = fields.clone();
                // It would have two of them.
                fields.retain(|put| put.at != doma_keys::one_password::At::Website);
                if fields.is_empty() || self.changes == Changes::Trial && !is_trial {
                    return Err(Failed::Trouble(Trouble::ChangeThere));
                }
                if !change(&mut json, &fields) {
                    return Err(Failed::Trouble(Trouble::NotAllowed));
                }
                // Its version goes along, and the app refuses an old one.
                let answer = self.client.invoke("ItemsPut", json!({ "item": json }));
                (answer.map_err(refused)?, key.vault().to_owned())
            }
            Write::New { mark, item } => {
                let own = self.own.clone();
                let own = own.ok_or(Failed::Trouble(Trouble::NotAllowed))?;
                (self.makes(&own, mark, item)?, own)
            }
            Write::Archive { key } => {
                let json = self.fresh(key)?;
                let vault = self.name_of(key.vault());
                let before = self.read(&json, &vault)?;
                let before = before.map_err(|_| Failed::Trouble(Trouble::NotAllowed))?;
                let parameters = json!({ "vault_id": key.vault(), "item_id": key.item() });
                let answer = self.client.invoke("ItemsArchive", parameters);
                answer.map_err(refused)?;
                self.read.remove(key);
                return Ok(Item {
                    is_archived: true,
                    ..before
                });
            }
        };
        let name = self.name_of(&vault);
        let item = self.read(&answer, &name)?;
        let item = item.map_err(|_| at_app(AtApp::NotUnderstood))?;
        self.read.insert(item.key.clone(), item.version);
        Ok(item)
    }

    fn makes(
        &mut self,
        vault: &str,
        mark: &Id,
        item: &doma_keys::one_password::Draft,
    ) -> Tried<Value> {
        let parameters = json!({ "params": draft(vault, mark, item) });
        self.client
            .invoke("ItemsCreate", parameters)
            .map_err(refused)
    }
}

/// An answer about one item among many.
fn said(answer: &Value) -> Failed {
    let kind = answer.pointer("/error/type").and_then(Value::as_str);
    Failed::Said(kind.unwrap_or_default().into())
}

/// Why a change wasn't made. The app says so only in words, and **what nobody knows is no promise that it can't be written.**
fn refused(why: Failed) -> Failed {
    let Failed::Said(text) = &why else { return why };
    let text = text.to_lowercase();
    let has = |all: &[&str]| all.iter().any(|words| text.contains(words));
    if has(&[
        "incorrectitemversion",
        "incorrect item version",
        "incorrect version",
        "version mismatch",
    ]) {
        return Failed::Trouble(Trouble::Faster);
    }
    if has(&[
        "not supported",
        "invalid user input",
        "permission",
        "forbidden",
        "toobig",
        "too big",
    ]) {
        return Failed::Trouble(Trouble::NotAllowed);
    }
    why
}

fn own_vault(vaults: &[Vault]) -> Option<String> {
    let own = vaults.iter().filter(|vault| vault.kind == "personal");
    own.map(|vault| vault.id.clone()).min()
}

/// The app has no number for the account. The owner's own vault is in no other one, and stays for good.
fn account(vaults: &[Vault], name: &str) -> String {
    own_vault(vaults).unwrap_or_else(|| {
        let sum = Sha256::digest(format!("os.doma account\n{name}"));
        hex::encode(&sum[..13])
    })
}

/// A sentence of 1Password can have in it what it was sent.
fn without_secrets(why: Failed, write: &Write) -> Failed {
    let Failed::Said(mut text) = why else {
        return why;
    };
    let secrets: Vec<&Secret> = match write {
        Write::Change { fields, .. } => {
            fields.iter().filter_map(|put| put.value.as_ref()).collect()
        }
        Write::New { item, .. } => {
            let pieces = item.pieces.iter();
            pieces.filter_map(|piece| piece.value.as_ref()).collect()
        }
        Write::Archive { .. } => Vec::new(),
    };
    for secret in secrets.into_iter().filter(|secret| !secret.is_empty()) {
        text = text.replace(secret.reveal(), "…");
    }
    Failed::Said(text)
}

impl There for App<'_> {
    fn list(&mut self) -> Result<List, Trouble> {
        Ok(self.everything()?)
    }

    fn get(&mut self, keys: &[Key]) -> Result<Vec<Got>, Trouble> {
        Ok(self.items(keys)?)
    }

    fn check(&mut self, keys: &[Key]) -> Result<Vec<Fate>, Trouble> {
        Ok(self.fates(keys)?)
    }

    fn write(&mut self, write: &Write) -> Result<Item, Trouble> {
        let done = self.does(write);
        Ok(done.map_err(|why| without_secrets(why, write))?)
    }
}

impl Account for App<'_> {
    fn is_signed_in(&self) -> bool {
        self.client.is_in()
    }

    /// **1Password asks the owner now,** so the service only sends it if [`super::Asking`] agrees.
    fn sign_in(&mut self, sign_in: SignIn, tell: &mut dyn FnMut(Said)) -> Result<Said, Trouble> {
        let app = sign_in.app.ok_or(Trouble::App(AtApp::NotUnderstood))?;
        let name = app.account.trim();
        if name.is_empty() {
            return Err(Trouble::App(AtApp::NoSuchAccount));
        }
        if name != self.client.account {
            self.vaults.clear();
            self.alone.clear();
            self.read.clear();
            self.client.account = name.into();
        }
        self.changes = app.changes;
        self.client.comes_in(&mut || tell(Said::WaitsForClick))?;
        // The first request shows whether the yes counts.
        let vaults = self.all_vaults().map_err(|why| match why {
            // It was locked again at once.
            Failed::Over => at_app(AtApp::RanOut),
            why => why,
        })?;
        Ok(Said::SignedIn {
            account: account(&vaults, name),
            device: Secret::default(),
        })
    }

    fn code(&mut self, _: Secret) -> Result<Said, Trouble> {
        Err(Trouble::App(AtApp::NotUnderstood))
    }

    /// The app has a network of its own, and nobody here knows about it.
    fn wait_for_network(&mut self, _: &UnixStream) -> io::Result<Said> {
        Ok(Said::Network)
    }
}

/// Both ways in one program: the app of 1Password, or whatever else there is. The sign-in says which one it is.
pub struct Ways<'a, Other> {
    pub app: App<'a>,
    pub other: Other,
    is_app: bool,
}

impl<'a, Other: Account> Ways<'a, Other> {
    pub fn new(app: App<'a>, other: Other) -> Ways<'a, Other> {
        Ways {
            app,
            other,
            is_app: false,
        }
    }

    fn now(&mut self) -> &mut dyn Account {
        match self.is_app {
            true => &mut self.app,
            false => &mut self.other,
        }
    }
}

impl<Other: Account> There for Ways<'_, Other> {
    fn list(&mut self) -> Result<List, Trouble> {
        self.now().list()
    }

    fn get(&mut self, keys: &[Key]) -> Result<Vec<Got>, Trouble> {
        self.now().get(keys)
    }

    fn check(&mut self, keys: &[Key]) -> Result<Vec<Fate>, Trouble> {
        self.now().check(keys)
    }

    fn write(&mut self, write: &Write) -> Result<Item, Trouble> {
        self.now().write(write)
    }
}

impl<Other: Account> Account for Ways<'_, Other> {
    fn is_signed_in(&self) -> bool {
        match self.is_app {
            true => self.app.is_signed_in(),
            false => self.other.is_signed_in(),
        }
    }

    fn sign_in(&mut self, sign_in: SignIn, tell: &mut dyn FnMut(Said)) -> Result<Said, Trouble> {
        self.is_app = sign_in.app.is_some();
        self.now().sign_in(sign_in, tell)
    }

    fn code(&mut self, code: Secret) -> Result<Said, Trouble> {
        self.now().code(code)
    }

    fn wait_for_network(&mut self, stream: &UnixStream) -> io::Result<Said> {
        self.now().wait_for_network(stream)
    }
}
