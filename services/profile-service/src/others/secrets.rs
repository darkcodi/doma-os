//! Passwords, letting computers in, and the recovery key (docs/SECURITY.md, "Secrets"). The work itself is done by
//! `doma-secrets`.

use super::Here;
use super::place::{Content, Home, Placed};
use crate::held::{self, Held};
use crate::included::{LeftOut, Seen, Stamp, name_of_place};
use crate::places::Places;
use crate::{Failure, Result};
use doma_bus::types;
use doma_guard::files::Include;
use doma_history::{KeyHolder, NoKey, Side};
use doma_profile::{Change, Setup, file_rule};
use doma_secrets::{Access, For, Merged, RecoveryKey, Renewed, Replace, Secrets, Stored};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// Nobody types that much.
const LONGEST: usize = 64 * 1024;
/// How long another program may take to write what it promised.
const PATIENCE: Duration = Duration::from_secs(10);

pub fn failure(error: doma_secrets::Error) -> Failure {
    use doma_secrets::Error;
    let code = match &error {
        Error::NotAllowed(_) => "not-allowed",
        Error::NotSetUp | Error::Unseen(_) => "needs-recovery-key",
        Error::KeyChanged(_) => "changed",
        Error::NotFound(_) => "not-found",
        Error::BeingWritten(_) => "keeps-changing",
        Error::Newer => "newer-schema",
        Error::Io { .. } | Error::Damaged(_) | Error::Other(_) => "failed",
        _ => "refused",
    };
    Failure::new(code, error.to_string())
}

pub fn open(here: Here) -> Result<Secrets> {
    open_at(here.places)
}

pub fn open_at(places: &Places) -> Result<Secrets> {
    Secrets::open(&places.active(), &places.key()).map_err(failure)
}

/// Reads a password or passphrase that somebody sent as a descriptor.
pub fn read(from: OwnedFd) -> Result<Zeroizing<Vec<u8>>> {
    let odd = |why: &str| Failure::refused(format!("The password didn't arrive: {why}."));
    let flags = fcntl_getfl(&from).map_err(|e| odd(&e.to_string()))?;
    fcntl_setfl(&from, flags | OFlags::NONBLOCK).map_err(|e| odd(&e.to_string()))?;
    let until = Instant::now() + PATIENCE;
    // In one piece from the start, so that no part of it stays behind somewhere when it grows.
    let mut text = Zeroizing::new(vec![0; LONGEST + 1]);
    let mut size = 0;
    loop {
        match rustix::io::read(&from, &mut text[size..]) {
            Ok(0) => break,
            Ok(read) => size += read,
            Err(rustix::io::Errno::INTR) => {}
            Err(rustix::io::Errno::AGAIN) => {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(Failure::new(
                        "timeout",
                        "The password didn't arrive. Try it once more.",
                    ));
                }
                let left = left.try_into().ok();
                match poll(&mut [PollFd::new(&from, PollFlags::IN)], left.as_ref()) {
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(error) => return Err(odd(&error.to_string())),
                }
            }
            Err(error) => return Err(odd(&error.to_string())),
        }
        if size > LONGEST {
            return Err(odd("it is too long"));
        }
    }
    text.truncate(size);
    Ok(text)
}

/// Whether this computer can read the secrets.
pub fn access(here: Here) -> Result<types::Access> {
    Ok(match open(here)?.access().map_err(failure)? {
        Access::NotSetUp => types::Access::NotSetUp,
        Access::Allowed { .. } => types::Access::Allowed,
        Access::Asking { code, .. } => types::Access::Asking { code },
        Access::NotAsked | Access::Removed => types::Access::NotAllowed,
    })
}

/// What the owner should know about the secrets.
pub fn state(here: Here) -> Result<types::Secrets> {
    let (notices, recovery_id) = open(here)?.notices_and_recovery_id().map_err(failure)?;
    Ok(types::Secrets {
        notices,
        recovery_id,
        exposed: exposed(here.places),
    })
}

