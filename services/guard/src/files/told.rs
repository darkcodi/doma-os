//! What the kernel should know, what it knows already, and the way from one to the other.
//!
//! Everything that changes makes a new [`Want`], and [`Told::bring`] tells only the difference. So there is one place that decides, and a
//! mistake somewhere else can't leave something behind.
//!
//! **The kernel has one entry for each file and each folder,** whatever lists name it. So the lists don't tell it theirs one after the other:
//! [`claims`] works out first which of them has it, and an entry moves to its next list before the last one is forgotten.

use super::kernel::{Kernel, Key};
use super::places::{FileId, Place};
use doma_protected::{Changed, EVERYTHING, Reach, Thing};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Which process may open something, how far that goes, and until when.
pub type Processes = BTreeMap<Key, (u8, Option<Duration>)>;

/// Which list has a file that is in several of them: the last of these.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rank {
    #[default]
    Thing,
    Trash,
    Picked,
}

/// Who may rename the folders above what is on a list. The next service looks for it by its name, so nobody may do that in silence.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Above {
    /// The list says nothing about them, because another one does.
    #[default]
    Nothing,
    /// Explorer, which says where it is from then on. Nobody who may only open what is on the list.
    Explorer,
    Root,
}

/// A list of its own for the kernel: a protected thing, files that were picked, or something in the Trash.
#[derive(Debug, Default)]
pub struct List {
    /// What all of this belongs to, as in the rules.
    pub thing: String,
    pub places: Vec<Place>,
    pub rank: Rank,
    /// Names right in its folders that stay open.
    pub open: Vec<String>,
    pub above: Above,
    pub programs: BTreeSet<PathBuf>,
    pub processes: Processes,
}

#[derive(Debug, Default)]
pub struct Want {
    /// By a name of their own, such as `ssh-keys` or `trash /home/sam/…`.
    pub lists: BTreeMap<String, List>,
    /// These may open everything.
    pub everything: Processes,
    /// Programs of Doma that nobody may look into, although their files alone are allowed nothing.
    pub guarded: BTreeSet<PathBuf>,
    /// Supervisors that may inspect their own app's launches. Gives no permission to open files.
    pub supervisors: BTreeMap<Key, PathBuf>,
    /// Folders with code that all of these programs may load.
    pub code: BTreeSet<PathBuf>,
}

#[derive(Debug, Default)]
struct Known {
    thing: String,
    number: Thing,
    /// The number for the folders above it. **Nobody is ever allowed this one,** because whoever may open what is on one list may not rename
    /// a folder that something of another list is in, too.
    above: Thing,
    /// What was looked for in here before.
    places: BTreeSet<FileId>,
    open: BTreeSet<String>,
    /// False until this path has been registered again. Keep it for taking back its old permission meanwhile.
    programs: BTreeMap<PathBuf, bool>,
    processes: Processes,
}

/// What this kernel was told.
#[derive(Debug, Default)]
pub struct Told {
    last: Thing,
    lists: BTreeMap<String, Known>,
    /// Whose each file and folder is for the kernel, by the number of a list, and whether its sockets count, too.
    places: BTreeMap<FileId, (Thing, bool)>,
    /// The same for the folders above, and whether only root may rename them.
    above: BTreeMap<FileId, (Thing, bool)>,
    /// Files with a second name somewhere else, which have an entry of their own for that.
    others: BTreeSet<FileId>,
    /// Such a file has lost its entry, because it had been picked or was in the Trash meanwhile.
    look_again: bool,
    /// Something that Doma protects by itself couldn't be told the last time.
    is_missing: bool,
    everything: Processes,
    guarded: BTreeSet<PathBuf>,
    /// False means that registration will be tried again, but the problem has already gone to the log.
    supervisors: BTreeMap<Key, bool>,
    cannot_supervise: bool,
    code: BTreeSet<PathBuf>,
}

/// Goes on after a problem, because a half that is protected is better than nothing, and remembers the first one.
#[derive(Debug, Default)]
struct Problems(Vec<String>);

