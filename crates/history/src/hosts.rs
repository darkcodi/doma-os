//! Git always updates the whole branch. A profile operation only sees its selected subtree.
use crate::disk::{Disk, Move};
use crate::error::{Error, Result};
use crate::git::Git;
use crate::repository::Turn;
use crate::step::Step;
use crate::tree::{Name, Store, Tree, differing};

impl Git {
    pub(crate) fn physical(&self, name: &Name) -> Name {
        let Some(prefix) = &self.prefix else {
            return name.clone();
        };
        Name::new([prefix.as_bytes(), name.bytes()].concat()).expect("checked computer and path")
    }

    pub(crate) fn selected(&self, tree: Tree) -> Tree {
        let Some(prefix) = &self.prefix else {
            return tree;
        };
        tree.into_iter()
            .filter_map(|(name, entry)| {
                Some((
                    Name::new(name.bytes().strip_prefix(prefix.as_bytes())?)?,
                    entry,
                ))
            })
            .collect()
    }

    pub(crate) fn checkout(&self) -> Git {
        let mut git = self.clone();
        if git.prefix.take().is_some() {
            git.work = self.dir.parent().expect("checkout above .git").to_owned();
        }
        git
    }
}

/// Each name is valid only between the move that introduced it and the next
/// move. An in-place replacement keeps the history. Reusing a free name starts
/// a different history, even if a computer with that name existed earlier.
/// A merge introduces a name only when none of its parents has it.
#[derive(Default)]
pub(crate) struct Period {
    pub prefix: String,
    pub before: Vec<crate::tree::Id>,
    markers: std::collections::BTreeSet<crate::tree::Id>,
}

impl Git {
    pub(crate) fn lineage(&self) -> Result<Vec<Period>> {
        let mut result: Vec<Period> = Vec::new();
        let mut name = self.prefix.clone();
        while let Some(prefix) = name.take() {
            let from = result.last().map(|later| later.before.as_slice());
            if let Some((period, old)) = self.period(prefix, from)? {
                result.push(period);
                name = old;
            }
        }
        Ok(result)
    }

    /// The last time that this name was introduced before these commits, or before now, and the name that the computer
    /// had until then.
    fn period(
        &self,
        prefix: String,
        from: Option<&[crate::tree::Id]>,
    ) -> Result<Option<(Period, Option<String>)>> {
        use crate::tree::Id;
        let path = format!("{prefix}installation");
        let list = self
            .call("follow this computer's names")
            .args([
                "log",
                // Never a parent before its child, whatever the clocks of the computers said.
                "--date-order",
                "--full-history",
                // Only commits that touch this file, but with all of their files, to see where it came from.
                "--full-diff",
                "--find-renames=100%",
                "--find-copies-harder",
                // The first commit of all has something to say, and a merge as often as it has parents that it differs from.
                "--root",
                "--diff-merges=separate",
                "--format=%H %P",
                "--raw",
                "--no-abbrev",
                "-z",
            ])
            .args(from.is_none().then_some("HEAD"))
            .args(from.unwrap_or_default().iter().map(Id::as_str))
            .args(["--", &path])
            .run()?;
        let mut period = Period {
            prefix,
            ..Period::default()
        };
        let text = |bytes| std::str::from_utf8(bytes).map_err(|_| Error::Replaced);
        let (mut commit, mut parents) = ("", Vec::new());
        // How the file came here, compared with each parent.
        let mut ways = Vec::new();
        let mut fields = list.stdout.split(|&b| b == 0);
        while let Some(field) = fields.next() {
            let field = text(field)?.trim_start();
            let Some(raw) = field.strip_prefix(':') else {
                if field != commit {
                    commit = field;
                    parents = field.split(' ').skip(1).filter_map(Id::new).collect();
                    ways.clear();
                }
                continue;
            };
            let mut data = raw.split(' ').skip(3);
            let marker = data.next().and_then(Id::new).ok_or(Error::Replaced)?;
            let status = data.next().ok_or(Error::Replaced)?;
            let old = fields.next().ok_or(Error::Replaced)?;
            let new = match status.starts_with(['R', 'C']) {
                true => fields.next().ok_or(Error::Replaced)?,
                false => old,
            };
            // Whoever had the name has left it. A merge may only have dropped what one of its sides brought along.
            let gone = old == path.as_bytes() && status.starts_with(['D', 'R']);
            if gone && parents.len() < 2 {
                return Err(Error::Replaced);
            }
            if gone || new != path.as_bytes() {
                continue;
            }
            ways.push((status, old));
            // A merge that has the file from one of its parents changes nothing.
            if ways.len() < parents.len() {
                continue;
            }
            period.markers.insert(marker);
            if ways.iter().any(|(status, _)| *status == "M") {
                continue;
            }
            if ways.iter().any(|(way, _)| !matches!(*way, "A" | "R100")) {
                return Err(Error::Replaced);
            }
            let moved = ways.iter().find(|(status, _)| *status == "R100");
            let old = moved
                .map(|(_, old)| {
                    let old = text(old)?
                        .strip_prefix("hosts/")
                        .and_then(|s| s.strip_suffix("/installation"))
                        .ok_or(Error::Replaced)?;
                    doma_profile::check_computer_name(old).map_err(|_| Error::Replaced)?;
                    Ok(format!("hosts/{old}/"))
                })
                .transpose()?;
            period.before = parents;
            return Ok(Some((period, old)));
        }
        // Every file has a commit that added it, so this computer was never committed.
        Ok(None)
    }
}