fn exposed(places: &Places) -> Vec<types::Exposed> {
    let text = places.read_own(&places.exposed()).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

fn write_exposed(places: &Places, exposed: &[types::Exposed]) -> Result<()> {
    let text = serde_json::to_vec(exposed).map_err(|e| Failure::new("failed", e.to_string()))?;
    places.write_own(&places.exposed(), &text)
}

/// Remembers what a removed computer could read. The owner may find out only later that it was stolen.
fn expose(places: &Places, computer: &str, paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut all = exposed(places);
    let at = all.iter().position(|one| one.computer == computer);
    let at = at.unwrap_or_else(|| {
        all.push(types::Exposed {
            computer: computer.into(),
            secrets: Vec::new(),
        });
        all.len() - 1
    });
    for secret in paths.iter().map(|path| doma_secrets::describe(path)) {
        if !all[at].secrets.contains(&secret) {
            all[at].secrets.push(secret);
        }
    }
    write_exposed(places, &all)
}

/// The owner has replaced everything that this computer could read.
pub fn replaced(places: &Places, computer: &str) -> Result<()> {
    let mut all = exposed(places);
    all.retain(|one| one.computer != computer);
    write_exposed(places, &all)
}

/// Computers that want to read the secrets, with the codes that are on their screens. Takes a moment for each.
pub fn asking(here: Here) -> Result<Vec<types::Asking>> {
    let asking = open(here)?.asking().map_err(failure)?;
    let shown = asking.into_iter().map(|asking| types::Asking {
        computer: asking.computer,
        code: asking.code,
    });
    Ok(shown.collect())
}

/// Finds the request that the owner has just looked at. Another code means another key.
fn request(secrets: &Secrets, computer: &str, code: &str) -> Result<doma_secrets::Asking> {
    let digits = |code: &str| {
        code.chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
    };
    let asking = secrets.asking_as(computer).map_err(failure)?;
    if asking.is_empty() {
        return Err(Failure::not_found(format!(
            "{computer} doesn't ask to read your secrets any more."
        )));
    }
    let same = asking
        .into_iter()
        .find(|asking| digits(&asking.code) == digits(code));
    same.ok_or_else(|| failure(doma_secrets::Error::KeyChanged(computer.into())))
}

pub fn allow(here: Here, computer: &str, code: &str) -> Result<Renewed> {
    let secrets = open(here)?;
    let request = request(&secrets, computer, code)?;
    secrets.allow(&request).map_err(failure)
}

pub fn decline(here: Here, computer: &str, code: &str) -> Result<Renewed> {
    let secrets = open(here)?;
    let request = request(&secrets, computer, code)?;
    secrets.decline(&request).map_err(failure)
}

/// The 24 words that a window sends. Over the bus comes only where it says them, because every program of the owner hears what goes over that
/// bus. **Whoever has them opens everything,** so a crash leaves no copy of this program from now on.
pub fn read_words(from: OwnedFd) -> Result<Zeroizing<Vec<u8>>> {
    use rustix::process::{Resource, Rlimit, setrlimit};
    let quietly = Rlimit {
        current: Some(1),
        maximum: Some(1),
    };
    if let Err(error) = setrlimit(Resource::Core, quietly) {
        tracing::warn!("A crash would leave a copy of the words: {error}");
    }
    doma_keys::aside::hear(read(from)?)
        .map_err(|error| Failure::refused(format!("The words didn't arrive: {error}.")))
}

fn recovery_key(words: &[u8]) -> Result<RecoveryKey> {
    let words = std::str::from_utf8(words);
    let words = words.map_err(|_| Failure::refused("That isn't a recovery key."))?;
    RecoveryKey::parse(words).map_err(failure)
}

/// Makes these words the recovery key: the first one of a profile, or in place of the one before.
pub fn set_recovery_key(here: Here, words: &[u8]) -> Result<Renewed> {
    let key = recovery_key(words)?;
    let secrets = open(here)?;
    match secrets.access().map_err(failure)? {
        Access::NotSetUp => secrets.set_up(here.computer, &key),
        _ => secrets.change_recovery_key(&key),
    }
    .map_err(failure)
}

/// Lets this computer in with the recovery key.
pub fn recover(here: Here, words: &[u8]) -> Result<Renewed> {
    let key = recovery_key(words)?;
    open(here)?.recover(here.computer, &key).map_err(failure)
}

/// Stores a password for all computers. Returns whether it is another one than before.
pub fn set_secret(here: Here, name: &str, value: &[u8]) -> Result<bool> {
    if value.is_empty() {
        return Err(Failure::refused("The password is empty."));
    }
    open(here)?
        .encrypt_password(name, value, &For::All)
        .map_err(failure)
}

fn has_secrets(here: &Places, computer: &str) -> bool {
    let root = here.active();
    root.join("secrets").is_dir() || root.join("hosts").join(computer).join("secrets").is_dir()
}

fn hash_of(stored: &Stored) -> String {
    held::hash(stored.is_link, &stored.bytes)
}

/// The encrypted files for this computer, by the hash of what the repository has, whether this computer can open them or not.
pub fn hashes(
    places: &Places,
    computer: &str,
    is_wanted: &dyn Fn(&str) -> bool,
) -> Result<Vec<(String, String)>> {
    if !has_secrets(places, computer) {
        return Ok(Vec::new());
    }
    let all = open_at(places)?.stored(computer, is_wanted);
    let all = all.map_err(failure)?.into_iter();
    Ok(all
        .map(|one| (hash_of(&one), one.name))
        .map(|(hash, name)| (name, hash))
        .collect())
}

/// Protected files that the owner has agreed to, opened with the recovery key: afterwards, they are encrypted anew, and nobody can tell any more
/// whether they are still the same.
pub struct Agreed(Vec<(Stored, Zeroizing<Vec<u8>>)>);

impl Agreed {
    pub fn with(here: Here, held: &Held, words: &[u8]) -> Result<Agreed> {
        if !has_secrets(here.places, here.computer) {
            return Ok(Agreed(Vec::new()));
        }
        let key = recovery_key(words)?;
        let secrets = open(here)?;
        let is_protected = |path: &str| held.at(here.places, path).is_some();
        let stored = secrets.stored(here.computer, is_protected);
        let mut all = Vec::new();
        for one in stored.map_err(failure)? {
            if !held.expects(&one.name, &hash_of(&one)) {
                tracing::warn!(
                    "{} stays in the repository: nobody has agreed to this one.",
                    one.name
                );
                continue;
            }
            match secrets.open_stored(&one, Some(&key)) {
                Ok(content) => all.push((one, content)),
                Err(error) => tracing::warn!("{} stays closed: {error}", one.name),
            }
        }
        Ok(Agreed(all))
    }

    /// Puts them into the home folder. One that is there already stays, unless `replaces` says that the owner has chosen the other one. Returns
    /// those that are there now.
    pub fn put(&self, places: &Places, replaces: &dyn Fn(&str) -> bool) -> Result<Vec<String>> {
        let home = Home::with_the_owner(&places.home)?;
        let mut done = Vec::new();
        for (stored, content) in &self.0 {
            let path = &stored.name;
            if home.has(path) && !replaces(path) {
                continue;
            }
            match home.replace(path, content_of(stored, content)) {
                Ok(Placed::There | Placed::Same) => done.push(path.clone()),
                Ok(placed) => tracing::warn!("{path} isn't here yet: {placed:?}"),
                Err(failure) => tracing::warn!("{path} isn't here yet: {failure}"),
            }
        }
        Ok(done)
    }

    /// Those that couldn't be written now, as the repository has them since they were encrypted anew. The owner has agreed to what is in them, so
    /// they come [later](open_agreed).
    pub fn later(&self, here: Here) -> Result<Vec<Include>> {
        let home = Home::with_the_owner(&here.places.home)?;
        let missing: Vec<_> = self.0.iter().filter(|one| !home.has(&one.0.name)).collect();
        if missing.is_empty() {
            return Ok(Vec::new());
        }
        let secrets = open(here)?;
        let is_missing = |path: &str| missing.iter().any(|(one, _)| one.name == path);
        let stored = secrets.stored(here.computer, is_missing);
        let stored = stored.map_err(failure)?.into_iter().filter(|now| {
            let content = secrets.open_stored(now, None).ok();
            // Somebody can have changed it a moment ago.
            missing.iter().any(|(one, wanted)| {
                (&one.name, one.is_link) == (&now.name, now.is_link)
                    && content.as_ref() == Some(wanted)
            })
        });
        Ok(stored
            .map(|now| Include::Expect {
                hash: hash_of(&now),
                path: now.name,
            })
            .collect())
    }
}

/// Protected files that aren't here, that the owner has agreed to and that this computer can read. Something was in the way the last time. Returns
/// those that are there now.
pub fn open_agreed(places: &Places, computer: &str, held: &Held) -> Result<Vec<String>> {
    if !has_secrets(places, computer) {
        return Ok(Vec::new());
    }
    let home = Home::with_the_owner(&places.home)?;
    let secrets = open_at(places)?;
    let is_missing = |path: &str| held.at(places, path).is_some() && !home.has(path);
    let stored = secrets.stored(computer, is_missing).map_err(failure)?;
    let mut agreed = Vec::new();
    for one in stored {
        // Before the recovery key is typed, this computer can't read them, and that is nothing to tell.
        if held.expects(&one.name, &hash_of(&one))
            && let Ok(content) = secrets.open_stored(&one, None)
        {
            agreed.push((one, content));
        }
    }
    Agreed(agreed).put(places, &|_| false)
}

/// What was encrypted, for the home folder. Nobody else can read it there.
pub fn content_of<'a>(stored: &Stored, content: &'a [u8]) -> Content<'a> {
    use std::os::unix::ffi::OsStrExt;
    match stored.is_link {
        true => Content::Link(std::ffi::OsStr::from_bytes(content).as_ref()),
        false => Content::Bytes {
            bytes: content,
            mode: if stored.is_program { 0o700 } else { 0o600 },
        },
    }
}

