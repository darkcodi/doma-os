//! What the kernel should know, what it knows already, and the way from one to the other.
//!
//! Everything that changes makes a new [`Want`], and [`Told::bring`] tells only the difference. So there is one place that decides, and a
//! mistake somewhere else can't leave something behind.

use super::kernel::{Kernel, Key};
use super::places::{FileId, Place};
use doma_protected::{Changed, EVERYTHING, Reach, Thing};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::time::Duration;

/// Which process may open something, how far that goes, and until when.
pub type Processes = BTreeMap<Key, (u8, Option<Duration>)>;

/// A list of its own for the kernel: a protected thing, files that were picked, or something in the Trash.
#[derive(Debug, Default)]
pub struct List {
    pub places: Vec<Place>,
    /// Names right in its folders that stay open.
    pub open: Vec<String>,
    /// Whether nobody but root may rename the folders above.
    pub only_root: bool,
    pub programs: BTreeSet<PathBuf>,
    pub processes: Processes,
}

#[derive(Debug, Default)]
pub struct Want {
    /// By a name of their own, such as `ssh-keys` or `picked 7`.
    pub lists: BTreeMap<String, List>,
    /// These may open everything.
    pub everything: Processes,
    /// Programs of Doma that nobody may look into, although their files alone are allowed nothing.
    pub guarded: BTreeSet<PathBuf>,
    /// Folders with code that all of these programs may load.
    pub code: BTreeSet<PathBuf>,
}

#[derive(Debug, Default)]
struct Known {
    number: Thing,
    places: BTreeSet<(FileId, bool)>,
    above: BTreeSet<FileId>,
    open: BTreeSet<String>,
    programs: BTreeSet<PathBuf>,
    /// Some of these can be gone.
    again: bool,
    processes: Processes,
}

/// What this kernel was told.
#[derive(Debug, Default)]
pub struct Told {
    last: Thing,
    lists: BTreeMap<String, Known>,
    everything: Processes,
    guarded: BTreeSet<PathBuf>,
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

impl Told {
    /// The name of the list with this number.
    pub fn name_of(&self, number: Thing) -> Option<&str> {
        let mut lists = self.lists.iter();
        let (name, _) = lists.find(|(_, known)| known.number == number)?;
        Some(name)
    }

    pub fn number_of(&self, name: &str) -> Option<Thing> {
        self.lists.get(name).map(|known| known.number)
    }

    pub fn has_place(&self, name: &str, id: FileId) -> bool {
        let known = self.lists.get(name);
        known.is_some_and(|known| known.places.iter().any(|(one, _)| *one == id))
    }

    /// Something that the kernel knew is gone. If it comes back under the same name, it is another file for the kernel, so everything is told
    /// once more the next time. That changes nothing for what is still there.
    pub fn say_again(&mut self, changed: Changed) {
        self.guarded.clear();
        self.code.clear();
        for known in self.lists.values_mut() {
            known.again |= !known.programs.is_empty();
            if changed.drive {
                known.places.clear();
                known.above.clear();
            }
        }
    }

    /// Tells the kernel what is new and takes back what is over. Who may open something comes first, and then what is protected. So nobody is
    /// refused for a moment who is allowed. What went wrong comes back, for the log. It is tried again the next time.
    pub fn bring(&mut self, want: Want, kernel: &mut dyn Kernel) -> Vec<String> {
        let mut problems = Problems::default();
        for folder in want.code.difference(&self.code.clone()) {
            if problems.note(folder.display(), kernel.know_code(folder)) {
                self.code.insert(folder.clone());
            }
        }
        for program in want.guarded.difference(&self.guarded.clone()) {
            if problems.note(program.display(), kernel.guard(program)) {
                self.guarded.insert(program.clone());
            }
        }
        processes(
            kernel,
            EVERYTHING,
            &mut self.everything,
            want.everything,
            &mut problems,
        );
        let over: Vec<String> = self
            .lists
            .keys()
            .filter(|name| !want.lists.contains_key(*name))
            .cloned()
            .collect();
        for name in over {
            if let Some(known) = self.lists.remove(&name) {
                problems.note(&name, kernel.forget(known.number));
            }
        }
        for (name, list) in want.lists {
            self.list(name, list, kernel, &mut problems);
        }
        problems.0
    }

    fn list(&mut self, name: String, want: List, kernel: &mut dyn Kernel, problems: &mut Problems) {
        let last = &mut self.last;
        let known = self.lists.entry(name.clone()).or_insert_with(|| {
            *last += 1;
            Known {
                number: *last,
                ..Known::default()
            }
        });
        let number = known.number;
        // What isn't open any more. The kernel can only forget all of it, and then hears the rest again.
        let open: BTreeSet<String> = want.open.into_iter().collect();
        if !known.open.is_subset(&open) && problems.note(&name, kernel.forget(number)) {
            *known = Known {
                number,
                ..Known::default()
            };
        }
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
            if (known.again || !known.programs.contains(program))
                && problems.note(program.display(), kernel.allow(program, number))
            {
                known.programs.insert(program.clone());
            }
        }
        known.again = false;
        processes(
            kernel,
            number,
            &mut known.processes,
            want.processes,
            problems,
        );
        for place in &want.places {
            for (folder, id) in &place.above {
                if !known.above.contains(id)
                    && problems.note(
                        &name,
                        kernel.keep_name(folder.as_fd(), number, want.only_root),
                    )
                {
                    known.above.insert(*id);
                }
            }
            let key = (place.id, place.sockets);
            if !known.places.contains(&key)
                && problems.note(
                    place.path.display(),
                    kernel.protect(place.held.as_fd(), number, place.sockets),
                )
            {
                known.places.insert(key);
            }
        }
        for program in known.programs.clone().difference(&want.programs) {
            if problems.note(program.display(), kernel.take_back(program, number)) {
                known.programs.remove(program);
            }
        }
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
    want: Processes,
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
        if known.get(&who) != Some(&how)
            && problems.note(
                format!("process {}", who.0),
                kernel.allow_process(who, number, how.1, reach(how.0)),
            )
        {
            known.insert(who, how);
        }
    }
}
