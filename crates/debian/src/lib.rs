//! The Debian archives, repositories named by the owner and those in Debian's extrepo directory.
//! The list for Software is a cache. The profile service checks the source and packages again
//! before installing, without asking a package manager to make changes to the system.
mod catalog;
mod sources;
pub use catalog::{apps, refresh};
mod packages;
pub use packages::newer;
mod fetch;
mod resolve;
mod signed;
pub use fetch::fetch;
pub use signed::installed;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sources {
    pub extrepo: bool,
    /// One source per line: address, suite, component, address of the signing key and its SHA-256.
    pub extra: Vec<String>,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            extrepo: true,
            extra: Vec::new(),
        }
    }
}

fn address(text: &str) -> Result<Url> {
    let url = Url::parse(text)?;
    ensure!(
        text.len() <= 2048
            && url.scheme() == "https"
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && !text.contains(['\\', '\n', '\r', '\t']),
        "Use an https address without a password, query or fragment."
    );
    Ok(url)
}

fn part(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && !text.starts_with('.')
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c))
}

fn digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|c| c.is_ascii_hexdigit())
}

fn fields(line: &str) -> Result<[&str; 5]> {
    ensure!(
        line.len() <= 4608 && !line.contains(['\r', '\n']),
        "Enter one repository on each line."
    );
    let fields: [&str; 5] = line
        .split_whitespace()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| {
            anyhow::anyhow!(
                "Enter the address, suite, component, signing key address and SHA-256 of the key."
            )
        })?;
    let [base, suite, component, key, hash] = fields;
    address(base)?;
    address(key)?;
    ensure!(
        part(suite) && part(component),
        "Check the suite and component."
    );
    ensure!(
        digest(hash),
        "The SHA-256 of the signing key needs 64 hexadecimal digits."
    );
    Ok(fields)
}

impl Sources {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.extra.len() <= 32,
            "Doma can use up to 32 added repositories."
        );
        for line in &self.extra {
            fields(line)?;
        }
        Ok(())
    }
}

/// One version of an app offered to Software.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    pub id: String,
    pub package: String,
    pub title: String,
    pub summary: String,
    pub version: String,
    pub source: String,
    pub website: String,
    pub size: u64,
    pub unfree: bool,
}

/// A file in a new, private folder, checked against the signed list of its publisher.
#[derive(Debug, Clone)]
pub struct Deb {
    pub file: PathBuf,
    pub sha256: String,
    pub package: String,
    pub version: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_repositories_are_signed_and_extrepo_is_on_by_default() {
        let mut sources: Sources = serde_json::from_str("{}").unwrap();
        assert!(sources.extrepo);
        let line = format!(
            "https://packages.example/ stable main https://example.org/key.asc {}",
            "12".repeat(32)
        );
        sources.extra.push(line.clone());
        sources.validate().unwrap();
        for bad in [
            line.replace("https:", "http:"),
            line.replace("stable", ".."),
            line.replace("main", "main/../main"),
            line.replace("https://", "https://me@"),
            line.replace("12", "xx"),
            format!("{line}\n{line}"),
        ] {
            sources.extra[0] = bad;
            assert!(sources.validate().is_err());
        }
    }
}
