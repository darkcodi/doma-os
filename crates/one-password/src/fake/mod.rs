//! A made-up `op`, and the account that it opens. For tests only: its passwords open nothing, and nothing in it is encrypted.
//!
//! ```no_run
//! use doma_one_password::fake::{Account, FOLDER, Wish};
//! # let folder = std::path::Path::new("/tmp/x");
//! let phone = Account::make(folder)?;                                  // Sam, with the vaults Personal and Shared
//! let shop = phone.add_login("Shop", "https://shop.example", "sam", "first")?;
//! let mut op = std::process::Command::new("doma-fake-op");
//! op.env(FOLDER, folder).args(["item", "get", &shop, "--format", "json"]);
//! phone.set_password(&shop, "second")?;                                // Somebody has changed it on the phone
//! phone.wish(&Wish { limit: Some(phone.requests()? + 20), ..Wish::default() })?;
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! | In the folder | |
//! | --- | --- |
//! | `account.json` | [`World`]: who it is, the vaults, and the entries as 1Password itself keeps them, with what `op` never shows, such as a passkey |
//! | `wishes.toml` | [`Wish`]: what goes wrong |
//! | `calls.jsonl` | [`Call`]: every start, with the arguments **as every program could read them in `/proc`** |
//!
//! It does what the real one did in `tests/recordings`, and a test compares the two. **What isn't in there is a guess:** the sign-in after the
//! password (a wrong one, and a second factor), what a real server says when there were too many requests, and the answers to `vault get`,
//! `vault user list` and `vault group list`, which are like those in the documentation of 1Password.
//!
//! **A test of another package** has no `CARGO_BIN_EXE_doma-fake-op`. It takes this crate with the feature `fake` as a dev-dependency, and an example
//! with the one line `fn main() -> std::process::ExitCode { doma_one_password::fake::main() }`. Cargo puts that into `examples`, beside the programs.
//!
//! What it leaves out on purpose: everything that isn't JSON, the daemon that the real one starts and that keeps what it has fetched, and searching for
//! entries by address or tag below `item get`.

mod edit;
mod program;
mod shown;

pub use program::main;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The variable that names the folder with the account.
pub const FOLDER: &str = "DOMA_FAKE_OP";

/// The version of the real one that it does the same as.
pub const VERSION: &str = "2.42.0";

/// Who it is, and everything that they have. The phone and `op` see the same.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct World {
    /// Such as `my.1password.com`.
    pub address: String,
    pub email: String,
    pub password: String,
    pub secret_key: String,
    /// A computer that this account doesn't know has to say this, too.
    pub code: Option<String>,
    /// The token of a service account, which sees the last vault and nothing else.
    #[serde(default)]
    pub token: Option<String>,
    pub user: String,
    pub account: String,
    pub vaults: Vec<Vault>,
    pub items: Vec<Item>,
    /// How often somebody has asked the server.
    pub requests: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vault {
    pub id: String,
    pub name: String,
    /// Goes up with every change in it.
    pub content_version: u64,
    /// Somebody else shares it, and only for reading.
    #[serde(default)]
    pub read_only: bool,
    /// `PERSONAL` for the built-in one, `USER_CREATED`, or `EVERYONE`.
    #[serde(default)]
    pub kind: String,
    /// Who may do what in there, beside Sam: `user` or `group`, and the name of the right.
    #[serde(default)]
    pub others: Vec<(String, String)>,
}

/// An entry as 1Password itself keeps it. `op` makes something else of it, see `shown.rs`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub uuid: String,
    pub vault: String,
    /// `001` is a login. `shown.rs` has all of them.
    pub template_uuid: String,
    pub item_version: u64,
    /// `N`: no. `Y`: archived. `D`: deleted, and `op` doesn't see it any more.
    pub trashed: String,
    #[serde(default)]
    pub fave_index: u64,
    pub created_at: String,
    pub updated_at: String,
    pub overview: Value,
    pub details: Value,
}

/// What goes wrong. Without `times`, it stays like that until the next wish.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub struct Wish {
    pub fail: Option<Fail>,
    /// Only for these commands, such as `item edit`. Otherwise for everything that asks the server.
    pub only: Option<String>,
    /// After that often, everything is fine again.
    pub times: Option<u32>,
    /// How long each start takes longer.
    pub takes_ms: Option<u64>,
    /// So many requests altogether, and then [`Fail::Busy`]. [`Account::requests`] says how many there were.
    pub limit: Option<u64>,
    /// Right before `op` changes something, the phone sets the password of this entry.
    pub phone_first: Option<PhoneFirst>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhoneFirst {
    pub item: String,
    pub password: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Fail {
    /// No network.
    Offline,
    /// The server says nothing. `op` waits, and this one for two minutes.
    Silent,
    /// The server is broken.
    Down,
    /// Too many requests.
    Busy,
    /// The server has ended the session. `op` had thought that it goes on.
    SignedOut,
    /// Not allowed.
    Forbidden,
    /// Somebody else was faster. Only for changes.
    Conflict,
    /// The change is on the server, and `op` is killed before it can say so.
    DiesAfterwards,
}

/// One start of `op`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Call {
    /// What stood in `/proc`. No secret may be in there.
    pub visible: Vec<String>,
    pub code: u8,
    pub requests: u64,
}

