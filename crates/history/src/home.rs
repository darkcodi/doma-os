//! The home folder: which of its files a computer has, what new versions mean for them, and what is still to be written.
//!
//! Nothing here writes to the home folder. That is the profile service's job, and a note on the disk remembers what it
//! still has to do.

use crate::error::{Result, at_os};
use crate::incoming::{FileChange, Place};
use crate::layers::{self, Layer, Layers, home_path};
use crate::merge::{Keep, KeyHolder, question_id};
use crate::repository::{Repository, Turn, refs};
use crate::step::Step;
use crate::tree::{Entry, Id, Kind, Name, Store, Tree};
use doma_bus::types::{Answer, Question};
use doma_profile::{FileRule, FolderState, Problems, Profile, file_rule, folder_state};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Which files from the home folder one computer has, by the entries under `[files]`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Rules {
    rules: BTreeMap<String, FileRule>,
    /// The entries that are only for this computer. They win over those for all.
    own: BTreeSet<String>,
    computer: Option<String>,
    /// The folders to keep, or `None` if there is no list.
    pub keep: Option<Vec<String>>,
    /// What may go at a restart.
    pub may_go: Vec<String>,
}

/// A file in the repository.
type Stored = (Name, Entry);

impl Rules {
    pub(crate) fn read(profile: &Profile, computer: Option<&str>) -> Result<Rules, Problems> {
        let mut rules = Rules {
            computer: computer.map(str::to_owned),
            ..Rules::default()
        };
        for entry in profile.file_entries(computer)? {
            if entry.computer.is_some() {
                rules.own.insert(entry.path.clone());
            }
            rules.rules.insert(entry.path, entry.rule);
        }
        Ok(rules)
    }

    /// The entries in a profile that this Doma can't read, because a newer one made it. As far as it looks familiar.
    fn guessed(layers: &Layers, computer: Option<&str>) -> Rules {
        let mut rules = Rules {
            computer: computer.map(str::to_owned),
            ..Rules::default()
        };
        let own = computer.map(|name| Layer::Computer(name.into()));
        for layer in [Some(Layer::All), own].into_iter().flatten() {
            for (address, (_, value)) in layers.parts(&layer) {
                match (address.key().as_str(), &address.item) {
                    ("files", Some(path)) => {
                        let on =
                            |name: &str| value.get(name).and_then(|v| v.as_bool()) == Some(true);
                        let rule = FileRule {
                            include: on("include"),
                            encrypted: on("encrypted"),
                        };
                        rules.rules.insert(path.clone(), rule);
                        if layer.computer().is_some() {
                            rules.own.insert(path.clone());
                        }
                    }
                    ("keep.folders", Some(folder)) => {
                        rules.keep.get_or_insert_default().push(folder.clone());
                    }
                    ("keep.temporary", Some(path)) => rules.may_go.push(path.clone()),
                    _ => {}
                }
            }
        }
        rules
    }

    /// The entry that decides about a path in the home folder.
    pub(crate) fn rule(&self, path: &str) -> Option<FileRule> {
        file_rule(&self.rules, path).map(|(_, rule)| rule)
    }

    /// `~/test.txt` if this computer has the file from exactly this place. The same file can be in several: for all
    /// computers and for this one, encrypted and not.
    fn path(&self, name: &Name) -> Option<String> {
        let path = home_path(name)?;
        let (closest, rule) = file_rule(&self.rules, &path)?;
        let whose = self
            .computer
            .as_ref()
            .filter(|_| self.own.contains(&closest));
        let counts = rule.include
            && rule.encrypted == layers::is_secret(name)
            && layers::computer_of(name).as_ref() == whose;
        counts.then_some(path)
    }

    /// The files that this computer has, by their paths in the home folder.
    pub(crate) fn files(&self, tree: &Tree) -> BTreeMap<String, Stored> {
        tree.iter()
            .filter_map(|(name, entry)| Some((self.path(name)?, (name.clone(), entry.clone()))))
            .collect()
    }
}

