//! `op`, one command after the other. What the real one does is in `crates/one-password` and in its recordings, and `doma-fake-op` does the same.
//!
//! | Job | Command |
//! | --- | --- |
//! | Sign in | `op account add --address … --email … --signin --raw` the first time, with `OP_SECRET_KEY`. Later the settings from [`SignIn::device`] and `op signin --raw`. Both at a terminal of our own, because that is where it asks for the code |
//! | List | `op item list --include-archive --format json` |
//! | Which vaults are the owner's | `op vault list`, `op vault get`, and for those that somebody has made `op vault user list` and `op vault group list`. Once for each session |
//! | Get | `op item get - --format json`, with the numbers of items and vaults in a pipe |
//! | Check | Up to 10: `op item get` for each. More: the list once more. And `op vault list` in any case |
//! | Change | `op item edit <number> --vault <number> --format json`, everything else through [`Hidden`] |
//! | New | `op item create --format json -`, with JSON in a pipe and [`MARK`](doma_keys::one_password::MARK) in it |
//! | Archive | `op item delete <number> --vault <number> --archive` |
//!
//! **No secret ever is in an argument that others can read,** and nothing that `op` says gets into a log.

use crate::json::{self, text};
use crate::network::Network;
use crate::program::Program;
use crate::run::{self, Done, Ends, Terminal};
use doma_keys::Secret;
use doma_keys::one_password::{
    At, Fate, Got, Item, Key, Line, List, Put, Said, SignIn, Sort, Trouble, Write,
};
use doma_one_password::hidden::{Hidden, field};
use doma_one_password::{Account, There};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, Permissions};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// It never gives up by itself.
const PATIENCE: Duration = Duration::from_secs(30);
/// Fifty items, one request for each.
const PATIENCE_WITH_MANY: Duration = Duration::from_secs(120);
/// A code counts for half a minute, and somebody has to find their phone.
const PATIENCE_WITH_CODE: Duration = Duration::from_secs(90);
/// So many items are asked for one by one.
const ONE_BY_ONE: usize = 10;

/// These say how to get to the internet, if it isn't the usual way.
const PROXY: [&str; 6] = [
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
];

/// Who asks.
#[derive(Debug)]
enum Session {
    /// The number of the user, and the word that `op` has given.
    Of { user: String, word: Secret },
    /// A service account, which needs no session.
    Token(Secret),
}

/// A sign-in that waits for the second factor.
struct Waits {
    terminal: Terminal,
    since: Instant,
}

/// `op` with a session. It lives as long as the connection to the service.
pub struct Op<'a> {
    program: Program,
    /// It was checked, and nobody but this program can write there.
    checked: Option<PathBuf>,
    /// Its home, its settings and its session. In `/run`, and only for this user.
    folder: PathBuf,
    /// The connection to the service. When it ends, whatever runs is killed.
    stops: Option<&'a UnixStream>,
    /// For the made-up one: what else is in its environment.
    more: Vec<(String, OsString)>,
    patience: Duration,
    session: Option<Session>,
    waits: Option<Waits>,
    /// The number of the account, and which vaults are nobody else's.
    vaults: Option<Vaults>,
    /// The version in which somebody has read an item last.
    read: BTreeMap<Key, u64>,
    network: Option<Network>,
}

#[derive(Debug, Clone, Default)]
struct Vaults {
    account: String,
    all: BTreeSet<String>,
    own: BTreeSet<String>,
    /// New items go there.
    takes_new: Option<String>,
}

impl<'a> Op<'a> {
    pub fn new(program: Program, folder: PathBuf, stops: Option<&'a UnixStream>) -> Op<'a> {
        Op {
            program,
            checked: None,
            folder,
            stops,
            more: Vec::new(),
            patience: PATIENCE,
            session: None,
            waits: None,
            vaults: None,
            read: BTreeMap::new(),
            network: None,
        }
    }

    /// For tests: the made-up `op` finds its account in a variable, and nobody wants to wait half a minute for one that says nothing.
    pub fn with(self, name: &str, value: impl Into<OsString>, patience: Duration) -> Op<'a> {
        let mut op = self;
        op.more.push((name.into(), value.into()));
        op.patience = patience;
        op
    }

