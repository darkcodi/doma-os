//! **Get changes**: what other computers pushed, put together with what is here (docs/ARCHITECTURE.md).

use crate::changes::has_profile;
use crate::error::{Error, Result, is_newer};
use crate::firefox::Moved;
use crate::home::{Arriving, HomeFiles, Left};
use crate::layers::{self, Layer};
use crate::merge::{Judge, Keep, KeyHolder, Merge, Merged, question_id};
use crate::parts::{Address, take};
use crate::repository::{Repository, Turn};
use crate::step::Step;
use crate::tree::{Entry, Id, Kind, Name, Store, Tree};
use doma_bus::types::{Answer, Incoming, Question, Reach};
use doma_profile::{Difference, FolderState, Problems, folder_state};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// What came of **Get changes**.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// There was nothing new.
    Nothing,
    /// Both computers changed the same. Nothing has changed here yet: ask, and call again with all answers.
    Questions(Vec<Question>),
    Got(Got),
}

/// The new versions are here, and the profile folder holds both sides.
#[derive(Debug, Clone, PartialEq)]
pub struct Got {
    /// The last version now.
    pub version: String,
    /// The computers that the new versions come from.
    pub from: Vec<String>,
    /// What changed on this computer.
    pub differences: Vec<Difference>,
    /// Files from the home folder that changed in the repository and concern this computer. Until they are written,
    /// [`Repository::arriving`] knows them, too.
    pub files: Vec<FileChange>,
    /// What has become of the files about Firefox.
    pub firefox: Moved,
    /// Something the owner should know.
    pub notes: Vec<String>,
}

/// A file from the home folder that another computer added, changed or left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct FileChange {
    /// `~/test.txt`
    pub path: String,
    /// Its place in the repository. The content is `Repository::read(&change.version, &change.stored)`.
    pub stored: String,
    /// Only for [`Repository::read`]. Not always a version of the timeline.
    pub version: String,
    pub encrypted: bool,
    pub place: Place,
    /// What Git calls this content, encrypted or not. Two looks that say the same are about the same content. Empty in the note of an older Doma.
    #[serde(default)]
    pub content: String,
}

/// What to do in the home folder. The owner has agreed to all of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Place {
    /// Write it to its path. If there was another file, the owner chose this one.
    Put,
    /// The file that is there stays. The owner chose it.
    Leave,
    /// The file that is there stays, and the other one goes here, next to it.
    Beside(String),
    /// It isn't in the repository any more. The file in the home folder stays: getting changes deletes nothing there.
    LeftOut,
}

/// The whole result before anything happens.
struct Plan {
    there: Id,
    /// What the folder will hold.
    folder: Tree,
    questions: Vec<Question>,
    decided: BTreeMap<String, Keep>,
    files: Vec<Arriving>,
    /// Folders to go on keeping here, which only the newer Doma can write down.
    keep: Vec<String>,
    notes: Vec<String>,
    differences: Vec<Difference>,
}