/// Puts the encrypted files that this computer can read now into the home folder. Never replaces one: those that differ
/// from what is there are returned. A protected one that isn't there needs the owner, see [`crate::held`].
///
/// Called after **Get changes** and with the recovery key, so it also encrypts again what another computer has encrypted
/// before it knew about all the others.
pub fn open_files(here: Here, held: &Held) -> Result<Vec<String>> {
    let secrets = open(here)?;
    if !matches!(secrets.access().map_err(failure)?, Access::Allowed { .. }) {
        return Ok(Vec::new());
    }
    let renewed = secrets.refresh().map_err(failure)?;
    for path in renewed.damaged {
        let what = doma_secrets::describe(&path);
        tracing::warn!("{what} is damaged. Bring back an earlier version of it.");
    }
    let mut differ = Vec::new();
    for path in secrets.files().map_err(failure)? {
        if held.at(here.places, &path).is_some() {
            continue;
        }
        match secrets.open_file(&here.places.home, &path, Replace::Never) {
            Ok(doma_secrets::Opened::Differs) => differ.push(path),
            Ok(doma_secrets::Opened::Written) => crate::written::note(&path),
            Ok(_) => {}
            // One that can't be opened yet is no reason to leave out the others.
            Err(error) => tracing::warn!("{path} stays closed: {error}"),
        }
    }
    Ok(differ)
}