    /// For the trial with the real `op` at a made-up server, which knows nothing about signing in.
    #[cfg(feature = "fake")]
    pub fn with_session(mut self, user: &str, word: Secret) -> Op<'a> {
        let program = self.program.get(None, &mut |_, _| {});
        self.checked = program.ok();
        self.session = Some(Session::Of {
            user: user.into(),
            word,
        });
        self
    }

    // ---- Starting it ----

    fn settings(&self) -> PathBuf {
        self.folder.join("config")
    }

    /// Folders that nobody else can look into, or it refuses.
    fn make_folders(&self) -> io::Result<()> {
        for name in ["home", "tmp", "run", "config"] {
            let mut make = DirBuilder::new();
            make.recursive(true)
                .mode(0o700)
                .create(self.folder.join(name))?;
        }
        Ok(())
    }

    fn command(&self) -> Result<Hidden, Trouble> {
        let mut op = Hidden::new(self.checked.as_ref().ok_or(Trouble::NoProgram)?);
        let command = op.command();
        command.env_clear();
        // Not even the message bus of this user. That is only for the link to the app.
        command.env("PATH", "/nowhere");
        for (name, folder) in [
            ("HOME", "home"),
            ("TMPDIR", "tmp"),
            ("XDG_RUNTIME_DIR", "run"),
            ("OP_CONFIG_DIR", "config"),
        ] {
            command.env(name, self.folder.join(folder));
        }
        command.env("USER", "doma-keys-1password");
        command.env("OP_BIOMETRIC_UNLOCK_ENABLED", "false");
        command.env("OP_LOAD_DESKTOP_APP_SETTINGS", "false");
        command.env("NO_COLOR", "1");
        let proxy = PROXY.iter();
        command.envs(proxy.filter_map(|name| Some((name, std::env::var_os(name)?))));
        command.envs(self.more.iter().map(|(name, value)| (name, value)));
        match &self.session {
            Some(Session::Of { user, word }) => {
                command.env(format!("OP_SESSION_{user}"), word.reveal());
            }
            Some(Session::Token(token)) => {
                command.env("OP_SERVICE_ACCOUNT_TOKEN", token.reveal());
            }
            None => {}
        }
        Ok(op)
    }

    /// One command with a session, until its end. `input` is a pipe, and without one it gets nothing at all.
    fn runs(
        &mut self,
        op: &mut Hidden,
        input: Option<&[u8]>,
        patience: Duration,
    ) -> Result<Done, Trouble> {
        let done = run::run(op, input, patience, self.stops)?;
        if done.is_signed_out() {
            self.session = None;
        }
        Ok(done)
    }

    /// The answer, which is JSON.
    fn asks(&mut self, words: &[&str]) -> Result<Value, Trouble> {
        let mut op = self.command()?;
        op.args(words).args(["--format", "json"]);
        let patience = self.patience;
        let done = self.runs(&mut op, None, patience)?;
        done.json()
    }

    // ---- The sign-in ----

    fn forgets(&mut self) {
        self.session = None;
        self.waits = None;
        self.vaults = None;
        self.read.clear();
    }

    /// The settings of `op`, with the account that this computer is known to. `None` if there is none for this email address.
    fn known(&self) -> Option<(String, Secret)> {
        let own = Zeroizing::new(fs::read_to_string(self.settings().join("config")).ok()?);
        let settings: Value = serde_json::from_str(&own).ok()?;
        let account = json::list(&settings, "accounts").first()?;
        let user = text_of_letters(text(account, "userUUID"))?;
        Some((user, Secret::from(own)))
    }

    fn put_settings(&self, device: Option<&Secret>) -> io::Result<()> {
        let folder = self.settings();
        match fs::remove_dir_all(&folder) {
            Err(why) if why.kind() != io::ErrorKind::NotFound => return Err(why),
            _ => self.make_folders()?,
        }
        fs::set_permissions(&folder, Permissions::from_mode(0o700))?;
        if let Some(device) = device.filter(|device| !device.is_empty()) {
            let mut file = File::options()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(folder.join("config"))?;
            file.write_all(device.reveal().as_bytes())?;
        }
        Ok(())
    }

    fn signs_in(&mut self, sign_in: SignIn, tell: &mut dyn FnMut(Said)) -> Result<Said, Trouble> {
        self.forgets();
        if self.network.is_none() {
            let network = Network::new();
            self.network = network
                .inspect_err(|why| tracing::warn!("Nobody will say when there is a network: {why}"))
                .ok();
        }
        if self.checked.is_none() {
            let mut tell = |done, all| tell(Said::Fetches { done, all });
            self.checked = Some(self.program.get(self.stops, &mut tell)?);
        }
        let odd = |why: io::Error| {
            tracing::error!("The folder for the program of 1Password can't be made: {why}");
            Trouble::Other("There is no place for the program of 1Password.".into())
        };
        if let Some(token) = sign_in.token.filter(|token| !token.is_empty()) {
            self.put_settings(None).map_err(odd)?;
            self.session = Some(Session::Token(token));
            // Whatever else it says about a token that it can't use.
            return self.is_in().map_err(|why| match why {
                Trouble::Other(_) | Trouble::NotAllowed => Trouble::WrongSignIn,
                why => why,
            });
        }
        self.put_settings(sign_in.device.as_ref()).map_err(odd)?;
        let known = self.known();
        let mut op = self.command()?;
        match &known {
            Some((user, _)) => {
                op.args(["signin", "--raw", "--account", user]);
            }
            None => {
                let address = address(&sign_in.address).ok_or(Trouble::WrongSignIn)?;
                let email = sign_in.email.trim();
                if email.is_empty() || email.starts_with('-') {
                    return Err(Trouble::WrongSignIn);
                }
                op.args(["account", "add", "--signin", "--raw", "--address"]);
                // Whose account it is is nobody's business either.
                let odd = |_| Trouble::WrongSignIn;
                op.hidden(&address).map_err(odd)?;
                op.arg("--email").hidden(email).map_err(odd)?;
                let key = sign_in.secret_key.reveal().trim();
                op.command().env("OP_SECRET_KEY", key);
            }
        }
        let terminal = Terminal::start(&mut op, sign_in.password, self.patience);
        let terminal = terminal.map_err(|why| {
            tracing::error!("The program of 1Password can't be started: {why}");
            Trouble::NoProgram
        })?;
        self.goes_on(terminal, None)
    }

    /// Answers what it asks, until it is in or wants the code.
    fn goes_on(&mut self, mut terminal: Terminal, code: Option<Secret>) -> Result<Said, Trouble> {
        match terminal.goes_on(code, self.stops)? {
            Ends::WantsCode => {
                self.waits = Some(Waits {
                    terminal,
                    since: Instant::now(),
                });
                Ok(Said::WantsCode)
            }
            Ends::Word(word) => {
                let (user, _) = self.known().ok_or_else(not_understood)?;
                self.session = Some(Session::Of { user, word });
                self.is_in()
            }
        }
    }

    /// The first question shows whether that counts, and whose it is.
    fn is_in(&mut self) -> Result<Said, Trouble> {
        let account = match self.look_at_vaults() {
            Ok(vaults) => vaults.account.clone(),
            Err(why) => {
                self.forgets();
                return Err(why);
            }
        };
        let known = self.known().map(|(_, device)| device);
        Ok(Said::SignedIn {
            account,
            device: known.unwrap_or_default(),
        })
    }

    // ---- The vaults ----

    fn list_of_vaults(&mut self) -> Result<Vec<(String, String)>, Trouble> {
        let answer = self.asks(&["vault", "list"])?;
        let all = answer.as_array().ok_or_else(not_understood)?;
        let all: Option<Vec<_>> = all
            .iter()
            .map(|vault| {
                Some((
                    text_of_letters(text(vault, "id"))?,
                    text(vault, "name").into(),
                ))
            })
            .collect();
        all.ok_or_else(not_understood)
    }

    fn look_at_vaults(&mut self) -> Result<&Vaults, Trouble> {
        let all = self.list_of_vaults()?;
        let is_service = matches!(self.session, Some(Session::Token(_)));
        let mut vaults = Vaults::default();
        for (id, _) in &all {
            let kind = match self.asks(&["vault", "get", id]) {
                Ok(vault) => text(&vault, "type").to_owned(),
                Err(why) if is_about_this(&why) => String::new(),
                Err(why) => return Err(why),
            };
            let is_own = match kind.as_str() {
                "PERSONAL" => {
                    // The smallest one, if there ever are two.
                    let before = vaults.takes_new.as_ref();
                    if before.is_none_or(|before| id < before) {
                        vaults.takes_new = Some(id.clone());
                    }
                    true
                }
                "USER_CREATED" => self.is_alone(id)?,
                _ => false,
            };
            if is_own {
                vaults.own.insert(id.clone());
            }
            vaults.all.insert(id.clone());
        }
        vaults.account = match &vaults.takes_new {
            Some(own) => own.clone(),
            // A service account has no vault of its own, and never gets another number. So the ones that it may see are what it is.
            None => {
                let who = match self.asks(&["whoami"]) {
                    Ok(who) => text(&who, "account_uuid").to_owned(),
                    Err(why) if is_about_this(&why) => String::new(),
                    Err(why) => return Err(why),
                };
                let sum = Sha256::digest(format!("os.doma account\n{who}\n{is_service}"));
                hex::encode(&sum[..13])
            }
        };
        if is_service && let [(only, _)] = &all[..] {
            vaults.takes_new = Some(only.clone());
        }
        Ok(self.vaults.insert(vaults))
    }

    /// Whether exactly one user may write there, and no group: a group could have anybody in it. **If nobody says so, somebody can.**
    fn is_alone(&mut self, vault: &str) -> Result<bool, Trouble> {
        let mut writers = |who: &str| -> Result<Option<usize>, Trouble> {
            match self.asks(&["vault", who, "list", vault]) {
                Ok(Value::Array(all)) => Ok(Some(all.iter().filter(|one| may_write(one)).count())),
                Ok(_) => Ok(None),
                Err(why) if is_about_this(&why) => Ok(None),
                Err(why) => Err(why),
            }
        };
        Ok(writers("user")? == Some(1) && writers("group")? == Some(0))
    }

    // ---- What there is ----

    fn lines(&mut self) -> Result<Vec<Line>, Trouble> {
        let answer = self.asks(&["item", "list", "--include-archive"])?;
        let all = answer.as_array().ok_or_else(not_understood)?;
        let lines: Option<Vec<Line>> = all.iter().map(json::line).collect();
        // One that nobody understands could be the one that everybody then takes for deleted.
        lines.ok_or_else(not_understood)
    }

    fn items(&mut self, keys: &[Key]) -> Result<Vec<Got>, Trouble> {
        let mut got: BTreeMap<Key, Got> = BTreeMap::new();
        let mut left: Vec<Key> = keys.to_vec();
        while !left.is_empty() {
            let wanted: Vec<Value> = left
                .iter()
                .map(|key| json!({ "id": key.item(), "vault": { "id": key.vault() } }))
                .collect();
            let mut op = self.command()?;
            op.args(["item", "get", "-", "--format", "json"]);
            let input = Value::Array(wanted).to_string();
            let patience = PATIENCE_WITH_MANY.min(self.patience * 4);
            let done = self.runs(&mut op, Some(input.as_bytes()), patience)?;
            let answers = done.all_json();
            let before = left.len();
            for answer in &answers {
                let Some(item) = json::item(answer) else {
                    // Its number is enough to say which one can't be read.
                    let id = text(answer, "id");
                    for key in left.iter().filter(|key| key.item() == id) {
                        let why = "It isn’t like any other item.".to_owned();
                        got.insert(key.clone(), Got::Not(why));
                    }
                    left.retain(|key| key.item() != id);
                    continue;
                };
                if left.contains(&item.key) {
                    self.read.insert(item.key.clone(), item.version);
                    left.retain(|key| *key != item.key);
                    got.insert(item.key.clone(), Got::Item(Box::new(item)));
                }
            }
            match done.trouble() {
                None if left.is_empty() => {}
                // It has left some out without a word.
                None if left.len() < before => {}
                None => {
                    let why = || Got::Not("1Password doesn’t give it away.".into());
                    got.extend(left.drain(..).map(|key| (key, why())));
                }
                Some(why) if is_about_this(&why) && done.is_about_a_line() => {
                    // Everything before this one has come, and everything behind it is still to come.
                    let key = left.remove(0);
                    got.insert(key, Got::Not("1Password doesn’t give it away.".into()));
                }
                Some(why) => return Err(why),
            }
        }
        let not = || Got::Not(String::new());
        Ok(keys
            .iter()
            .map(|key| got.get(key).cloned().unwrap_or_else(not))
            .collect())
    }

    /// `None`: `op` says that there is no such item. That can also be about its vault.
    fn one(&mut self, key: &Key) -> Result<Option<Item>, Trouble> {
        let mut op = self.command()?;
        op.args(["item", "get", key.item(), "--vault", key.vault()]);
        op.args(["--format", "json"]);
        let patience = self.patience;
        let done = self.runs(&mut op, None, patience)?;
        if done.is_no_item() {
            return Ok(None);
        }
        let item = json::item(&done.json()?).filter(|item| item.key == *key);
        item.map(Some).ok_or_else(not_understood)
    }

    fn fates(&mut self, keys: &[Key]) -> Result<Vec<Fate>, Trouble> {
        let vaults = self.list_of_vaults()?;
        let has_vault = |key: &Key| vaults.iter().any(|(id, _)| id == key.vault());
        let there: Option<BTreeSet<Key>> = match keys.len() > ONE_BY_ONE {
            true => Some(self.lines()?.into_iter().map(|line| line.key).collect()),
            false => None,
        };
        let mut fates = Vec::with_capacity(keys.len());
        for key in keys {
            if !has_vault(key) {
                fates.push(Fate::NoVault);
                continue;
            }
            let is_there = match &there {
                Some(there) => there.contains(key),
                None => self.one(key)?.is_some(),
            };
            fates.push(if is_there { Fate::There } else { Fate::Gone });
        }
        // A vault that goes away in between takes its items along, and that is no deletion.
        if fates.contains(&Fate::Gone) {
            let after = self.list_of_vaults()?;
            for (key, fate) in keys.iter().zip(&mut fates) {
                if *fate == Fate::Gone && !after.iter().any(|(id, _)| id == key.vault()) {
                    *fate = Fate::NoVault;
                }
            }
        }
        Ok(fates)
    }

    // ---- Changing it ----

    fn changes(&mut self, key: &Key, fields: &[Put]) -> Result<Item, Trouble> {
        let mut op = self.command()?;
        op.args(["item", "edit", key.item(), "--vault", key.vault()]);
        op.args(["--format", "json"]);
        let mut has_some = false;
        for put in fields {
            let Some((flag, argument)) = argument(put) else {
                continue;
            };
            if let Some(flag) = flag {
                op.arg(flag);
            }
            // Too long for an argument, or with a zero in it.
            op.hidden(argument).map_err(|_| Trouble::NotAllowed)?;
            has_some = true;
        }
        if !has_some {
            return Err(Trouble::NotAllowed);
        }
        let patience = self.patience;
        let done = self.runs(&mut op, None, patience)?;
        self.answer(&done)
    }

    /// The item as it is after a change.
    fn answer(&mut self, done: &Done) -> Result<Item, Trouble> {
        let item = json::item(&done.json()?).ok_or_else(not_understood)?;
        self.read.insert(item.key.clone(), item.version);
        Ok(item)
    }

    fn does(&mut self, write: &Write) -> Result<Item, Trouble> {
        match write {
            Write::Change { key, fields } => self.changes(key, fields),
            Write::New { mark, item } => {
                let vault = match &self.vaults {
                    Some(vaults) => vaults.takes_new.clone(),
                    None => self.look_at_vaults()?.takes_new.clone(),
                };
                // Never into one that somebody else reads.
                let vault = vault.ok_or(Trouble::NotAllowed)?;
                let mut op = self.command()?;
                op.args(["item", "create", "-", "--vault", &vault]);
                op.args(["--format", "json"]);
                let input = json::draft(mark, item).to_string();
                let patience = self.patience;
                let done = self.runs(&mut op, Some(input.as_bytes()), patience)?;
                self.answer(&done)
            }
            Write::Archive { key } => {
                let read = self.read.get(key).copied();
                // It is gone altogether, and the next look says so.
                let before = self.one(key)?.ok_or(Trouble::Faster)?;
                if read.is_some_and(|read| read != before.version) {
                    return Err(Trouble::Faster);
                }
                let mut op = self.command()?;
                op.args(["item", "delete", key.item(), "--vault", key.vault()]);
                op.arg("--archive");
                let patience = self.patience;
                let done = self.runs(&mut op, None, patience)?;
                if let Some(why) = done.trouble() {
                    return Err(why);
                }
                self.read.remove(key);
                Ok(Item {
                    is_archived: true,
                    ..before
                })
            }
        }
    }
}