impl Turn<'_> {
    fn plan(
        &self,
        store: &Store,
        disk: &Tree,
        head: Option<&Id>,
        there: &Id,
        holder: &dyn KeyHolder,
        answers: &[Answer],
    ) -> Result<Plan> {
        let last = self.tree(store, head)?;
        let theirs = store.tree(there)?;
        let commits = self.new_there(there)?;
        let mut plan = Plan {
            there: there.clone(),
            folder: Tree::new(),
            questions: Vec::new(),
            decided: BTreeMap::new(),
            files: Vec::new(),
            keep: Vec::new(),
            notes: Vec::new(),
            differences: Vec::new(),
        };

        let before = if disk.is_empty() {
            // A new computer that has nothing yet.
            None
        } else {
            Some(self.load(store, disk)?.map_err(Error::broken)?)
        };
        let from_all = computers(&commits);
        let base = match head {
            Some(head) => match self.merge_base(head, there)? {
                Some(base) => store.tree(&base)?,
                None => Tree::new(),
            },
            None => Tree::new(),
        };
        if self.is_replaced(store, &base, disk, &theirs)? {
            return Err(Error::Replaced);
        }
        let from = |name: &Name| self.last_to_touch(name, there, head, &commits);
        let left = self.left()?;
        let home = HomeFiles {
            turn: self,
            store,
            base: &base,
            here: disk,
            there: &theirs,
            version: there,
            holder,
            answers,
            from: &from,
            left: &left.files,
            hashes: Default::default(),
        };
        // A repository that was made with a README on the web page of a Git host has no profile yet. There is nothing to
        // read, only files to add.
        let no_profile_yet = !has_profile(&theirs) && !has_profile(&base);
        if !no_profile_yet && let Err(problems) = self.load(store, &theirs)? {
            if !is_newer(&problems) {
                return Err(Error::BrokenThere {
                    computer: and(&from_all),
                    problems,
                });
            }
            // Only the newer Doma knows what is in there, and it arrives with these very versions. So take them as they
            // are, unless something here would have to be put together with them.
            let nothing_here = match head {
                Some(head) => *disk == last && self.merge_base(head, there)?.as_ref() == Some(head),
                None => disk.is_empty(),
            };
            if !nothing_here {
                return Err(Error::NewerSchema {
                    what: "The new versions".into(),
                });
            }
            plan.notes.push(
                "The new versions were made with a newer Doma. Activate them before you change anything."
                    .into(),
            );
            plan.folder = theirs.clone();
            plan.files = home.find(&mut plan.folder, &plan.decided, &mut plan.questions)?;
            if let Some(before) = &before {
                let after = self.rules(store, &theirs)?;
                let has_list = after.keep.is_some();
                // The usual folders are kept there without an entry, too.
                let after = doma_profile::Keep {
                    folders: after.keep.unwrap_or_default(),
                    files: Vec::new(),
                    temporary: after.may_go,
                };
                let after = after.all();
                let kept = self.setup(before).keep.all().into_iter();
                let lost =
                    kept.filter(|folder| folder_state(&after, folder) == FolderState::Temporary);
                plan.keep = lost.collect();
                // Without any list, the newer Doma only calls it something else.
                if has_list && !plan.keep.is_empty() {
                    plan.notes.push(goes_on_keeping(&from_all, &plan.keep));
                }
            }
            return Ok(plan);
        }

        let merge = Merge {
            turn: self,
            store,
            base: &base,
            here: disk,
            there: &theirs,
            holder,
            judge: Judge::Owner(answers),
            from: &from,
        };
        let Merged {
            mut tree,
            mut questions,
            mut decided,
            notes,
        } = merge.run()?;
        plan.notes.extend(notes);

        // Every setting is fine by itself, but together they make no sense.
        if questions.is_empty()
            && has_profile(&tree)
            && let Err(problems) = self.load(store, &tree)?
        {
            let ids = question_id(&["setup", store.write_tree(disk)?.as_str(), there.as_str()]);
            let answer = answers.iter().rev().find(|a| a.question == ids);
            match answer.map(|a| a.keep.as_str()) {
                Some(side @ ("here" | "there")) => {
                    let side = if side == "here" { disk } else { &theirs };
                    whole_setup(&mut tree, side);
                    self.keep_named(store, &mut tree, &[disk, &theirs])?;
                    let keep = if std::ptr::eq(side, disk) {
                        Keep::Here
                    } else {
                        Keep::There
                    };
                    decided.insert(WHOLE_SETUP.into(), keep);
                    self.load(store, &tree)?.map_err(Error::Broken)?;
                }
                _ => questions.push(Question {
                    id: ids,
                    about: format!(
                        "Your settings. The two sides don't go together: {}",
                        first(&problems)
                    ),
                    here: "The settings of this computer".into(),
                    there: format!("The settings from {}", and(&from_all)),
                    from: and(&from_all),
                }),
            }
        }

        plan.files = home.find(&mut tree, &decided, &mut questions)?;

        if let Some(before) = &before
            && let Ok(after) = self.load(store, &tree)?
        {
            let files = &self.setup(&after).keep.files;
            let lost_files: Vec<_> = self
                .setup(before)
                .keep
                .files
                .iter()
                .filter(|path| !files.contains(path))
                .cloned()
                .collect();
            if !lost_files.is_empty() {
                self.keep_paths(store, &mut tree, "files", &lost_files)?;
            }
            let after = &self.setup(&after).keep.all();
            plan.notes
                .extend(self.cleared_soon(store, &tree, after, &plan.files, &from_all)?);
            let lost = self.setup(before).keep.all().into_iter();
            let lost: Vec<String> = lost
                .filter(|folder| folder_state(after, folder) == FolderState::Temporary)
                .collect();
            if !lost.is_empty() {
                self.keep_here(store, &mut tree, &lost)?;
                plan.notes.push(goes_on_keeping(&from_all, &lost));
            }
            plan.differences = self.on_the_way(store, disk, &tree)?;
        }
        if let Some(name) = self.computer()
            && disk.keys().any(|n| n.is_in(&format!("hosts/{name}")))
            && !theirs.keys().any(|n| n.is_in(&format!("hosts/{name}")))
            && base.keys().any(|n| n.is_in(&format!("hosts/{name}")))
        {
            plan.notes.push(format!(
                "{} took {name} out of your setup. It is still here, and stays in the setup once you commit that.",
                and(&from_all)
            ));
        }
        plan.folder = tree;
        plan.questions = questions;
        plan.decided = decided;
        Ok(plan)
    }

    /// Whether another computer has the name of this one in the repository: Doma was installed there in its place. With the
    /// disks of that one, this computer couldn't start any more.
    fn is_replaced(&self, store: &Store, base: &Tree, here: &Tree, there: &Tree) -> Result<bool> {
        if self.git().prefix.is_some() {
            let id = Name::from("installation");
            if base.get(&id) != there.get(&id) && here.get(&id) != there.get(&id) {
                return Ok(true);
            }
        }
        let name = self.computer().map(|name| {
            if self.git().prefix.is_some() {
                "hardware.toml".into()
            } else {
                format!("hosts/{name}/hardware.toml")
            }
        });
        let Some(name) = name.and_then(Name::new) else {
            return Ok(false);
        };
        let disks = |tree: &Tree| -> Result<BTreeSet<String>> {
            let Some(entry) = tree.get(&name) else {
                return Ok(BTreeSet::new());
            };
            let text = store.text(&name, entry)?.parse::<toml_edit::DocumentMut>();
            let text = text.unwrap_or_default();
            let disks = text.get("disk").and_then(|disk| disk.as_array_of_tables());
            let disks = disks.into_iter().flatten();
            let devices = disks.filter_map(|disk| disk.get("device")?.as_str());
            Ok(devices.map(str::to_owned).collect())
        };
        let (base, here, there) = (disks(base)?, disks(here)?, disks(there)?);
        // If the disks there are the ones that both sides had, it is this computer that is new, and hasn't pushed yet.
        let other = |one: &BTreeSet<String>| !one.is_empty() && one.is_disjoint(&there);
        Ok(!there.is_empty() && other(&base) && other(&here))
    }

    /// Says which files the next restart takes away, because only the repository kept them.
    fn cleared_soon(
        &self,
        store: &Store,
        tree: &Tree,
        kept: &[String],
        files: &[Arriving],
        from: &[String],
    ) -> Result<Option<String>> {
        let rules = self.rules(store, tree)?;
        let gone: Vec<String> = files
            .iter()
            .map(|file| &file.change)
            .filter(|change| change.place == Place::LeftOut && self.is_in_home(change))
            .filter(|change| !rules.rule(&change.path).is_some_and(|rule| rule.include))
            .filter(|change| folder_state(kept, &change.path) == FolderState::Temporary)
            .map(|change| change.path.clone())
            .collect();
        let (them, are) = match gone.as_slice() {
            [] => return Ok(None),
            [_] => ("it", "It is"),
            _ => ("them", "They are"),
        };
        Ok(Some(format!(
            "{} left {} out of your repository. {are} still here, but the next restart clears {them} away. To keep {them}, include {them} again or move {them} to a folder you keep.",
            and(from),
            some(&gone)
        )))
    }

    pub(crate) fn merge_base(&self, one: &Id, other: &Id) -> Result<Option<Id>> {
        let found = self
            .git()
            .call("find where the two sides parted")
            .args(["merge-base", one.as_str(), other.as_str()])
            .output()?;
        match found.code {
            Some(0) => Ok(Id::new(&found.text())),
            // Two histories that have nothing in common, such as two profiles that were started separately.
            Some(1) => Ok(None),
            _ => Err(self.git().failed("find where the two sides parted", &found)),
        }
    }

    /// The computer that changed a file last, of those that are new.
    fn last_to_touch(
        &self,
        name: &Name,
        there: &Id,
        head: Option<&Id>,
        commits: &[crate::versions::Commit],
    ) -> String {
        let not = head.map(|head| format!("^{head}"));
        let mut what = vec!["-1", there.as_str()];
        what.extend(not.as_deref());
        // Only a name in a question. Whatever goes wrong here, the question is the same.
        let last = self.log(&what, std::slice::from_ref(name)).ok();
        let last = last.and_then(|mut commits| commits.pop());
        last.map_or_else(|| and(&computers(commits)), |commit| commit.computer)
    }

    /// Goes on keeping these folders, as entries in this computer's own file.
    pub(crate) fn keep_here(
        &self,
        store: &Store,
        tree: &mut Tree,
        folders: &[String],
    ) -> Result<()> {
        self.keep_paths(store, tree, "folders", folders)
    }

    fn keep_paths(
        &self,
        store: &Store,
        tree: &mut Tree,
        key: &str,
        folders: &[String],
    ) -> Result<()> {
        let layer = match self.computer() {
            Some(name) if tree.keys().any(|n| n.is_in(&format!("hosts/{name}"))) => {
                Layer::Computer(name.into())
            }
            // A profile for one computer has everything in one file.
            _ => Layer::All,
        };
        let name = layer.entry();
        let mut entries = toml_edit::Array::new();
        for folder in folders {
            let mut entry = toml_edit::Value::from(folder.as_str());
            entry.decor_mut().set_prefix("\n  ");
            entries.push_formatted(entry);
        }
        entries.set_trailing("\n");
        entries.set_trailing_comma(true);
        let mut section = toml_edit::Table::new();
        section.insert(key, toml_edit::value(entries));
        let mut doc = toml_edit::DocumentMut::new();
        doc.insert("keep", toml_edit::Item::Table(section));

        let old = match tree.get(&name) {
            Some(entry) => store.text(&name, entry)?,
            None => String::new(),
        };
        let addresses: Vec<Address> = folders
            .iter()
            .map(|folder| Address::item(&format!("keep.{key}"), folder))
            .collect();
        let text = take(&old, &doc.to_string(), &addresses)
            .ok_or_else(|| Error::NotAlone(name.to_string()))?;
        let id = store.write(text.as_bytes())?;
        let kind = tree.get(&name).map_or(Kind::File, |e| e.kind);
        tree.insert(name, Entry { kind, id });
        Ok(())
    }

    /// `~/notes (from thinkpad).txt`, or with a number if there is one already.
    pub(crate) fn free_name(&self, path: &str, computer: &str) -> String {
        let (folder, file) = path.rsplit_once('/').unwrap_or(("~", path));
        // `.bashrc` is all name and no ending.
        let (stem, ending) = match file.rfind('.') {
            Some(at) if at > 0 => file.split_at(at),
            _ => (file, ""),
        };
        let taken = |path: &str| {
            let home = self.repository.options.home.as_ref();
            let name = path.trim_start_matches("~/");
            home.is_some_and(|home| home.join(name).symlink_metadata().is_ok())
        };
        // The name of a computer is a host name, but somebody could have pushed anything.
        let computer = computer.replace(['/', '\0'], "-");
        let mut number = 1;
        loop {
            let more = if number == 1 {
                String::new()
            } else {
                format!(" {number}")
            };
            let name = format!("{folder}/{stem} (from {computer}){more}{ending}");
            if !taken(&name) {
                return name;
            }
            number += 1;
        }
    }
}