/// Brings the secrets in line with a change of the profile: a computer that is gone can't read them any more, one with
/// another name keeps its key, and a password that no network names any more goes away.
pub fn follow(here: Here, before: &Setup, changes: &[Change]) -> Result<()> {
    let of = |setup: &Setup| -> BTreeSet<String> {
        setup
            .wifi
            .iter()
            .filter_map(|wifi| wifi.password.clone())
            .collect()
    };
    let gone: Vec<String> = of(before).difference(&of(here.setup)).cloned().collect();
    let about_computers = |change: &Change| {
        matches!(
            change,
            Change::RenameComputer { .. } | Change::RemoveComputer { .. }
        )
    };
    if (gone.is_empty() && !changes.iter().any(about_computers))
        || !here.places.active().join("secrets").is_dir()
    {
        return Ok(());
    }
    let secrets = open(here)?;
    for change in changes {
        match change {
            Change::RenameComputer { from, to } => {
                secrets.rename_computer(from, to).map_err(failure)?;
            }
            Change::RemoveComputer { computer } => {
                let done = secrets.remove_computer(computer).map_err(failure)?;
                expose(here.places, computer, &done.could_read)?;
                for path in done.locked {
                    tracing::warn!(
                        "{computer} may still read {path}, which this computer can't open."
                    );
                }
            }
            _ => {}
        }
    }
    // Another computer may have a network of its own with the same password.
    let elsewhere: BTreeSet<String> = here
        .computers
        .iter()
        .filter_map(|name| here.profile?.setup(Some(name)).ok())
        .flat_map(|setup| of(&setup))
        .collect();
    for name in gone.iter().filter(|name| !elsewhere.contains(*name)) {
        secrets.remove_password(name, &For::All).map_err(failure)?;
    }
    Ok(())
}