/// `--title` and the like, and the argument itself. `None` for what `op` can't do: taking away a title or the main website, and a tag with a comma.
fn argument(put: &Put) -> Option<(Option<&'static str>, OsString)> {
    let own = put.value.as_ref().map(Secret::reveal).unwrap_or_default();
    match &put.at {
        At::Title | At::Website if own.is_empty() => None,
        At::Title => Some((Some("--title"), own.into())),
        At::Website => Some((Some("--url"), own.into())),
        At::Tags if own.contains(',') => None,
        At::Tags => Some((
            Some("--tags"),
            own.lines().collect::<Vec<_>>().join(",").into(),
        )),
        At::Piece(id) if id.is_empty() => None,
        At::Piece(id) => {
            // These three are always there, and everything else goes away with its value.
            let stays = matches!(put.sort, Sort::User | Sort::Password | Sort::Note);
            Some((
                None,
                match own.is_empty() && !stays {
                    true => {
                        let mut gone = field(id, "").into_encoded_bytes();
                        gone.pop();
                        gone.extend(b"[delete]");
                        String::from_utf8(gone).ok()?.into()
                    }
                    false => field(id, &json::value(put.sort, own)),
                },
            ))
        }
        At::New(_) if own.is_empty() => None,
        At::New(name) => {
            let (section, label) = json::place(name);
            let escaped = |name: &str| {
                let mut name = field(name, "").into_encoded_bytes();
                name.pop();
                String::from_utf8(name).ok()
            };
            // A bracket would begin the kind.
            if name.contains(['[', ']']) {
                return None;
            }
            let section = section.map(escaped);
            let section = match section {
                Some(section) => format!("{}.", section?),
                None => String::new(),
            };
            let (_, kind) = json::kind(put.sort);
            let own = json::value(put.sort, own);
            Some((
                None,
                format!("{section}{}[{kind}]={own}", escaped(label)?).into(),
            ))
        }
    }
}