impl Store<'_> {
    pub(crate) fn historical(&self, id: &crate::tree::Id) -> Result<Tree> {
        let full = self.full_tree(id)?;
        if self.git.prefix.is_none() {
            return Ok(full);
        }
        let Some(prefix) = self.prefix_at(&full)? else {
            return Ok(Tree::new());
        };
        let mut git = self.git.clone();
        git.prefix = Some(prefix);
        Ok(git.selected(full))
    }

    fn prefix_at(&self, full: &Tree) -> Result<Option<String>> {
        if self.lineage.get().is_none() {
            let _ = self.lineage.set(self.git.lineage()?);
        }
        for period in self.lineage.get().expect("loaded above") {
            let marker = Name::from(format!("{}installation", period.prefix).as_str());
            if full
                .get(&marker)
                .is_some_and(|entry| period.markers.contains(&entry.id))
            {
                return Ok(Some(period.prefix.clone()));
            }
        }
        Ok(None)
    }
}

impl Turn<'_> {
    /// The durable journal and Git's index always speak in repository paths. A sibling
    /// may only be updated to the exact incoming contents if its copy is still clean.
    pub(crate) fn checkout_step(&self, store: &Store, step: &Step) -> Result<Step> {
        let mut whole = step.clone();
        for file in &mut whole.files {
            file.name = self.git().physical(&file.name);
        }
        if let Some((from, to)) = &step.index {
            let before = from
                .as_ref()
                .map(|id| store.full_tree(id))
                .transpose()?
                .unwrap_or_default();
            let after = store.full_tree(to)?;
            let prefix = self.git().prefix.as_deref().expect("scoped checkout");
            let siblings = differing(&before, &after)
                .filter(|(name, _, _)| !name.bytes().starts_with(prefix.as_bytes()));
            for (name, old, new) in siblings {
                if !name.is_in("hosts") {
                    return Err(Error::Replaced);
                }
                whole.files.push(Move {
                    name: name.clone(),
                    from: old.cloned(),
                    to: new.cloned(),
                });
            }
        }
        Ok(whole)
    }

    /// No merge of personal settings is allowed on this path. The only local changes
    /// since the common ancestor must be ours and all remote changes must be siblings.
    pub(crate) fn siblings(&self) -> Result<bool> {
        let Some(prefix) = &self.git().prefix else {
            return Ok(false);
        };
        let (Some(head), Some(there)) = (self.head()?, self.there()?) else {
            return Ok(false);
        };
        if head == there || self.commit_at(crate::repository::refs::VISITED)?.is_some() {
            return Ok(false);
        }
        self.nothing_under_way()?;
        let base = self.merge_base(&head, &there)?;
        if base.as_ref() == Some(&there) {
            return Ok(false);
        }
        let store = self.lasting()?;
        let common = base
            .as_ref()
            .map(|id| store.full_tree(id))
            .transpose()?
            .unwrap_or_default();
        let local = store.full_tree(&head)?;
        let mut remote = store.full_tree(&there)?;
        // A rename also removed the old folder. It belongs to this change only
        // when the same installation moved, leaving no files behind.
        let marker = Name::from(format!("{prefix}installation").as_str());
        let mut previous = None;
        if !common.contains_key(&marker)
            && let Some(id) = local.get(&marker)
        {
            for period in self.git().lineage()?.into_iter().skip(1) {
                let old = period.prefix;
                if common.get(&Name::from(format!("{old}installation").as_str())) == Some(id)
                    && !local.keys().any(|n| n.bytes().starts_with(old.as_bytes()))
                {
                    if previous.is_some() {
                        return Err(Error::Replaced);
                    }
                    previous = Some(old);
                }
            }
        }
        let ours = |n: &Name| {
            n.bytes().starts_with(prefix.as_bytes())
                || previous
                    .as_ref()
                    .is_some_and(|old| n.bytes().starts_with(old.as_bytes()))
        };
        if differing(&common, &remote).any(|(name, _, _)| ours(name) || !name.is_in("hosts"))
            || differing(&common, &local).any(|(name, _, _)| !ours(name))
        {
            return Ok(false);
        }
        let mut step = Step::default();
        let tip = if base.as_ref() == Some(&head) {
            there
        } else {
            remote.retain(|name, _| !ours(name));
            remote.extend(local.into_iter().filter(|(name, _)| ours(name)));
            let combined = store.write_full(&remote)?;
            let merged = self.write_commit(
                &store,
                &combined,
                [&head, &there].into_iter(),
                "Get changes from other computers",
            )?;
            step = step.point(
                format!("refs/doma/siblings/{merged}"),
                None,
                Some(merged.clone()),
            );
            merged
        };
        self.run(
            &store,
            &Disk::default(),
            &step.advance(&self.branch()?, Some(head), tip),
        )?;
        Ok(true)
    }
}