const WHOLE_SETUP: &str = "setup";

/// Every settings file and what belongs to them, from one side.
fn whole_setup(tree: &mut Tree, side: &Tree) {
    let settings = |name: &Name| !layers::is_file_of_owner(name) && !layers::is_secret(name);
    tree.retain(|name, _| !settings(name));
    let of_side = side.iter().filter(|(name, _)| settings(name));
    tree.extend(of_side.map(|(name, entry)| (name.clone(), entry.clone())));
}

fn first(problems: &Problems) -> String {
    problems
        .0
        .first()
        .map(ToString::to_string)
        .unwrap_or_default()
}

/// The computers of these versions, each once.
fn computers(commits: &[crate::versions::Commit]) -> Vec<String> {
    let made = commits.iter().filter(|c| c.parents.len() < 2);
    let names: BTreeSet<String> = made.map(|c| c.computer.clone()).collect();
    names.into_iter().collect()
}

fn goes_on_keeping(from: &[String], folders: &[String]) -> String {
    format!(
        "{} stopped keeping {}. This computer goes on keeping {}.",
        and(from),
        and(folders),
        if folders.len() == 1 { "it" } else { "them" }
    )
}

/// A few of them by name, and how many more there are.
fn some(names: &[String]) -> String {
    match names {
        [one, two, three, _, more @ ..] => {
            format!("{one}, {two}, {three} and {} more", more.len() + 1)
        }
        few => and(few),
    }
}

