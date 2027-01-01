//! Small, replaceable display lists per source. Turning off a source takes effect on
//! the next read, including offline. No package address comes from a display list.

use crate::packages::{Archive, desktop_names, include};
use crate::signed::{cache, fresh, index, listed, read, repos, save};
use crate::sources::{Key, Repo};
use crate::{App, Sources};
use anyhow::{Context, Result, ensure};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use ureq::Agent;

fn shelf(root: &Path, repo: &Repo) -> PathBuf {
    root.join(repo.identity()).join("apps.json")
}

fn cached(root: &Path, repo: &Repo) -> Vec<App> {
    let file = shelf(root, repo);
    let mut apps: Vec<App> = read(&file, 32 << 20)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    apps.retain(|app| app.id == repo.app_id(&app.package));
    apps
}

fn sources(sources: &Sources) -> impl Iterator<Item = Repo> + '_ {
    std::iter::once(Repo::debian()).chain(
        sources
            .extra
            .iter()
            .take(32)
            .filter_map(|spec| Repo::custom(spec).ok()),
    )
}

/// Read only cached search results, including on a connection that costs money.
pub fn apps(home: &Path, settings: &Sources) -> Vec<App> {
    let root = cache(home);
    let directory = if settings.extrepo {
        listed(&root)
    } else {
        Vec::new()
    };
    let mut seen = HashSet::new();
    sources(settings)
        .chain(directory)
        .filter(|repo| seen.insert(repo.identity()))
        .flat_map(|repo| cached(&root, &repo))
        .collect()
}

pub(crate) fn archive(agent: &Agent, root: &Path, repo: &Repo) -> Result<Archive> {
    let mut packages = Archive::new();
    include(&mut packages, repo, &index(agent, root, repo, false)?);
    if matches!(repo.key, Key::Debian) {
        let security = Repo::security();
        include(
            &mut packages,
            &security,
            &index(agent, root, &security, false)?,
        );
    }
    ensure!(
        !packages.is_empty(),
        "{} has no packages for this computer.",
        repo.label
    );
    Ok(packages)
}

fn update(agent: &Agent, root: &Path, repo: &Repo) -> Result<()> {
    let file = shelf(root, repo);
    if fresh(&file) {
        return Ok(());
    }
    let packages = archive(agent, root, repo)?;
    let mut apps = vec![];
    if matches!(repo.key, Key::Debian) {
        let desktop = index(agent, root, repo, true)?;
        for (name, title) in desktop_names(&desktop) {
            if let Some(package) = packages.get(name) {
                apps.push(package.app(repo, Some(title)));
            }
        }
    } else {
        apps.extend(packages.values().map(|app| app.app(repo, None)));
    }
    apps.sort_unstable_by(|a, b| a.title.cmp(&b.title).then(a.package.cmp(&b.package)));
    let bytes = serde_json::to_vec(&apps)?;
    ensure!(
        bytes.len() <= 32 << 20,
        "This repository has too many apps."
    );
    save(&file, &bytes)
}

/// Refresh the list once a day, at a search. A failure at one publisher doesn't
/// prevent the other lists from being saved or remove the last good copy.
pub fn refresh(home: &Path, settings: &Sources, query: &str) -> Result<()> {
    settings.validate()?;
    let agent = doma_download::agent();
    let root = cache(home);
    let mut failure = None;
    let mut report = |result: Result<()>| {
        if let Err(error) = result {
            tracing::warn!("Debian packages: {error:#}");
            failure.get_or_insert(error);
        }
    };
    for repo in sources(settings) {
        report(
            update(&agent, &root, &repo)
                .with_context(|| format!("Couldn't read the list from {}.", repo.label)),
        );
    }
    if settings.extrepo
        && query
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(3)
            .count()
            == 3
    {
        match repos(&agent, &root) {
            Ok(directory) => {
                let mut matches: Vec<_> = directory.iter().filter(|r| r.matches(query)).collect();
                let query = query.trim().to_ascii_lowercase();
                matches.sort_by_key(|r| (!r.label.starts_with(&query), r.label.len()));
                for repo in matches.into_iter().take(4) {
                    report(
                        update(&agent, &root, repo).with_context(|| {
                            format!("Couldn't read the list from {}.", repo.label)
                        }),
                    );
                }
            }
            Err(error) => report(Err(error.context("Couldn't read the extrepo directory."))),
        }
    }
    failure.map_or(Ok(()), Err)
}

/// Recompute the stable ID with an enabled, authenticated repository. A stale cache
/// cannot change a publisher, or supply a package from a source that is now disabled.
pub(crate) fn find(
    agent: &Agent,
    root: &Path,
    settings: &Sources,
    id: &str,
) -> Result<(Repo, App)> {
    let find = |repo: Repo| {
        let app = cached(root, &repo).into_iter().find(|app| app.id == id)?;
        Some((repo, app))
    };
    if let Some(item) = sources(settings).find_map(find) {
        return Ok(item);
    }
    if settings.extrepo
        && listed(root).into_iter().any(|repo| find(repo).is_some())
        && let Some(item) = repos(agent, root)?.into_iter().find_map(find)
    {
        return Ok(item);
    }
    anyhow::bail!("This package is no longer in an enabled repository.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_a_source_hides_cached_apps_and_disallows_installing_them() {
        let home = tempfile::tempdir().unwrap();
        let root = cache(home.path());
        let line = format!(
            "https://example.test/ stable main https://example.test/key {}",
            "ab".repeat(32)
        );
        let repo = Repo::custom(&line).unwrap();
        let id = repo.app_id("example");
        let app = App {
            id: id.clone(),
            package: "example".into(),
            ..App::default()
        };
        save(&shelf(&root, &repo), &serde_json::to_vec(&[app]).unwrap()).unwrap();
        let mut settings = Sources {
            extra: vec![line],
            extrepo: false,
        };
        assert_eq!(apps(home.path(), &settings).len(), 1);
        let agent = doma_download::agent();
        assert!(find(&agent, &root, &settings, &id).is_ok());
        settings.extra.clear();
        assert!(apps(home.path(), &settings).is_empty());
        assert!(find(&agent, &root, &settings, &id).is_err());
    }
}