impl Turn<'_> {
    pub(crate) fn rules(&self, store: &Store, tree: &Tree) -> Result<Rules> {
        if let Ok(loaded) = self.load(store, tree)? {
            let known = |name: &&str| loaded.setups.computers.contains_key(*name);
            let own = self.computer().filter(known).map(str::to_owned);
            return Ok(loaded.files.get(&own).cloned().unwrap_or_default());
        }
        Ok(Rules::guessed(&Layers::of(store, tree)?, self.computer()))
    }
}

/// A file for the home folder that isn't there yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct Arriving {
    pub change: FileChange,
    /// The copy in the profile folder that this computer uses, if the file replaces another one.
    #[serde(default)]
    pub copy: Option<Stored>,
    /// Which file was at its place when the new versions came: the hash of its content. As long as it is this one,
    /// nobody has written the new one.
    #[serde(default)]
    pub home: Option<String>,
}

/// What **Get changes** left to do. A Doma of another version may read it, so everything can be missing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub(crate) struct Left {
    pub files: Vec<Arriving>,
    /// Folders to go on keeping here, once there is a Doma that can write the profile.
    pub keep: Vec<String>,
}

impl Left {
    fn is_empty(&self) -> bool {
        self.files.is_empty() && self.keep.is_empty()
    }
}

/// What new versions mean for files in the home folder.
pub(crate) struct HomeFiles<'a> {
    pub turn: &'a Turn<'a>,
    pub store: &'a Store<'a>,
    /// Where the two sides parted, the profile folder, and the new version.
    pub base: &'a Tree,
    pub here: &'a Tree,
    pub there: &'a Tree,
    pub version: &'a Id,
    pub holder: &'a dyn KeyHolder,
    pub answers: &'a [Answer],
    pub from: &'a dyn Fn(&Name) -> String,
    /// What still hasn't been written since the last time.
    pub left: &'a [Arriving],
    pub hashes: Hashes,
}

/// What files hold, by the ID and whether it is encrypted. `None` for an encrypted one that this computer can't open.
pub(crate) type Hashes = RefCell<HashMap<(Id, bool), Option<String>>>;

