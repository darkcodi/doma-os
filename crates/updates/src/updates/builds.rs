//! What a repository offers as a Doma build, for the choice in System Properties.

use super::world::{Entry, Latest, is_commit};
use super::{Error, Tag, Watch, World, order, origin, releases};
use crate::catalog::make::{clean, is_trick};
use doma_bus::types::{BuildAt, BuildsAt};
use doma_profile::{At, OFFICIAL_REPOSITORY, Origin, repository_address, repository_name};

/// More releases or branches than anybody reads through.
const MOST: usize = 200;

/// The releases and branches of a repository, and the latest commits of one branch. Blocks while it asks the network.
///
/// `repository` is an address as in a profile, and empty for the official one. `branch` is empty for the one that counts
/// if nobody names one.
pub fn builds_at(
    repository: &str,
    branch: &str,
    world: &dyn World,
    watch: &dyn Watch,
) -> Result<BuildsAt, Error> {
    let address = address(repository)?;
    let refs = world.branches(&address, watch)?;
    let latest = |of: Latest| {
        world.latest(&address, of).unwrap_or_else(|error| {
            tracing::warn!(%error, "what the host of a repository shows");
            Vec::new()
        })
    };
    let at = |at: At| Origin::Repository {
        address: address.clone(),
        at,
    };

    let mut tags: Vec<Tag> = releases(&refs).collect();
    // Of the same release, the last one counts: the commit behind a signed tag.
    tags.reverse();
    tags.sort_by(|a, b| order(b.release).cmp(&order(a.release)));
    tags.dedup_by_key(|tag| order(tag.release));
    tags.truncate(MOST);
    let dated = match tags.is_empty() {
        true => Vec::new(),
        false => latest(Latest::Tags),
    };
    let releases = tags.iter().map(|tag| {
        let origin = at(At::Release(tag.name.into()));
        let entry = dated.iter().find(|entry| entry.name == tag.name);
        BuildAt {
            build: match origin.is_official() {
                true => tag.release.into(),
                false => origin.build(),
            },
            title: tag.release.into(),
            commit: tag.commit.into(),
            time: entry.and_then(|entry| entry.time.clone()),
        }
    });

    let names = refs.iter().filter_map(|(name, _)| {
        let name = name.strip_prefix("refs/heads/")?;
        can_be_named(name).then(|| name.to_owned())
    });
    let mut branches: Vec<String> = names.collect();
    if let Some((_, others)) = branches.split_first_mut() {
        others.sort();
    }
    if branches.is_empty() && tags.is_empty() {
        return Err(Error::Missing(format!(
            "There is no Doma at {}: it has no releases and no branches.",
            repository_name(&address)
        )));
    }
    let branch = match branch.trim() {
        "" => branches.first(),
        asked => Some(branches.iter().find(|name| *name == asked).ok_or_else(|| {
            Error::Missing(format!(
                "There is no branch \"{}\" at {}.",
                clean(asked, 100),
                repository_name(&address)
            ))
        })?),
    };
    let commits = branch.map_or(Vec::new(), |branch| latest(Latest::Commits(branch)));
    let commits = commits.into_iter().filter(|entry| is_commit(&entry.name));
    let commits = commits.map(|Entry { name, title, time }| BuildAt {
        build: at(At::Commit(name.clone())).build(),
        title,
        commit: name,
        time,
    });
    let (releases, commits) = (releases.collect(), commits.collect());
    branches.truncate(MOST);
    Ok(BuildsAt {
        repository: address,
        releases,
        branches,
        commits,
    })
}

/// The address of what somebody typed, in the form that a profile has.
fn address(typed: &str) -> Result<String, Error> {
    if typed.trim().is_empty() {
        return Ok(OFFICIAL_REPOSITORY.into());
    }
    let known = repository_address(typed).and_then(|address| origin(&address).ok());
    match known {
        Some(Origin::Repository { address, .. }) => Ok(address),
        _ => Err(Error::Refused(format!(
            "\"{}\" isn't the address of a repository. Write owner/name for one on GitHub, or a whole address that starts with https://.",
            clean(typed, 200)
        ))),
    }
}

/// Whether a profile can name this branch, and a window can show it as it is. Somebody else chose the name.
fn can_be_named(name: &str) -> bool {
    name.len() <= 200
        && !name.starts_with('-')
        && !name.contains("..")
        && !name.contains(|c: char| c == '%' || c.is_whitespace() || is_trick(c))
        // One that looks like a version or a commit would stand for something else.
        && matches!(
            Origin::of(&format!("{OFFICIAL_REPOSITORY}#{name}")),
            Origin::Repository { at: At::Branch(_), .. }
        )
}