impl crate::Repository {
    /// The path of this same setup at a historical commit, for a path-limited Git diff.
    pub fn setup_prefix(&self, version: &str) -> Result<String> {
        let turn = self.turn()?;
        let store = turn.passing()?;
        let full = store.full_tree(&turn.find(version)?)?;
        store
            .prefix_at(&full)?
            .ok_or_else(|| Error::NoSuchVersion(version.into()))
    }
    /// Rename only a clean setup. The journal covers both paths and the branch, so
    /// neither a hand edit nor a staged file can disappear into the rename.
    pub fn rename_host(
        &self,
        to: &str,
        prepare_keys: impl FnOnce() -> Result<String>,
    ) -> Result<()> {
        let turn = self.turn()?;
        turn.not_visiting()?;
        turn.nothing_under_way()?;
        let prefix = self.git.prefix.as_ref().ok_or(Error::Replaced)?;
        let root = self.git.checkout();
        let dest = doma_profile::host_folder(&root.work, to).map_err(|_| Error::Replaced)?;
        if dest.symlink_metadata().is_ok() {
            return Err(Error::InTheWay(dest));
        }
        let head = turn.head()?.ok_or(Error::NothingToCommit)?;
        let store = turn.lasting()?;
        let full = store.full_tree(&head)?;
        let target = format!("hosts/{to}/");
        let on_host = |name: &Name| name.bytes().starts_with(prefix.as_bytes());
        let collision = |name: &Name| name.bytes().starts_with(target.as_bytes());
        let staged = crate::step::staged(&self.git)?;
        if full.keys().any(collision) || staged.keys().any(collision) {
            return Err(Error::InTheWay(dest));
        }
        let disk = crate::disk::look(&root, &turn.temporary, &full)?;
        let current = self.git.selected(full.clone());
        if current.is_empty()
            || current != self.git.selected(disk.tree.clone())
            || current != self.git.selected(staged)
        {
            return Err(Error::PushRefused(
                "Commit the changes to this computer before renaming it.".into(),
            ));
        }
        let mut renamed = Tree::new();
        for (name, entry) in &full {
            let name = if on_host(name) {
                Name::new([target.as_bytes(), &name.bytes()[prefix.len()..]].concat())
                    .ok_or(Error::Replaced)?
            } else {
                name.clone()
            };
            renamed.insert(name, entry.clone());
        }
        if let Some(keys) =
            renamed.get_mut(&Name::from(format!("{target}secrets/keys.toml").as_str()))
        {
            keys.id = store.write(prepare_keys()?.as_bytes())?;
        }
        let tree = store.write_full(&renamed)?;
        let commit = turn.write_commit(
            &store,
            &tree,
            [&head].into_iter(),
            &format!("Rename this computer to {to}"),
        )?;
        let step =
            Step::default()
                .files(&full, &renamed)
                .advance(&turn.branch()?, Some(head), commit);
        turn.run_at(&store, &disk, &step)
    }
}
