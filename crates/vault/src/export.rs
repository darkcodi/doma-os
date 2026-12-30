//! Everything in one file, so that nobody is caught here.

use crate::entry::Entry;
use crate::{Error, Result, Vault};
use doma_secrets::RecoveryKey;
use std::collections::BTreeMap;
use zeroize::Zeroizing;

/// What an encrypted copy has, by the names of the entries.
pub type Copied = BTreeMap<String, Entry>;

impl Vault {
    /// A copy that only the 24 words open, for a USB drive. Needs no password of its own. The program `age` opens it as
    /// well, and then it is JSON.
    pub fn sealed_copy(&self) -> Result<Vec<u8>> {
        let all: BTreeMap<&str, &Entry> = self.entries().collect();
        let text = Zeroizing::new(
            serde_json::to_vec(&all)
                .map_err(|e| Error::Other(format!("The copy can't be written: {e}.")))?,
        );
        Ok(self.secrets().encrypt_for_recovery(&text)?)
    }

    /// Opens a copy with the 24 words.
    pub fn open_copy(file: &[u8], recovery: &RecoveryKey) -> Result<Copied> {
        serde_json::from_slice(&recovery.open(file)?)
            .map_err(|e| Error::Other(format!("This copy can't be read: {e}.")))
    }

    /// Takes in a copy. What is here already becomes one with it, so an old copy undoes nothing.
    pub fn take_in_copy(&mut self, copy: Copied) -> Result<()> {
        for (name, theirs) in copy {
            let both = match self.get(&name) {
                Some(mine) => mine.merge(&theirs),
                None => theirs,
            };
            if self.get(&name) != Some(&both) {
                self.put(name, both)?;
            }
        }
        Ok(())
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
