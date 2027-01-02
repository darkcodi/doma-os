//! The caller supplies a new, private folder. No part of a file name comes from a publisher.

use crate::catalog::{archive, find};
use crate::packages::{Archive, Package};
use crate::resolve::plan;
use crate::signed::cache;
use crate::sources::{Key, Repo};
use crate::{Deb, Sources};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;
use tempfile::NamedTempFile;
use ureq::Agent;

fn packages(agent: &Agent, home: &Path, settings: &Sources, id: &str) -> Result<Vec<Package>> {
    settings.validate()?;
    let root = cache(home);
    let (repo, app) = find(agent, &root, settings, id)?;
    let debian = archive(agent, &root, &Repo::debian())?;
    let publisher = if matches!(repo.key, Key::Debian) {
        Archive::new()
    } else {
        archive(agent, &root, &repo)?
    };
    let listing = if matches!(repo.key, Key::Debian) {
        &debian
    } else {
        &publisher
    };
    let app = listing
        .get(&app.package)
        .filter(|p| p.version == app.version)
        .context("The version has changed. Search again for this app.")?;
    Ok(plan(app, &debian, &publisher)?
        .into_iter()
        .cloned()
        .collect())
}

pub(crate) fn stage(
    package: &Package,
    into: &Path,
    mut data: impl Read,
    mut progress: impl FnMut(u64) -> Result<()>,
) -> Result<Deb> {
    let mut temp = NamedTempFile::new_in(into)?;
    let mut got = 0;
    let mut buffer = vec![0; 256 << 10];
    let mut hash = Sha256::new();
    loop {
        let n = data.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        got += n as u64;
        ensure!(
            got <= package.size,
            "The file is larger than the signed list says."
        );
        hash.update(&buffer[..n]);
        temp.write_all(&buffer[..n])?;
        progress(n as u64)?;
    }
    ensure!(
        got == package.size && hex::encode(hash.finalize()) == package.sha256,
        "The checksum of {} doesn't match its signed list.",
        package.name
    );
    let file = into.join(format!("{}.deb", package.sha256));
    temp.persist_noclobber(&file)?;
    Ok(Deb {
        file,
        sha256: package.sha256.clone(),
        package: package.name.clone(),
        version: package.version.clone(),
    })
}

/// This runs on a worker. The app comes first, followed by the packages it needs.
/// `tell` receives total bytes already written and expected bytes for the whole download.
pub fn fetch(
    home: &Path,
    settings: &Sources,
    id: &str,
    into: &Path,
    mut tell: impl FnMut(u64, u64),
    is_stopped: impl Fn() -> bool,
) -> Result<Vec<Deb>> {
    ensure!(!is_stopped(), "The download was stopped.");
    let agent = doma_download::agent();
    let packages = packages(&agent, home, settings, id)?;
    let total = packages.iter().map(|p| p.size).sum();
    let mut done = 0;
    tell(done, total);
    let mut files = Vec::new();
    for package in packages {
        ensure!(!is_stopped(), "The download was stopped.");
        let response = agent
            .get(&package.url)
            .config()
            .https_only(true)
            .http_status_as_error(true)
            .build()
            .call()
            .with_context(|| format!("Couldn't get {}.", package.name))?;
        let data = response.into_body().into_reader();
        files.push(stage(&package, into, data, |bytes| {
            ensure!(!is_stopped(), "The download was stopped.");
            done += bytes;
            tell(done, total);
            Ok(())
        })?);
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::sha;

    #[test]
    fn files_appear_only_after_their_size_and_checksum_match() {
        let folder = tempfile::tempdir().unwrap();
        let package = Package {
            sha256: sha(b"!<arch>\n"),
            size: 8,
            ..Package::default()
        };
        for bad in [b"wrong!".as_slice(), b"badbytes", b"!<arch>\n1"] {
            assert!(stage(&package, folder.path(), bad, |_| Ok(())).is_err());
            assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
        }
        let file = stage(&package, folder.path(), &b"!<arch>\n"[..], |_| Ok(())).unwrap();
        assert_eq!(std::fs::read(file.file).unwrap(), b"!<arch>\n");
    }

    /// Only reads publicly signed lists. No .deb is fetched or installed.
    #[test]
    #[ignore = "needs internet and gpgv"]
    fn real_debian_and_claude_desktop_dependency_lists() -> Result<()> {
        let home = tempfile::tempdir()?;
        let settings = Sources::default();
        crate::refresh(home.path(), &settings, "claude desktop")?;
        // The same detached signature must never validate even one changed byte.
        let root = cache(home.path());
        let mut body = std::fs::read(root.join("index.yaml"))?;
        let signature = std::fs::read(root.join("index.yaml.asc"))?;
        let trusted = include_bytes!("../data/extrepo.gpg");
        crate::signed::verify(trusted, &body, Some(&signature))?;
        body[0] ^= 1;
        ensure!(crate::signed::verify(trusted, &body, Some(&signature)).is_err());
        let list = crate::apps(home.path(), &settings);
        let claude = list
            .iter()
            .find(|app| app.package == "claude-desktop")
            .context("No Claude Desktop")?;
        ensure!(list.iter().any(|app| app.source == "Debian"));
        let files = packages(&doma_download::agent(), home.path(), &settings, &claude.id)?;
        ensure!(files[0].name == "claude-desktop" && files.iter().any(|p| p.name == "libc6"));
        eprintln!(
            "{} apps, Claude Desktop {} needs {} other packages ({} bytes total)",
            list.len(),
            claude.version,
            files.len() - 1,
            files.iter().map(|p| p.size).sum::<u64>()
        );
        let off = Sources {
            extrepo: false,
            ..Sources::default()
        };
        ensure!(
            crate::apps(home.path(), &off)
                .iter()
                .all(|a| a.package != "claude-desktop")
        );
        Ok(())
    }
}