impl Problems {
    fn note(&mut self, about: impl std::fmt::Display, done: io::Result<()>) -> bool {
        // What is gone meanwhile needs nothing.
        if let Err(error) = &done
            && error.kind() != io::ErrorKind::NotFound
        {
            self.0.push(format!("{about}: {error}"));
        }
        done.is_ok()
    }
}

fn reach(number: u8) -> Reach {
    match number {
        1 => Reach::Itself,
        2 => Reach::Copies,
        _ => Reach::Family,
    }
}

/// Which list has a file or a folder, and what it says about it.
struct Claim<'a, By> {
    by: By,
    list: &'a str,
    held: &'a OwnedFd,
    about: &'a Place,
}

type Claims<'a, By> = BTreeMap<FileId, Claim<'a, By>>;

/// One list for each file, and one for each folder above: the strictest of all that have something in there.
fn claims(
    lists: &BTreeMap<String, List>,
) -> (Claims<'_, Rank>, Claims<'_, (Above, Reverse<Rank>)>) {
    let mut places: Claims<'_, Rank> = BTreeMap::new();
    let mut above: Claims<'_, (Above, Reverse<Rank>)> = BTreeMap::new();
    for (name, list) in lists {
        for place in &list.places {
            if places.get(&place.id).is_none_or(|one| list.rank >= one.by) {
                let claim = Claim {
                    by: list.rank,
                    list: name,
                    held: &place.held,
                    about: place,
                };
                places.insert(place.id, claim);
            }
            let by = (list.above, Reverse(list.rank));
            for (held, id) in &place.above {
                if list.above != Above::Nothing && above.get(id).is_none_or(|one| by > one.by) {
                    let claim = Claim {
                        by,
                        list: name,
                        held,
                        about: place,
                    };
                    above.insert(*id, claim);
                }
            }
        }
    }
    (places, above)
}

impl Told {
    /// The name of the list with this number.
    pub fn name_of(&self, number: Thing) -> Option<&str> {
        let mut lists = self.lists.iter();
        let (name, _) = lists.find(|(_, known)| known.number == number)?;
        Some(name)
    }

    /// What a number belongs to, as in the rules, and whether it is about the name of a folder above it.
    pub fn thing_of(&self, number: Thing) -> Option<(&str, bool)> {
        let mut lists = self.lists.values();
        let known = lists.find(|known| [known.number, known.above].contains(&number))?;
        Some((&known.thing, known.above == number))
    }

    pub fn has_place(&self, name: &str, id: FileId) -> bool {
        let known = self.lists.get(name);
        known.is_some_and(|known| known.places.contains(&id))
    }

    /// A verified program still has to reach the kernel. A list that was turned off has to have left it.
    pub fn program_ready(&self, name: &str, file: &Path, protected: bool) -> bool {
        match self.lists.get(name) {
            Some(list) => list.programs.get(file) == Some(&true),
            None => !protected,
        }
    }

    /// Whether it knows all that Doma protects by itself, as far as anybody has found it.
    pub fn is_whole(&self) -> bool {
        !self.is_missing
    }

    /// Whether files with a second name have to be looked for once more, everywhere.
    pub fn looks_again(&mut self) -> bool {
        std::mem::take(&mut self.look_again)
    }

    /// Something that the kernel knew is gone. If it comes back under the same name, it is another file for the kernel, so everything is told
    /// once more the next time. That changes nothing for what is still there.
    pub fn say_again(&mut self, changed: Changed) {
        self.guarded.clear();
        self.code.clear();
        for known in self.lists.values_mut() {
            for current in known.programs.values_mut() {
                *current = false;
            }
            if changed.drive {
                known.places.clear();
            }
        }
        if changed.drive {
            self.places.clear();
            self.above.clear();
        }
    }

    /// Folders with code that the kernel doesn't know yet.
    pub fn new_code(&self, code: &BTreeSet<PathBuf>) -> Vec<PathBuf> {
        code.difference(&self.code).cloned().collect()
    }