fn not_understood() -> Trouble {
    Trouble::Other("The program of 1Password said something that Doma doesn’t understand.".into())
}

/// A sentence about this one item or vault, and not about the way to the server.
fn is_about_this(why: &Trouble) -> bool {
    matches!(why, Trouble::Other(_) | Trouble::NotAllowed)
}

/// A number that gets into an argument.
fn text_of_letters(text: &str) -> Option<String> {
    Key::new(text, "x").map(|key| key.vault().to_owned())
}

/// What the owner has typed can be the address of a page.
fn address(typed: &str) -> Option<String> {
    let host = typed.trim().trim_start_matches("https://");
    let host = host.split('/').next()?.to_lowercase();
    let fits = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
    let is_one = host.contains('.') && !host.starts_with(['-', '.']) && host.bytes().all(fits);
    is_one.then_some(host)
}

/// `op` names what somebody may do in a vault. **Only what is known to be harmless doesn't count.**
fn may_write(one: &Value) -> bool {
    const READS: [&str; 7] = [
        "view_items",
        "view_and_copy_passwords",
        "view_item_history",
        "copy_and_share_items",
        "print_items",
        "export_items",
        "allow_viewing",
    ];
    let rights = json::list(one, "permissions");
    let harmless = |right: &Value| {
        let right = right.as_str().unwrap_or_default().to_lowercase();
        READS.contains(&right.as_str())
    };
    rights.is_empty() || !rights.iter().all(harmless)
}

