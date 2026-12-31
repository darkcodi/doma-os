//! A made-up app of 1Password, with an account in memory. **Tests use nothing else,** because the real one would ask the owner. It listens at a name
//! that comes from the test, so it never meets the real one or that of another test.
//!
//! It does what the documentation of the real one and the people who use it say: no version in a list, an archive that nobody can read, a card that
//! can't be changed, digits that are others each time. What nobody knows yet is in `docs/STATUS.md`.

use super::client::{Connects, Times};
use super::items::{list, text};
use super::wire::other;
use super::{App, Places};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use doma_keys::Secret;
use doma_keys::link::Found;
use doma_keys::one_password::{AtApp, ByApp, Changes, Item, Key, SignIn, Trouble};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::net::Shutdown;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

/// The name of the account, as somebody types it.
pub const ACCOUNT: &str = "Sam’s family";
/// The owner's own vault, and one that others see, too.
pub const OWN: &str = "ownvault";
pub const SHARED: &str = "sharedvault";

/// What somebody does with the question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Click {
    #[default]
    Yes,
    /// It says so.
    No,
    /// It hangs up, which is another way to say no.
    Closes,
    Never,
}

/// Something goes wrong, once.
#[derive(Debug, Clone)]
pub enum What {
    /// Somebody locks it. Everybody has to ask anew.
    Locks,
    /// Nobody has done anything for ten minutes. It knows this client no more.
    Forgets,
    /// Nothing is done, and it hangs up.
    HangsUp,
    /// It is done, and nobody hears it.
    LosesAnswer,
    TooMany,
    Says(&'static str),
    /// These bytes instead of an answer.
    Nonsense(Vec<u8>),
    Slow(Duration),
    /// The phone sets this password right before it.
    PhoneIsFaster(Key, String),
}

pub struct Vault {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub changes: u64,
    /// Somebody else can write to it, too.
    pub is_shared: bool,
    /// Nobody may look inside.
    pub is_closed: bool,
    pub is_read_only: bool,
}

/// An item, and what the app never shows of it.
#[derive(Clone)]
pub struct Thing {
    /// As the app gives it away.
    pub json: Value,
    pub is_archived: bool,
    pub is_deleted: bool,
    pub passkey: Option<String>,
    /// Values that only an address gets: a key as a file of OpenSSH, and what is `Unsupported`.
    pub by_address: BTreeMap<String, String>,
    pub history: Vec<Value>,
}

pub struct World {
    pub account: String,
    pub vaults: Vec<Vault>,
    pub things: BTreeMap<Key, Thing>,
    pub clock: Timestamp,
    pub click: Click,
    /// So often, the owner was asked.
    pub asked: usize,
    /// Every request, by its name.
    pub calls: Vec<String>,
    /// At the next request with this name.
    pub happens: Vec<(&'static str, What)>,
    /// Bytes as numbers, as newer versions do.
    pub writes_numbers: bool,
    /// A change takes the passkey away. **Nobody knows whether the real one does.**
    pub loses_passkeys: bool,
    /// After each change, the item is this one.
    pub makes_of_it: Option<fn(&mut Value, &Value)>,
    clients: BTreeSet<u64>,
    /// The number of the last item and of the last client.
    pub last: u64,
}

/// The app. It is closed until [`MadeUp::opens`].
pub struct MadeUp {
    socket: String,
    world: Arc<Mutex<World>>,
    door: Mutex<Option<Door>>,
}

struct Door {
    is_over: Arc<AtomicBool>,
    all: Arc<Mutex<Vec<UnixStream>>>,
    thread: JoinHandle<()>,
}

fn locked<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MadeUp {
    /// `name` is that of the test.
    pub fn new(name: &str) -> MadeUp {
        MadeUp::at(format!(
            "doma-made-up-1password-{name}-{}",
            std::process::id()
        ))
    }

    /// At this very name. **The one of the real app only in a network of its own,** where nobody else is.
    pub fn at(socket: String) -> MadeUp {
        let vault = |id: &str, title: &str, kind: &str| Vault {
            id: id.into(),
            title: title.into(),
            kind: kind.into(),
            changes: 1,
            is_shared: id == SHARED,
            is_closed: false,
            is_read_only: false,
        };
        let world = World {
            account: ACCOUNT.into(),
            vaults: vec![
                vault(OWN, "Personal", "personal"),
                vault(SHARED, "Family", "userCreated"),
            ],
            things: BTreeMap::new(),
            clock: Timestamp::from_second(1_800_000_000).unwrap_or_default(),
            click: Click::Yes,
            asked: 0,
            calls: Vec::new(),
            happens: Vec::new(),
            writes_numbers: true,
            loses_passkeys: false,
            makes_of_it: None,
            clients: BTreeSet::new(),
            last: 0,
        };
        MadeUp {
            socket,
            world: Arc::new(Mutex::new(world)),
            door: Mutex::default(),
        }
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        locked(&self.world)
    }

    pub fn socket(&self) -> &str {
        &self.socket
    }

    /// It starts, with its switch on.
    pub fn opens(&self) -> &MadeUp {
        let address = SocketAddr::from_abstract_name(&self.socket).expect("a short name");
        let listener = UnixListener::bind_addr(&address).expect("nobody else has this name");
        let (is_over, all) = (Arc::new(AtomicBool::new(false)), Arc::default());
        let (over, streams): (_, Arc<Mutex<Vec<UnixStream>>>) = (is_over.clone(), Arc::clone(&all));
        let world = self.world.clone();
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                if over.load(Ordering::Relaxed) {
                    break;
                }
                locked(&streams).extend(stream.try_clone());
                let world = world.clone();
                std::thread::spawn(move || drop(talks(&stream, &world)));
            }
        });
        *locked(&self.door) = Some(Door {
            is_over,
            all,
            thread,
        });
        self
    }

    /// It ends, also in the middle of something. Whoever was allowed in isn't any more.
    pub fn closes(&self) {
        let Some(door) = locked(&self.door).take() else {
            return;
        };
        door.is_over.store(true, Ordering::Relaxed);
        for stream in locked(&door.all).drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
        let address = SocketAddr::from_abstract_name(&self.socket);
        // Wakes it up.
        let _ = address.and_then(|address| UnixStream::connect_addr(&address));
        let _ = door.thread.join();
        self.world().clients.clear();
    }

    /// For `doma-keys-link`, on a computer where nothing else is.
    pub fn places(&self) -> Places {
        Places {
            socket: self.socket.clone(),
            programs: Vec::new(),
            flathub: Vec::new(),
            proc: "/nowhere".into(),
        }
    }

    /// An [`App`] that comes here directly.
    pub fn app(&self) -> App<'static> {
        let places = self.places();
        let connects: Connects<'static> = Box::new(move || match places.find() {
            (Found::Connection, Some(file)) => Ok(file.into()),
            _ => Err(Trouble::App(AtApp::NotOpen)),
        });
        let times = Times {
            asks: Duration::from_secs(20),
            waits: Duration::from_millis(50),
            call: Duration::from_secs(20),
        };
        App::with(connects, None, times)
    }

    pub fn sign_in(changes: Changes) -> SignIn {
        SignIn {
            app: Some(ByApp {
                account: ACCOUNT.into(),
                changes,
            }),
            ..SignIn::default()
        }
    }
}

