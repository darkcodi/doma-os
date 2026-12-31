//! The program itself: what it is told, what it says, and the number at the end.

use super::edit::{self, Refused};
use super::shown::{KINDS, category, list, row, text, whole};
use super::{Account, Call, FOLDER, Fail, SESSION, VERSION, Wish, World, random};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use rustix::fs::{FileType, Mode, OFlags};
use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Permissions};
use std::io::{self, BufRead, BufReader, IsTerminal, Read, Write, stdin};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

/// These take a value behind them. Everything else that begins with two lines is a yes or a no.
const WITH_VALUE: [&str; 20] = [
    "account",
    "address",
    "categories",
    "category",
    "config",
    "current-vault",
    "destination-vault",
    "email",
    "encoding",
    "fields",
    "format",
    "secret-key",
    "session",
    "shorthand",
    "tags",
    "template",
    "title",
    "url",
    "vault",
    "generate-password",
];

const YES_OR_NO: [&str; 18] = [
    "all",
    "archive",
    "cache",
    "debug",
    "dry-run",
    "favorite",
    "force",
    "forget",
    "help",
    "include-archive",
    "iso-timestamps",
    "long",
    "no-color",
    "otp",
    "raw",
    "reveal",
    "signin",
    "version",
];

const NOT_SIGNED_IN: &str =
    "You are not currently signed in. Please run `op signin --help` for instructions";

/// What the kernel gives everybody who asks for the arguments of this program.
fn visible() -> Vec<String> {
    let text = fs::read("/proc/self/cmdline").unwrap_or_default();
    let text = String::from_utf8_lossy(&text).into_owned();
    text.trim_end_matches('\0')
        .split('\0')
        .skip(1)
        .map(String::from)
        .collect()
}

struct Told {
    words: Vec<String>,
    flags: BTreeMap<String, String>,
}

impl Told {
    fn parse(arguments: impl Iterator<Item = String>) -> Result<Told, Refused> {
        let mut told = Told {
            words: Vec::new(),
            flags: BTreeMap::new(),
        };
        let mut arguments = arguments;
        while let Some(argument) = arguments.next() {
            let short = match argument.as_str() {
                "-f" => Some("force"),
                "-h" => Some("help"),
                "-v" => Some("version"),
                _ => None,
            };
            let Some(flag) = short.or(argument.strip_prefix("--")) else {
                told.words.push(argument);
                continue;
            };
            let (name, value) = match flag.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (flag, None),
            };
            let value = match value {
                Some(value) => value,
                None if YES_OR_NO.contains(&name) => "true".into(),
                None if WITH_VALUE.contains(&name) => arguments
                    .next()
                    .ok_or((1, format!("flag needs an argument: --{name}")))?,
                None => return Err((1, format!("unknown flag: --{name}"))),
            };
            told.flags.insert(name.into(), value);
        }
        Ok(told)
    }

    fn flag(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }

    fn is(&self, name: &str) -> bool {
        self.flag(name) == Some("true")
    }

    /// Such as `item edit`.
    fn command(&self) -> String {
        let one = matches!(
            self.words.first().map(String::as_str),
            Some("signin" | "signout" | "whoami")
        );
        self.words[..self.words.len().min(if one { 1 } else { 2 })].join(" ")
    }
}

/// `op`, with the account in the folder that `DOMA_FAKE_OP` names.
pub fn main() -> ExitCode {
    let visible = visible();
    let Some(folder) = std::env::var_os(FOLDER) else {
        eprintln!("The made-up op needs a folder with an account in {FOLDER}.");
        return ExitCode::from(70);
    };
    let account = Account::open(Path::new(&folder));
    let mut op = Op {
        account,
        asked: 0,
        wish: Wish::default(),
        told: Told {
            words: Vec::new(),
            flags: BTreeMap::new(),
        },
    };
    let mut out = String::new();
    let code = match op.run(&mut out) {
        Ok(()) => 0,
        Err((code, why)) => {
            // What it has said before stays said.
            say(&out);
            out.clear();
            let now = jiff::Timestamp::now().strftime("%Y/%m/%d %H:%M:%S");
            eprintln!("[ERROR] {now} {why}");
            code
        }
    };
    say(&out);
    let call = Call {
        visible,
        code,
        requests: op.asked,
    };
    if let Err(why) = op.account.note(&call) {
        eprintln!("The made-up op can't write down that it was started: {why}");
        return ExitCode::from(70);
    }
    ExitCode::from(code)
}

/// Whoever has started it may be gone already.
fn say(text: &str) {
    let _ = io::stdout().write_all(text.as_bytes());
    let _ = io::stdout().flush();
}

struct Op {
    account: Account,
    told: Told,
    wish: Wish,
    asked: u64,
}