impl There for Op<'_> {
    fn list(&mut self) -> Result<List, Trouble> {
        if let Some(network) = &self.network {
            // Only what comes after this could change something.
            network.has_come();
        }
        let lines = self.lines()?;
        let is_new = |vaults: &Vaults| {
            let mut own = lines.iter().map(|line| line.key.vault());
            own.any(|vault| !vaults.all.contains(vault))
        };
        let vaults = match &self.vaults {
            Some(vaults) if !is_new(vaults) => vaults.clone(),
            _ => self.look_at_vaults()?.clone(),
        };
        Ok(List {
            account: vaults.account,
            own: vaults.own.into_iter().collect(),
            lines,
            unread: Vec::new(),
        })
    }

    fn get(&mut self, keys: &[Key]) -> Result<Vec<Got>, Trouble> {
        self.items(keys)
    }

    fn check(&mut self, keys: &[Key]) -> Result<Vec<Fate>, Trouble> {
        self.fates(keys)
    }

    fn write(&mut self, write: &Write) -> Result<Item, Trouble> {
        self.does(write).map_err(|why| match why {
            Trouble::Other(why) => Trouble::Other(without_secrets(why, write)),
            why => why,
        })
    }
}

/// A sentence of `op` can have in it what it was told.
fn without_secrets(mut text: String, write: &Write) -> String {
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
    text
}