impl Drop for MadeUp {
    fn drop(&mut self) {
        self.closes();
    }
}

impl Thing {
    /// In the words of Doma, also if it is in the archive.
    pub fn item(&self, vault: &str) -> Option<Item> {
        let said = self.by_address.iter();
        let said = said.map(|(id, value)| (id.clone(), Secret::new(value.as_str())));
        let item = super::items::item(&self.json, vault, &said.collect())?;
        Some(Item {
            is_archived: self.is_archived,
            ..item
        })
    }
}

fn talks(stream: &UnixStream, world: &Mutex<World>) -> std::io::Result<()> {
    while let Some(message) = other::hear(stream)? {
        match answer(world, &message) {
            Some(answer) => other::say(stream, &answer)?,
            None => break,
        }
    }
    stream.shutdown(Shutdown::Both)
}

/// Another kind of end than an answer: `None` hangs up.
fn answer(world: &Mutex<World>, message: &[u8]) -> Option<Vec<u8>> {
    let request: Value = serde_json::from_slice(message).expect("a request is JSON");
    let payload = BASE64_STANDARD
        .decode(text(&request, "payload"))
        .expect("Base64");
    let payload: Value = serde_json::from_slice(&payload).expect("JSON inside");
    let kind = text(&request, "kind").to_owned();
    let mut loses_answer = false;
    let said = match kind.as_str() {
        "init_client" => {
            assert_eq!(text(&payload, "integrationName"), "Doma Keys");
            let click = {
                let mut world = locked(world);
                world.calls.push(kind);
                if text(&request, "account_name") != world.account {
                    let why = "An internal error occurred when processing SDK request: Error { msg: Account not found, inner: None }";
                    return Some(world.says(Err(why.into())));
                }
                world.asked += 1;
                world.click
            };
            match click {
                Click::Yes => {
                    let mut world = locked(world);
                    world.last += 1;
                    let id = world.last;
                    world.clients.insert(id);
                    Ok(json!(id))
                }
                Click::No => Err("An error occurred when processing SDK request: Error { msg: Denied authorization for SDK client, inner: None }".into()),
                Click::Closes => {
                    // Longer than somebody waits before the window says that 1Password asks.
                    std::thread::sleep(Duration::from_millis(1300));
                    return None;
                }
                Click::Never => {
                    std::thread::sleep(Duration::from_secs(60));
                    return None;
                }
            }
        }
        "invoke" => {
            let call = &payload["invocation"];
            let method = text(&call["parameters"], "name").to_owned();
            let what = {
                let mut world = locked(world);
                world.calls.push(method.clone());
                let at = world.happens.iter().position(|(name, _)| *name == method);
                at.map(|at| world.happens.remove(at).1)
            };
            let mut world = match what {
                Some(What::Slow(time)) => {
                    std::thread::sleep(time);
                    locked(world)
                }
                Some(what) => {
                    let mut world = locked(world);
                    match what {
                        What::Locks => {
                            world.clients.clear();
                            let why = r#"{"name":"DesktopSessionExpired","message":"The session has expired."}"#;
                            return Some(world.says(Err(why.into())));
                        }
                        What::Forgets => world.clients.clear(),
                        What::HangsUp => return None,
                        What::LosesAnswer => loses_answer = true,
                        What::TooMany => {
                            let why =
                                r#"{"name":"RateLimitExceeded","message":"Too many requests."}"#;
                            return Some(world.says(Err(why.into())));
                        }
                        What::Says(why) => return Some(world.says(Err(why.into()))),
                        What::Nonsense(bytes) => return Some(bytes),
                        What::PhoneIsFaster(key, password) => {
                            world.set(&key, "password", &password)
                        }
                        What::Slow(_) => {}
                    }
                    world
                }
                None => locked(world),
            };
            let is_in = call["clientId"]
                .as_u64()
                .is_some_and(|id| world.clients.contains(&id));
            match is_in {
                true => world.does(&method, &call["parameters"]["parameters"]),
                false => Err("invalid client id".into()),
            }
        }
        "release_client" => {
            let mut world = locked(world);
            world.clients.remove(&payload.as_u64().unwrap_or_default());
            Ok(Value::Null)
        }
        _ => Err("unknown kind".into()),
    };
    (!loses_answer).then(|| locked(world).says(said))
}

