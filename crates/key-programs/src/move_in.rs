//! **Move in SSH keys…**: takes the keys of the owner out of `~/.ssh` and into Doma Keys.
//!
//! A key leaves its file only once Doma Keys has it on its disk, a server has taken it from there, and the 24 words are typed. If no server
//! knows the key, the file goes only when the owner says so ([`take_away`]). The public half stays beside it, and so do the owner's settings
//! for `ssh`, which find the key by that half.
//!
//! `~/.ssh/doma_ed25519` never moves in. It is Doma's own key for the profile, and Doma needs it before anybody is there.

use crate::agent::{Asked, Server, Store, Talk};
use crate::hosts;
use crate::keys::{Key, checksum, kind_of, public_of, tidy};
use crate::wire::Reader;
use base64::{Engine, engine::general_purpose::STANDARD};
use doma_keys::{Client, Id, NewEntry, Refusal, Secret, Status, field};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Mutex;
use std::thread;

const OWN: &str = ".ssh/doma_ed25519";
/// More than any key has.
const LONGEST: u64 = 64 * 1024;
/// So many names of servers are looked at, and so many are asked about one key.
const NAMES: usize = 40;
const TRIES: usize = 3;

/// A private key in the owner's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub file: PathBuf,
    /// The name behind the public half, or that of the file.
    pub name: String,
    /// `Ed25519`, `RSA, 4096 bits`. Empty if only the passphrase would tell.
    pub kind: String,
    /// The line for a server. Empty if only the passphrase would tell.
    pub public: String,
    /// The servers that `ssh` would show this key, as far as somebody can tell.
    pub servers: Vec<String>,
    pub needs_passphrase: bool,
    /// Why it can't move in.
    pub why_not: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub id: Id,
    pub file_is_gone: bool,
    /// The key is in Doma Keys, and its file stays until somebody has typed the 24 words.
    pub waits_for_words: bool,
    /// Its file stays only because nobody could try the key. For [`take_away`].
    pub left: Option<Left>,
    /// What has happened, for the owner.
    pub said: String,
}

/// A file whose key is in Doma Keys, and what was in it then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Left {
    file: PathBuf,
    was: String,
    entry: Id,
}

/// All private keys in `~/.ssh` and where the settings of `ssh` say that there is one, without Doma's own.
pub fn found(home: &Path) -> Vec<Found> {
    let folder = home.join(".ssh");
    let settings = Settings::read(home);
    let there = fs::read_dir(&folder).into_iter().flatten().flatten();
    let mut files: BTreeSet<PathBuf> = there.map(|file| file.path()).collect();
    files.extend(settings.files);
    files.remove(&home.join(OWN));
    let own = fs::read_to_string(home.join(format!("{OWN}.pub"))).unwrap_or_default();
    let own = public_of(&own);
    let mut all: Vec<Found> = files
        .iter()
        .filter_map(|file| look_at(file, own.as_deref()))
        .collect();
    for name in &settings.names {
        let Some(place) = Resolved::of(name) else {
            continue;
        };
        for key in all.iter_mut() {
            let is_named = |file: &String| expanded(home, file) == key.file;
            if place.files.iter().any(is_named) {
                key.servers.push(name.clone());
            }
        }
    }
    all
}