impl Op {
    fn run(&mut self, out: &mut String) -> Result<(), Refused> {
        self.told = Told::parse(std::env::args().skip(1))?;
        if self.told.is("version") {
            *out += &format!("{VERSION}\n");
            return Ok(());
        }
        let command = self.told.command();
        {
            let _alone = self.account.alone().map_err(broken)?;
            self.wish = self.account.wish_for(&command).map_err(broken)?;
        }
        if let Some(ms) = self.wish.takes_ms {
            std::thread::sleep(Duration::from_millis(ms));
        }
        match command.as_str() {
            "account list" => self.account_list(out),
            "account add" => self.account_add(out),
            "account forget" => self.account_forget(),
            "signin" => self.sign_in(out),
            "signout" => self.sign_out(),
            "whoami" => self.who_am_i(out),
            "vault list" => self.vault_list(out),
            "vault get" => self.vault_get(out),
            "vault user" | "vault group" => self.vault_members(out),
            "item list" => self.item_list(out),
            "item get" => self.item_get(out),
            "item create" => self.item_create(out),
            "item edit" => self.item_edit(out),
            "item delete" => self.item_delete(),
            "item template" => self.template(out),
            _ => Err((1, format!("unknown command \"{command}\" for \"op\""))),
        }
    }

    /// Doma never reads the tables that are for people.
    fn json(&self) -> Result<(), Refused> {
        let variable = std::env::var("OP_FORMAT").ok();
        match self.told.flag("format").or(variable.as_deref()) {
            Some("json") => Ok(()),
            _ => Err((70, "the made-up op only speaks JSON: --format json".into())),
        }
    }

    // The account, on this computer.

    fn config(&self) -> PathBuf {
        let variable = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let named = self
            .told
            .flag("config")
            .map(PathBuf::from)
            .or_else(|| variable("OP_CONFIG_DIR"));
        let usual = || variable("XDG_CONFIG_HOME").map(|folder| folder.join("op"));
        let home = || variable("HOME").unwrap_or_default().join(".config/op");
        named.or_else(usual).unwrap_or_else(home)
    }

    fn known(&self) -> Result<Vec<Value>, Refused> {
        let (folder, file) = (self.config(), self.config().join("config"));
        for (path, most) in [(&folder, 0o700), (&file, 0o600)] {
            let Ok(about) = fs::metadata(path) else {
                return Ok(Vec::new());
            };
            if about.permissions().mode() & 0o777 & !most != 0 {
                let path = path.display();
                return Err((
                    1,
                    format!(
                        "Can't continue. We can't safely access \"{path}\" because its permissions are too broad. Change its permissions to \
                     {most:o} and try again."
                    ),
                ));
            }
        }
        let text = fs::read(&file).map_err(broken)?;
        let config: Value = serde_json::from_slice(&text)
            .map_err(|_| (1, format!("cannot read config at {file:?}: invalid JSON")))?;
        Ok(list(&config, "accounts").to_vec())
    }

    /// **The Secret Key is in there as it is,** also with the real one.
    fn write_config(&self, accounts: &[Value], latest: &str) -> Result<(), Refused> {
        let folder = self.config();
        let mut make = fs::DirBuilder::new();
        make.recursive(true)
            .mode(0o700)
            .create(&folder)
            .map_err(broken)?;
        let config =
            json!({"latest_signin": latest, "device": "d".repeat(26), "accounts": accounts});
        let file = folder.join("config");
        fs::write(
            &file,
            serde_json::to_vec_pretty(&config).unwrap_or_default(),
        )
        .map_err(broken)?;
        fs::set_permissions(&file, Permissions::from_mode(0o600)).map_err(broken)
    }

    fn account_list(&self, out: &mut String) -> Result<(), Refused> {
        self.json()?;
        let known = self.known()?;
        let known: Vec<Value> = known.iter().map(shown_account).collect();
        print(out, &json!(known));
        Ok(())
    }

    fn account_add(&mut self, out: &mut String) -> Result<(), Refused> {
        let told = |name: &str| self.told.flag(name).map(String::from);
        let (address, email) = (told("address"), told("email"));
        let variable = std::env::var("OP_SECRET_KEY").ok();
        let mut from = Answers::new()?;
        let address = match address {
            Some(address) => address,
            None => from.line("Enter your sign-in address (example.1password.com): ")?,
        };
        if !address.contains('.') {
            return Err((1, "Can't sign in. Enter your full sign-in address.".into()));
        }
        let email = match email {
            Some(email) => email,
            None => from.line(&format!(
                "Enter the email address for your account on {address}: "
            ))?,
        };
        let key = match variable {
            Some(key) => key,
            None if from.is_terminal => {
                from.line(&format!("Enter the Secret Key for {email} on {address}: "))?
            }
            None => return Err((1, "missing OP_SECRET_KEY environment variable".into())),
        };
        let shorthand = told("shorthand");
        let shorthand =
            shorthand.unwrap_or_else(|| address.split('.').next().unwrap_or_default().into());
        let password = from.secret(&format!("Enter the password for {email} at {address}: "))?;
        let world = self.ask_unknown(2)?;
        let right = address == world.address && email == world.email;
        if !right || key != world.secret_key || password != world.password {
            return Err((7, NOT_SIGNED_IN.into()));
        }
        // Nobody has seen yet how the real one takes it. The strings in the program say how it asks.
        if let Some(code) = &world.code
            && from.line("Enter your six-digit authentication code: ")? != *code
        {
            return Err((7, NOT_SIGNED_IN.into()));
        }
        let mut accounts = self.known()?;
        accounts.retain(|one| text(one, "userUUID") != world.user);
        accounts.push(json!({
            "shorthand": shorthand, "accountUUID": world.account, "url": format!("https://{address}"), "email": email,
            "accountKey": key, "userUUID": world.user,
        }));
        self.write_config(&accounts, &shorthand)?;
        if self.told.is("signin") {
            self.new_session(&world, &shorthand, out)?;
        }
        Ok(())
    }

