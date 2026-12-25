//! **Get changes**: what other computers pushed, put together with what is here (docs/ARCHITECTURE.md).

use crate::error::{Error, Result, is_newer};
use crate::layers::{self, Layer, home_path};
use crate::merge::{Judge, Keep, KeyHolder, Merge, Merged, question_id};
use crate::parts::{Address, take};
use crate::repository::{Repository, Turn};
use crate::step::Step;
use crate::tree::{Entry, Id, Kind, Name, Store, Tree, differing};
use doma_bus::types::{Answer, Incoming, Question, Reach};
use doma_profile::{Difference, FolderState, Problems, folder_state};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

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
    /// Files from the home folder that changed in the repository and concern this computer.
    pub files: Vec<FileChange>,
    /// Something the owner should know.
    pub notes: Vec<String>,
}

/// A file from the home folder that another computer added, changed or left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// `~/test.txt`
    pub path: String,
    /// Its place in the repository. The content is `Repository::read(&change.version, &change.stored)`.
    pub stored: String,
    pub version: String,
    pub encrypted: bool,
    pub place: Place,
}

/// What to do in the home folder. The owner has agreed to all of it.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    files: Vec<FileChange>,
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
        if let Err(problems) = self.load(store, &theirs)? {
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
            plan.folder = theirs;
            return Ok(plan);
        }

        let base = match head {
            Some(head) => match self.merge_base(head, there)? {
                Some(base) => store.tree(&base)?,
                None => Tree::new(),
            },
            None => Tree::new(),
        };
        let from = |name: &Name| self.last_to_touch(name, there, head, &commits);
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
        } = merge.run()?;

        // Every setting is fine by itself, but together they make no sense.
        if questions.is_empty()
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

        plan.files = HomeFiles {
            turn: self,
            store,
            there,
            before: disk,
            after: &tree,
            holder,
            answers,
            from: &from,
        }
        .find(&decided, &mut questions)?;

        if let Some(before) = &before
            && let Ok(after) = self.load(store, &tree)?
        {
            let after = &self.setup(&after).keep.folders;
            let lost = self.setup(before).keep.folders.iter();
            let lost: Vec<String> = lost
                .filter(|folder| folder_state(after, folder) == FolderState::Temporary)
                .cloned()
                .collect();
            if !lost.is_empty() {
                self.keep_here(store, &mut tree, &lost)?;
                plan.notes.push(format!(
                    "{} stopped keeping {}. This computer goes on keeping {}.",
                    and(&from_all),
                    and(&lost),
                    if lost.len() == 1 { "it" } else { "them" }
                ));
            }
            plan.differences = self.on_the_way(store, disk, &tree)?;
        }
        if let Some(name) = self.computer()
            && disk.keys().any(|n| n.is_in(&format!("hosts/{name}")))
            && !theirs.keys().any(|n| n.is_in(&format!("hosts/{name}")))
            && base.keys().any(|n| n.is_in(&format!("hosts/{name}")))
        {
            plan.notes.push(format!(
                "{} took {name} out of your computers. It is still here, and stays in the profile once you commit that.",
                and(&from_all)
            ));
        }
        plan.folder = tree;
        plan.questions = questions;
        plan.decided = decided;
        Ok(plan)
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
    fn keep_here(&self, store: &Store, tree: &mut Tree, folders: &[String]) -> Result<()> {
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
        section.insert("folders", toml_edit::value(entries));
        let mut doc = toml_edit::DocumentMut::new();
        doc.insert("keep", toml_edit::Item::Table(section));

        let old = match tree.get(&name) {
            Some(entry) => store.text(&name, entry)?,
            None => String::new(),
        };
        let addresses: Vec<Address> = folders
            .iter()
            .map(|folder| Address::item("keep.folders", folder))
            .collect();
        let text = take(&old, &doc.to_string(), &addresses)
            .ok_or_else(|| Error::NotAlone(name.to_string()))?;
        let id = store.write(text.as_bytes())?;
        let kind = tree.get(&name).map_or(Kind::File, |e| e.kind);
        tree.insert(name, Entry { kind, id });
        Ok(())
    }

    /// `~/notes (from thinkpad).txt`, or with a number if there is one already.
    fn free_name(&self, path: &str, computer: &str) -> String {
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

/// What the new versions mean for files in the home folder.
struct HomeFiles<'a> {
    turn: &'a Turn<'a>,
    store: &'a Store<'a>,
    there: &'a Id,
    /// The profile folder as it is, and as it will be.
    before: &'a Tree,
    after: &'a Tree,
    holder: &'a dyn KeyHolder,
    answers: &'a [Answer],
    from: &'a dyn Fn(&Name) -> String,
}

