//! What is protected, for all that copies files of the owner into the repository and back (docs/PROTECTED_FILES.md, "In your repository").
//!
//! The kernel lets this service open everything. But it copies what the profile says, and **every program of the owner can write there**. The key
//! of this computer lies open beside it, so an encrypted copy keeps nobody out who really wants to know. That leaves two rules:
//!
//! - **Out:** a protected file is copied only if the owner has included it with a click in a window of Doma, and then only encrypted.
//! - **In:** nothing is written into a protected place but a file that the owner has agreed to, by the hash that it has in the repository. What
//!   the repository had when it came to this computer counts as well, or nobody would get their files back.
//!
//! The guard remembers both, as root. If it can't be asked, the usual things and the list in the profile are protected, and nothing goes in.

use crate::answers::{place_of, text};
use crate::places::Places;
use crate::service::{Loaded, Now, Service, Writer};
use doma_guard::files::{
    Closed, Elsewhere, Files, Include, Included, Place, Rules, State, Step, is_folder,
};
use doma_history::{FileChange, PROTECTED, read_protected};
use doma_profile::{Change, FolderState, Setup, check_folder, file_rule, folder_state};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// What this service knows by itself. It holds while the guard doesn't answer.
#[derive(Default)]
pub struct Known {
    /// What was protected the last time that somebody said it.
    last: Mutex<Option<State>>,
    said: Mutex<Said>,
    /// Files that **Get changes** has shown the owner in a window, each with [its content](FileChange::content). The click is about these.
    named: Mutex<BTreeSet<(String, String)>>,
    /// This is the owner's service, and not the command `doma` or a test that works on folders.
    serves: AtomicBool,
}

/// What the owner has said.
#[derive(Debug, Default)]
struct Said {
    included: Included,
    /// The guard has told what it remembers. Until then, nobody knows whether this computer had a look at its repository before.
    is_told: bool,
    /// What the guard doesn't know yet.
    waits: Vec<Include>,
}

/// All of it at this moment. Get it anew for each look at the files, with the writer in hand.
#[derive(Debug, Default)]
pub struct Held {
    pub closed: Closed,
    included: Included,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How the guard names a file in the repository. A link and a file with the same words in it aren't the same.
pub fn hash(is_link: bool, content: &[u8]) -> String {
    let kind: &[u8] = if is_link { b"link\0" } else { b"file\0" };
    hex::encode(
        Sha256::new()
            .chain_update(kind)
            .chain_update(content)
            .finalize(),
    )
}

/// Asks the guard, from a thread that may wait. `None` if nobody answers. The command `doma` doesn't ask: the kernel stops it like every other
/// program.
fn ask<T>(
    service: &Service,
    what: impl AsyncFnOnce(Files) -> Result<T, doma_bus::Error>,
) -> Option<T> {
    if !service.held.serves.load(Ordering::Relaxed) {
        return None;
    }
    let runtime = tokio::runtime::Handle::try_current().ok()?;
    let answer = runtime.block_on(async {
        let bus = service.system_bus().await?;
        Some(match Files::on(bus).await {
            Ok(files) => what(files).await,
            Err(error) => Err(error),
        })
    })?;
    answer
        .map_err(|error| tracing::warn!("The guard doesn't say what is protected: {error}"))
        .ok()
}

impl Held {
    pub fn now(service: &Service) -> Held {
        // Every program can have systemd start this one with another home folder, in which nothing would be protected.
        let of_the_account = std::env::var_os("DOMA_SCREEN")
            .is_none()
            .then(|| doma_who::Reader::default().home_of(rustix::process::getuid().as_raw()));
        let homes: Vec<PathBuf> = [Some(service.places.home.clone()), of_the_account.flatten()]
            .into_iter()
            .flatten()
            .collect();
        let state = ask(service, async |files| files.state().await);
        let mut last = locked(&service.held.last);
        if state.is_some() {
            *last = state.clone();
        }
        let closed = match &state {
            Some(state) => closed_in(&state.rules, &state.elsewhere, &homes),
            None => {
                let elsewhere = last.as_ref().map(|state| state.elsewhere.clone());
                let known = last.as_ref().map(|state| state.rules.clone());
                let rules = as_far_as_known(known, in_profile(service));
                closed_in(&rules, &elsewhere.unwrap_or_default(), &homes)
            }
        };
        drop(last);
        let included = service.held.tell(service, Vec::new());
        Held { closed, included }
    }