    /// After a start, these are thousands, and that can take seconds. What went wrong comes back, for the log.
    pub fn know_code(&mut self, new: &[PathBuf], kernel: &mut dyn Kernel) -> Vec<String> {
        let mut problems = Problems::default();
        for folder in new {
            if problems.note(folder.display(), kernel.know_code(folder)) {
                self.code.insert(folder.clone());
            }
        }
        problems.0
    }

    /// The first launch can't wait for the next look at the folders. If a kernel can't check this safely, the usual protection stays.
    pub fn supervise(&mut self, who: Key, program: &Path, kernel: &mut dyn Kernel) {
        if self.cannot_supervise || self.supervisors.get(&who) == Some(&true) {
            return;
        }
        match kernel.supervise(who, program) {
            Ok(()) => {
                self.supervisors.insert(who, true);
            }
            Err(error) if error.kind() == io::ErrorKind::Unsupported => {
                self.cannot_supervise = true;
                tracing::warn!(
                    room = who.0,
                    "The kernel couldn't load the read-only rule for room launches. The guard still blocks inspection of protected processes"
                );
            }
            Err(error) => {
                if self.supervisors.insert(who, false).is_none() {
                    tracing::warn!(room = who.0, cause = ?error.kind(), errno = error.raw_os_error(), "The kernel couldn't register a room to check what its app starts");
                }
            }
        }
    }

    /// Tells the kernel what is new and takes back what is over. Who may open something comes first, and then what is protected. So nobody is
    /// refused for a moment who is allowed. What goes from one list to another belongs to the new one before the old one is forgotten, so it
    /// is never open in between. What went wrong comes back, for the log. It is tried again the next time.
    pub fn bring(&mut self, want: Want, kernel: &mut dyn Kernel) -> Vec<String> {
        let new = self.new_code(&want.code);
        let mut problems = Problems(self.know_code(&new, kernel));
        for program in want.guarded.difference(&self.guarded.clone()) {
            if problems.note(program.display(), kernel.guard(program)) {
                self.guarded.insert(program.clone());
            }
        }
        self.supervisors.retain(|who, active| {
            want.supervisors.contains_key(who)
                || (*active
                    && !problems.note(format!("room {}", who.0), kernel.stop_supervising(*who)))
        });
        for (who, program) in &want.supervisors {
            self.supervise(*who, program, kernel);
        }
        processes(
            kernel,
            EVERYTHING,
            &mut self.everything,
            &want.everything,
            &mut problems,
        );
        for (name, list) in &want.lists {
            self.list(name, list, kernel, &mut problems);
        }
        self.is_missing = false;
        let is_usual = |list: &str| {
            let list = want.lists.get(list);
            list.is_some_and(|list| list.above == Above::Root)
        };
        let (places, above) = claims(&want.lists);
        for (id, claim) in above {
            let Some(known) = self.lists.get(claim.list) else {
                continue;
            };
            let entry = (known.above, claim.by.0 == Above::Root);
            if self.above.get(&id) == Some(&entry) {
                continue;
            }
            let before = problems.0.len();
            let done = kernel.keep_name(claim.held.as_fd(), entry.0, entry.1);
            if problems.note(claim.about.path.display(), done) {
                self.above.insert(id, entry);
            }
            self.is_missing |= problems.0.len() > before && is_usual(claim.list);
        }
        for (id, claim) in places {
            let Some(known) = self.lists.get(claim.list) else {
                continue;
            };
            let entry = (known.number, claim.about.sockets);
            if self.places.get(&id) == Some(&entry) {
                continue;
            }
            let before = problems.0.len();
            let done = kernel.protect(claim.held.as_fd(), entry.0, entry.1);
            if problems.note(claim.about.path.display(), done) {
                self.places.insert(id, entry);
            }
            self.is_missing |= problems.0.len() > before && is_usual(claim.list);
        }
        for (name, list) in &want.lists {
            let Some(known) = self.lists.get_mut(name) else {
                continue;
            };
            known
                .places
                .extend(list.places.iter().filter(|p| p.is_shown).map(|p| p.id));
            known.programs.retain(|program, _| {
                list.programs.contains(program)
                    || !problems.note(program.display(), kernel.take_back(program, known.number))
            });
        }
        let is_over = |name: &&String| !want.lists.contains_key(*name);
        let over: Vec<String> = self.lists.keys().filter(is_over).cloned().collect();
        for name in over {
            if let Some(known) = self.lists.remove(&name) {
                self.forget(&name, &known, kernel, &mut problems);
            }
        }
        problems.0
    }