/// Looks into secrets while two computers' versions are put together. Without a key, nothing can be opened.
pub fn key_holder(here: Here) -> Box<dyn KeyHolder + Send + Sync> {
    struct Holder(Secrets);
    impl KeyHolder for Holder {
        fn merge_secret(
            &self,
            base: Option<&[u8]>,
            here: Option<&[u8]>,
            there: Option<&[u8]>,
        ) -> Side {
            match self.0.merge(base, here, there) {
                Merged::Ours => Side::Here,
                Merged::Theirs => Side::There,
                Merged::Ask => Side::Ask,
            }
        }
        fn merge_keys(&self, base: &str, here: &str, there: &str) -> Option<String> {
            doma_secrets::merge_keys(base, here, there).ok()
        }
        fn is_usable(&self, keys: &str) -> bool {
            doma_secrets::is_usable(keys)
        }
        fn open(&self, encrypted: &[u8]) -> Option<Vec<u8>> {
            // The path is only for a message that nobody sees.
            self.0
                .decrypt("", encrypted)
                .ok()
                .map(|content| content.to_vec())
        }
    }
    match here
        .places
        .active()
        .join("secrets")
        .is_dir()
        .then(|| open(here))
    {
        Some(Ok(secrets)) => Box::new(Holder(secrets)),
        Some(Err(failure)) => {
            tracing::warn!("The secrets can't be compared: {failure}");
            Box::new(NoKey)
        }
        None => Box::new(NoKey),
    }
}

/// Why a protected file stays out that an entry says to encrypt.
fn not_clicked(entry: &str) -> Failure {
    let mut left_out = LeftOut::default();
    left_out.sealed.insert(entry.into(), false);
    Failure::new("protected", left_out.sentences().concat())
}

