//! The Git host: the SSH key that opens it, and what can be seen there.

use super::Here;
use crate::places::{Places, git_key, set_local};
use crate::{Failure, Result};
use doma_bus::types::{GitKey, GitState, Pushed, Repository};
use doma_history::Cancel;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::io::{Read, Seek};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long a host may take to say that it is there.
const PATIENCE: Duration = Duration::from_secs(45);
/// Making a key takes a fraction of a second, even on an old laptop.
const LOCAL: Duration = Duration::from_secs(30);

/// `git.json`: what happened last with both repositories.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Notes {
    pushed: Option<Pushed>,
}

fn notes(places: &Places) -> Notes {
    let text = places
        .read_own(&places.state.join("git.json"))
        .unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn note(places: &Places, change: impl FnOnce(&mut Notes)) -> Result<()> {
    let mut notes = notes(places);
    change(&mut notes);
    places.write_own(&places.state.join("git.json"), &serde_json::to_vec(&notes)?)
}

/// Remembers a push to the private repository. `message` is that of the newest version in it.
pub fn note_pushed(places: &Places, time: String, message: String) -> Result<()> {
    note(places, |notes| {
        notes.pushed = Some(Pushed { time, message })
    })
}

/// What Control Panel shows about both repositories. Asks nobody on the network, and makes no key.
pub fn state(places: &Places) -> GitState {
    let notes = notes(places);
    GitState {
        pushed: notes.pushed,
        key: key_at(places, &git_key(places)).ok(),
    }
}

/// The public half of the key for the Git host. Makes the key if this computer has none yet.
pub fn key(here: Here) -> Result<GitKey> {
    let path = git_key(here.places);
    if !path.exists() {
        if path != usual_key(here.places) {
            return Err(Failure::not_found(format!(
                "The SSH key {} isn't there any more. Choose another one, or go back to the one Doma makes.",
                shown(here.places, &path)
            )));
        }
        make(&path, here.computer)?;
    }
    key_at(here.places, &path)
}

/// Where the key is that Doma makes.
fn usual_key(places: &Places) -> PathBuf {
    places.home.join(".ssh/doma_ed25519")
}

fn shown(places: &Places, path: &Path) -> String {
    places
        .from_home(path)
        .unwrap_or_else(|| path.display().to_string())
}

fn public_half(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".pub");
    name.into()
}

fn key_at(places: &Places, path: &Path) -> Result<GitKey> {
    let there = std::fs::metadata(path).map_err(Failure::io(path))?;
    let public = match beside(&public_half(path)) {
        Some(public) => public,
        // It can always be worked out again from the private half.
        None => public_of(path)?,
    };
    let time = there
        .modified()
        .ok()
        .and_then(|time| jiff::Timestamp::try_from(time).ok());
    Ok(GitKey {
        public,
        path: shown(places, path),
        made_by_doma: path == usual_key(places),
        made: time.map(|time| time.round(jiff::Unit::Second).unwrap_or(time).to_string()),
    })
}

/// The public half that is beside a key. Everybody may see it, so it has to be one, and in this very file: any program can put a link or
/// something else there.
fn beside(path: &Path) -> Option<String> {
    let mut text = String::new();
    let file = super::place::open(path).ok()?;
    file.take(64 * 1024).read_to_string(&mut text).ok()?;
    public_line(&text)
}

/// The first line, if it is a public key.
fn public_line(text: &str) -> Option<String> {
    let line = text.lines().next()?.trim();
    doma_key_programs::keys::public_of(line)?;
    Some(line.to_owned())
}

fn public_of(path: &Path) -> Result<String> {
    let mut command = Command::new("ssh-keygen");
    // An empty passphrase, so that it fails for a key that has one instead of asking somebody.
    command.args(["-y", "-P", "", "-f"]).arg(path);
    let done = run(&mut command, LOCAL)?;
    match public_line(&done.out).filter(|_| done.success) {
        Some(public) => Ok(public),
        None if done.said.contains("incorrect passphrase") => Err(Failure::refused(format!(
            "{} has a passphrase, and Doma has nobody to ask for it when it looks for changes. Choose a key without one. \
             The disk of this computer is encrypted.",
            path.display()
        ))),
        None => Err(Failure::refused(format!(
            "{} isn't an SSH key: {}",
            path.display(),
            last_line(&done.said)
        ))),
    }
}