impl Account for Op<'_> {
    fn is_signed_in(&self) -> bool {
        self.session.is_some()
    }

    fn sign_in(&mut self, sign_in: SignIn, tell: &mut dyn FnMut(Said)) -> Result<Said, Trouble> {
        self.signs_in(sign_in, tell)
    }

    fn code(&mut self, code: Secret) -> Result<Said, Trouble> {
        let waits = self.waits.take().ok_or(Trouble::WrongCode)?;
        if waits.since.elapsed() > PATIENCE_WITH_CODE {
            return Err(Trouble::WrongCode);
        }
        self.goes_on(waits.terminal, Some(code))
    }

    fn wait_for_network(&mut self, stream: &UnixStream) -> io::Result<Said> {
        match &self.network {
            Some(network) => network.wait(stream)?,
            // Then only the next job ends it.
            None => run::waits_for_words(stream)?,
        }
        Ok(Said::Network)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(at: At, sort: Sort, value: &str) -> Put {
        let value = Some(Secret::new(value)).filter(|value| !value.is_empty());
        Put { at, sort, value }
    }

    #[test]
    fn a_change_is_an_argument_that_means_nothing_else() {
        let told = |at, sort, value: &str| {
            argument(&put(at, sort, value)).map(|(flag, text)| {
                let text = text.into_string().unwrap();
                format!(
                    "{}{text}",
                    flag.map(|flag| format!("{flag} ")).unwrap_or_default()
                )
            })
        };
        let piece = |id: &str| At::Piece(id.into());
        let new = |name: &str| At::New(name.into());
        for (got, expected) in [
            (
                told(At::Title, Sort::Text, "A shop"),
                Some("--title A shop"),
            ),
            (told(At::Title, Sort::Text, ""), None),
            (
                told(At::Tags, Sort::Text, "one\ntwo"),
                Some("--tags one,two"),
            ),
            (told(At::Tags, Sort::Text, "a,b"), None),
            (told(At::Tags, Sort::Text, ""), Some("--tags ")),
            (
                told(piece("password"), Sort::Password, "a=b.c"),
                Some("password=a=b.c"),
            ),
            (
                told(piece("password"), Sort::Password, ""),
                Some("password="),
            ),
            (told(piece("a.b"), Sort::Hidden, ""), Some("a\\.b[delete]")),
            (
                told(piece("until"), Sort::Month, "12/2029"),
                Some("until=202912"),
            ),
            (told(piece(""), Sort::Text, "x"), None),
            (
                told(new("Card/PIN.2"), Sort::Hidden, "77"),
                Some("Card.PIN\\.2[password]=77"),
            ),
            (
                told(new("one-time password"), Sort::Code, "otpauth://x"),
                Some("one-time password[otp]=otpauth://x"),
            ),
            (told(new("a[text]=evil"), Sort::Text, "x"), None),
        ] {
            assert_eq!(got.as_deref(), expected);
        }
    }

    #[test]
    fn only_a_host_is_an_address() {
        for (typed, host) in [
            (
                " https://My.1password.com/signin ",
                Some("my.1password.com"),
            ),
            ("my.1password.eu", Some("my.1password.eu")),
            ("--help.x", None),
            ("my", None),
            ("a b.com", None),
            ("", None),
        ] {
            assert_eq!(address(typed).as_deref(), host, "{typed}");
        }
    }

    #[test]
    fn what_nobody_knows_is_a_right_to_write() {
        assert!(!may_write(
            &json!({ "permissions": ["view_items", "ALLOW_VIEWING"] })
        ));
        for rights in [
            json!([]),
            json!(["allow_editing"]),
            json!(["view_items", "dance"]),
            json!([3]),
        ] {
            assert!(may_write(&json!({ "permissions": rights })), "{rights}");
        }
        assert!(may_write(&json!({})));
    }
}