impl World {
    fn says(&self, said: Result<Value, String>) -> Vec<u8> {
        let (success, payload) = match said {
            Ok(value) => (true, value.to_string()),
            Err(why) => (false, why),
        };
        let payload = match self.writes_numbers {
            true => json!(payload.as_bytes()),
            false => json!(BASE64_STANDARD.encode(payload)),
        };
        json!({ "success": success, "payload": payload })
            .to_string()
            .into_bytes()
    }

    // ---- What a phone does ----

    /// A field as the app has it.
    pub fn field(id: &str, kind: &str, value: &str) -> Value {
        json!({ "id": id, "title": id, "fieldType": kind, "value": value })
    }

    pub fn add(&mut self, vault: &str, category: &str, title: &str, fields: Vec<Value>) -> Key {
        self.last += 1;
        let key = Key::new(vault, &format!("item{}", self.last)).expect("letters and digits");
        let now = self.ticks(vault);
        let json = json!({
            "id": key.item(), "title": title, "category": category, "vaultId": vault,
            "fields": fields, "sections": [], "notes": "", "tags": [], "websites": [],
            "version": 1, "files": [], "document": null, "createdAt": now, "updatedAt": now,
        });
        let thing = Thing {
            json,
            is_archived: false,
            is_deleted: false,
            passkey: None,
            by_address: BTreeMap::new(),
            history: Vec::new(),
        };
        self.things.insert(key.clone(), thing);
        key
    }