    fn account_forget(&self) -> Result<(), Refused> {
        self.write_config(&[], "")?;
        fs::remove_dir_all(sessions())
            .or_else(gone_is_fine)
            .map_err(broken)
    }

    // The session.

    /// The one that this command is for.
    fn chosen(&self) -> Result<Value, Refused> {
        let mut known = self.known()?;
        if known.is_empty() {
            return Err((
                1,
                "No accounts configured for use with 1Password CLI.".into(),
            ));
        }
        let variable = std::env::var("OP_ACCOUNT").ok();
        let Some(wanted) = self.told.flag("account").or(variable.as_deref()) else {
            return Ok(known.swap_remove(0));
        };
        let site = format!("https://{wanted}");
        let fits = |one: &&Value| {
            let names = ["shorthand", "accountUUID", "userUUID", "email", "url"];
            names
                .iter()
                .any(|name| [wanted, &site].contains(&text(one, name)))
        };
        let found = known.iter().find(fits).cloned();
        found.ok_or((1, format!("no accounts found matching filter {wanted:?}")))
    }

    fn sign_in(&mut self, out: &mut String) -> Result<(), Refused> {
        let account = self.chosen()?;
        let host = text(&account, "url")
            .trim_start_matches("https://")
            .to_owned();
        let question = format!(
            "Enter the password for {} at {host}: ",
            text(&account, "email")
        );
        let password = Answers::new()?.secret(&question)?;
        let world = self.ask_unknown(2)?;
        if password != world.password || text(&account, "accountKey") != world.secret_key {
            return Err((7, NOT_SIGNED_IN.into()));
        }
        self.new_session(&world, text(&account, "shorthand"), out)
    }

    fn new_session(&self, world: &World, shorthand: &str, out: &mut String) -> Result<(), Refused> {
        let token = BASE64_URL_SAFE_NO_PAD.encode(random::<32>());
        let mut make = fs::DirBuilder::new();
        make.recursive(true)
            .mode(0o700)
            .create(sessions())
            .map_err(broken)?;
        // The real one is encrypted with the token.
        let mut open = File::options();
        open.write(true).create_new(true).mode(0o600);
        let mut file = open.open(session(&token)).map_err(broken)?;
        file.write_all(world.user.as_bytes()).map_err(broken)?;
        if self.told.is("raw") {
            *out += &format!("{token}\n");
        } else {
            *out += &format!(
                "export OP_SESSION_{}=\"{token}\"\n# This command is meant to be used with your shell's eval function.\n# Run 'eval \
                 $(op signin --account {shorthand})' to sign in to your 1Password account.\n# Use the --raw flag to only output the \
                 session token.\n",
                world.user
            );
        }
        Ok(())
    }

    /// The token of a session that still goes on, which begins its half hour anew.
    fn session(&self, user: &str) -> Option<PathBuf> {
        let variables = [format!("OP_SESSION_{user}"), "OP_SESSION".into()];
        let variables = variables.iter().find_map(|name| std::env::var(name).ok());
        let token = self.told.flag("session").map(String::from).or(variables)?;
        let path = session(&token);
        let file = File::options().write(true).open(&path).ok()?;
        let last = file.metadata().ok()?.modified().ok()?;
        let age = SystemTime::now().duration_since(last).unwrap_or_default();
        file.set_modified(SystemTime::now()).ok()?;
        (age < SESSION).then_some(path)
    }

    fn sign_out(&mut self) -> Result<(), Refused> {
        let user = text(&self.chosen()?, "userUUID").to_owned();
        let session = self
            .session(&user)
            .ok_or((1, "session token not set in environment".to_owned()))?;
        self.ask_unknown(2)?;
        fs::remove_file(session).map_err(broken)
    }

    fn who_am_i(&self, out: &mut String) -> Result<(), Refused> {
        self.json()?;
        if std::env::var_os("OP_SERVICE_ACCOUNT_TOKEN").is_some() {
            let account = self.account.read().map_err(broken)?.account;
            print(
                out,
                &json!({ "account_uuid": account, "user_type": "SERVICE_ACCOUNT" }),
            );
            return Ok(());
        }
        let account = self.chosen()?;
        if self.session(text(&account, "userUUID")).is_none() {
            return Err((
                1,
                format!(
                    "no active session found for account {}",
                    text(&account, "shorthand")
                ),
            ));
        }
        let mut shown = shown_account(&account);
        shown["user_type"] = json!("HUMAN");
        print(out, &shown);
        Ok(())
    }

    // The server.