impl HomeFiles<'_> {
    /// Says what to do with every file that is new, different or gone. Adds a question for each one that would replace
    /// something nobody has agreed to lose. `after` is what the profile folder will hold.
    pub(crate) fn find(
        &self,
        after: &mut Tree,
        decided: &BTreeMap<String, Keep>,
        questions: &mut Vec<Question>,
    ) -> Result<Vec<Arriving>> {
        let files = |tree: &Tree| Ok(self.turn.rules(self.store, tree)?.files(tree));
        let (base, here, there) = (files(self.base)?, files(self.here)?, files(self.there)?);
        let new: BTreeMap<String, Stored> = files(after)?;
        let paths: BTreeSet<&String> = here.keys().chain(new.keys()).collect();
        let paths: Vec<&String> = paths
            .into_iter()
            .filter(|path| {
                let old = here.get(*path);
                let same_place = |other: &Stored| old.is_some_and(|old| old.0 == other.0);
                old != new.get(*path) || there.get(*path).is_some_and(|t| !same_place(t))
            })
            .collect();
        // All at once. Asking git for one file after the other takes long.
        let sides = [&base, &here, &there, &new];
        self.learn(
            paths
                .iter()
                .flat_map(|path| sides.iter().filter_map(|side| side.get(*path))),
        )?;

        let mut found = Vec::new();
        for path in paths {
            let Some(now) = new.get(path) else {
                if let Some(old) = here.get(path) {
                    found.push(self.arriving(path, old, None, Place::LeftOut)?);
                }
                continue;
            };
            let Some(old) = here.get(path) else {
                if let Some(place) = self.meet(path, now, questions)? {
                    found.push(self.arriving(path, now, Some(now), place)?);
                }
                continue;
            };
            // One side has it in another place: it was encrypted or opened, or this computer got one of its own. It is
            // still the same file, unless the old place goes on being there for the other computers.
            let moved = there
                .get(path)
                .filter(|theirs| theirs.0 != old.0)
                .filter(|theirs| theirs.0 == now.0 || !after.contains_key(&theirs.0));
            let Some(theirs) = moved else {
                if now != old
                    && let Some(place) = self.replace(path, old, now, questions)?
                {
                    found.push(self.arriving(path, now, Some(now), place)?);
                }
                continue;
            };
            let same = self.same(old, theirs)?;
            let before = base.get(path);
            let is_as_before = |file: &Stored| before.map_or(Ok(false), |b| self.same(b, file));
            let keep = if same || is_as_before(old)? {
                Keep::There
            } else if is_as_before(theirs)? {
                Keep::Here
            } else {
                match self.ask(path, old, theirs, questions) {
                    Some(keep) => keep,
                    None => continue,
                }
            };
            if keep == Keep::There {
                if now.0 == old.0 && same {
                    continue;
                }
                let theirs = match now.0 == theirs.0 {
                    true => now.clone(),
                    false => self.bring(after, theirs, &now.0)?,
                };
                if let Some(place) = self.replace(path, old, &theirs, questions)? {
                    let now = (now.0.clone(), after.get(&now.0).unwrap_or(&now.1).clone());
                    found.push(self.arriving(path, &theirs, Some(&now), place)?);
                }
                continue;
            }
            if now.0 != old.0 {
                // The file in the home folder has the owner's edit. It goes into its new place with the next look at
                // the home folder. If it isn't there, it comes back from here.
                let mine = self.bring(after, old, &now.0)?;
                let place = match self.in_home(&now.0) {
                    Some(_) => Place::Leave,
                    None => Place::Put,
                };
                found.push(self.arriving(path, &mine, None, place)?);
            }
            if keep == Keep::Both {
                found.push(self.beside(path, theirs)?);
            }
        }
        // Files that both changed, where the owner wants both.
        for (place, keep) in decided {
            let of_this_computer = |name: &Name| {
                let of = layers::computer_of(name);
                of.is_none() || of.as_deref() == self.turn.computer()
            };
            if *keep == Keep::Both
                && let Some(name) = Name::parse(place).filter(of_this_computer)
                && let Some(path) = home_path(&name)
                && let Some(entry) = self.there.get(&name)
            {
                found.push(self.beside(&path, &(name, entry.clone()))?);
            }
        }
        found.sort_by(|a, b| a.change.stored.cmp(&b.change.stored));
        Ok(found)
    }

    fn arriving(
        &self,
        path: &str,
        file: &Stored,
        copy: Option<&Stored>,
        place: Place,
    ) -> Result<Arriving> {
        let (name, entry) = file;
        let is_there = place == Place::LeftOut || self.there.get(name) == Some(entry);
        let version = if is_there {
            self.version.clone()
        } else {
            // No version has this content at this place. So it gets a tree of its own.
            let alone = Tree::from([(name.clone(), entry.clone())]);
            self.store.write_tree(&alone)?
        };
        let change = FileChange {
            path: path.into(),
            stored: name.escaped(),
            version: version.to_string(),
            encrypted: layers::is_secret(name),
            place,
            content: entry.id.to_string(),
        };
        Ok(Arriving {
            home: self
                .turn
                .place_in_home(&change)
                .and_then(|place| hash_at(&place)),
            copy: copy.filter(|_| change.place == Place::Put).cloned(),
            change,
        })
    }

    fn beside(&self, path: &str, theirs: &Stored) -> Result<Arriving> {
        let other = self.turn.free_name(path, &(self.from)(&theirs.0));
        self.arriving(path, theirs, None, Place::Beside(other))
    }

    /// Takes a file to another place in the repository. This crate can open files and not encrypt them, so one that has
    /// to be encrypted stays as it is, and the home folder gets it from its old place.
    fn bring(&self, after: &mut Tree, file: &Stored, to: &Name) -> Result<Stored> {
        let (name, entry) = file;
        if !layers::is_secret(name) || layers::is_secret(to) {
            return Ok(file.clone());
        }
        let encrypted = self.store.read(&[&entry.id])?.pop().unwrap_or_default();
        let Some(content) = self.holder.open(&encrypted) else {
            return Ok(file.clone());
        };
        let kind = match after.get(to) {
            _ if layers::is_encrypted_link(name) => Kind::Link,
            Some(now) if now.kind == Kind::Program => Kind::Program,
            _ => Kind::File,
        };
        let id = self.store.write(&content)?;
        let entry = Entry { kind, id };
        after.insert(to.clone(), entry.clone());
        Ok((to.clone(), entry))
    }

    /// Reads these files and remembers what they hold.
    fn learn<'s>(&self, files: impl Iterator<Item = &'s Stored>) -> Result<()> {
        let mut known = self.hashes.borrow_mut();
        let new: BTreeSet<(&Id, bool)> = files
            .map(|(name, entry)| (&entry.id, layers::is_secret(name)))
            .filter(|(id, secret)| !known.contains_key(&((*id).clone(), *secret)))
            .collect();
        let new: Vec<(&Id, bool)> = new.into_iter().collect();
        let ids: Vec<&Id> = new.iter().map(|(id, _)| *id).collect();
        self.store.each(&ids, |at, _, content| {
            let (id, secret) = new[at];
            let here = crate::error::at(&self.turn.git().dir);
            let hash = if secret {
                let mut encrypted = Vec::new();
                content.read_to_end(&mut encrypted).map_err(here)?;
                self.holder.open(&encrypted).map(|content| hash(&content))
            } else {
                Some(hash_all(content).map_err(here)?)
            };
            known.insert((id.clone(), secret), hash);
            Ok(())
        })
    }

    fn hash(&self, file: &Stored) -> Result<Option<String>> {
        let key = (file.1.id.clone(), layers::is_secret(&file.0));
        if !self.hashes.borrow().contains_key(&key) {
            self.learn([file].into_iter())?;
        }
        Ok(self.hashes.borrow().get(&key).cloned().flatten())
    }

    /// Whether two files hold the same, encrypted or not. One that can't be opened is only the same as itself.
    fn same(&self, one: &Stored, other: &Stored) -> Result<bool> {
        if one.1.id == other.1.id && layers::is_secret(&one.0) == layers::is_secret(&other.0) {
            return Ok(true);
        }
        let one = self.hash(one)?;
        Ok(one.is_some() && one == self.hash(other)?)
    }

    /// What is in the home folder now, if there is anything.
    fn in_home(&self, name: &Name) -> Option<String> {
        hash_at(&self.turn.home_file(name)?)
    }

    /// A file that this computer has, in another version. If the one in the home folder isn't the one that is stored
    /// here, somebody has just edited it, and the edit isn't in the profile folder yet. It must not get lost.
    fn replace(
        &self,
        path: &str,
        old: &Stored,
        new: &Stored,
        questions: &mut Vec<Question>,
    ) -> Result<Option<Place>> {
        let Some(home) = self.in_home(&old.0) else {
            return Ok(Some(Place::Put));
        };
        // Or the last version never got there.
        let waits = |left: &Arriving| {
            left.change.path == path
                && left.change.place == Place::Put
                && left.home.as_ref() == Some(&home)
        };
        if self.hash(old)?.as_ref() == Some(&home) || self.left.iter().any(waits) {
            return Ok(Some(Place::Put));
        }
        self.meet(path, new, questions)
    }

    /// A new file, and maybe one that is there already. That one is never replaced without asking. `None` if there is
    /// nothing to do, or nothing yet.
    fn meet(
        &self,
        path: &str,
        new: &Stored,
        questions: &mut Vec<Question>,
    ) -> Result<Option<Place>> {
        let Some(home) = self.in_home(&new.0) else {
            return Ok(Some(Place::Put));
        };
        if self.hash(new)?.as_ref() == Some(&home) {
            return Ok(None);
        }
        let from = (self.from)(&new.0);
        let parts = [
            "home",
            &secret()?,
            &new.0.escaped(),
            &home,
            new.1.id.as_str(),
        ];
        let keep = self.answer(
            Question {
                id: question_id(&parts),
                about: path.into(),
                here: "The file that is already on this computer".into(),
                there: format!("The one from {from}"),
                from: from.clone(),
            },
            questions,
        );
        Ok(keep.map(|keep| match keep {
            Keep::Here => Place::Leave,
            Keep::There => Place::Put,
            Keep::Both => Place::Beside(self.turn.free_name(path, &from)),
        }))
    }

    /// Both changed what is in the file, and one of them its place, too.
    fn ask(
        &self,
        path: &str,
        ours: &Stored,
        theirs: &Stored,
        questions: &mut Vec<Question>,
    ) -> Option<Keep> {
        let from = (self.from)(&theirs.0);
        let ids = (ours.1.id.as_str(), theirs.1.id.as_str());
        let question = Question {
            id: question_id(&["moved", path, ids.0, ids.1]),
            about: path.into(),
            here: "The one on this computer".into(),
            there: format!("The one from {from}"),
            from,
        };
        self.answer(question, questions)
    }

    fn answer(&self, question: Question, questions: &mut Vec<Question>) -> Option<Keep> {
        let mut answers = self.answers.iter().rev();
        let answer = answers.find(|a| a.question == question.id);
        let keep = answer.and_then(|answer| match answer.keep.as_str() {
            "here" => Some(Keep::Here),
            "there" => Some(Keep::There),
            "both" => Some(Keep::Both),
            _ => None,
        });
        if keep.is_none() {
            questions.push(question);
        }
        keep
    }
}