    pub fn login(&mut self, title: &str, site: &str, user: &str, password: &str) -> Key {
        let fields = vec![
            World::field("username", "Text", user),
            World::field("password", "Concealed", password),
        ];
        let key = self.add(OWN, "Login", title, fields);
        self.change(&key, |thing| {
            thing.json["websites"] = json!([{
                "url": site, "label": "website", "autofillBehavior": "AnywhereOnWebsite",
            }]);
        });
        key
    }

    /// A second later, in this vault. As the app writes a time.
    fn ticks(&mut self, vault: &str) -> String {
        self.clock += SignedDuration::from_secs(1);
        self.counts(vault);
        self.clock.strftime("%Y-%m-%dT%H:%M:%S.000Z").to_string()
    }

    fn counts(&mut self, vault: &str) {
        for one in self.vaults.iter_mut().filter(|one| one.id == vault) {
            one.changes += 1;
        }
    }

    pub fn change(&mut self, key: &Key, how: impl FnOnce(&mut Thing)) {
        let now = self.ticks(key.vault());
        let Some(thing) = self.things.get_mut(key) else {
            return;
        };
        thing.history.push(thing.json.clone());
        how(thing);
        thing.json["version"] = json!(thing.json["version"].as_u64().unwrap_or_default() + 1);
        thing.json["updatedAt"] = json!(now);
    }

    /// The same, and nobody can see it from the time: it is the same second still.
    pub fn change_at_once(&mut self, key: &Key, how: impl FnOnce(&mut Thing)) {
        self.clock -= SignedDuration::from_secs(1);
        self.change(key, how);
    }

    pub fn set(&mut self, key: &Key, id: &str, value: &str) {
        self.change(key, |thing| {
            let fields = thing.json["fields"].as_array_mut().into_iter().flatten();
            for field in fields.filter(|field| text(field, "id") == id) {
                field["value"] = json!(value);
            }
        });
    }

    pub fn value(&self, key: &Key, id: &str) -> &str {
        let fields = self
            .things
            .get(key)
            .map(|thing| list(&thing.json, "fields"));
        let mut fields = fields.into_iter().flatten();
        let field = fields.find(|field| text(field, "id") == id);
        field.map(|field| text(field, "value")).unwrap_or_default()
    }

    // ---- What it does for a program ----

    fn vault(&self, parameters: &Value) -> Result<&Vault, String> {
        let id = text(parameters, "vault_id");
        let vault = self.vaults.iter().find(|vault| vault.id == id);
        vault
            .filter(|vault| !vault.is_closed)
            .ok_or_else(|| "vault not found".into())
    }