    /// Asks the server so many times, if it answers.
    fn count(&mut self, world: &mut World, times: u64) -> Result<(), Refused> {
        self.asked += times;
        world.requests += times;
        match self.wish.fail {
            Some(Fail::Silent) => {
                std::thread::sleep(Duration::from_secs(120));
                Err((1, "context deadline exceeded".into()))
            }
            Some(Fail::Down) => Err((
                9,
                "(500) Internal Server Error: Server experienced a fatal error.".into(),
            )),
            Some(Fail::Forbidden) => Err((
                6,
                "(403) Forbidden: You aren't authorized to access this resource.".into(),
            )),
            Some(Fail::SignedOut) => Err((7, NOT_SIGNED_IN.into())),
            Some(Fail::Busy) => Err((1, busy())),
            _ if self.wish.limit.is_some_and(|most| world.requests > most) => Err((1, busy())),
            _ => Ok(()),
        }
    }

    /// For a sign-in, which has no session yet.
    fn ask_unknown(&mut self, times: u64) -> Result<World, Refused> {
        if self.wish.fail == Some(Fail::Offline) {
            let host = "lookup my.1password.com: no such host";
            return Err((
                4,
                format!(
                    "failed to request.DoUnencrypted: Post \"/api/v3/auth/start\": dial tcp: {host}"
                ),
            ));
        }
        self.server(|op, world| op.count(world, times).map(|()| world.clone()))
    }

    /// Everything that needs a session. While it works, nobody else changes the account.
    fn with<T>(
        &mut self,
        does: impl FnOnce(&mut Op, &mut World, &mut Seen) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        let token = std::env::var("OP_SERVICE_ACCOUNT_TOKEN").ok();
        if token.is_none() {
            let user = text(&self.chosen()?, "userUUID").to_owned();
            if self.session(&user).is_none() {
                return Err((1, NOT_SIGNED_IN.into()));
            }
        }
        if self.wish.fail == Some(Fail::Offline) {
            let host = "lookup my.1password.com: no such host";
            return Err((
                1,
                format!("Get \"/api/v2/account/keysets\": dial tcp: {host}"),
            ));
        }
        let mut seen = Seen::read(self.told.flag("cache") != Some("false"));
        let done = self.server(|op, world| {
            op.count(world, if seen.any { 1 } else { 2 })?;
            let Some(token) = token else {
                return does(op, world, &mut seen);
            };
            if world.token != Some(token) {
                return Err((1, "failed to DecodeSACredentials: this is no token".into()));
            }
            // It sees nothing else, and what it changes there is what it is for.
            let own = world.vaults.len().saturating_sub(1);
            let hidden: Vec<_> = world.vaults.drain(..own).collect();
            let done = does(op, world, &mut seen);
            world.vaults.splice(..0, hidden);
            done
        });
        seen.any = true;
        seen.write();
        done
    }

    fn server<T>(
        &mut self,
        does: impl FnOnce(&mut Op, &mut World) -> Result<T, Refused>,
    ) -> Result<T, Refused> {
        let alone = self.account.alone().map_err(broken)?;
        let mut world = self.account.read().map_err(broken)?;
        let done = does(self, &mut world);
        // Also after an error: it has asked, and what came before the error has arrived.
        self.account.write(&world).map_err(broken)?;
        drop(alone);
        done
    }

    /// The numbers of the vaults that are meant.
    fn vaults(&mut self, world: &mut World, seen: &mut Seen) -> Result<Vec<String>, Refused> {
        let wanted = self.told.flag("vault").map(String::from);
        let fits = |vault: &&super::Vault| {
            wanted
                .as_ref()
                .is_none_or(|w| *w == vault.id || *w == vault.name)
        };
        let found: Vec<String> = world
            .vaults
            .iter()
            .filter(fits)
            .map(|vault| vault.id.clone())
            .collect();
        if let (Some(wanted), true) = (&wanted, found.is_empty()) {
            return Err((
                1,
                format!(
                    "{wanted:?} isn't a vault in this account. Specify the vault with its ID or name."
                ),
            ));
        }
        if found
            .iter()
            .any(|vault| seen.is_new("vault", vault, vault, world))
        {
            self.count(world, 1)?;
        }
        Ok(found)
    }

    fn vault_list(&mut self, out: &mut String) -> Result<(), Refused> {
        self.json()?;
        let list = self.with(|op, world, seen| {
            let found = op.vaults(world, seen)?;
            op.count(world, 1)?;
            let vaults = world.vaults.iter().filter(|vault| found.contains(&vault.id)).map(|vault| {
                let there = world.items.iter().filter(|item| item.vault == vault.id && item.trashed == "N");
                json!({
                    "id": vault.id, "name": vault.name, "content_version": vault.content_version,
                    "created_at": "2020-01-01T00:00:00Z", "updated_at": "2026-11-01T00:00:00Z", "items": there.count(),
                })
            });
            Ok(vaults.collect::<Vec<_>>())
        })?;
        print(out, &json!(list));
        Ok(())
    }

    /// The vault that a word means.
    fn one_vault(&mut self, at: usize) -> Result<super::Vault, Refused> {
        let wanted = self.told.words.get(at).cloned().unwrap_or_default();
        self.with(|op, world, _| {
            op.count(world, 1)?;
            let vaults = world.vaults.iter();
            let mut fits = vaults.filter(|vault| vault.id == wanted || vault.name == wanted);
            fits.next().cloned().ok_or((
                1,
                format!(
                    "{wanted:?} isn't a vault in this account. Specify the vault with its ID or name."
                ),
            ))
        })
    }