/// `None` if there is no private key in it, or Doma's own.
fn look_at(file: &Path, own: Option<&[u8]>) -> Option<Found> {
    let is_link = fs::symlink_metadata(file).ok()?.is_symlink();
    let opened = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(file)
        .ok()?;
    let about = opened.metadata().ok()?;
    if !about.is_file() || about.len() > LONGEST {
        return None;
    }
    let mut text = zeroize::Zeroizing::new(String::with_capacity(LONGEST as usize));
    opened.take(LONGEST).read_to_string(&mut text).ok()?;
    let start = text.trim_start();
    let (first, rest) = start.split_once('\n')?;
    if !(first.starts_with("-----BEGIN ") && first.contains("PRIVATE KEY-----")) {
        return None;
    }
    let (inside, mut needs_passphrase) = match first.contains("OPENSSH") {
        true => halves(rest)?,
        false => (None, start.contains("ENCRYPTED")),
    };
    let beside = fs::read_to_string(public_half(file)).unwrap_or_default();
    let public = inside.or_else(|| public_of(&beside));
    let comment = beside.split_whitespace().nth(2).map(|_| {
        let words = beside.split_whitespace().skip(2);
        words.collect::<Vec<_>>().join(" ")
    });
    let name = file.file_name()?.to_string_lossy().into_owned();
    let public = public.unwrap_or_default();
    if !public.is_empty() && own.is_some_and(|own| own == public) {
        return None;
    }
    let kind = kind_of(&public);
    let why_not = if is_link {
        Some("This is a link to a file in another place.".to_owned())
    } else if kind.starts_with("sk-") {
        needs_passphrase = false;
        Some("This key is on a security key, and only ssh can use it there.".into())
    } else if about.mode() & 0o077 != 0 {
        Some("Others on this computer can read this file, and ssh refuses such a key.".into())
    } else {
        None
    };
    let line = match public.is_empty() {
        true => String::new(),
        false => {
            let kind = Reader::new(&public).text().unwrap_or_default().to_owned();
            format!("{kind} {}", STANDARD.encode(&public))
        }
    };
    Some(Found {
        file: file.into(),
        name: comment.map_or(name, |name| tidy_name(&name)),
        kind,
        public: line,
        servers: Vec::new(),
        needs_passphrase,
        why_not,
    })
}

/// Old keys have the path of their file there.
fn tidy_name(name: &str) -> String {
    let short = name.rsplit('/').next().unwrap_or(name);
    short.chars().filter(|c| !c.is_control()).take(60).collect()
}

/// The public half in a file of OpenSSH, which nobody needs a passphrase for, and whether the other half has one.
fn halves(text: &str) -> Option<(Option<Vec<u8>>, bool)> {
    let (text, _) = text.split_once("-----END")?;
    let packed: zeroize::Zeroizing<String> =
        zeroize::Zeroizing::new(text.split_whitespace().collect());
    let bytes = zeroize::Zeroizing::new(STANDARD.decode(&*packed).ok()?);
    let mut read = Reader::new(bytes.strip_prefix(b"openssh-key-v1\0")?);
    let has_passphrase = read.text()? != "none";
    let (_, _, _) = (read.string()?, read.string()?, read.number()?);
    Some((Some(read.string()?.to_vec()), has_passphrase))
}

fn public_half(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".pub");
    name.into()
}

fn expanded(home: &Path, file: &str) -> PathBuf {
    match file.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => file.into(),
    }
}

/// `~/.ssh/id_ed25519`, so that it means the same on another computer.
fn short(home: &Path, file: &Path) -> String {
    match file.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => file.display().to_string(),
    }
}

/// What the owner's settings of `ssh` name.
#[derive(Default)]
struct Settings {
    names: Vec<String>,
    files: Vec<PathBuf>,
}

impl Settings {
    fn read(home: &Path) -> Settings {
        let mut settings = Settings::default();
        settings.add(home, &home.join(".ssh/config"), 0);
        // A key without a line of its own is for everybody, and most of all for these.
        let known = home.join(".ssh/known_hosts");
        for host in ["github.com", "gitlab.com", "codeberg.org"] {
            let mut find = Command::new("ssh-keygen");
            find.args(["-F", host, "-f"]).arg(&known);
            let is_new = !settings.names.iter().any(|name| name == host);
            if is_new && run(&mut find).is_ok_and(|output| output.status.success()) {
                settings.names.push(host.into());
            }
        }
        settings.names.truncate(NAMES);
        settings
    }