/// `desktop, laptop and thinkpad`
fn and(names: &[String]) -> String {
    match names {
        [] => "your repository".into(),
        [one] => one.clone(),
        [more @ .., last] => format!("{} and {last}", more.join(", ")),
    }
}

fn changes(left: &Left) -> Vec<FileChange> {
    left.files.iter().map(|file| file.change.clone()).collect()
}

impl Repository {
    /// What **Get changes** would do here, and the questions it has. Uses what the last look found, not the network.
    ///
    /// Included files in the repository folder have to be as they are in the home folder. Copy them there first.
    pub fn incoming(&self, holder: &dyn KeyHolder) -> Result<Incoming> {
        self.incoming_with(&[], holder)
    }

    /// The same, if the owner gives these answers. As long as the two sides don't go together, nobody can say what would change.
    pub fn incoming_with(&self, answers: &[Answer], holder: &dyn KeyHolder) -> Result<Incoming> {
        Ok(self.coming(answers, holder)?.0)
    }

    /// The same, with the files for the home folder that would come along. Nothing is left over from the last time in there.
    pub fn coming(
        &self,
        answers: &[Answer],
        holder: &dyn KeyHolder,
    ) -> Result<(Incoming, Vec<FileChange>)> {
        let turn = self.turn()?;
        let nothing = Incoming {
            versions: Vec::new(),
            differences: Vec::new(),
            questions: Vec::new(),
        };
        let Some(there) = turn.there()? else {
            return Ok((nothing, Vec::new()));
        };
        let commits = turn.new_there(&there)?;
        if commits.is_empty() {
            return Ok((nothing, Vec::new()));
        }
        turn.not_visiting()?;
        let head = turn.head()?;
        let store = turn.passing()?;
        let (_, disk) = turn.whole_disk(&store)?;
        let plan = turn.plan(&store, &disk.tree, head.as_ref(), &there, holder, answers)?;
        let incoming = Incoming {
            versions: commits
                .into_iter()
                .map(|commit| turn.shown(commit, None, false, Reach::Build))
                .collect(),
            differences: plan.differences,
            questions: plan.questions,
        };
        let files = plan.files.into_iter().map(|file| file.change).collect();
        Ok((incoming, files))
    }