    fn vault_get(&mut self, out: &mut String) -> Result<(), Refused> {
        self.json()?;
        let vault = self.one_vault(2)?;
        let shown = json!({
            "id": vault.id, "name": vault.name, "content_version": vault.content_version, "type": vault.kind,
            "created_at": "2020-01-01T00:00:00Z", "updated_at": "2026-11-01T00:00:00Z",
        });
        print(out, &shown);
        Ok(())
    }

    /// `op vault user list`, and the same for groups.
    fn vault_members(&mut self, out: &mut String) -> Result<(), Refused> {
        self.json()?;
        let who = self.told.words[1].clone();
        let vault = self.one_vault(3)?;
        let one =
            |right: &str| json!({ "id": "M".repeat(26), "name": who, "permissions": [right] });
        let own = (who == "user").then(|| one("allow_managing"));
        let others = vault.others.iter().filter(|(kind, _)| *kind == who);
        let all = own.into_iter().chain(others.map(|(_, right)| one(right)));
        print(out, &json!(all.collect::<Vec<_>>()));
        Ok(())
    }

    fn item_list(&mut self, out: &mut String) -> Result<(), Refused> {
        self.json()?;
        let split = |name: &str| {
            self.told
                .flag(name)
                .map(|all| all.split(',').map(String::from).collect::<Vec<_>>())
        };
        let (kinds, tags) = (split("categories"), split("tags"));
        let kinds = kinds.map(|all| {
            all.iter()
                .map(|kind| kind.to_uppercase().replace(' ', "_"))
                .collect::<Vec<_>>()
        });
        let archive = self.told.is("include-archive")
            || std::env::var("OP_INCLUDE_ARCHIVE").is_ok_and(|v| v == "true");
        let only_favorites = self.told.is("favorite");
        let rows = self.with(|op, world, seen| {
            let vaults = op.vaults(world, seen)?;
            for vault in &vaults {
                if seen.is_new("list", vault, vault, world) {
                    op.count(world, 1)?;
                }
            }
            op.count(world, 1)?;
            let fits = |item: &&super::Item| {
                let own = list(&item.overview, "tags");
                let has = |tag: &String| {
                    own.iter().filter_map(Value::as_str).any(|own| {
                        own == tag
                            || own
                                .strip_prefix(tag.as_str())
                                .is_some_and(|rest| rest.starts_with('/'))
                    })
                };
                vaults.contains(&item.vault)
                    && (item.trashed == "N" || archive && item.trashed == "Y")
                    && kinds
                        .as_ref()
                        .is_none_or(|kinds| kinds.contains(&category(&item.template_uuid)))
                    && tags.as_ref().is_none_or(|tags| tags.iter().any(has))
                    && (!only_favorites || item.fave_index > 0)
            };
            Ok(world
                .items
                .iter()
                .filter(fits)
                .map(|item| row(world, item))
                .collect::<Vec<_>>())
        })?;
        print(out, &json!(rows));
        Ok(())
    }

    /// The number of an entry that `op` can see, in one of these vaults.
    fn find(
        &mut self,
        world: &mut World,
        seen: &mut Seen,
        wanted: &str,
        vault: Option<&str>,
    ) -> Result<String, Refused> {
        let in_vault = |item: &&super::Item| vault.is_none_or(|vault| item.vault == vault);
        let found = world
            .items
            .iter()
            .filter(in_vault)
            .filter(|item| item.uuid == wanted || text(&item.overview, "title") == wanted);
        let found: Vec<(String, String, bool)> = found
            .map(|item| (item.uuid.clone(), item.vault.clone(), item.trashed == "D"))
            .collect();
        match &found[..] {
            [(id, vault, false)] => {
                if seen.is_new("item", id, vault, world) {
                    self.count(world, 1)?;
                }
                Ok(id.clone())
            }
            [] => {
                self.count(world, 1)?;
                let place = vault
                    .map(|vault| format!(" in the {vault:?} vault"))
                    .unwrap_or_default();
                Err((
                    1,
                    format!(
                        "{wanted:?} isn't an item{place}. Specify the item with its UUID, name, or domain."
                    ),
                ))
            }
            [_] => {
                let place = vault
                    .map(|vault| format!(" in the {vault:?} vault"))
                    .unwrap_or_default();
                Err((1, format!("{wanted:?} isn't an item{place}.")))
            }
            several => {
                let ids = several
                    .iter()
                    .map(|(id, ..)| format!("\n\t{id}"))
                    .collect::<String>();
                Err((
                    1,
                    format!(
                        "More than one item matches {wanted:?}. Try again and specify the item by its ID: {ids}"
                    ),
                ))
            }
        }
    }