    /// The protected place that this file belongs to: `~/.ssh/id`.
    pub fn at(&self, places: &Places, path: &str) -> Option<&Place> {
        self.closed.at(&places.at_home(path))
    }

    /// Whether the owner has included this protected file, encrypted: by itself, or with a protected folder that it is in. A click on a folder
    /// around that says nothing about it.
    pub fn is_included(&self, places: &Places, path: &str) -> bool {
        let mut clicks = self.included.around(path);
        clicks.any(|clicked| self.at(places, clicked).is_some())
    }

    /// Whether the owner has agreed to this file from the repository. See [`hash`].
    pub fn expects(&self, path: &str, hash: &str) -> bool {
        self.included.expects(path, hash)
    }

    /// The owner sees these files in the window of **Get changes** right now.
    pub fn were_named(&self, service: &Service, files: &[FileChange]) {
        let named = files.iter().map(|file| (&file.path, &file.content));
        *locked(&service.held.named) = named.map(|(a, b)| (a.clone(), b.clone())).collect();
    }

    /// Whether that was this very content. A program can have another one brought here at any moment.
    pub fn was_named(&self, service: &Service, file: &FileChange) -> bool {
        locked(&service.held.named).contains(&(file.path.clone(), file.content.clone()))
    }

    /// Tells the guard, and goes by it from now on.
    pub fn say(&mut self, service: &Service, what: Vec<Include>) {
        if !what.is_empty() {
            self.included = service.held.tell(service, what);
        }
    }

    /// Takes what the repository has for protected places, once on each computer: right after the installation, or after the update that brought
    /// this. Until then, every program could write there itself. **Only the guard knows whether that is over,** and without its word it is.
    pub fn begin(&mut self, writer: &Writer, loaded: &Loaded) {
        if !self.included.has_begun {
            let expected = self.in_the_repository(writer, loaded);
            self.say(writer.service, vec![Include::Begin { expected }]);
        }
    }

    /// The same for a repository that the owner has just brought here, whenever that is.
    pub fn take_all(&mut self, writer: &Writer, loaded: &Loaded) {
        let expected = self.in_the_repository(writer, loaded).into_iter();
        let mut said = vec![Include::Begin {
            expected: BTreeMap::new(),
        }];
        said.extend(expected.map(|(path, hash)| Include::Expect { path, hash }));
        self.say(writer.service, said);
    }

    fn in_the_repository(&self, writer: &Writer, loaded: &Loaded) -> BTreeMap<String, String> {
        let places = &writer.service.places;
        let kept = loaded.setup.keep.all();
        // What is here already needs nothing, unless the next start of the computer clears it away.
        let is_wanted = |path: &str| {
            self.at(places, path).is_some()
                && (folder_state(&kept, path) == FolderState::Temporary
                    || places.at_home(path).symlink_metadata().is_err())
        };
        let found = crate::included::hashes(places, loaded, &self.closed, &is_wanted);
        found.unwrap_or_else(|failure| {
            tracing::warn!("Protected files from the repository stay there: {failure}");
            BTreeMap::new()
        })
    }
}

impl Known {
    /// From now on, the guard is asked. **Say this before anybody can ask this service for something:** whoever comes earlier would find a service
    /// that knows nothing of the guard, and that takes its look at the repository for the first one.
    pub fn serves(&self) {
        self.serves.store(true, Ordering::Relaxed);
    }

