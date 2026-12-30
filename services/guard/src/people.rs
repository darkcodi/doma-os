//! Who has an account, from `/etc/passwd`. Nobody but root can change that.

use serde::Deserialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub user: u32,
    pub group: u32,
    pub home: PathBuf,
}

/// Everybody in this file.
pub fn all(file: &Path) -> std::io::Result<Vec<Person>> {
    let text = std::fs::read_to_string(file)?;
    // `sam:x:1000:100:Sam:/home/sam:/bin/bash`
    let read = |line: &str| {
        let mut words = line.split(':');
        let name = words.next()?.to_owned();
        let user = words.nth(1)?.parse().ok()?;
        let group = words.next()?.parse().ok()?;
        let home = words.nth(1)?.into();
        Some(Person {
            name,
            user,
            group,
            home,
        })
    };
    Ok(text.lines().filter_map(read).collect())
}

/// `/etc/doma/system.json`: whose computer this is.
#[derive(Deserialize)]
struct System {
    uid: u32,
}

/// The owner of this computer.
pub fn owner(system: &Path, everybody: &[Person]) -> Result<Person, String> {
    let said = |why: String| format!("{} can't be used: {why}", system.display());
    let text = std::fs::read(system).map_err(|error| said(error.to_string()))?;
    let system: System = serde_json::from_slice(&text).map_err(|error| said(error.to_string()))?;
    let owner = everybody.iter().find(|person| person.user == system.uid);
    owner
        .cloned()
        .ok_or_else(|| said(format!("nobody has the number {}", system.uid)))
}