    fn item_get(&mut self, out: &mut String) -> Result<(), Refused> {
        self.json()?;
        let given = self.told.words.get(2).cloned();
        let vault = self.told.flag("vault").map(String::from);
        let nothing = || {
            (
                1,
                "\"-\" isn't an item. Specify the item with its UUID, name, or domain.".to_owned(),
            )
        };
        let wanted: Vec<(String, Option<String>)> = match given.as_deref() {
            Some("-") | None => {
                // A file or /dev/null isn't read. An empty pipe is as good as none.
                let input = piped()
                    .filter(|text| !text.trim().is_empty())
                    .ok_or_else(nothing)?;
                let mut wanted = Vec::new();
                for (value, line) in serde_json::Deserializer::from_str(&input)
                    .into_iter::<Value>()
                    .zip(1..)
                {
                    let value = value.map_err(|_| {
                        (
                            1,
                            format!("unable to process line {line}: invalid JSON in piped input"),
                        )
                    })?;
                    let several = value.as_array().cloned().unwrap_or_else(|| vec![value]);
                    wanted.extend(several.iter().map(|one| {
                        let vault = one["vault"]["id"].as_str().map(String::from);
                        (text(one, "id").to_owned(), vault)
                    }));
                }
                wanted
            }
            Some(one) => vec![(one.to_owned(), vault)],
        };
        let several = given.as_deref().is_none_or(|given| given == "-");
        self.with(|op, world, seen| {
            op.count(world, 1)?;
            for ((id, vault), line) in wanted.iter().zip(1..) {
                let found = op.find(world, seen, id, vault.as_deref());
                let found = found.map_err(|(code, why)| match several {
                    true if code == 1 => (1, format!("unable to process line {line}: {why}")),
                    _ => (code, why),
                })?;
                let item = world
                    .items
                    .iter()
                    .find(|item| item.uuid == found)
                    .ok_or_else(nothing)?;
                print(out, &whole(world, item));
            }
            Ok(())
        })
    }

    /// The change arrives at the server, unless something is wrong with it.
    fn arrives(&mut self, world: &mut World, vault: &str) -> Result<(), Refused> {
        self.count(world, 1)?;
        if self.wish.fail == Some(Fail::Conflict) {
            return Err((3, "(409) Conflict: Internal server conflict.".into()));
        }
        if world.vault(vault).is_some_and(|vault| vault.read_only) {
            return Err((
                6,
                "(403) Forbidden: You aren't authorized to access this resource.".into(),
            ));
        }
        Ok(())
    }

    /// It has arrived, and nobody hears of it.
    fn dies(&mut self, world: &World) {
        if self.wish.fail == Some(Fail::DiesAfterwards) {
            let _ = self.account.write(world);
            let _ = rustix::process::kill_process(
                rustix::process::getpid(),
                rustix::process::Signal::KILL,
            );
        }
    }

    fn item_create(&mut self, out: &mut String) -> Result<(), Refused> {
        self.json()?;
        let words: Vec<String> = self.told.words.iter().skip(2).cloned().collect();
        let from_pipe = words.first().is_some_and(|word| word == "-");
        let mut json = if from_pipe {
            let input = piped().unwrap_or_default();
            match serde_json::from_str::<Value>(&input) {
                Ok(json) if json.is_object() => json,
                _ if input.trim().is_empty() => {
                    return Err((1, "invalid JSON in piped input".into()));
                }
                _ => {
                    return Err((
                        1,
                        "unable to process line 1: invalid JSON in piped input".into(),
                    ));
                }
            }
        } else {
            let Some(kind) = self.told.flag("category") else {
                return Err((1, "provide the item category with '--category' flag".into()));
            };
            if kind.to_lowercase().starts_with("ssh") {
                return Err((70, "the made-up op makes no SSH keys".into()));
            }
            json!({"category": kind.to_uppercase().replace(' ', "_")})
        };
        if let Some(title) = self.told.flag("title") {
            json["title"] = json!(title);
        }
        if let Some(site) = self.told.flag("url") {
            json["urls"] = json!([{"primary": true, "href": site}]);
        }
        let arguments = words
            .into_iter()
            .filter(|word| word != "-")
            .collect::<Vec<_>>();
        let tags = self.told.flag("tags").map(String::from);
        let dry = self.told.is("dry-run");
        let shown = self.with(|op, world, seen| {
            let vault = op.vaults(world, seen)?.swap_remove(0);
            // It asks which kinds there are, each time.
            op.count(world, 1)?;
            let mut item = edit::made(&json, &vault)?;
            edit::assign(&mut item, &arguments)?;
            if let Some(tags) = tags {
                item.overview["tags"] = split_tags(&tags);
            }
            edit::tidy(&mut item);
            let checked = edit::check(&item);
            checked.map_err(|why| (1, format!("unable to process line 1: Validation: (validateVaultItem failed to Validate), {why}")))?;
            let mut shown = whole(world, &item);
            if let Some(shown) = shown.as_object_mut() {
                shown.shift_remove("last_edited_by");
                if json["favorite"] == true {
                    shown.insert("favorite".into(), json!(true));
                }
                if list(&json, "fields").is_empty() && arguments.is_empty() {
                    shown.shift_remove("additional_information");
                }
            }
            if !dry {
                op.arrives(world, &vault)?;
                world.items.push(item);
                world.has_changed(&vault);
                op.dies(world);
            }
            Ok(shown)
        })?;
        print(out, &shown);
        Ok(())
    }

