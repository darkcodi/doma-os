//! **Always**: what one program may do with one key at one place, without a question and without an end. The file is beside the list of protected
//! files, so only root writes it, and it counts on this computer alone.
//!
//! Everybody can write such a permission for a name. So it is for a program that [`Prover::prove`] has recognized, and that happens **at each
//! use**, for the process that runs: its file is the one from nixpkgs, and nothing else runs in it.

use crate::files::keep;
use crate::files::nix;
use crate::files::store::Store;
use crate::guard::Changed;
use doma_guard::files::{InStore, Program};
use doma_guard::{By, Grant, Kind, Question};
use doma_who::{Chain, Code, Reader};
use jiff::Timestamp;
use memchr::memmem::Finder;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The numbers of what is allowed for a while begin at 1 with each start of the guard. These stay, so that a late click on **Take back** never
/// takes back something else.
const FIRST: u64 = 1 << 40;
/// More than anybody clicks.
const MOST: usize = 1000;

/// `always.json`
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Kept {
    last: u64,
    list: Vec<Given>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Given {
    id: u64,
    /// As in [`Question::item`]: the entry, the account and the key of the server.
    item: String,
    /// The package and the file in it, in every version.
    program: Program,
    /// `Claude Code`
    name: String,
    wants: String,
    at: String,
    since: Timestamp,
    private: bool,
}

impl Given {
    /// What no click could have made counts for nothing.
    fn is_possible(&self) -> bool {
        self.id > FIRST && !self.item.is_empty() && can_be_always(&self.program)
    }

    fn grant(&self) -> Grant {
        let package = match &self.program {
            Program::Package { package, .. } => package.as_str(),
            _ => "",
        };
        Grant {
            id: self.id,
            kind: Kind::Key,
            item: self.item.clone(),
            wants: self.wants.clone(),
            by: By {
                name: self.name.clone(),
                line: format!("{package} from nixpkgs, in every version"),
                ..By::default()
            },
            since: self.since,
            until: Timestamp::MAX,
            always: true,
            at: self.at.clone(),
            private: self.private,
            ..Grant::default()
        }
    }
}

/// Only a package, and nothing that does what others say. A `*` in it is for a version in a path, and never for a whole package.
fn can_be_always(program: &Program) -> bool {
    matches!(program, Program::Package { package, .. } if !package.contains('*'))
        && !program.does_what_others_say()
}

pub struct Always {
    file: PathBuf,
    kept: Mutex<Kept>,
    changed: Changed,
}

impl Always {
    /// A file that nobody can read is put aside, and then everything asks again.
    pub fn open(file: PathBuf, changed: Changed) -> Always {
        let mut kept: Kept = keep::load(&file).unwrap_or_default();
        kept.list.retain(Given::is_possible);
        let highest = kept.list.iter().map(|given| given.id).max();
        kept.last = kept.last.max(FIRST).max(highest.unwrap_or(0));
        Always {
            file,
            kept: Mutex::new(kept),
            changed,
        }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether any program has it, so that it is worth a closer look at the one that asks.
    pub fn has_some(&self, item: &str) -> bool {
        self.kept().list.iter().any(|given| given.item == item)
    }

    pub fn has(&self, item: &str, program: &Program) -> bool {
        let kept = self.kept();
        let mut list = kept.list.iter();
        list.any(|given| given.item == item && given.program == *program)
    }

    /// Only after a click in the window of the guard. It counts once it is on the disk.
    pub fn give(&self, program: Program, name: &str, question: &Question) -> io::Result<()> {
        if !can_be_always(&program) || question.item.is_empty() {
            return Err(io::Error::other("nobody can have this always"));
        }
        let mut kept = self.kept();
        let mut new = kept.clone();
        let is_it = |given: &Given| given.item == question.item && given.program == program;
        new.list.retain(|given| !is_it(given));
        if new.list.len() >= MOST {
            return Err(io::Error::other("the list is full"));
        }
        new.last += 1;
        new.list.push(Given {
            id: new.last,
            item: question.item.clone(),
            program,
            name: name.into(),
            wants: wants(question),
            at: doma_guard::clean(&question.at, 100),
            since: Timestamp::now(),
            private: question.private,
        });
        keep::save(&self.file, &new)?;
        *kept = new;
        drop(kept);
        self.changed.tell();
        Ok(())
    }

    /// At once, also if the disk is full: then the whole file goes, and everything asks again.
    pub fn take_back(&self, id: u64) -> io::Result<()> {
        let mut kept = self.kept();
        let before = kept.list.len();
        kept.list.retain(|given| given.id != id);
        if kept.list.len() == before {
            return Ok(());
        }
        let done = keep::save(&self.file, &*kept).or_else(|error| {
            tracing::error!("{} can't be written: {error}", self.file.display());
            fs::remove_file(&self.file)
        });
        drop(kept);
        self.changed.tell();
        done
    }

    pub fn list(&self) -> Vec<Grant> {
        self.kept().list.iter().map(Given::grant).collect()
    }
}

/// What the lists say: *Claude Code may* and this.
pub fn wants(question: &Question) -> String {
    let words = match question.may.is_empty() {
        true => &question.wants,
        false => &question.may,
    };
    doma_guard::clean(words, 200)
}

/// What the guard knows about a chain without asking anybody: whether its program could have something always. So nothing builds or installs
/// in it, above the program or below it, and everybody in it is known.
pub fn can_be_asked_about(chain: &Chain, reader: &Reader) -> bool {
    !chain.builds_somewhere() && !chain.has_lost_its_start(|pid| reader.unit(pid))
}

/// Variables with which whoever starts a program puts other code into it. What the kernel loads from a file is seen anyway, but not a script.
fn lets_in_code(name: &str) -> bool {
    const THESE: [&str; 13] = [
        "DENO_OPTIONS",
        "DOTNET_STARTUP_HOOKS",
        "ELECTRON_RUN_AS_NODE",
        "GCONV_PATH",
        "GUILE_LOAD_PATH",
        "JAVA_TOOL_OPTIONS",
        "JDK_JAVA_OPTIONS",
        "LUA_INIT",
        "OPENSSL_CONF",
        "RUBYLIB",
        "RUBYOPT",
        "TCLLIBPATH",
        "_JAVA_OPTIONS",
    ];
    // Claude Code is made with Bun, which would be Bun again with one of these.
    const ALL_OF: [&str; 5] = ["BUN_", "LD_", "NODE_", "PERL5", "PYTHON"];
    const HARMLESS: [&str; 4] = [
        // `Prover::folders` looks at this one.
        "LD_LIBRARY_PATH",
        "BUN_INSTALL",
        "NODE_ENV",
        "PYTHONUNBUFFERED",
    ];
    THESE.contains(&name)
        || ALL_OF.iter().any(|start| name.starts_with(start)) && !HARMLESS.contains(&name)
}

/// Says which program of nixpkgs a process is.
pub struct Prover {
    store: Arc<Store>,
    /// Where code stands in the file of a program that has written it out to load it. That takes a moment to find.
    own: Mutex<BTreeMap<PathBuf, Vec<u64>>>,
}

impl Prover {
    pub fn new(store: Arc<Store>) -> Prover {
        Prover {
            store,
            own: Mutex::default(),
        }
    }

    /// `None` for everything that isn't certain. Asks Nix about a program that is new here, which takes some seconds.
    ///
    /// For nixpkgs, the proof is that of protected files ([`Store::prove`]), and it also goes for all folders with code that runs in the
    /// process. Claude Code isn't free and so is built here: the system works out itself where it has to be.
    pub fn prove(&self, reader: &Reader, asker: &doma_who::Program) -> Option<Program> {
        let file = asker.file.as_deref()?;
        let program = InStore::of(&self.store.named(file))?.program();
        if !can_be_always(&program) {
            return None;
        }
        let inside = reader.inside(asker)?;
        let mut folders = BTreeSet::from([self.folder(file)?]);
        for line in &inside.environment {
            let (name, value) = line.split_once('=').unwrap_or((line, ""));
            if lets_in_code(name) {
                tracing::info!("{program} doesn't get anything always, because of {name}");
                return None;
            }
            if name == "LD_LIBRARY_PATH" {
                // The starter of Claude Code names a library of its own there.
                for place in value.split(':').filter(|place| !place.is_empty()) {
                    folders.insert(self.folder(&fs::canonicalize(place).ok()?)?);
                }
            }
        }
        for code in &inside.code {
            match self.folder(&code.file).filter(|_| !code.is_gone) {
                Some(folder) => _ = folders.insert(folder),
                None if self.has_written(reader, asker.pid, file, code) => {}
                None => {
                    let other = code.file.display();
                    tracing::info!("{program} doesn't get anything always, because of {other}");
                    return None;
                }
            }
        }
        let is_real = self.store.are_real(&folders);
        // Meanwhile, it could have turned into something else.
        (is_real && reader.inside(asker).is_some()).then_some(program)
    }

    /// The folder of the store that something is in.
    fn folder(&self, file: &Path) -> Option<String> {
        nix::name(&self.store.named(file))
    }

    /// Whether a program has this code out of its own file. Bun writes libraries that are packed into a program to `/tmp`, loads them from there
    /// and deletes them. So what is in the memory counts, and it has to stand in the file letter by letter.
    fn has_written(&self, reader: &Reader, pid: i32, file: &Path, code: &Code) -> bool {
        const LARGEST: u64 = 64 << 20;
        /// A few letters stand in every file somewhere.
        const LEAST: usize = 4096;
        if code.at.end.saturating_sub(code.at.start) > LARGEST {
            return false;
        }
        let Some(mut code) = reader.memory(pid, &code.at) else {
            return false;
        };
        // The kernel fills the last page with zeros.
        let long = code
            .iter()
            .rposition(|byte| *byte != 0)
            .map_or(0, |at| at + 1);
        code.truncate(long);
        if code.len() < LEAST {
            return false;
        }
        let Ok(program) = fs::File::open(file) else {
            return false;
        };
        let stands_at = |at: u64| {
            let mut there = vec![0; code.len()];
            program.read_exact_at(&mut there, at).is_ok() && there == code
        };
        let mut own = self.own.lock().unwrap_or_else(PoisonError::into_inner);
        let known = own.entry(file.into()).or_default();
        if known.iter().any(|at| stands_at(*at)) {
            return true;
        }
        let found = find(&program, &code[..LEAST], stands_at);
        known.extend(found);
        found.is_some()
    }
}

/// Where the file has `start`, if `is_it` agrees.
fn find(file: &fs::File, start: &[u8], is_it: impl Fn(u64) -> bool) -> Option<u64> {
    const PIECE: usize = 4 << 20;
    let finder = Finder::new(start);
    let mut piece = vec![0; PIECE + start.len()];
    let mut at = 0;
    loop {
        let mut long = 0;
        while long < piece.len() {
            match file.read_at(&mut piece[long..], at + long as u64) {
                Ok(0) => break,
                Ok(read) => long += read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
        let mut here = finder
            .find_iter(&piece[..long])
            .map(|found| at + found as u64);
        if let Some(found) = here.find(|found| is_it(*found)) {
            return Some(found);
        }
        if long < piece.len() {
            return None;
        }
        at += PIECE as u64;
    }
}

#[cfg(test)]
#[path = "always_tests.rs"]
mod tests;