    /// The kernel can only forget all of a list.
    fn forget(
        &mut self,
        name: &str,
        known: &Known,
        kernel: &mut dyn Kernel,
        problems: &mut Problems,
    ) -> bool {
        let done = [known.number, known.above].map(|one| problems.note(name, kernel.forget(one)));
        let others = &self.others;
        let mut look_again = false;
        self.places.retain(|id, (number, _)| {
            look_again |= *number == known.number && others.contains(id);
            *number != known.number
        });
        self.look_again |= look_again;
        self.above.retain(|_, (number, _)| *number != known.above);
        done == [true; 2]
    }

    /// Who may open what is on a list. Its places come afterwards.
    fn list(&mut self, name: &str, want: &List, kernel: &mut dyn Kernel, problems: &mut Problems) {
        let mut known = self.lists.remove(name).unwrap_or_else(|| {
            self.last += 2;
            Known {
                number: self.last - 1,
                above: self.last,
                ..Known::default()
            }
        });
        known.thing.clone_from(&want.thing);
        let open: BTreeSet<String> = want.open.iter().cloned().collect();
        // What isn't open any more. The kernel hears the rest again after that.
        if !known.open.is_subset(&open) && self.forget(name, &known, kernel, problems) {
            known = Known {
                thing: known.thing,
                number: known.number,
                above: known.above,
                ..Known::default()
            };
        }
        let number = known.number;
        for pattern in open {
            if !known.open.contains(&pattern)
                && problems.note(
                    format!("{name}, {pattern}"),
                    kernel.leave_open(number, &pattern),
                )
            {
                known.open.insert(pattern);
            }
        }
        for program in &want.programs {
            if known.programs.get(program) != Some(&true)
                && problems.note(program.display(), kernel.allow(program, number))
            {
                known.programs.insert(program.clone(), true);
            }
        }
        processes(
            kernel,
            number,
            &mut known.processes,
            &want.processes,
            problems,
        );
        self.lists.insert(name.into(), known);
    }

    /// A file of this list has a second name somewhere else, where no folder around it is protected.
    pub fn other_name(
        &mut self,
        name: &str,
        file: BorrowedFd,
        sockets: bool,
        kernel: &mut dyn Kernel,
    ) -> io::Result<()> {
        let Some(number) = self.lists.get(name).map(|known| known.number) else {
            return Ok(());
        };
        if let Some(id) = FileId::of(file) {
            self.others.insert(id);
            // It was picked or is in the Trash, and that list has it now.
            if self.places.contains_key(&id) {
                return Ok(());
            }
        }
        kernel.protect(file, number, sockets)
    }

    /// A process that may open something from now on, before anything else is worked out anew.
    pub fn add(
        &mut self,
        name: Option<&str>,
        who: Key,
        how: (u8, Option<Duration>),
        kernel: &mut dyn Kernel,
    ) -> io::Result<()> {
        let (number, known) = match name {
            None => (EVERYTHING, &mut self.everything),
            Some(name) => match self.lists.get_mut(name) {
                Some(known) => (known.number, &mut known.processes),
                None => return Ok(()),
            },
        };
        kernel.allow_process(who, number, how.1, reach(how.0))?;
        known.insert(who, how);
        Ok(())
    }
}

fn processes(
    kernel: &mut dyn Kernel,
    number: Thing,
    known: &mut Processes,
    want: &Processes,
    problems: &mut Problems,
) {
    known.retain(|who, _| {
        want.contains_key(who)
            || !problems.note(
                format!("process {}", who.0),
                kernel.take_back_process(*who, number),
            )
    });
    for (who, how) in want {
        if known.get(who) != Some(how)
            && problems.note(
                format!("process {}", who.0),
                kernel.allow_process(*who, number, how.1, reach(how.0)),
            )
        {
            known.insert(*who, *how);
        }
    }
}
