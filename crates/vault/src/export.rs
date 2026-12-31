//! Everything in one file, so that nobody is caught here.

use crate::entry::Entry;
use crate::set::{Set, is_entry};
use crate::{Error, Files, Imported, Result, Vault};
use doma_keys::{Bytes, COPY_START};
use doma_secrets::RecoveryKey;
use zeroize::Zeroizing;

impl Vault {
    /// The whole set in one file, for a USB drive. Only the 24 words open it, and it needs no password of its own. Everything in it is
    /// signed as in the repository, so nobody can swap it for one that sends a login somewhere else.
    pub fn sealed_copy(&self, now: u64) -> Result<Vec<u8>> {
        let files = self.set(now)?.ok_or_else(|| {
            Error::Other(
                "Type your 24 words first. Without them, nobody could open the copy.".into(),
            )
        })?;
        Ok(copy_of(files))
    }

    /// Takes in a copy with the 24 words that it was made with. What is here already becomes one with it, so an old copy undoes nothing, and
    /// what was deleted here stays deleted.
    pub fn take_in_copy(
        &mut self,
        file: &[u8],
        recovery: &RecoveryKey,
        now: u64,
    ) -> Result<Imported> {
        let set = Set::open(&files_of(file)?, recovery)?;
        if !set.is_vouched {
            return Err(Error::Other(
                "None of your computers has made this copy. Doma leaves it alone.".into(),
            ));
        }
        let mut done = Imported {
            unread: set.unread,
            ..Imported::default()
        };
        let mut new = Vec::new();
        for (path, theirs) in set.entries {
            let shows = crate::is_there(&theirs);
            let mine = self.get(&path);
            let both = mine.map_or_else(|| theirs.clone(), |mine| mine.merge(&theirs));
            let count = match mine {
                None => &mut done.new,
                Some(mine) if mine.deleted().is_some() && both.deleted().is_some() => {
                    &mut done.deleted
                }
                Some(mine) if *mine == both => &mut done.same,
                Some(_) => &mut done.changed,
            };
            *count += usize::from(shows);
            if mine != Some(&both) {
                new.push(self.kept(path, both)?);
            }
        }
        self.put_kept(new)?;
        self.settle(now)?;
        Ok(done)
    }

    /// The logins as a table for other password managers, with the columns that 1Password, Bitwarden, KeePassXC and the
    /// browsers know. **Everybody who gets the file can read it.** Says also what a table can't hold.
    pub fn as_table(&self) -> (Zeroizing<String>, usize) {
        let mut left_out = 0;
        let mut entries = Vec::new();
        for (_, entry) in self
            .entries()
            .filter(|(_, entry)| entry.deleted().is_none())
        {
            match entry.get("password") {
                Some(_) => entries.push(entry),
                None => left_out += 1,
            }
        }
        (table(&entries), left_out)
    }
}

/// A set as one file.
pub(crate) fn copy_of(files: Files) -> Vec<u8> {
    let files = files.into_iter().map(|(path, file)| (path, Bytes(file)));
    let files = doma_keys::Files(files.collect());
    let mut copy = COPY_START.to_vec();
    // It can only fail for what isn't in there, such as a map without texts for names.
    copy.extend(serde_json::to_vec(&files).unwrap_or_default());
    copy
}

pub(crate) fn files_of(copy: &[u8]) -> Result<Files> {
    let wrong = || Error::Other("This isn't an encrypted copy of Doma Keys.".into());
    let files = copy.strip_prefix(COPY_START).ok_or_else(wrong)?;
    let damaged = |_| Error::Other("This copy is damaged.".into());
    let files: doma_keys::Files = serde_json::from_slice(files).map_err(damaged)?;
    let known = |path: &str| {
        is_entry(path) || [crate::set::KEYS, crate::set::KEY, crate::set::MARK].contains(&path)
    };
    let files = files.0.into_iter().filter(|(path, _)| known(path));
    Ok(files.map(|(path, file)| (path, file.0)).collect())
}

/// These entries as a table.
pub fn table(entries: &[&Entry]) -> Zeroizing<String> {
    const HEAD: &str = "title,url,username,password,otpauth,notes\r\n";
    const COLUMNS: [&str; 6] = ["title", "website", "user", "password", "code", "note"];
    // As long as it can get, so that it never moves and leaves a copy behind.
    let cells = entries
        .iter()
        .flat_map(|entry| COLUMNS.map(|column| entry.get(column).unwrap_or_default().len()));
    let length = cells.map(|length| 2 * length + 5).sum::<usize>() + HEAD.len();
    let mut text = Zeroizing::new(String::with_capacity(length));
    text.push_str(HEAD);
    for entry in entries {
        for (i, column) in COLUMNS.into_iter().enumerate() {
            text.push_str(if i > 0 { ",\"" } else { "\"" });
            for letter in entry.get(column).unwrap_or_default().chars() {
                // A quotation mark stands there twice.
                if letter == '"' {
                    text.push(letter);
                }
                text.push(letter);
            }
            text.push('"');
        }
        text.push_str("\r\n");
    }
    text
}