/// Brings the encrypted files in the repository up to date with those in the home folder. A file that isn't there is
/// left alone: it may not have arrived yet.
///
/// One that can't be encrypted is no reason to stop, because the rest of the profile has nothing to do with it. Returns
/// these files, and why.
///
/// **A protected file needs a click of the owner for that,** because every program can read the key of this computer, and with it the copy.
/// Without one, an older copy stays as it is.
pub fn encrypt_files(
    here: Here,
    seen: &mut Seen,
    held: &Held,
    left_out: &mut LeftOut,
) -> Result<Vec<(String, Failure)>> {
    let mut left = Vec::new();
    let Some(profile) = here.profile else {
        return Ok(left);
    };
    let known = here.computers.iter().any(|name| name == here.computer);
    let entries = profile.file_entries(known.then_some(here.computer))?;
    let whose = |path: &str| {
        // The longest entry above a path decides, as in `file_rule`.
        let (entry, rule) = file_rule(&here.setup.files, path)?;
        let entry = entries.iter().find(|known| known.path == entry)?;
        (rule.include && rule.encrypted).then(|| match &entry.computer {
            Some(name) => For::Computer(name.clone()),
            None => For::All,
        })
    };
    let there = has_secrets(here.places, here.computer);
    let wanted = entries
        .iter()
        .filter(|entry| entry.rule.include && entry.rule.encrypted);
    let wanted: Vec<&str> = wanted.map(|entry| entry.path.as_str()).collect();
    if wanted.is_empty() && !there {
        return Ok(left);
    }
    let known = open(here).and_then(|secrets| {
        let list = secrets.list().map_err(failure)?;
        Ok((secrets, list))
    });
    let (secrets, stored) = match known {
        Ok(known) => known,
        Err(failure) => {
            tracing::warn!("Nothing can be encrypted: {failure}");
            let wanted = wanted.into_iter();
            left.extend(wanted.map(|path| (path.to_owned(), failure.clone())));
            return Ok(left);
        }
    };
    let is_stored = |path: &str| {
        let mine = |name: &Option<String>| name.as_deref().is_none_or(|name| name == here.computer);
        stored
            .iter()
            .any(|secret| secret.is_file && secret.name == path && mine(&secret.computer))
    };
    for entry in wanted {
        let walk = walkdir::WalkDir::new(here.places.at_home(entry))
            .follow_links(false)
            .follow_root_links(false)
            .sort_by_file_name()
            .into_iter()
            // A repository in there comes without its history, as everywhere, and drafts are Doma's own.
            .filter_entry(|entry| {
                let name = entry.file_name();
                !name.eq_ignore_ascii_case(".git")
                    && !name.as_encoded_bytes().starts_with(b".doma-")
            });
        for found in walk {
            let found = match found {
                Ok(found) => found,
                // Not here, or gone a moment ago.
                Err(error)
                    if error
                        .io_error()
                        .is_some_and(|e| e.kind() == ErrorKind::NotFound) =>
                {
                    continue;
                }
                Err(error) => {
                    left.push((entry.to_owned(), Failure::failed(error.to_string())));
                    continue;
                }
            };
            let kind = found.file_type();
            let Some(path) = here.places.from_home(found.path()) else {
                continue;
            };
            if !(kind.is_file() || kind.is_symlink()) || seen.waiting.contains_key(&path) {
                continue;
            }
            let Some(to) = whose(&path) else { continue };
            let stamp = Stamp::of(found.path());
            // Another computer has left it out, and nobody has written to it here since.
            if path != entry && seen.was_encrypted(&path, stamp) && !is_stored(&path) {
                continue;
            }
            if held.at(here.places, &path).is_some() && !held.is_included(here.places, &path) {
                let has_copy = is_stored(&path);
                let same = has_copy
                    && (seen.was_encrypted(&path, stamp)
                        || secrets.is_stored(&here.places.home, &path).unwrap_or(false));
                if same {
                    // Nothing is left out, and the next look is a short one.
                    seen.note_encrypted(&path, stamp);
                } else if let Some(name) = name_of_place(held, here.places, entry, &path) {
                    if !has_copy && name == entry.trim_end_matches('/') {
                        // Committed without its file, the entry would look on every other computer as if the owner had stored it.
                        left.push((path, not_clicked(&name)));
                    } else {
                        *left_out.sealed.entry(name).or_default() |= has_copy;
                    }
                }
                continue;
            }
            match secrets.encrypt_file(&here.places.home, &path, &to) {
                Ok(_) => seen.note_encrypted(&path, stamp),
                Err(error) => left.push((path, failure(error))),
            }
        }
    }
    // What the owner has opened up or left out since then doesn't stay behind, encrypted or not.
    for secret in stored {
        let place = match &secret.computer {
            Some(name) if name != here.computer => continue,
            Some(name) => For::Computer(name.clone()),
            None => For::All,
        };
        if secret.is_file && whose(&secret.name).as_ref() != Some(&place) {
            // Another computer may have an entry of its own for a file they have in common.
            let still = place == For::All
                && here.computers.iter().any(|name| {
                    let setup = profile.setup(Some(name)).ok();
                    let rule = setup.and_then(|setup| file_rule(&setup.files, &secret.name));
                    rule.is_some_and(|(_, rule)| rule.include && rule.encrypted)
                });
            if !still {
                secrets.remove_file(&secret.name, &place).map_err(failure)?;
                seen.note_encrypted(&secret.name, None);
            }
        }
    }
    Ok(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_password_arrives_through_a_pipe() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(b"correct horse").unwrap();
        drop(writer);
        assert_eq!(&**read(reader.into()).unwrap(), b"correct horse");

        let (reader, mut writer) = std::io::pipe().unwrap();
        let endless = std::thread::spawn(move || while writer.write_all(&[b'x'; 4096]).is_ok() {});
        assert_eq!(read(reader.into()).unwrap_err().code, "refused");
        endless.join().unwrap();
    }
}