const NOTE: &str = "arriving.json";

impl Turn<'_> {
    /// Where a file from the repository belongs. `None` if nobody said where the home folder is.
    fn home_file(&self, name: &Name) -> Option<PathBuf> {
        let home = self.repository.options.home.as_ref()?;
        // Bytes and not text: a file can have any name.
        Some(home.join(std::ffi::OsStr::from_bytes(layers::home_bytes(name)?)))
    }

    /// Where a file is to be written.
    fn place_in_home(&self, change: &FileChange) -> Option<PathBuf> {
        match &change.place {
            Place::Beside(path) => {
                let home = self.repository.options.home.as_ref()?;
                Some(home.join(path.trim_start_matches("~/")))
            }
            _ => self.home_file(&Name::parse(&change.stored)?),
        }
    }

    pub(crate) fn is_in_home(&self, change: &FileChange) -> bool {
        let place = self.place_in_home(change);
        place.is_some_and(|place| place.symlink_metadata().is_ok())
    }

    /// What is still to be done after new versions came: these files, and those of the last time that weren't written
    /// yet and still count.
    pub(crate) fn left_after(
        &self,
        before: Left,
        found: &[Arriving],
        keep: &[String],
        rules: &Rules,
    ) -> Left {
        if self.repository.options.home.is_none() {
            return Left {
                files: Vec::new(),
                keep: keep.to_vec(),
            };
        }
        let new = found
            .iter()
            .filter(|a| matches!(a.change.place, Place::Put | Place::Beside(_)));
        let new_paths: BTreeSet<&str> = found.iter().map(|a| a.change.path.as_str()).collect();
        let still = before.files.into_iter().filter(|a| {
            let counts = match (&a.change.place, &a.copy) {
                (Place::Put, Some((name, _))) => rules.path(name).is_some(),
                _ => true,
            };
            counts && !new_paths.contains(a.change.path.as_str())
        });
        let mut keep = keep.to_vec();
        keep.extend(before.keep);
        Left {
            files: still.chain(new.cloned()).collect(),
            keep,
        }
    }

    pub(crate) fn left(&self) -> Result<Left> {
        // Written in one piece, so it is whole. What a later Doma may have made of it isn't worth stopping for.
        let note = self.own.read(NOTE)?;
        Ok(note
            .and_then(|note| serde_json::from_slice(&note).ok())
            .unwrap_or_default())
    }

    pub(crate) fn write_left(&self, left: &Left) -> Result<()> {
        if left.is_empty() {
            return self.own.remove(NOTE).map(|_| ());
        }
        self.write_whole(NOTE, left)
    }

    /// Looks what has been written to the home folder in the meantime, and does what had to wait for a newer Doma.
    ///
    /// Until a file is written, the home folder has the older one, and whoever copies it into the profile folder puts it
    /// in place of the new one there. That isn't an edit of the owner. Without this, it would look as if they had taken
    /// the work of the other computer back.
    pub(crate) fn finish_arriving(&self) -> Result<()> {
        let mut left = self.left()?;
        if left.is_empty() || self.commit_at(refs::VISITED)?.is_some() {
            return Ok(());
        }
        let before = left.clone();
        left.files
            .retain(|file| match self.place_in_home(&file.change) {
                Some(place) => hash_at(&place) == file.home,
                None => true,
            });
        if left.is_empty() {
            return self.write_left(&left);
        }
        let store = self.lasting()?;
        let (_, disk) = self.whole_disk(&store)?;
        let mut tree = disk.tree.clone();
        // Somebody is in the middle of an edit, or a newer Doma has to do this.
        let Ok(loaded) = self.load(&store, &disk.tree)? else {
            return Ok(());
        };
        let rules = self.rules(&store, &disk.tree)?;
        left.files.retain(|file| {
            let Some((name, entry)) = &file.copy else {
                return true;
            };
            let counts = rules.path(name).is_some();
            if counts && file.home.is_some() {
                tree.insert(name.clone(), entry.clone());
            }
            counts
        });
        let kept = &self.setup(&loaded).keep.all();
        let lost = std::mem::take(&mut left.keep).into_iter();
        let lost: Vec<String> = lost
            .filter(|folder| folder_state(kept, folder) == FolderState::Temporary)
            .collect();
        if !lost.is_empty() {
            self.keep_here(&store, &mut tree, &lost)?;
        }
        if tree == disk.tree && left == before {
            return Ok(());
        }
        let step = Step {
            left: Some(left),
            ..Step::default().files(&disk.tree, &tree)
        };
        self.run(&store, &disk, &step)
    }
}