pub struct Account {
    folder: PathBuf,
}

impl Account {
    /// A new one, for somebody called Sam, with the password `amber`.
    pub fn make(folder: &Path) -> io::Result<Account> {
        let vault = |id: &str, name: &str| Vault {
            id: id.repeat(26),
            name: name.into(),
            content_version: 1,
            read_only: false,
            kind: if id == "p" {
                "PERSONAL"
            } else {
                "USER_CREATED"
            }
            .into(),
            others: match id {
                "p" => Vec::new(),
                _ => vec![("user".into(), "allow_editing".into())],
            },
        };
        Account::with(
            folder,
            &World {
                address: "my.1password.com".into(),
                email: "sam@example.invalid".into(),
                password: "amber".into(),
                secret_key: "A3-AAAAAA-AAAAAA-AAAAA-AAAAA-AAAAA-AAAAA".into(),
                code: None,
                token: None,
                user: "B".repeat(26),
                account: "A".repeat(26),
                vaults: vec![vault("p", "Personal"), vault("t", "Shared")],
                items: Vec::new(),
                requests: 0,
            },
        )
    }

    pub fn with(folder: &Path, world: &World) -> io::Result<Account> {
        fs::create_dir_all(folder)?;
        let account = Account::open(folder);
        account.write(world)?;
        Ok(account)
    }

    /// One that is there already.
    pub fn open(folder: &Path) -> Account {
        Account {
            folder: folder.into(),
        }
    }

    pub fn world(&self) -> io::Result<World> {
        let _alone = self.alone()?;
        self.read()
    }

    /// Changes anything at all, while no `op` looks.
    pub fn change<T>(&self, how: impl FnOnce(&mut World) -> T) -> io::Result<T> {
        let _alone = self.alone()?;
        let mut world = self.read()?;
        let answer = how(&mut world);
        self.write(&world)?;
        Ok(answer)
    }

    /// Changes one entry, as the app on the phone does: it has a new version and a new time.
    pub fn change_item(&self, id: &str, how: impl FnOnce(&mut Item)) -> io::Result<()> {
        self.change(|world| world.change_item(id, how))?
            .ok_or_else(|| io::Error::other(format!("no entry has the number {id}")))
    }

    /// The first vault is where new ones go. The number is what `op` calls `id`.
    pub fn add_login(
        &self,
        title: &str,
        website: &str,
        user: &str,
        password: &str,
    ) -> io::Result<String> {
        let overview = json!({
            "title": title, "url": website, "URLs": [{"l": "website", "u": website}], "ainfo": user, "ps": 50,
        });
        let details = json!({
            "fields": [
                {"designation": "username", "name": "username", "type": "T", "value": user},
                {"designation": "password", "name": "password", "type": "P", "value": password},
            ],
            "notesPlain": "", "passwordHistory": [], "sections": [],
        });
        self.add("001", overview, details)
    }

    /// Any kind of entry, as 1Password itself keeps it. `tests/recordings` has one of most of them.
    pub fn add(&self, template: &str, overview: Value, details: Value) -> io::Result<String> {
        self.change(|world| {
            let vault = world.vaults[0].id.clone();
            world.add(&vault, template, overview, details)
        })
    }

    pub fn set_password(&self, id: &str, password: &str) -> io::Result<()> {
        self.change_item(id, |item| edit::set_password(item, password))
    }

    /// Only the phone can do that. `op` neither shows it nor says that there is one.
    pub fn add_passkey(&self, id: &str, site: &str) -> io::Result<()> {
        self.change_item(id, |item| {
            item.details["passkey"] =
                json!({"rpId": site, "credentialId": "AAAA", "privateKey": "made-up"});
            item.overview["passkey"] = json!({"rpId": site, "credentialIds": ["AAAA"]});
        })
    }

    pub fn archive(&self, id: &str) -> io::Result<()> {
        self.change_item(id, |item| item.trashed = "Y".into())
    }

    pub fn delete(&self, id: &str) -> io::Result<()> {
        self.change_item(id, |item| item.trashed = "D".into())
    }