    fn item_edit(&mut self, out: &mut String) -> Result<(), Refused> {
        self.json()?;
        let Some(wanted) = self.told.words.get(2).cloned() else {
            return Err((1, "accepts at least 1 arg(s), received 0".into()));
        };
        for name in ["url", "title"] {
            if self.told.flag(name) == Some("") {
                return Err((
                    1,
                    format!("invalid argument \"\" for \"--{name}\" flag: it's empty."),
                ));
            }
        }
        // Whatever is in a pipe has to be an entry, also if there are arguments and the pipe is empty.
        let json = match piped() {
            None => None,
            Some(input) => match serde_json::from_str::<Value>(&input) {
                Ok(json) if json.is_object() => Some(json),
                _ => {
                    self.with(|_, _, _| Ok(()))?;
                    return Err((1, "invalid JSON provided".into()));
                }
            },
        };
        let arguments = self.told.words[3..].to_vec();
        let told = |name: &str| self.told.flag(name).map(String::from);
        let (title, site, tags, favorite) =
            (told("title"), told("url"), told("tags"), told("favorite"));
        let dry = self.told.is("dry-run");
        let phone_first = self.wish.phone_first.clone();
        let shown = self.with(|op, world, seen| {
            let vault = match op.told.flag("vault") {
                Some(_) => Some(op.vaults(world, seen)?.swap_remove(0)),
                None => None,
            };
            op.count(world, 1)?;
            if let Some(first) = phone_first {
                world.change_item(&first.item, |item| edit::set_password(item, &first.password));
            }
            let id = op.find(world, seen, &wanted, vault.as_deref())?;
            let place = world.items.iter().position(|item| item.uuid == id).unwrap_or_default();
            let mut item = world.items[place].clone();
            if item.template_uuid == "114" {
                return Err((1, "SSH Key item editing in the CLI is not yet supported.".into()));
            }
            if let Some(json) = &json {
                edit::from_json(&mut item, json)?;
            }
            edit::assign(&mut item, &arguments)?;
            if let Some(title) = title {
                item.overview["title"] = json!(title);
            }
            if let Some(site) = site {
                edit::set_site(&mut item, &site);
            }
            if let Some(tags) = tags {
                item.overview["tags"] = split_tags(&tags);
            }
            if let Some(favorite) = favorite {
                item.fave_index = u64::from(favorite == "true");
            }
            edit::tidy(&mut item);
            edit::check(&item).map_err(|why| match json {
                Some(_) => (1, format!("unable to process line 1: Validation: (validateVaultItem failed to Validate), {why}")),
                None => (8, format!("validateVaultItem failed to Validate: {why}")),
            })?;
            item.item_version += 1;
            item.updated_at = super::now();
            if !dry {
                op.arrives(world, &item.vault)?;
                op.count(world, 1)?;
                world.has_changed(&item.vault);
                world.items[place] = item.clone();
                // It keeps what it has sent itself.
                seen.is_new("item", &item.uuid, &item.vault, world);
                op.dies(world);
            }
            Ok(whole(world, &item))
        })?;
        print(out, &shown);
        Ok(())
    }

    fn item_delete(&mut self) -> Result<(), Refused> {
        let Some(wanted) = self.told.words.get(2).cloned() else {
            return Err((1, "accepts at least 1 arg(s), received 0".into()));
        };
        let to = if self.told.is("archive") { "Y" } else { "D" };
        self.with(|op, world, seen| {
            let vault = match op.told.flag("vault") {
                Some(_) => Some(op.vaults(world, seen)?.swap_remove(0)),
                None => None,
            };
            let id = op.find(world, seen, &wanted, vault.as_deref())?;
            let there = world.items.iter().find(|item| item.uuid == id);
            let Some(vault) = there
                .filter(|item| item.trashed != to)
                .map(|item| item.vault.clone())
            else {
                return Ok(());
            };
            op.arrives(world, &vault)?;
            world.change_item(&id, |item| item.trashed = to.into());
            op.dies(world);
            Ok(())
        })
    }

    fn template(&mut self, out: &mut String) -> Result<(), Refused> {
        self.json()?;
        let words = self.told.words.clone();
        let words: Vec<&str> = words.iter().skip(2).map(String::as_str).collect();
        let shown = self.with(|op, world, _| {
            op.count(world, 1)?;
            match words[..] {
                ["list"] => {
                    let kinds = KINDS.iter().map(|(number, name)| json!({"uuid": number, "name": name}));
                    Ok(json!(kinds.collect::<Vec<_>>()))
                }
                ["get", kind] if kind.eq_ignore_ascii_case("login") => {
                    let field = |id: &str, kind: &str, purpose: &str| {
                        json!({"id": id, "type": kind, "purpose": purpose, "label": id, "value": ""})
                    };
                    let fields = [
                        field("username", "STRING", "USERNAME"),
                        field("password", "CONCEALED", "PASSWORD"),
                        field("notesPlain", "STRING", "NOTES"),
                    ];
                    Ok(json!({"title": "", "category": "LOGIN", "fields": fields}))
                }
                _ => Err((70, "the made-up op only has the template of a login".into())),
            }
        })?;
        print(out, &shown);
        Ok(())
    }
}