impl Repository {
    /// Files from the home folder that [`Repository::get_changes`] brought and that aren't there yet: the program ended
    /// before it had written them, or it couldn't. Until they are, the older ones there don't count as changes.
    pub fn arriving(&self) -> Result<Vec<FileChange>> {
        let left = self.turn()?.left()?;
        Ok(left.files.into_iter().map(|file| file.change).collect())
    }

    /// The file with this [`path`](FileChange::path) is in the home folder now, or isn't wanted there any more.
    ///
    /// Without this call, a file counts as written as soon as something else is at its place than before.
    pub fn arrived(&self, path: &str) -> Result<()> {
        let turn = self.turn()?;
        let mut left = turn.left()?;
        let before = left.files.len();
        left.files.retain(|file| file.change.path != path);
        if left.files.len() == before {
            return Ok(());
        }
        turn.write_left(&left)
    }
}

/// What a file holds, as the repository would store it. `None` if there is nothing.
fn hash_at(path: &Path) -> Option<String> {
    // Not the same as anything. A folder, for example.
    let unreadable = || "unreadable".to_owned();
    let about = path.symlink_metadata().ok()?;
    if about.is_symlink() {
        let leads_to = std::fs::read_link(path).ok();
        return Some(leads_to.map_or_else(unreadable, |to| hash(&to.into_os_string().into_vec())));
    }
    if !about.is_file() {
        return Some(unreadable());
    }
    let read = std::fs::File::open(path).and_then(|mut file| hash_all(&mut file));
    Some(read.unwrap_or_else(|_| unreadable()))
}

fn hash_all(content: &mut dyn Read) -> std::io::Result<String> {
    let mut hash = Sha256::new();
    let mut part = vec![0; 64 * 1024];
    loop {
        match content.read(&mut part) {
            Ok(0) => return Ok(hex(&hash.finalize())),
            Ok(read) => hash.update(&part[..read]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// For the ID of a question about a file in the home folder. Every program can see that ID, and it isn't made from something that anybody could
/// work out, because the file may be protected. Another one each time the program starts: then the owner is asked once more.
fn secret() -> Result<String> {
    static SECRET: OnceLock<String> = OnceLock::new();
    if SECRET.get().is_none() {
        let mut bytes = [0; 32];
        let got = rustix::rand::getrandom(&mut bytes, rustix::rand::GetRandomFlags::empty())
            .map_err(at_os("/dev/urandom"))?;
        debug_assert_eq!(got, bytes.len(), "the kernel gives so few at once");
        // Somebody else may have been faster.
        let _ = SECRET.set(hex(&bytes));
    }
    Ok(SECRET.get().cloned().unwrap_or_default())
}

fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