    /// Tells the guard what is new, and returns all that it remembers. What it doesn't take counts here for as long as this service runs.
    fn tell(&self, service: &Service, what: Vec<Include>) -> Included {
        let mut said = locked(&self.said);
        for one in &what {
            said.included.apply(one);
        }
        said.waits.extend(what);
        if said.is_told && said.waits.is_empty() {
            return said.included.clone();
        }
        let waits = said.waits.clone();
        match ask(service, async |files| files.include(&waits).await) {
            Some(included) => {
                *said = Said {
                    included,
                    is_told: true,
                    waits: Vec::new(),
                };
            }
            // Nobody knows whether this has begun, so nothing goes in. Without a guard on this computer, as in a build of Doma, only a repository
            // that the owner brings here has something.
            None => said.included.has_begun |= self.serves.load(Ordering::Relaxed),
        }
        said.included.clone()
    }
}

/// So long an answer about one file counts for the next one, when a whole folder is copied.
const AT_ONCE: Duration = Duration::from_secs(1);

/// Has everything that freezes a folder leave out what is protected: the source of a Doma build, and what the profile names. A snapshot lies open
/// to every program, and any of them can name a folder.
pub fn guards_snapshots(service: &Arc<Service>) {
    let service = Arc::clone(service);
    let known: Mutex<Option<(Instant, Closed)>> = Mutex::new(None);
    doma_snapshot::never_copy(move |file| {
        let mut known = locked(&known);
        if known
            .as_ref()
            .is_none_or(|(since, _)| since.elapsed() > AT_ONCE)
        {
            *known = Some((Instant::now(), Held::now(&service).closed));
        }
        // What can't be found out isn't copied either.
        let closed = known.as_ref().map(|(_, closed)| closed.opened(file));
        !matches!(closed, Some(Ok(None)))
    });
}

/// What is protected in each of these home folders.
fn closed_in(rules: &Rules, elsewhere: &[Elsewhere], homes: &[PathBuf]) -> Closed {
    let all = homes.iter().map(|home| Closed::new(rules, elsewhere, home));
    all.fold(Closed::default(), Closed::and)
}

/// The usual things, and what anybody has said to be protected. That something is open says nothing here: every program can write that.
fn as_far_as_known(last: Option<Rules>, in_profile: Option<Rules>) -> Rules {
    let mut rules = Rules::default();
    let said: BTreeSet<String> = last
        .into_iter()
        .chain(in_profile)
        .flat_map(|rules| rules.things.into_keys())
        .filter(|thing| is_folder(thing))
        .collect();
    for folder in said {
        rules.apply(&Step::Add {
            folder,
            programs: BTreeSet::new(),
        });
    }
    rules
}

fn in_profile(service: &Service) -> Option<Rules> {
    let loaded = match service.now() {
        Now::Good(loaded) => loaded,
        Now::Broken { last, .. } => last?,
        Now::Nothing => return None,
    };
    let path = place_of(service, &loaded, PROTECTED)?;
    read_protected(&text(&path).ok()??)
}

/// What clicks in a window of Doma say: that files are included and encrypted, or that they aren't any more. Also about files that nobody has
/// protected, because the owner can still do that.
pub fn clicks(held: &Held, changes: &[Change], after: &Setup) -> Vec<Include> {
    let is_sealed = |path: &str| {
        let rule = file_rule(&after.files, path).map(|(_, rule)| rule);
        rule.is_some_and(|rule| rule.include && rule.encrypted)
    };
    let mut said = Vec::new();
    for change in changes {
        match change {
            Change::SetFile { path, .. } => {
                let Ok(path) = check_folder(path) else {
                    continue;
                };
                let over = held.included.inside(&path).filter(|path| !is_sealed(path));
                said.extend(over.map(|path| Include::TakeBack { path: path.into() }));
                if is_sealed(&path) {
                    said.push(Include::Click { path });
                }
            }
            Change::Moved { from, to } => {
                if let (Ok(from), Ok(to)) = (check_folder(from), check_folder(to)) {
                    said.push(Include::Moved { from, to });
                }
            }
            _ => {}
        }
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_says_that_something_is_open_isnt_believed() {
        let rules = |text: &str| read_protected(text);
        let known = as_far_as_known(
            rules("on = false\n[\"~/Papers\"]\n"),
            rules("on = false\n[ssh-keys]\nopen = true\n[\"~/Taxes\"]\n[\"~/.config\"]\n"),
        );
        assert!(known.on);
        for thing in ["ssh-keys", "telegram", "~/Papers", "~/Taxes"] {
            assert!(known.protects(thing), "{thing}");
        }
        assert!(!known.protects("~/.config"));
        assert_eq!(as_far_as_known(None, None), Rules::default());
    }

    #[test]
    fn a_click_on_a_folder_around_it_says_nothing_about_a_protected_one() {
        let folder = tempfile::tempdir().unwrap();
        let places = Places {
            home: folder.path().to_owned(),
            ..Places::here().unwrap()
        };
        let mut after: Setup =
            serde_json::from_value(serde_json::json!({"schema": 1, "name": "", "build": ""}))
                .unwrap();
        let mut held = Held {
            closed: Closed::new(&Rules::default(), &[], folder.path()),
            included: Included::default(),
        };
        let mut set = |held: &mut Held, path: &str, include: bool, encrypted: bool| {
            let rule = doma_profile::FileRule { include, encrypted };
            after.files.insert(path.into(), rule);
            let change = Change::SetFile {
                path: path.into(),
                include: Some(include),
                encrypted: Some(encrypted),
                computers: doma_profile::Computers::All,
            };
            for one in clicks(held, &[change], &after) {
                held.included.apply(&one);
            }
        };
        let token = "~/.config/gh/hosts.yml";
        set(&mut held, "~/.config", true, true);
        assert!(!held.is_included(&places, token));
        set(&mut held, "~/.config/gh", true, true);
        assert!(held.is_included(&places, token));
        // The folder around it is opened up, and this one keeps its own entry.
        set(&mut held, "~/.config", true, false);
        assert!(held.is_included(&places, token));
        set(&mut held, "~/.config/gh", true, false);
        assert!(!held.is_included(&places, token) && held.included.clicked.is_empty());
    }

    #[test]
    fn another_home_folder_hides_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let (home, other) = (folder.path().join("sam"), folder.path().join("sam/other"));
        std::fs::create_dir_all(home.join(".ssh")).unwrap();
        std::fs::create_dir_all(other.join(".ssh")).unwrap();
        std::fs::write(home.join(".ssh/id"), "the key").unwrap();
        std::os::unix::fs::symlink("../.ssh", other.join("keys")).unwrap();
        let closed = |homes: &[PathBuf]| closed_in(&Rules::default(), &[], homes);
        let both = closed(&[other.clone(), home.clone()]);
        for path in ["keys/id", ".ssh/id"] {
            assert!(both.at(&other.join(path)).is_some(), "{path}");
        }
        assert!(both.at(&other.join("note.txt")).is_none());
        // That is why the one of the account counts as well.
        let alone = closed(std::slice::from_ref(&other));
        assert!(alone.at(&other.join("keys/id")).is_none());
    }

    /// Somebody asks the service in the moment when it starts, and the guard hasn't answered yet.
    #[test]
    fn a_service_that_hasnt_heard_the_guard_takes_no_look_for_the_first_one() {
        for serves in [true, false] {
            let folder = tempfile::tempdir().unwrap();
            let home = folder.path().join("home");
            let places = Places {
                profile: home.join(".config/doma"),
                state: home.join(".local/state/doma"),
                system: folder.path().join("system"),
                home: home.clone(),
                ..Places::here().unwrap()
            };
            let copy = places.profile.join("home/.ssh/made-up");
            std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
            std::fs::write(copy, "made up").unwrap();
            let text = "schema = 1\nname = \"A\"\nbuild = \"1.0\"\n[files]\n\"~/.ssh\" = { include = true }\n";
            std::fs::write(places.profile.join("doma.toml"), text).unwrap();
            let (service, _news) = Service::new(places);
            if serves {
                service.held.serves();
            }
            service.reload().unwrap();
            crate::included::settle(&service).unwrap();
            // Without a guard at all, as with the command `doma`, the kernel is what stops it.
            assert_eq!(home.join(".ssh/made-up").exists(), !serves);
            let said = locked(&service.held.said);
            assert!(said.included.has_begun);
            assert_eq!(
                said.waits.is_empty(),
                serves,
                "nothing is said to the guard later"
            );
        }
    }

    #[test]
    fn a_link_isnt_a_file_with_the_same_words() {
        assert_ne!(hash(true, b"x"), hash(false, b"x"));
        assert_eq!(hash(false, b"").len(), 64);
    }
}
