//! Keys that the owner has seen and is fine with. A file has a mark of each, and no key can be read out of it.

use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// The mark of a key. With another salt it is another one, so nobody can look it up in a list.
pub fn mark(salt: &[u8], key: &[u8]) -> String {
    let mut sum = Sha256::new();
    sum.update((salt.len() as u64).to_le_bytes());
    sum.update(salt);
    sum.update(key);
    hex::encode(sum.finalize())
}

/// A list of marks in a file, with a salt of its own in the first line.
///
/// A file that is damaged or can't be read has no marks: then a question comes once more.
#[derive(Debug)]
pub struct Remembered {
    path: PathBuf,
    salt: Vec<u8>,
    marks: HashSet<String>,
}

impl Remembered {
    pub fn open(path: &Path) -> io::Result<Remembered> {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let mut lines = text.lines();
        let salt = lines
            .next()
            .and_then(|line| line.strip_prefix("salt "))
            .and_then(|salt| hex::decode(salt).ok());
        let salt = match salt.filter(|salt| salt.len() >= 16) {
            Some(salt) => salt,
            None => {
                let mut salt = vec![0; 16];
                std::fs::File::open("/dev/urandom")?.read_exact(&mut salt)?;
                return Ok(Remembered {
                    path: path.into(),
                    salt,
                    marks: HashSet::new(),
                });
            }
        };
        Ok(Remembered {
            path: path.into(),
            salt,
            marks: lines.map(str::to_string).collect(),
        })
    }

    pub fn has(&self, key: &[u8]) -> bool {
        self.marks.contains(&mark(&self.salt, key))
    }

    /// Remembers these, for good. Another program may have written since, so what is there now stays.
    pub fn add<'a>(&mut self, keys: impl IntoIterator<Item = &'a [u8]>) -> io::Result<()> {
        let now = Remembered::open(&self.path)?;
        if !now.marks.is_empty() {
            self.salt = now.salt;
            self.marks = now.marks;
        }
        let new: Vec<String> = keys.into_iter().map(|key| mark(&self.salt, key)).collect();
        self.marks.extend(new);
        let folder = self.path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(folder)?;
        let beside = self
            .path
            .with_extension(format!("new-{}", std::process::id()));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&beside)?;
        let mut marks: Vec<&str> = self.marks.iter().map(String::as_str).collect();
        marks.sort_unstable();
        writeln!(
            file,
            "salt {}\n{}",
            hex::encode(&self.salt),
            marks.join("\n")
        )?;
        file.sync_all()?;
        std::fs::rename(&beside, &self.path)
    }
}