    /// As it goes out. The digits of a code are others each time.
    fn shows(&self, thing: &Thing) -> Value {
        let mut json = thing.json.clone();
        let fields = json["fields"].as_array_mut().into_iter().flatten();
        for field in fields.filter(|field| text(field, "fieldType") == "Totp") {
            let digits = format!("{:06}", self.calls.len() % 1_000_000);
            field["details"] = json!({ "type": "Otp", "content": { "code": digits } });
        }
        json
    }

    fn there(&self, vault: &str, item: &str) -> Result<&Thing, &'static str> {
        let key = Key::new(vault, item).ok_or("invalid user input")?;
        let thing = self.things.get(&key).filter(|thing| !thing.is_deleted);
        match thing {
            Some(thing) if thing.is_archived => Err("item is not in an active state"),
            thing => thing.ok_or("itemNotFound"),
        }
    }

    fn does(&mut self, method: &str, parameters: &Value) -> Result<Value, String> {
        match method {
            "VaultsList" => {
                let is_open = parameters.pointer("/params/decryptDetails") == Some(&json!(true));
                let vault = |vault: &Vault| {
                    json!({
                        "id": vault.id,
                        "title": if is_open { &vault.title } else { "[Encrypted]" },
                        "description": "",
                        "vaultType": vault.kind,
                        "activeItemCount": 0,
                        "contentVersion": vault.changes,
                        "attributeVersion": 1,
                    })
                };
                Ok(self.vaults.iter().map(vault).collect())
            }
            "VaultsGet" => {
                let vault = self.vault(parameters)?;
                let one = |kind: &str, rights: u32| {
                    json!({
                        "vaultUuid": vault.id,
                        "accessorType": kind,
                        "accessorUuid": "somebody",
                        "permissions": rights,
                    })
                };
                // Everybody who can bring an account back is in there, and can do nothing else.
                let mut access = vec![one("group", 1), one("user", 0x00f0_07f2)];
                access.extend(vault.is_shared.then(|| one("user", 32 | 64 | 128)));
                Ok(json!({ "id": vault.id, "title": vault.title, "access": access }))
            }
            "ItemsList" => {
                let vault = self.vault(parameters)?;
                let filter = parameters.pointer("/filters/0/content");
                let wants = |name: &str| filter.and_then(|all| all.get(name)) == Some(&json!(true));
                let things = self.things.iter();
                let there = things.filter(|(key, thing)| {
                    key.vault() == vault.id
                        && !thing.is_deleted
                        && wants(if thing.is_archived {
                            "archived"
                        } else {
                            "active"
                        })
                });
                // **No version in here.**
                let row = |(key, thing): (&Key, &Thing)| {
                    json!({
                        "id": key.item(),
                        "title": thing.json["title"],
                        "category": thing.json["category"],
                        "vaultId": key.vault(),
                        "websites": thing.json["websites"],
                        "tags": thing.json["tags"],
                        "createdAt": thing.json["createdAt"],
                        "updatedAt": thing.json["updatedAt"],
                        "state": if thing.is_archived { "archived" } else { "active" },
                    })
                };
                Ok(there.map(row).collect())
            }
            "ItemsGet" => {
                self.vault(parameters)?;
                let thing = self.there(text(parameters, "vault_id"), text(parameters, "item_id"));
                Ok(self.shows(thing?))
            }
            "ItemsGetAll" => {
                self.vault(parameters)?;
                let vault = text(parameters, "vault_id");
                let mut all = Vec::new();
                for item in list(parameters, "item_ids") {
                    all.push(match self.there(vault, item.as_str().unwrap_or_default()) {
                        Ok(thing) => json!({ "content": self.shows(thing), "error": null }),
                        Err("itemNotFound") => {
                            json!({ "content": null, "error": { "type": "itemNotFound" } })
                        }
                        // One spoils it for all.
                        Err(why) => return Err(why.into()),
                    });
                }
                Ok(json!({ "individualResponses": all }))
            }
            "ItemsPut" => self.puts(&parameters["item"]),
            "ItemsCreate" => {
                let own = &parameters["params"];
                let vault = text(own, "vaultId").to_owned();
                self.may_write(&vault)?;
                let key = self.add(
                    &vault,
                    text(own, "category"),
                    text(own, "title"),
                    Vec::new(),
                );
                if let Some(thing) = self.things.get_mut(&key) {
                    for name in ["fields", "sections", "notes", "tags", "websites"] {
                        if let Some(value) = own.get(name) {
                            thing.json[name] = value.clone();
                        }
                    }
                    tidies(&mut thing.json);
                }
                Ok(self.shows(&self.things[&key]))
            }
            "ItemsArchive" => {
                let vault = text(parameters, "vault_id").to_owned();
                self.may_write(&vault)?;
                self.there(&vault, text(parameters, "item_id"))?;
                let key = Key::new(&vault, text(parameters, "item_id")).ok_or("invalid")?;
                self.change(&key, |thing| thing.is_archived = true);
                Ok(Value::Null)
            }
            "SecretsResolve" => {
                let address = text(parameters, "secret_reference");
                let path = address.strip_prefix("op://").ok_or("invalid reference")?;
                let path = path.split('?').next().unwrap_or_default();
                let parts: Vec<&str> = path.split('/').collect();
                let [vault, item, .., field] = parts[..] else {
                    return Err("invalid reference".into());
                };
                let thing = self.there(vault, item)?;
                let value = thing.by_address.get(field);
                Ok(json!(value.ok_or("no matching field")?))
            }
            _ => Err(format!("unknown method {method}")),
        }
    }

    fn may_write(&self, vault: &str) -> Result<(), String> {
        let vault = self.vaults.iter().find(|one| one.id == vault);
        match vault {
            None => Err("vault not found".into()),
            Some(vault) if vault.is_read_only => Err("item status permission error".into()),
            Some(_) => Ok(()),
        }
    }

    fn puts(&mut self, item: &Value) -> Result<Value, String> {
        let (vault, id) = (text(item, "vaultId").to_owned(), text(item, "id"));
        self.may_write(&vault)?;
        let before = self.there(&vault, id)?.clone();
        if before.json["version"] != item["version"] {
            return Err("item status incorrect item version".into());
        }
        let is_odd = |field: &Value| text(field, "fieldType") == "Unsupported";
        if list(&before.json, "fields").iter().any(is_odd) {
            return Err(format!(
                "invalid user input: encountered the following errors: cannot update item {id}. Editing is not supported for unsupported fields"
            ));
        }
        let key = Key::new(&vault, id).ok_or("invalid")?;
        let (loses_passkeys, makes_of_it) = (self.loses_passkeys, self.makes_of_it);
        self.change(&key, |thing| {
            let mut new = item.clone();
            // All of them can't go away.
            if list(&new, "websites").is_empty() {
                new["websites"] = before.json["websites"].clone();
            }
            tidies(&mut new);
            if let Some(makes) = makes_of_it {
                makes(&mut new, &before.json);
            }
            if loses_passkeys {
                thing.passkey = None;
            }
            thing.json = new;
        });
        Ok(self.shows(&self.things[&key]))
    }
}

/// What the app adds by itself: a section without a name for what has none.
fn tidies(json: &mut Value) {
    let mut needs = false;
    let fields = json["fields"].as_array_mut().into_iter().flatten();
    for field in fields {
        if !["username", "password"].contains(&text(field, "id"))
            && field.get("sectionId").is_none()
        {
            field["sectionId"] = json!("add more");
            needs = true;
        }
    }
    let has_it = list(json, "sections")
        .iter()
        .any(|one| text(one, "id") == "add more");
    if needs
        && !has_it
        && let Some(sections) = json["sections"].as_array_mut()
    {
        sections.push(json!({ "id": "add more", "title": "" }));
    }
}