fn split_tags(tags: &str) -> Value {
    let tags: Vec<&str> = tags.split(',').filter(|tag| !tag.is_empty()).collect();
    json!(tags)
}

fn shown_account(one: &Value) -> Value {
    json!({
        "url": one["url"], "email": one["email"], "user_uuid": one["userUUID"], "account_uuid": one["accountUUID"],
        "shorthand": one["shorthand"],
    })
}

fn busy() -> String {
    "Too many requests. Your client has been rate-limited. Try again in 30 seconds".into()
}

fn broken(why: io::Error) -> Refused {
    (70, format!("the made-up op is broken: {why}"))
}

fn gone_is_fine(why: io::Error) -> io::Result<()> {
    match why.kind() {
        io::ErrorKind::NotFound => Ok(()),
        _ => Err(why),
    }
}

fn print(out: &mut String, value: &Value) {
    *out += &serde_json::to_string_pretty(value).unwrap_or_default();
    out.push('\n');
}

/// Where the sessions are: in `TMPDIR`, below a folder with the number of the user.
fn sessions() -> PathBuf {
    let user = rustix::process::getuid().as_raw();
    std::env::temp_dir().join(format!("com.agilebits.op.{user}"))
}

/// The name says nothing about the token.
fn session(token: &str) -> PathBuf {
    let turned: String = token
        .chars()
        .rev()
        .take(27)
        .filter(char::is_ascii_alphanumeric)
        .collect();
    sessions().join(format!(".{turned}"))
}

/// Everything in the pipe. `None` if the input is something else, such as a file or `/dev/null`: that isn't read.
fn piped() -> Option<String> {
    let about = rustix::fs::fstat(stdin()).ok()?;
    let kind = FileType::from_raw_mode(about.st_mode);
    if !matches!(kind, FileType::Fifo | FileType::Socket) {
        return None;
    }
    let mut text = String::new();
    stdin().read_to_string(&mut text).ok()?;
    Some(text)
}

/// Who answers its questions: a pipe, line by line and without a question, or somebody at a terminal.
struct Answers {
    from: BufReader<File>,
    is_terminal: bool,
}

impl Answers {
    fn new() -> Result<Answers, Refused> {
        let about = rustix::fs::fstat(stdin()).map_err(|why| broken(why.into()))?;
        let is_pipe = matches!(
            FileType::from_raw_mode(about.st_mode),
            FileType::Fifo | FileType::Socket
        );
        let from = if stdin().is_terminal() || is_pipe {
            rustix::io::dup(stdin())
        } else {
            rustix::fs::open("/dev/null", OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty())
        };
        let from = from.map_err(|why| broken(why.into()))?;
        Ok(Answers {
            from: BufReader::new(from.into()),
            is_terminal: !is_pipe,
        })
    }

    fn line(&mut self, question: &str) -> Result<String, Refused> {
        if self.is_terminal {
            eprint!("{question}");
        }
        let mut line = String::new();
        self.from.read_line(&mut line).map_err(broken)?;
        if line.is_empty() && self.is_terminal {
            return Err((1, "inappropriate ioctl for device".into()));
        }
        Ok(line.trim_end_matches(['\n', '\r']).to_owned())
    }

    /// The terminal doesn't show it.
    fn secret(&mut self, question: &str) -> Result<String, Refused> {
        let before = tcgetattr(self.from.get_ref()).ok();
        if let Some(before) = &before {
            let mut quiet = before.clone();
            quiet.local_modes.remove(LocalModes::ECHO);
            let _ = tcsetattr(self.from.get_ref(), OptionalActions::Now, &quiet);
        }
        let line = self.line(question);
        if let Some(before) = &before {
            let _ = tcsetattr(self.from.get_ref(), OptionalActions::Now, before);
        }
        line
    }
}

/// What this computer has fetched already, by the state of the vault at that time. The real one has it in the memory of a daemon, encrypted.
/// **One change in a vault makes everything in it old,** so whoever then asks for all entries fetches all of them again.
struct Seen {
    use_it: bool,
    any: bool,
    things: BTreeSet<String>,
}

impl Seen {
    fn read(use_it: bool) -> Seen {
        let text = fs::read_to_string(sessions().join("fetched"));
        let text = text.ok().filter(|_| use_it);
        Seen {
            use_it,
            any: text.is_some(),
            things: text.unwrap_or_default().lines().map(String::from).collect(),
        }
    }

    fn write(&self) {
        if self.use_it {
            let things: Vec<&str> = self.things.iter().map(String::as_str).collect();
            let _ = fs::write(sessions().join("fetched"), things.join("\n"));
        }
    }

    fn is_new(&mut self, what: &str, id: &str, vault: &str, world: &World) -> bool {
        let state = world.vault(vault).map_or(0, |vault| vault.content_version);
        let start = format!("{what} {id} ");
        let now = format!("{start}{state}");
        if self.things.contains(&now) {
            return false;
        }
        self.things.retain(|there| !there.starts_with(&start));
        self.things.insert(now);
        true
    }
}