/// Makes a key. Its private half never leaves this computer.
fn make(path: &Path, computer: &str) -> Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
        .map_err(Failure::io(folder))?;
    let draft = tempfile::Builder::new()
        .prefix(".doma-")
        .tempdir_in(folder)
        .map_err(Failure::io(folder))?;
    let new = draft.path().join("key");
    let mut command = Command::new("ssh-keygen");
    command
        .args(["-q", "-t", "ed25519", "-N", "", "-C"])
        // The host lists it by this name, so that the owner can tell their computers apart there.
        .arg(format!("doma-{computer}"))
        .arg("-f")
        .arg(&new);
    let done = run(&mut command, LOCAL)?;
    if !done.success {
        return Err(Failure::failed(format!(
            "The SSH key for your Git host can't be made: {}",
            last_line(&done.said)
        )));
    }
    // The public half first. Without it, the private one would still work.
    for (from, to) in [
        (public_half(&new), public_half(path)),
        (new, path.to_owned()),
    ] {
        let mode = if to == path { 0o600 } else { 0o644 };
        std::fs::set_permissions(&from, PermissionsExt::from_mode(mode))
            .map_err(Failure::io(&from))?;
        std::fs::rename(&from, &to).map_err(Failure::io(&to))?;
    }
    Ok(())
}

/// Uses another key from now on. An empty path goes back to the one that Doma makes.
pub fn choose_key(places: &Places, path: &str) -> Result<()> {
    let path = path.trim();
    if path.is_empty() {
        return set_local(places, "git-key", None);
    }
    let file = match path.strip_prefix("~/") {
        Some(_) => places.at_home(path),
        None => PathBuf::from(path),
    };
    if !file.is_absolute() {
        return Err(Failure::refused(
            "Name the whole path of the key, starting with / or ~/.",
        ));
    }
    let there = std::fs::metadata(&file).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => Failure::not_found(format!("There is no file {path}.")),
        _ => Failure::io(&file)(error),
    })?;
    if file.extension() == Some(OsStr::new("pub")) {
        return Err(Failure::refused(
            "This is the public half of a key. Choose the file next to it, without .pub at the end.",
        ));
    }
    if file.starts_with(&places.profile) {
        return Err(Failure::refused(
            "This key is in your profile, from where it would be pushed. Move it to ~/.ssh first.",
        ));
    }
    // SSH ignores such a key without a word that anybody would see.
    if there.mode() & 0o077 != 0 {
        return Err(Failure::refused(format!(
            "Others on this computer can read {path}, and SSH refuses such a key. Run: sudo chmod 600 {path}"
        )));
    }
    public_of(&file)?;
    if file == usual_key(places) {
        return set_local(places, "git-key", None);
    }
    set_local(places, "git-key", Some(&shown(places, &file)))
}

/// Whether an address can be reached with this computer's key, and whether strangers can read what is there.
pub fn check(here: Here, address: &str) -> Result<Repository> {
    let address = address.trim();
    let folder = tempfile::tempdir().map_err(Failure::io("A temporary folder"))?;
    let options = doma_history::Options {
        key: Some(git_key(here.places)),
        ..doma_history::Options::default()
    };
    // Only to ask with. The owner's profile has nothing to do with an address they are still typing.
    let repository = doma_history::Repository::open(folder.path(), options)?;
    let strangers = match repository.strangers_can_read(address, &Cancel::new()) {
        Ok(strangers) => strangers,
        Err(error) => {
            return Ok(Repository {
                reachable: false,
                open_to_strangers: false,
                unsure: true,
                error: Some(error.to_string()),
            });
        }
    };
    let error = match strangers {
        // Whoever strangers can read, the owner can.
        Some(true) => None,
        _ => reach(here, address).err().map(|failure| failure.text),
    };
    Ok(Repository {
        reachable: error.is_none(),
        open_to_strangers: strangers == Some(true),
        unsure: strangers.is_none(),
        error,
    })
}