    /// Puts the versions that the last look found together with what is here.
    ///
    /// Everything happens or nothing does. If both sides changed the same and an answer is missing, the questions come
    /// back and nothing has changed. What was uncommitted still is afterwards. Folders that another computer stopped
    /// keeping stay kept here, as an uncommitted entry in this computer's own file.
    ///
    /// Nothing in the home folder is touched: [`Got::files`] says what to do there. If the program ends before it has
    /// done that, [`Repository::arriving`] knows what is left, and the next call returns it again. Included files in the
    /// repository folder have to be as they are in the home folder. Copy them there first.
    pub fn get_changes(&self, answers: &[Answer], holder: &dyn KeyHolder) -> Result<Outcome> {
        let turn = self.turn()?;
        turn.not_visiting()?;
        turn.nothing_under_way()?;
        let Some(there) = turn.there()? else {
            return Ok(Outcome::Nothing);
        };
        let branch = turn.branch()?;
        let head = turn.head()?;
        let commits = turn.new_there(&there)?;
        let left = turn.left()?;
        if commits.is_empty() {
            let version = head.map(|head| head.to_string());
            return Ok(match version {
                // Nothing new, but the last time wasn't finished.
                Some(version) if !left.files.is_empty() => Outcome::Got(Got {
                    version,
                    from: Vec::new(),
                    differences: Vec::new(),
                    files: changes(&left),
                    firefox: Moved::default(),
                    notes: Vec::new(),
                }),
                _ => Outcome::Nothing,
            });
        }
        let store = turn.lasting()?;
        let (_, disk) = turn.whole_disk(&store)?;
        let plan = turn.plan(&store, &disk.tree, head.as_ref(), &there, holder, answers)?;
        if !plan.questions.is_empty() {
            return Ok(Outcome::Questions(plan.questions));
        }
        let from = computers(&commits);
        let version = match &head {
            Some(head) if turn.merge_base(head, &there)?.as_ref() != Some(head) => {
                turn.join_versions(&store, head, &plan, holder, &from)?
            }
            _ => there,
        };
        // Before the first file is written to the home folder, there is a note about all of them.
        let rules = turn.rules(&store, &plan.folder)?;
        let left = turn.left_after(left, &plan.files, &plan.keep, &rules);
        let mut files: Vec<FileChange> = plan.files.into_iter().map(|file| file.change).collect();
        for older in changes(&left) {
            if !files.contains(&older) {
                files.push(older);
            }
        }
        let firefox = Moved::between(&store, &disk.tree, &plan.folder, turn.computer());
        let step = Step {
            left: Some(left),
            ..Step::default().files(&disk.tree, &plan.folder).advance(
                &branch,
                head,
                version.clone(),
            )
        };
        turn.run(&store, &disk, &step)?;
        Ok(Outcome::Got(Got {
            version: version.to_string(),
            from,
            differences: plan.differences,
            files,
            firefox,
            notes: plan.notes,
        }))
    }
}