    fn add(&mut self, home: &Path, file: &Path, depth: usize) {
        let text = fs::read_to_string(file).unwrap_or_default();
        for line in text.lines() {
            let line = line.trim().replacen('=', " ", 1);
            let mut words = line.split_whitespace().map(|word| word.trim_matches('"'));
            match words
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "host" => {
                    let names = words.filter(|name| !name.contains(['*', '?', '!', '%']));
                    let names = names.filter(|name| !name.starts_with('-'));
                    for name in names.map(str::to_owned) {
                        if !self.names.contains(&name) {
                            self.names.push(name);
                        }
                    }
                }
                "identityfile" => {
                    let files = words.filter(|file| !file.contains('%') && *file != "none");
                    self.files.extend(files.map(|file| expanded(home, file)));
                }
                "include" if depth < 4 => {
                    for word in words {
                        let at = home.join(".ssh").join(expanded(home, word));
                        for file in matching(&at) {
                            self.add(home, &file, depth + 1);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// `config.d/*` and `config.d/*.conf`
fn matching(at: &Path) -> Vec<PathBuf> {
    let name = at.file_name().unwrap_or_default().to_string_lossy();
    let (Some((start, end)), Some(folder)) = (name.split_once('*'), at.parent()) else {
        return vec![at.into()];
    };
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let fits = |file: &fs::DirEntry| {
        let name = file.file_name();
        let name = name.to_string_lossy();
        name.starts_with(start) && name.ends_with(end) && !name.starts_with('.')
    };
    let mut files: Vec<PathBuf> = files.filter(fits).map(|file| file.path()).collect();
    files.sort();
    files
}

/// Where a name leads, as `ssh` itself says it.
struct Resolved {
    lines: Vec<(String, String)>,
    /// The private keys that it would try.
    files: Vec<String>,
}

impl Resolved {
    fn of(name: &str) -> Option<Resolved> {
        let output = run(Command::new("ssh").args(["-G", "--", name])).ok()?;
        output.status.success().then_some(())?;
        let said = String::from_utf8_lossy(&output.stdout).into_owned();
        let lines = said.lines().filter_map(|line| line.split_once(' '));
        let (files, lines): (Vec<_>, Vec<_>) = lines
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .partition(|(name, _)| name == "identityfile");
        let files = files.into_iter().map(|(_, file)| file).collect();
        Some(Resolved { lines, files })
    }

    fn get(&self, name: &str) -> Option<&str> {
        let mut lines = self.lines.iter();
        let (_, value) = lines.find(|(own, _)| own == name)?;
        Some(value.as_str()).filter(|value| *value != "none")
    }

    /// Why `ssh` doesn't find a key in Doma Keys here. 1Password, for example, has people write its own agent into these settings.
    fn asks_elsewhere(&self, own: Option<&Path>) -> Option<String> {
        const VARIABLE: &str = "SSH_AUTH_SOCK";
        let mut lines = self.lines.iter();
        let named = lines.find(|(name, _)| name == "identityagent");
        let named = named
            .map(|(_, agent)| agent.as_str())
            .filter(|agent| ![VARIABLE, "$SSH_AUTH_SOCK"].contains(agent));
        let of_the_session = std::env::var(VARIABLE).unwrap_or_default();
        let agent = named.unwrap_or(&of_the_session);
        if own.is_some_and(|own| own == Path::new(agent)) {
            return None;
        }
        Some(match (named, agent) {
            (Some(agent), _) => format!(
                "Your settings in ~/.ssh/config send ssh to another agent: IdentityAgent {}. Take that line out, and move the key in again.",
                doma_guard::clean(agent, 120)
            ),
            (None, "") => {
                "ssh finds Doma Keys once you sign in again. Move the key in again after that."
                    .into()
            }
            (None, agent) => format!(
                "ssh asks another agent on this computer, {}, and that one doesn't have the key.",
                doma_guard::clean(agent, 120)
            ),
        })
    }

    /// Without the owner's settings, or `ssh` would also try the files that they name.
    fn options(&self) -> Vec<String> {
        let mut options = vec!["-F".to_owned(), "/dev/null".into()];
        // Nobody signs in there under a name of their own.
        let is_git = hosts::is_built_in(self.get("hostname").unwrap_or_default());
        for name in [
            "HostName",
            "User",
            "Port",
            "HostKeyAlias",
            "UserKnownHostsFile",
            "GlobalKnownHostsFile",
            "ProxyCommand",
        ] {
            let value = match name {
                "User" if is_git => Some("git"),
                name => self.get(&name.to_ascii_lowercase()),
            };
            if let Some(value) = value {
                options.extend(["-o".into(), format!("{name}={value}")]);
            }
        }
        options
    }
}

/// What a server says about the key.
#[derive(Debug, PartialEq, Eq)]
enum Tried {
    /// It took the key out of Doma Keys.
    Taken,
    /// It is there, and lets nobody in with this key.
    Unknown,
    /// Nobody can say, because of this.
    Unclear(String),
}

/// Moves one key in, and takes its file away if that loses nothing. It can be done again, also after a stop in the middle. This waits for the
/// disk and for servers.
pub fn move_in(
    keys: &mut Client,
    home: &Path,
    found: &Found,
    passphrase: Option<Secret>,
) -> Result<Moved, String> {
    if let Some(why) = &found.why_not {
        return Err(why.clone());
    }
    let status = keys.status().map_err(sentence)?;
    if !status.is_open() {
        return Err(Refusal::Locked.to_string());
    }
    if found.needs_passphrase && passphrase.is_none() {
        return Err("This key has a passphrase. Type it once, and never again after that.".into());
    }
    let before = key_in(&found.file);
    let key = read(&found.file, passphrase)?;
    let own = fs::read_to_string(home.join(format!("{OWN}.pub"))).unwrap_or_default();
    if found.file == home.join(OWN) || public_of(&own).as_ref() == Some(&key.public) {
        return Err("This is Doma's own key for your profile. It always stays in its file.".into());
    }
    let file = short(home, &found.file);
    if !is_free_for(&key, &public_half(&found.file)) {
        return Err(format!(
            "{file}.pub belongs to another key. ssh finds this one by that file once it is in Doma Keys, so give that file another name first."
        ));
    }
    let places: Vec<(String, Resolved)> = found
        .servers
        .iter()
        .filter_map(|name| Some((name.clone(), Resolved::of(name)?)))
        // The way over another computer needs a key for that one, too.
        .filter(|(_, place)| place.get("proxyjump").is_none())
        .take(TRIES)
        .collect();

    // The profile's own way to its repository. It never asks Doma Keys.
    crate::git_host::set_back(home, &found.file)?;

    let private = key.file().ok_or("This key can't be used.")?;
    let mut entry = NewEntry::ssh_key(&found.name, Secret::new(private.as_str()))
        .moved_from(&short(home, &found.file));
    if let Some((_, place)) = places.first() {
        entry = entry.with(field::WEBSITE, place.get("hostname").unwrap_or_default());
    }
    tidy(&mut entry)?;
    let kept = keys.keep(entry.clone(), false).map_err(sentence)?;
    leave_public_half(&found.file, &key, &found.name)
        .map_err(|error| format!("{} can't be written: {error}.", found.file.display()))?;

    let mut moved = Moved {
        id: kept.id,
        file_is_gone: false,
        waits_for_words: false,
        left: None,
        said: String::new(),
    };
    let mut results = Vec::new();
    let agent = doma_keys::door::folder().map(|folder| folder.join("ssh"));
    // `any.invalid` never exists. It has what the owner's settings say for all servers.
    let general = || Some(("any.invalid".to_owned(), Resolved::of("any.invalid")?));
    let general = if places.is_empty() { general() } else { None };
    let mut asked = places.iter().chain(&general);
    if let Some(why) = asked.find_map(|(_, place)| place.asks_elsewhere(agent.as_deref())) {
        moved.said = format!("The key is in Doma Keys, and {file} stays, too. {why}");
        return Ok(moved);
    }
    for (name, place) in &places {
        let tried = match &agent {
            Some(agent) => at_server(agent, name, place, &key),
            None => Tried::Unclear("Doma Keys isn't there.".into()),
        };
        let is_enough = tried == Tried::Taken;
        results.push((name, tried));
        if is_enough {
            break;
        }
    }
    let taken = results.iter().find(|(_, tried)| *tried == Tried::Taken);
    let unclear = results.iter().find_map(|(name, tried)| match tried {
        Tried::Unclear(why) => Some((name, why)),
        _ => None,
    });
    let tried = match (taken, unclear) {
        (Some((name, _)), _) => format!("{name} took it from Doma Keys."),
        (None, Some((name, why))) => {
            moved.said = format!(
                "The key is in Doma Keys. It couldn't be tried at {name}, so {file} stays, too: {why}"
            );
            return Ok(moved);
        }
        (None, None) if !results.is_empty() => {
            let names: Vec<&str> = results.iter().map(|(name, _)| name.as_str()).collect();
            // Names of the owner's own settings, and they can be long.
            let names = doma_guard::clean(&names.join(", "), 120);
            format!("No server knows this key: {names}.")
        }
        (None, None) => "Doma knows no server to try it at.".into(),
    };
    let compared = keys.compare(entry).map_err(sentence)?;
    if !compared.file_may_go {
        let status = keys.status().unwrap_or_else(|_| Status::default());
        moved.waits_for_words = compared.is_same && !status.files_may_go();
        moved.said = match moved.waits_for_words {
            true => format!(
                "{tried} {file} stays until you have typed the 24 words. Without them, one forgotten password would lose the key."
            ),
            false => format!("Doma Keys has another key in its place, so {file} stays."),
        };
        return Ok(moved);
    }
    let left = Left {
        file: found.file.clone(),
        was: before.unwrap_or_default(),
        entry: moved.id.clone(),
    };
    if taken.is_none() {
        moved.said = format!(
            "The key is in Doma Keys. {tried} So nobody has tried it from there, and {file} stays, too."
        );
        moved.left = Some(left);
        return Ok(moved);
    }
    match removed(keys, home, &left) {
        Ok(gone) => (moved.file_is_gone, moved.said) = (true, format!("{tried} {gone}")),
        Err(why) => moved.said = why,
    }
    Ok(moved)
}

/// The owner wants the file away, although no server has taken the key from Doma Keys. **Put everything back…** brings it back.
pub fn take_away(keys: &mut Client, home: &Path, left: &Left) -> Result<Moved, String> {
    if !keys.status().map_err(sentence)?.files_may_go() {
        return Err(
            "The file stays until Doma Keys is open and the 24 words are typed. Without them, one forgotten password would lose the key."
                .into(),
        );
    }
    // Somebody can have deleted it since.
    let is_there = keys
        .details(&left.entry)
        .is_ok_and(|entry| entry.row.deleted.is_none());
    if !is_there {
        return Err("The key isn't in Doma Keys any more, so the file stays.".into());
    }
    Ok(Moved {
        id: left.entry.clone(),
        said: removed(keys, home, left)?,
        file_is_gone: true,
        waits_for_words: false,
        left: None,
    })
}

fn removed(keys: &mut Client, home: &Path, left: &Left) -> Result<String, String> {
    let file = short(home, &left.file);
    // Trying it took a while. What is in the file now could be another key, and nobody else would have that one.
    if key_in(&left.file).is_none_or(|now| now != left.was) {
        return Err(format!(
            "The key is in Doma Keys. {file} has changed meanwhile, so it stays. Look at what is in it now."
        ));
    }
    fs::remove_file(&left.file).map_err(|error| {
        format!("The key is in Doma Keys, but {file} can't be removed: {error}.")
    })?;
    // Without it, `doma hit` finds out later.
    let _ = keys.left_file(Some(&left.entry), &file);
    Ok(format!(
        "{file} is gone, and {file}.pub stays for your settings."
    ))
}

fn sentence(refusal: Refusal) -> String {
    refusal.to_string()
}

/// What is in this file, by its checksum.
fn key_in(file: &Path) -> Option<String> {
    let text = zeroize::Zeroizing::new(fs::read(file).ok()?);
    Some(checksum(&text))
}

/// Whether the public half of this key is there, or can be.
fn is_free_for(key: &Key, path: &Path) -> bool {
    match fs::read_to_string(path) {
        Ok(text) => text.trim().is_empty() || public_of(&text).as_ref() == Some(&key.public),
        Err(error) => error.kind() == io::ErrorKind::NotFound,
    }
}

/// `ssh` finds a key that isn't in a file any more by its public half. So that half is on the disk before the other one goes.
fn leave_public_half(file: &Path, key: &Key, name: &str) -> io::Result<()> {
    let path = public_half(file);
    let there = fs::read_to_string(&path).unwrap_or_default();
    if public_of(&there).as_ref() == Some(&key.public) {
        return Ok(());
    }
    let folder = path.parent().unwrap_or(Path::new("/"));
    let mut draft = tempfile::NamedTempFile::new_in(folder)?;
    writeln!(draft, "{} {name}", key.line())?;
    let draft_file = draft.as_file();
    draft_file.set_permissions(fs::Permissions::from_mode(0o644))?;
    draft_file.sync_all()?;
    draft.persist(&path)?;
    File::open(folder)?.sync_all()
}

/// Signs in with nothing but this key, and only out of Doma Keys.
fn at_server(agent: &Path, name: &str, place: &Resolved, key: &Key) -> Tried {
    let unclear = |error: &dyn std::fmt::Display| Tried::Unclear(format!("{error}."));
    let folder = match private_folder() {
        Ok(folder) => folder,
        Err(error) => return unclear(&error),
    };
    // `ssh` looks for the private half here, finds only the other one, and asks the agent.
    let file = folder.path().join("key");
    if let Err(error) = fs::write(public_half(&file), key.line()) {
        return unclear(&error);
    }
    let mut ssh = Command::new("ssh");
    // `-i` leaves out a file that isn't there.
    ssh.args(place.options()).arg("-o");
    ssh.arg(format!("IdentityFile=\"{}\"", file.display()));
    ssh.arg("-o")
        .arg(format!("IdentityAgent=\"{}\"", agent.display()));
    for option in [
        "BatchMode=yes",
        "ConnectTimeout=10",
        "ControlMaster=no",
        "ControlPath=none",
        "ForwardAgent=no",
        "IdentitiesOnly=yes",
        // It says how somebody was let in only then.
        "LogLevel=VERBOSE",
        "PermitLocalCommand=no",
        "PreferredAuthentications=publickey",
        "ServerAliveCountMax=2",
        "ServerAliveInterval=10",
        "StrictHostKeyChecking=yes",
        "UpdateHostKeys=no",
    ] {
        ssh.args(["-o", option]);
    }
    let output = match run(ssh.args(["-T", "--", name, "true"])) {
        Ok(output) => output,
        Err(error) => return unclear(&format!("ssh can't be started: {error}")),
    };
    let said = String::from_utf8_lossy(&output.stderr);
    let says = |text: &str| said.lines().any(|line| line.contains(text));
    if said
        .lines()
        .any(|line| line.starts_with("Authenticated to ") && line.contains("\"publickey\""))
    {
        return Tried::Taken;
    }
    if says("agent refused operation") {
        return Tried::Unclear("Doma Keys didn't sign.".into());
    }
    if says("Permission denied (") {
        return Tried::Unknown;
    }
    if says("Host key verification failed") {
        return Tried::Unclear("It isn't the server that this computer knows by this name.".into());
    }
    let mut lines = said.lines().map(str::trim).filter(|line| !line.is_empty());
    let last = lines.next_back().unwrap_or("it didn't say why");
    let last: String = last.chars().filter(|c| !c.is_control()).take(200).collect();
    Tried::Unclear(format!("{}.", last.trim_end_matches('.')))
}

/// Reads any file that `ssh` reads: `ssh-add` hands the key over to an agent of its own.
fn read(file: &Path, passphrase: Option<Secret>) -> Result<Key, String> {
    let odd = |error: io::Error| format!("This key can't be read: {error}.");
    let folder = private_folder().map_err(odd)?;
    let socket = folder.path().join("agent");
    let listener = UnixListener::bind(&socket).map_err(odd)?;
    // It prints what stands on its input, so the passphrase is in no file, in no word of a command and in nobody's environment.
    let ask = folder.path().join("ask");
    let mut script = File::options()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .open(&ask)
        .map_err(odd)?;
    script.write_all(b"#!/bin/sh\nexec cat\n").map_err(odd)?;
    drop(script);
    let mut add = Command::new("ssh-add");
    add.arg("-q").arg("--").arg(file);
    add.env("SSH_AUTH_SOCK", &socket)
        .env("SSH_ASKPASS", &ask)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = add
        .spawn()
        .map_err(|error| format!("ssh-add can't be started: {error}."))?;
    if let (Some(mut input), Some(passphrase)) = (child.stdin.take(), &passphrase) {
        // It may have found out already that it needs none.
        let _ = input.write_all(passphrase.reveal().as_bytes());
    }
    let hands = Hands::default();
    let output = thread::scope(|scope| {
        scope.spawn(|| {
            // Once for the key, and once more if there is a certificate beside it.
            for stream in listener.incoming() {
                let Ok(stream) = stream else { break };
                let is_over = rustix::net::sockopt::socket_peercred(&stream)
                    .is_ok_and(|peer| peer.pid == rustix::process::getpid());
                if is_over {
                    break;
                }
                let _ = Talk::default().run(stream, &hands);
            }
        });
        let output = child.wait_with_output();
        // Nobody else comes. This wakes the thread, which ends then.
        let _ = std::os::unix::net::UnixStream::connect(&socket);
        output
    });
    let output = output.map_err(odd)?;
    if let Some(key) = hands.key.into_inner().ok().flatten() {
        return Ok(key);
    }
    let said = String::from_utf8_lossy(&output.stderr);
    Err(match () {
        () if said.contains("UNPROTECTED PRIVATE KEY") => {
            "Others on this computer can read this file, and ssh refuses such a key.".into()
        }
        () if passphrase.is_some() => "This isn't the passphrase of this key.".into(),
        () => "Doma Keys can't use this sort of key. It stays in its file.".into(),
    })
}

/// An agent that only takes one key.
#[derive(Default)]
struct Hands {
    key: Mutex<Option<Key>>,
}

impl Store for Hands {
    fn keys(&self, _: Option<&Server>, _: &[Server]) -> Vec<(Vec<u8>, String)> {
        Vec::new()
    }

    fn allow(&self, _: &Asked) -> Option<Key> {
        None
    }

    fn keep(&self, key: Key) -> bool {
        match self.key.lock() {
            Ok(mut own) => {
                own.get_or_insert(key);
                true
            }
            Err(_) => false,
        }
    }
}

/// Where only the owner gets to, and preferably in memory.
fn private_folder() -> io::Result<tempfile::TempDir> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let mut make = tempfile::Builder::new();
    make.prefix("doma-keys-")
        .permissions(fs::Permissions::from_mode(0o700));
    match runtime.filter(|folder| folder.is_dir()) {
        Some(folder) => make.tempdir_in(folder),
        None => make.tempdir(),
    }
}

fn run(command: &mut Command) -> io::Result<Output> {
    command.env("LC_ALL", "C").stdin(Stdio::null()).output()
}