/// Asks the host for its branches, as this computer will when it pushes.
fn reach(here: Here, address: &str) -> Result<()> {
    let key = git_key(here.places);
    let is_ssh =
        !address.contains("://") && !address.starts_with('/') || address.starts_with("ssh://");
    if is_ssh && !key.exists() {
        return Err(Failure::not_found(
            "Your Git host doesn't know this computer yet. Copy the key below, and add it to your account there.",
        ));
    }
    let quoted = key
        .to_string_lossy()
        .replace('%', "%%")
        .replace('\'', "'\\''");
    let mut command = Command::new("git");
    command
        .env_clear()
        .env("HOME", &here.places.home)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GIT_ALLOW_PROTOCOL", "https:ssh:file:http")
        .env(
            "GIT_SSH_COMMAND",
            format!(
                "ssh -i '{quoted}' -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes -o StrictHostKeyChecking=accept-new \
                 -o ConnectTimeout=20 -o ForwardAgent=no -o PermitLocalCommand=no -o LogLevel=ERROR"
            ),
        )
        .args(["ls-remote", "--quiet", "--heads", "--", address])
        .current_dir("/");
    for (name, _) in std::env::vars_os() {
        // A proxy or another set of certificates is the owner's choice for the whole computer.
        let keep = name.to_string_lossy().to_lowercase();
        if keep.ends_with("_proxy") || keep.starts_with("ssl_cert") || keep == "git_ssl_cainfo" {
            command.env(&name, std::env::var_os(&name).unwrap_or_default());
        }
    }
    let done = run(&mut command, PATIENCE)?;
    if done.success {
        return Ok(());
    }
    let says = |words: &[&str]| words.iter().any(|word| done.said.contains(word));
    Err(
        if says(&[
            "Permission denied",
            "Authentication failed",
            "could not read",
            "403",
        ]) {
            Failure::new(
                "not-allowed",
                "The Git host didn't let Doma in. Add this computer's SSH key to your account there.",
            )
        } else if says(&[
            "not found",
            "does not appear to be a git repository",
            "does not exist",
        ]) {
            Failure::not_found(
                "There is no repository at this address, or this computer's SSH key may not open it.",
            )
        } else if says(&["IDENTIFICATION HAS CHANGED", "Host key verification failed"]) {
            Failure::refused(
                "The Git host identifies itself with another key than before. Somebody may be pretending to be it.",
            )
        } else if says(&[
            "Could not resolve host",
            "Network is unreachable",
            "No route to host",
            "Connection refused",
            "Connection reset",
            "Connection closed",
            "timed out",
            "Failed to connect",
            "Couldn't connect to server",
            "Could not connect to server",
        ]) {
            // The same words as when Doma looks for new versions.
            doma_history::Error::Unreachable {
                host: host_of(address).to_owned(),
            }
            .into()
        } else {
            Failure::new(
                "not-reachable",
                format!("The Git host can't be reached: {}", reason(&done.said)),
            )
        },
    )
}

/// `codeberg.org` in `git@codeberg.org:amber/profile.git` and in `https://codeberg.org/amber/profile.git`.
fn host_of(address: &str) -> &str {
    let (rest, ends): (&str, &[char]) = match address.split_once("://") {
        Some((_, rest)) => (rest, &['/', ':']),
        None => (address, &[':']),
    };
    // The name before the host may come with a password.
    let whole = rest.split('/').next().unwrap_or(rest);
    let rest = match whole.rsplit_once('@') {
        Some((_, host)) => host,
        None => rest,
    };
    rest.split(ends).next().unwrap_or(rest)
}

/// What git said about the reason. Its last lines are always the same advice about access rights.
fn reason(said: &str) -> &str {
    let advice = [
        "Could not read from remote repository",
        "Please make sure you have the correct access rights",
        "and the repository exists.",
    ];
    let mut lines = said
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !advice.iter().any(|advice| line.contains(advice)));
    lines.next_back().unwrap_or("it didn't say why")
}

struct Done {
    success: bool,
    out: String,
    said: String,
}

fn last_line(said: &str) -> &str {
    let mut lines = said
        .lines()
        .rev()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    lines.next().unwrap_or("it said nothing")
}

/// Runs a program that says little, and gives up on it after a while.
fn run(command: &mut Command, patience: Duration) -> Result<Done> {
    let program = command.get_program().to_string_lossy().into_owned();
    let file = || tempfile::tempfile().map_err(Failure::io("A temporary file"));
    let (mut out, mut said) = (file()?, file()?);
    let clone = |file: &std::fs::File| file.try_clone().map_err(Failure::io("A temporary file"));
    let mut child = command
        .stdin(Stdio::null())
        .stdout(clone(&out)?)
        .stderr(clone(&said)?)
        .spawn()
        .map_err(|error| Failure::unavailable(format!("{program} can't be started: {error}")))?;
    let ended = Pid::from_child(&child);
    let ended = pidfd_open(ended, PidfdFlags::empty()).map_err(Failure::os(&program))?;
    let until = Instant::now() + patience;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let wait = left.try_into().ok();
        match poll(&mut [PollFd::new(&ended, PollFlags::IN)], wait.as_ref()) {
            Err(rustix::io::Errno::INTR) => {}
            Ok(0) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::new(
                    "timeout",
                    "That took too long. Check your network connection, and try it again.",
                ));
            }
            _ => break,
        }
    }
    let status = child.wait().map_err(Failure::io(&program))?;
    let read = |file: &mut std::fs::File| {
        let mut bytes = Vec::new();
        let read = file
            .rewind()
            .and_then(|()| file.take(64 * 1024).read_to_end(&mut bytes));
        read.map_err(Failure::io(&program))?;
        Ok::<_, Failure>(String::from_utf8_lossy(&bytes).into_owned())
    };
    Ok(Done {
        success: status.success(),
        out: read(&mut out)?,
        said: read(&mut said)?,
    })
}