impl HomeFiles<'_> {
    /// `~/test.txt` for a file that this computer has or should have.
    fn path(&self, name: &Name) -> Option<String> {
        let of = layers::computer_of(name);
        let mine = of.is_none() || of.as_deref() == self.turn.computer();
        home_path(name).filter(|_| mine)
    }

    fn change(&self, name: &Name, path: String, place: Place) -> FileChange {
        FileChange {
            path,
            stored: name.escaped(),
            version: self.there.to_string(),
            encrypted: layers::is_secret(name),
            place,
        }
    }

    /// Adds a question for every file that would replace another one that nobody knew about.
    fn find(
        &self,
        decided: &BTreeMap<String, Keep>,
        questions: &mut Vec<Question>,
    ) -> Result<Vec<FileChange>> {
        // A file that is encrypted from now on is in another place, but it is still the same file.
        let before: BTreeMap<String, (&Name, &Entry)> = self
            .before
            .iter()
            .filter_map(|(name, entry)| Some((self.path(name)?, (name, entry))))
            .collect();
        let after: BTreeSet<String> = self
            .after
            .keys()
            .filter_map(|name| self.path(name))
            .collect();
        let mut found = Vec::new();
        for (name, _, entry) in differing(self.before, self.after) {
            let Some(path) = self.path(name) else {
                continue;
            };
            let place = match entry {
                None if after.contains(&path) => continue,
                None => Place::LeftOut,
                Some(_)
                    if let Some(&(old, entry)) = before.get(&path)
                        && self.is_as_stored(old, entry)? =>
                {
                    Place::Put
                }
                Some(entry) => match self.meet(name, &path, entry, questions)? {
                    Some(place) => place,
                    None => continue,
                },
            };
            found.push(self.change(name, path, place));
        }
        // Files that both changed, where the owner wants both.
        for (place, keep) in decided {
            if *keep == Keep::Both
                && let Some(name) = Name::parse(place)
                && let Some(path) = self.path(&name)
            {
                let other = self.turn.free_name(&path, &(self.from)(&name));
                found.push(self.change(&name, path, Place::Beside(other)));
            }
        }
        Ok(found)
    }

    /// The file in the home folder, if there is one.
    fn in_home(&self, name: &Name) -> Option<PathBuf> {
        let home = self.turn.repository.options.home.as_ref()?;
        home_file(home, name).filter(|full| full.symlink_metadata().is_ok())
    }

    /// What a stored file holds. `None` if it is encrypted and this computer can't open it.
    fn content(&self, name: &Name, entry: &Entry) -> Result<Option<Vec<u8>>> {
        let stored = self.store.read(&[&entry.id])?.pop().unwrap_or_default();
        Ok(if layers::is_secret(name) {
            self.holder.open(&stored)
        } else {
            Some(stored)
        })
    }

    /// Whether the file in the home folder is the one that this computer has stored, or missing. If not, somebody has
    /// just edited it, and the edit isn't in the profile folder yet. It must not get lost.
    fn is_as_stored(&self, name: &Name, entry: &Entry) -> Result<bool> {
        let Some(full) = self.in_home(name) else {
            return Ok(true);
        };
        let content = self.content(name, entry)?;
        Ok(content.is_some() && content == content_of(&full))
    }

    /// A new file, and maybe one that is there already. That one is never replaced without asking. `None` if there is
    /// nothing to do, or nothing yet.
    fn meet(
        &self,
        name: &Name,
        path: &str,
        entry: &Entry,
        questions: &mut Vec<Question>,
    ) -> Result<Option<Place>> {
        let Some(full) = self.in_home(name) else {
            return Ok(Some(Place::Put));
        };
        let content = self.content(name, entry)?;
        let here = content_of(&full);
        if content.is_some() && content == here {
            return Ok(None);
        }
        let from = (self.from)(name);
        let here = here.map_or_else(|| "unreadable".into(), |content| hash(&content));
        let question = Question {
            id: question_id(&["home", &name.escaped(), &here, entry.id.as_str()]),
            about: path.into(),
            here: "The file that is already on this computer".into(),
            there: format!("The one from {from}"),
            from: from.clone(),
        };
        let answer = self
            .answers
            .iter()
            .rev()
            .find(|a| a.question == question.id);
        Ok(match answer.map(|a| a.keep.as_str()) {
            Some("here") => Some(Place::Leave),
            Some("there") => Some(Place::Put),
            Some("both") => Some(Place::Beside(self.turn.free_name(path, &from))),
            _ => {
                questions.push(question);
                None
            }
        })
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

fn hash(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn home_file(home: &std::path::Path, name: &Name) -> Option<PathBuf> {
    // Bytes and not text: a file can have any name.
    let bytes = name.bytes();
    let bytes = match layers::computer_of(name) {
        Some(computer) => bytes.get("hosts/".len() + computer.len() + 1..)?,
        None => bytes,
    };
    let path = match bytes.strip_prefix(b"home/") {
        Some(path) => path,
        None => bytes
            .strip_prefix(b"secrets/home/")?
            .strip_suffix(b".age")?,
    };
    Some(home.join(std::ffi::OsStr::from_bytes(path)))
}

/// A file as the repository would store it. `None` for a folder and for what can't be read.
fn content_of(path: &std::path::Path) -> Option<Vec<u8>> {
    if path.symlink_metadata().ok()?.is_symlink() {
        return Some(
            std::fs::read_link(path)
                .ok()?
                .as_os_str()
                .as_bytes()
                .to_vec(),
        );
    }
    std::fs::read(path).ok()
}

/// The computers of these versions, each once.
fn computers(commits: &[crate::versions::Commit]) -> Vec<String> {
    let made = commits.iter().filter(|c| c.parents.len() < 2);
    let names: BTreeSet<String> = made.map(|c| c.computer.clone()).collect();
    names.into_iter().collect()
}

/// `desktop, laptop and thinkpad`
fn and(names: &[String]) -> String {
    match names {
        [] => "another computer".into(),
        [one] => one.clone(),
        [more @ .., last] => format!("{} and {last}", more.join(", ")),
    }
}

impl Repository {
    /// What **Get changes** would do here, and the questions it has. Uses what the last look found, not the network.
    ///
    /// Included files in the repository folder have to be as they are in the home folder. Copy them there first.
    pub fn incoming(&self, holder: &dyn KeyHolder) -> Result<Incoming> {
        let turn = self.turn()?;
        let nothing = Incoming {
            versions: Vec::new(),
            differences: Vec::new(),
            questions: Vec::new(),
        };
        let Some(there) = turn.there()? else {
            return Ok(nothing);
        };
        let commits = turn.new_there(&there)?;
        if commits.is_empty() {
            return Ok(nothing);
        }
        turn.not_visiting()?;
        let head = turn.head()?;
        let store = turn.passing()?;
        let (_, disk) = turn.whole_disk(&store)?;
        let plan = turn.plan(&store, &disk.tree, head.as_ref(), &there, holder, &[])?;
        Ok(Incoming {
            versions: commits
                .into_iter()
                .map(|commit| turn.shown(commit, None, false, Reach::Build))
                .collect(),
            differences: plan.differences,
            questions: plan.questions,
        })
    }

    /// Puts the versions that the last look found together with what is here.
    ///
    /// Everything happens or nothing does. If both sides changed the same and an answer is missing, the questions come
    /// back and nothing has changed. What was uncommitted still is afterwards. Folders that another computer stopped
    /// keeping stay kept here, as an uncommitted entry in this computer's own file.
    ///
    /// Nothing in the home folder is touched: [`Got::files`] says what to do there. Included files in the repository
    /// folder have to be as they are in the home folder. Copy them there first.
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
        if commits.is_empty() {
            return Ok(Outcome::Nothing);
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
        let step =
            Step::default()
                .files(&disk.tree, &plan.folder)
                .advance(&branch, head, version.clone());
        turn.run(&store, &disk, &step)?;
        Ok(Outcome::Got(Got {
            version: version.to_string(),
            from,
            differences: plan.differences,
            files: plan.files,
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
        let tree = store.write_tree(&merged)?;
        let message = format!("Got changes from {}", and(from));
        self.write_commit(store, &tree, [head, &plan.there].into_iter(), &message)
    }
}