    /// The entry in the other vault is a new one with a new number, and the old one is deleted.
    pub fn move_to(&self, id: &str, vault: &str) -> io::Result<String> {
        let old = self.item(id)?;
        self.delete(id)?;
        self.change(|world| world.add(vault, &old.template_uuid, old.overview, old.details))
    }

    pub fn item(&self, id: &str) -> io::Result<Item> {
        let mut items = self.world()?.items.into_iter();
        items
            .find(|item| item.uuid == id)
            .ok_or_else(|| io::Error::other(format!("no entry has the number {id}")))
    }

    pub fn requests(&self) -> io::Result<u64> {
        Ok(self.world()?.requests)
    }

    /// From now on, and instead of the last one. [`Wish::default`]: everything works.
    pub fn wish(&self, wish: &Wish) -> io::Result<()> {
        let _alone = self.alone()?;
        self.write_wish(wish)
    }

    pub fn calls(&self) -> io::Result<Vec<Call>> {
        let _alone = self.alone()?;
        let text = match fs::read_to_string(self.folder.join("calls.jsonl")) {
            Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            text => text?,
        };
        text.lines()
            .map(|line| serde_json::from_str(line).map_err(Into::into))
            .collect()
    }

    /// Until it is dropped, every other `op` and every phone waits.
    fn alone(&self) -> io::Result<File> {
        let file = File::create(self.folder.join("lock"))?;
        file.lock()?;
        Ok(file)
    }

    fn read(&self) -> io::Result<World> {
        Ok(serde_json::from_slice(&fs::read(
            self.folder.join("account.json"),
        )?)?)
    }

    fn write(&self, world: &World) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(world)?;
        fs::write(self.folder.join("account.new"), text)?;
        fs::rename(
            self.folder.join("account.new"),
            self.folder.join("account.json"),
        )
    }

    fn read_wish(&self) -> io::Result<Wish> {
        match fs::read_to_string(self.folder.join("wishes.toml")) {
            Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(Wish::default()),
            text => toml::from_str(&text?).map_err(io::Error::other),
        }
    }

    fn write_wish(&self, wish: &Wish) -> io::Result<()> {
        let text = toml::to_string(wish).map_err(io::Error::other)?;
        fs::write(self.folder.join("wishes.toml"), text)
    }

    /// The wish that counts for this command, which is one time less afterwards.
    fn wish_for(&self, command: &str) -> io::Result<Wish> {
        let mut wish = self.read_wish()?;
        if wish.only.as_ref().is_some_and(|only| only != command) || wish.times == Some(0) {
            return Ok(Wish::default());
        }
        if let Some(times) = &mut wish.times {
            *times -= 1;
            self.write_wish(&wish)?;
        }
        Ok(wish)
    }

    fn note(&self, call: &Call) -> io::Result<()> {
        let _alone = self.alone()?;
        let calls = self.folder.join("calls.jsonl");
        let mut file = File::options().append(true).create(true).open(calls)?;
        writeln!(file, "{}", serde_json::to_string(call)?)
    }
}

impl World {
    fn vault(&self, id: &str) -> Option<&Vault> {
        self.vaults.iter().find(|vault| vault.id == id)
    }

    fn change_item(&mut self, id: &str, how: impl FnOnce(&mut Item)) -> Option<()> {
        let item = self.items.iter_mut().find(|item| item.uuid == id)?;
        how(item);
        item.item_version += 1;
        item.updated_at = now();
        let vault = item.vault.clone();
        self.has_changed(&vault);
        Some(())
    }

    fn add(&mut self, vault: &str, template: &str, overview: Value, details: Value) -> String {
        let uuid = number();
        self.items.push(Item {
            uuid: uuid.clone(),
            vault: vault.into(),
            template_uuid: template.into(),
            item_version: 1,
            trashed: "N".into(),
            fave_index: 0,
            created_at: now(),
            updated_at: now(),
            overview,
            details,
        });
        self.has_changed(vault);
        uuid
    }

    fn has_changed(&mut self, vault: &str) {
        for there in self.vaults.iter_mut().filter(|there| there.id == vault) {
            there.content_version += 1;
        }
    }
}

fn now() -> String {
    jiff::Timestamp::now().to_string()
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    let mut from = File::open("/dev/urandom").expect("there are random numbers");
    from.read_exact(&mut bytes)
        .expect("there are random numbers");
    bytes
}

/// 26 letters and digits, as everything in 1Password has them.
fn number() -> String {
    let letters = b"abcdefghijklmnopqrstuvwxyz234567";
    let bytes: [u8; 26] = random();
    bytes
        .iter()
        .map(|byte| char::from(letters[usize::from(byte % 32)]))
        .collect()
}

/// How long the real one waits without a word before it needs the password again.
const SESSION: Duration = Duration::from_secs(30 * 60);