impl Turn<'_> {
    /// Makes the version that has both sides as its parents. Uncommitted changes aren't in it.
    fn join_versions(
        &self,
        store: &Store,
        head: &Id,
        plan: &Plan,
        holder: &dyn KeyHolder,
        from: &[String],
    ) -> Result<Id> {
        // Building on the remote tree must never discard a local commit outside
        // the selected setup, including a pending rename of another path.
        if let Some(prefix) = &self.git().prefix {
            let common = self
                .merge_base(head, &plan.there)?
                .map(|id| store.full_tree(&id))
                .transpose()?
                .unwrap_or_default();
            let local = store.full_tree(head)?;
            if crate::tree::differing(&common, &local)
                .any(|(name, _, _)| !name.bytes().starts_with(prefix.as_bytes()))
            {
                return Err(Error::PushRefused("There are local changes outside this computer's folder. Reconcile them in Git first.".into()));
            }
        }
        let (here, there) = (store.tree(head)?, store.tree(&plan.there)?);
        let base = match self.merge_base(head, &plan.there)? {
            Some(base) => store.tree(&base)?,
            None => Tree::new(),
        };
        let merge = Merge {
            turn: self,
            store,
            base: &base,
            here: &here,
            there: &there,
            holder,
            judge: Judge::Again(&plan.decided, &plan.folder),
            from: &|_| String::new(),
        };
        let mut merged = merge.run()?.tree;
        match plan.decided.get(WHOLE_SETUP) {
            Some(Keep::Here) => whole_setup(&mut merged, &here),
            Some(_) => whole_setup(&mut merged, &there),
            None => {}
        }
        self.keep_named(store, &mut merged, &[&here, &there])?;
        self.load(store, &merged)?.map_err(Error::Needs)?;
        let tree = store.write_in(&merged, Some(&plan.there))?;
        let message = format!("Got changes from {}", and(from));
        self.write_commit(store, &tree, [head, &plan.there].into_iter(), &message)
    }
}
