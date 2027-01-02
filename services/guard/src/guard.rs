//! Is it allowed, or does somebody have to be asked?

use crate::always::{Always, Prover, can_be_asked_about};
use crate::files::store::Store;
use crate::grants::{Grants, ended};
use crate::log::Log;
use crate::proof::Proofs;
use crate::window::Window;
use doma_guard::files::Program as InPackage;
use doma_guard::{Answer, By, Entry, Kind, Launch, Question, Said, Shown, Verdict, Who, clean};
use doma_permissions::Patience;
use doma_starts::shells::{Change, Shells, can_be_theirs, sentence};
use doma_who::{Chain, Program, Reader};
use jiff::Timestamp;
use std::ffi::OsStr;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex as Turn, watch};

/// How long a question is open. An agent goes on without it, and nobody remembers a longer one.
pub const PATIENCE: Duration = Duration::from_secs(5 * 60);

/// So long a question waits for the proof which program it is. Nix answers later all the same, and then the next question has it.
const PROOF: Duration = Duration::from_secs(10);

/// So many questions wait at most. A program that asks in a loop is turned away.
const MOST: usize = 16;

/// Rings when the log or the list of permissions has something new.
#[derive(Clone, Default)]
pub struct Changed(Arc<watch::Sender<()>>);

impl Changed {
    pub fn tell(&self) {
        self.0.send_replace(());
    }

    /// Hears of everything from now on.
    pub fn listen(&self) -> watch::Receiver<()> {
        self.0.subscribe()
    }
}

/// How it was set up.
pub struct Setup {
    pub reader: Reader,
    /// Where the log is.
    pub folder: PathBuf,
    /// The owner's home, which paths show as `~`.
    pub home: PathBuf,
    pub window: Window,
    pub patience: Duration,
    /// Looks after what shells read. Without it, the chain alone says what is typed.
    pub shells: Option<Arc<Shells>>,
}

pub struct Guard {
    pub reader: Reader,
    pub log: Log,
    pub grants: Grants,
    /// What has no end.
    pub always: Arc<Always>,
    /// As soon as the store of Nix is known. Without it, nobody gets anything always.
    prover: OnceLock<Arc<Prover>>,
    pub changed: Changed,
    pub proofs: Proofs,
    pub(crate) shells: Option<Arc<Shells>>,
    /// The bus, as soon as it is there.
    pub bus: OnceLock<zbus::Connection>,
    home: PathBuf,
    window: Window,
    /// How long a question is open.
    open: Duration,
    /// Who has heard no three times in a row waits before they may ask again.
    patience: Mutex<Patience>,
    /// One window after the other.
    turn: Turn<()>,
    waiting: AtomicUsize,
}

/// Counts a question for as long as somebody waits for its answer.
struct Waiting<'a>(&'a AtomicUsize);

/// The guard can see the owner's processes. Doma Keys cannot.
pub(crate) fn launch(process: BorrowedFd<'_>, chain: &Chain) -> Option<Launch> {
    Some(match doma_launch_proof::registered(process).ok()? {
        None => Launch::Outside,
        Some(identity) => Launch::Managed {
            user: chain.first().user,
            app: identity.app,
            group: identity.group,
        },
    })
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Guard {
    pub fn new(setup: Setup) -> Guard {
        let changed = Changed::default();
        let always = Always::open(setup.folder.join("always.json"), changed.clone());
        let log = Log::new(setup.folder);
        log.tidy_up();
        Guard {
            reader: setup.reader,
            log,
            grants: Grants::new(changed.clone()),
            always: Arc::new(always),
            prover: OnceLock::new(),
            changed,
            proofs: Proofs::default(),
            shells: setup.shells,
            bus: OnceLock::new(),
            home: setup.home,
            window: setup.window,
            open: setup.patience,
            patience: Mutex::default(),
            turn: Turn::new(()),
            waiting: AtomicUsize::new(0),
        }
    }

    /// From now on, programs can be recognized.
    pub fn can_prove(&self, store: Arc<Store>) {
        let _ = self.prover.set(Arc::new(Prover::new(store)));
    }

    /// Which program of nixpkgs wants this, if that is certain.
    async fn proven(&self, chain: &Chain) -> Option<InPackage> {
        let prover = self.prover.get()?.clone();
        if !can_be_asked_about(chain, &self.reader) {
            return None;
        }
        let (reader, asker) = (self.reader.clone(), chain.asker().clone());
        let proof = tokio::task::spawn_blocking(move || prover.prove(&reader, &asker));
        tokio::time::timeout(PROOF, proof).await.ok()?.ok()?
    }

    /// Adds a line to the log, with the time if it has none.
    pub fn write(&self, mut entry: Entry) {
        if entry.at == Timestamp::default() {
            entry.at = Timestamp::now();
        }
        self.log.write(entry);
        self.changed.tell();
    }

    /// `~/Projects/shop`
    pub fn short(&self, folder: &Path) -> String {
        match folder.strip_prefix(&self.home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => folder.display().to_string(),
        }
    }

    /// For the bus: finds out who that process is, and asks for it.
    pub async fn ask_for(&self, question: &Question, who: OwnedFd) -> Verdict {
        // Nobody has asked if it is gone.
        let Some(chain) = self.reader.of_pidfd(who.as_fd()) else {
            return Verdict::default();
        };
        if question.kind == Kind::Key || question.launch.is_some() {
            match launch(who.as_fd(), &chain) {
                Some(Launch::Outside) if question.launch.is_none() => {}
                Some(found @ Launch::Managed { .. })
                    if question.kind == Kind::Key && question.launch.as_ref() == Some(&found) =>
                {
                    // A grant for a parent or an installed tool doesn't belong
                    // to this launch. Offer Once, even below a typed shell.
                    let once = Question {
                        minutes: 0,
                        always: false,
                        ..question.clone()
                    };
                    let Ok(held) = who.try_clone() else {
                        return Verdict::default();
                    };
                    let verdict = self.ask_about(&once, &chain, who, Vec::new()).await;
                    if launch(held.as_fd(), &chain) == Some(found) {
                        return verdict;
                    }
                    return Verdict::default();
                }
                _ => return Verdict::default(),
            }
        }
        self.ask(question, &chain, who).await
    }

    /// Asks the owner, if nothing allows it yet, and writes the answer into the log. `who` is the first process of the chain. The window
    /// closes when that one ends, or the one that has started it.
    pub async fn ask(&self, question: &Question, chain: &Chain, who: OwnedFd) -> Verdict {
        // Below a typed `claude`, it doesn't matter. Below a typed `git` it does, and whoever asks for that says so.
        let looks_typed = chain.typed() || !question.changed.is_empty();
        let changes = match looks_typed {
            true => self.changes(chain).await,
            false => Vec::new(),
        };
        self.ask_about(question, chain, who, changes).await
    }

    /// The same if this would have been typed, if it weren't for these changes.
    pub(crate) async fn ask_about(
        &self,
        question: &Question,
        chain: &Chain,
        who: OwnedFd,
        changes: Vec<Change>,
    ) -> Verdict {
        let question = &Question {
            changed: sentence(&changes),
            can_be_theirs: !changes.is_empty() && can_be_theirs(&changes),
            // The choice is another one then: not how long, but whose change it was.
            minutes: if changes.is_empty() {
                question.minutes
            } else {
                0
            },
            ..question.clone()
        };
        if question.again
            && let Some(verdict) = self.allowed(question, chain).await
        {
            return verdict;
        }
        let verdict = self.decide(question, chain, who, &changes).await;
        let folder = chain.first().folder.as_deref();
        self.write(Entry {
            kind: question.kind,
            program: question.program.clone(),
            what: question.what.clone(),
            folder: folder.map(|folder| self.short(folder)).unwrap_or_default(),
            by: self.by_for(question, chain),
            answer: verdict.answer,
            until: verdict.until,
            item: question.item.clone(),
            used: question.used.clone(),
            // Whoever hears a no gets nothing.
            seen: question.seen && verdict.answer.is_yes(),
            private: question.private,
            ..Entry::default()
        });
        verdict
    }

    /// What a program is called: `systemctl`, or its whole path if it isn't one of the system. So `~/bin/ls` can't pass for `ls`.
    pub fn name(&self, program: &Program) -> String {
        let Some(file) = &program.file else {
            return program.name.clone();
        };
        if !is_of_the_system(program) {
            return self.short(file);
        }
        // One file can have several names, and does something else under each: `run0` is `systemd-run`.
        let called = program
            .words
            .first()
            .map(Path::new)
            .and_then(Path::file_name);
        let called = called.filter(|name| is_the_system_file(program, name));
        called.map_or_else(
            || program.name.clone(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    /// Who it was, for the log and for the window.
    pub fn by(&self, chain: &Chain) -> By {
        let by = By::of(chain);
        // `sudo` that Task Manager has started, and Task Manager itself.
        let part = chain.part_of_doma_at(1).or_else(|| chain.part_of_doma());
        if let Some(part) = part {
            return By {
                name: doma_who::name_of_part(part).into(),
                place: String::new(),
                ..by
            };
        }
        let asker = chain.asker();
        if is_only_called_that(chain) {
            // Any program can have this name.
            let folder = asker.file.as_deref().and_then(Path::parent);
            let folder = folder.map(|folder| self.short(folder)).unwrap_or_default();
            return By {
                name: clean(&format!("A program named {}", asker.name), 60),
                place: clean(&folder, 60),
                ..by
            };
        }
        By {
            // Not the name of the owner.
            place: if asker.folder.as_deref() == Some(&self.home) {
                String::new()
            } else {
                by.place
            },
            ..by
        }
    }

    /// Who it was, once the program is known for sure: also in another version than the one that is installed now.
    fn by_proven(&self, chain: &Chain) -> By {
        let by = By::of(chain);
        let is_at_home = chain.asker().folder.as_deref() == Some(&self.home);
        By {
            place: if is_at_home { String::new() } else { by.place },
            ..by
        }
    }

    /// `sudo` whose starter has ended says nothing about who wanted it.
    fn by_for(&self, question: &Question, chain: &Chain) -> By {
        if let Some(by) = question.launch.as_ref().and_then(Launch::by) {
            return by;
        }
        let by = self.by(chain);
        if !question.changed.is_empty() {
            let is_shell = matches!(chain.asker().kind, doma_who::Kind::Shell { .. });
            return By {
                name: if is_shell {
                    "Your shell".into()
                } else {
                    by.name
                },
                place: String::new(),
                is_owner: false,
                ..by
            };
        }
        if question.kind == Kind::Root && chain.asker().key() == chain.first().key() {
            return By {
                name: "A program".into(),
                place: String::new(),
                ..by
            };
        }
        by
    }

    fn patience(&self) -> MutexGuard<'_, Patience> {
        self.patience.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// By what somebody has allowed before. What always asks isn't covered by that.
    async fn allowed(&self, question: &Question, chain: &Chain) -> Option<Verdict> {
        if question.minutes == 0 {
            return None;
        }
        if let Some(until) = self.grants.covers(question.kind, &question.item, chain) {
            return Some(Verdict {
                answer: Answer::Until,
                until: Some(until),
            });
        }
        if !can_be_always(question) || !self.always.has_some(&question.item) {
            return None;
        }
        let program = self.proven(chain).await?;
        // Nix can take a while, and somebody can have taken it back meanwhile.
        let is_it = self.always.has(&question.item, &program);
        is_it.then_some(Verdict {
            answer: Answer::Always,
            until: None,
        })
    }

    /// Asks about protected files, which has no **Once**: what was refused is over, and the program has mostly ended by now. `asker` is who
    /// hears three times no before it has to wait. The caller writes the answer into the log.
    pub async fn show(&self, shown: &Shown, asker: &str) -> Said {
        let only = |answer| Said {
            answer,
            ..Said::default()
        };
        let turned_away = self.patience().pauses(asker, Instant::now()).is_some();
        if turned_away || self.waiting.load(Ordering::Relaxed) >= MOST {
            return only(Answer::NotAllowed);
        }
        self.waiting.fetch_add(1, Ordering::Relaxed);
        let _waiting = Waiting(&self.waiting);
        let answer = async {
            let _turn = self.turn.lock().await;
            let shown = Shown {
                waiting: self.waiting.load(Ordering::Relaxed).saturating_sub(1),
                ..shown.clone()
            };
            self.window.ask(&self.reader, "file", &shown).await
        };
        match tokio::time::timeout(self.open, answer).await {
            Ok(Ok(said)) => {
                self.patience()
                    .answered(asker, said.answer.is_yes(), Instant::now());
                said
            }
            Ok(Err(why)) => {
                tracing::warn!("The owner can't be asked: {why}");
                only(Answer::Nobody)
            }
            Err(_) => {
                self.patience().nobody_came(asker, Instant::now());
                only(Answer::Nobody)
            }
        }
    }

    /// After the click. The program can have become another one while the window was open, and then it was a yes for this once.
    async fn always_from_now_on(
        &self,
        question: &Question,
        chain: &Chain,
        offered: Option<InPackage>,
    ) -> Answer {
        let program = self.proven(chain).await;
        let Some(program) = program.filter(|program| Some(program) == offered.as_ref()) else {
            return Answer::Once;
        };
        let (always, question) = (self.always.clone(), question.clone());
        let name = self.by_proven(chain).name;
        let given = tokio::task::spawn_blocking(move || always.give(program, &name, &question));
        match given.await.map_err(std::io::Error::other).flatten() {
            Ok(()) => Answer::Always,
            Err(error) => {
                tracing::error!("What is allowed always can't be written down: {error}");
                Answer::Once
            }
        }
    }

    async fn decide(
        &self,
        question: &Question,
        chain: &Chain,
        who: OwnedFd,
        changes: &[Change],
    ) -> Verdict {
        let only = |answer| Verdict {
            answer,
            until: None,
        };
        if let Some(verdict) = self.allowed(question, chain).await {
            return verdict;
        }
        if question.quiet {
            return only(Answer::NotAllowed);
        }
        let asker = format!("{:?}", chain.asker().key());
        let turned_away = self.patience().pauses(&asker, Instant::now()).is_some();
        if turned_away || self.waiting.load(Ordering::Relaxed) >= MOST {
            return only(Answer::NotAllowed);
        }
        self.waiting.fetch_add(1, Ordering::Relaxed);
        let _waiting = Waiting(&self.waiting);
        let answer = async {
            let _turn = self.turn.lock().await;
            // The answer to the question before can be for this one, too.
            if let Some(verdict) = self.allowed(question, chain).await {
                return verdict;
            }
            let is_theirs = !changes.is_empty() && question.kind == Kind::Root;
            if is_theirs && self.changes(chain).await.is_empty() {
                return only(Answer::Typed);
            }
            let offered = match can_be_always(question) {
                true => self.proven(chain).await,
                false => None,
            };
            let shown = Shown {
                question: question.clone(),
                by: match offered {
                    Some(_) => self.by_proven(chain),
                    None => self.by_for(question, chain),
                },
                always: offered.is_some(),
                folder: chain
                    .first()
                    .folder
                    .as_deref()
                    .map(|folder| self.short(folder))
                    .unwrap_or_default(),
                waiting: self.waiting.load(Ordering::Relaxed).saturating_sub(1),
            };
            let kind = if question.kind == Kind::Key {
                "key"
            } else {
                "root"
            };
            match self
                .window
                .ask(&self.reader, kind, &shown)
                .await
                .map(|said| said.answer)
            {
                Ok(answer @ (Answer::Once | Answer::No)) => only(answer),
                Ok(Answer::Until) if question.can_be_theirs => {
                    self.vouch(changes);
                    only(Answer::Once)
                }
                Ok(Answer::Until) if question.minutes > 0 => {
                    let until = self.grants.give(chain, self.by(chain), question);
                    Verdict {
                        answer: Answer::Until,
                        until,
                    }
                }
                Ok(Answer::Always) if offered.is_some() => {
                    only(self.always_from_now_on(question, chain, offered).await)
                }
                Ok(_) => only(Answer::Nobody),
                Err(why) => {
                    tracing::warn!("The owner can't be asked: {why}");
                    only(Answer::Nobody)
                }
            }
        };
        let open = match question.seconds {
            0 => self.open,
            seconds => self.open.min(Duration::from_secs(seconds.into())),
        };
        let verdict = tokio::select! {
            verdict = answer => verdict,
            () = tokio::time::sleep(open) => {
                self.patience().nobody_came(&asker, Instant::now());
                only(Answer::Nobody)
            }
            // Somebody has pressed Ctrl+C, or it has given up.
            () = gone(chain, who) => only(Answer::Nobody),
        };
        if verdict.answer != Answer::Nobody {
            let yes = verdict.answer.is_yes();
            self.patience().answered(&asker, yes, Instant::now());
        }
        verdict
    }
}

/// Whether a click could allow this for good: only for a key that its program never sees, and only with words that say what it is. Doma Keys says
/// so for each use, and nobody else may ask about keys.
fn can_be_always(question: &Question) -> bool {
    question.always
        && question.kind == Kind::Key
        && question.minutes > 0
        && !question.seen
        && !question.can_be_theirs
        && question.changed.is_empty()
        && !question.item.is_empty()
        && !question.covers.is_empty()
}

/// Whether it calls itself Claude Code or Codex and nothing speaks for that: root hasn't installed it, the owner hasn't typed it, and it isn't
/// where its installer puts it. That is no wall, because the owner's programs can write there, too. But a copy somewhere else is odd.
fn is_only_called_that(chain: &Chain) -> bool {
    const USUAL: [&str; 6] = [
        "/.local/share/claude/versions/",
        "/.local/bin/",
        "/.claude/local/",
        "/node_modules/@anthropic-ai/claude-code/",
        "/node_modules/@openai/codex/",
        // The owner's apps
        "/etc/profiles/per-user/",
    ];
    let asker = chain.asker();
    if !matches!(
        asker.kind,
        doma_who::Kind::ClaudeCode | doma_who::Kind::Codex
    ) {
        return false;
    }
    let at = chain.programs.iter().position(|p| p.key() == asker.key());
    let file = asker.file.as_deref().map(Path::to_string_lossy);
    let mut said = file.into_iter().chain(asker.words.get(1).map(Into::into));
    let is_usual = said.any(|file| USUAL.iter().any(|place| file.contains(place)));
    !is_usual
        && !is_of_the_system(asker)
        && !is_an_app_of_the_owner(asker)
        && !at.is_some_and(|at| chain.typed_at(at))
}

/// Whether it is in the set of apps that the profile leads to. Its starter there is often another file, so the package counts.
pub fn is_an_app_of_the_owner(program: &Program) -> bool {
    let package = |file: &Path| {
        file.ancestors()
            .nth(file.components().count().saturating_sub(4))
            .map(Path::to_owned)
    };
    let file = program
        .file
        .as_deref()
        .filter(|_| is_where_it_says(program));
    let Some(own) = file.and_then(package) else {
        return false;
    };
    let folders = std::fs::read_dir("/etc/profiles/per-user")
        .into_iter()
        .flatten()
        .flatten();
    folders.into_iter().any(|folder| {
        let file = folder.path().join("bin").join(&program.name).canonicalize();
        file.is_ok_and(|file| package(&file) == Some(own.clone()))
    })
}

/// Whether everybody finds the same file at the place that the kernel names for it. **Every program can make a view of the disk of its own** (a user
/// namespace, as `bwrap` does), and put itself at the place of `ssh` or 1Password there. The kernel then names that place.
fn is_where_it_says(program: &Program) -> bool {
    let number = |file: &Path| {
        let file = std::fs::metadata(file).ok()?;
        Some((file.dev(), file.ino()))
    };
    let running = Path::new("/proc").join(program.pid.to_string()).join("exe");
    let running = number(&running);
    running.is_some() && running == program.file.as_deref().and_then(number)
}

/// What another service of Doma hears about a chain. It can't look at the programs of the owner itself.
pub fn describe(chain: &Chain, unit: String) -> Who {
    let mut who = Who::of(chain, unit);
    for (program, own) in who.programs.iter_mut().zip(&chain.programs) {
        program.of_system = is_of_the_system(own) || is_an_app_of_the_owner(own);
        // It would take the place for the program. A room can have places that only are in there, and those say nothing anyway.
        if program.file.starts_with("/nix/store/") && !is_where_it_says(own) {
            program.file.clear();
        }
    }
    who
}

/// The programs that root has installed for everybody.
pub const OF_THE_SYSTEM: [&str; 5] = [
    "/run/current-system/sw/bin",
    "/run/wrappers/bin",
    "/usr/bin",
    "/usr/sbin",
    "/bin",
];

/// Whether it runs one of these, whatever it calls itself.
pub fn is_of_the_system(program: &Program) -> bool {
    let file = program.file.as_deref().and_then(Path::file_name);
    let mut names = file.into_iter().chain([OsStr::new(&program.name)]);
    names.any(|name| is_the_system_file(program, name))
}

/// Whether the system has this very file under this name.
fn is_the_system_file(program: &Program, name: &OsStr) -> bool {
    let running = Path::new("/proc").join(program.pid.to_string()).join("exe");
    let mut places = OF_THE_SYSTEM
        .iter()
        .map(|folder| Path::new(folder).join(name));
    places.any(|place| is_the_same(&running, &place))
}

/// Whether both are the same file. In front of a program, Nix often puts a small starter, and what runs then is `.gh-wrapped` beside `gh` in the
/// same package. And Git starts itself from another place, such as `git fetch` for `git pull`, where it is a file of its own. The name for it
/// comes from the place, and never from the program.
fn is_the_same(running: &Path, place: &Path) -> bool {
    let number = |file: &Path| {
        let file = std::fs::metadata(file).ok()?;
        Some((file.dev(), file.ino()))
    };
    let Some(running) = number(running) else {
        return false;
    };
    let inside = || {
        let starter = place.canonicalize().ok()?;
        let name = place.file_name()?.to_str()?;
        let wrapped = starter.with_file_name(format!(".{name}-wrapped"));
        let helper = starter.parent()?.with_file_name("libexec/git-core");
        Some([number(&wrapped), number(&helper.join(name))])
    };
    number(place) == Some(running) || inside().is_some_and(|files| files.contains(&Some(running)))
}

/// Whoever asked has ended, or the program that waits for it. Nobody can end a `sudo` that waits, because it belongs to root, but an
/// agent that gives up ends its shell.
async fn gone(chain: &Chain, who: OwnedFd) {
    let above = chain
        .programs
        .get(1)
        .filter(|above| above.user != 0)
        .and_then(|above| doma_who::hold(above.pid));
    match above {
        Some(above) => {
            tokio::select! {
                () = ended(who) => {}
                () = ended(above) => {}
            }
        }
        None => ended(who).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `git pull` starts it.
    #[test]
    fn the_git_that_git_starts_is_the_one_of_the_system() {
        let folder = tempfile::tempdir().unwrap();
        let at = |file: &str| folder.path().join(file);
        for package in ["git", "evil"] {
            for part in ["bin", "libexec/git-core"] {
                std::fs::create_dir_all(at(package).join(part)).unwrap();
                std::fs::write(at(package).join(part).join("git"), package).unwrap();
            }
        }
        std::fs::write(at("git/libexec/git-core/git-lfs"), "").unwrap();
        std::fs::create_dir(at("system")).unwrap();
        std::os::unix::fs::symlink(at("git/bin/git"), at("system/git")).unwrap();
        let is = |running: &str| is_the_same(&at(running), &at("system/git"));
        assert!(is("git/bin/git") && is("git/libexec/git-core/git"));
        for other in [
            "evil/bin/git",
            "evil/libexec/git-core/git",
            "git/libexec/git-core/git-lfs",
        ] {
            assert!(!is(other), "{other}");
        }
    }

    #[test]
    fn a_program_behind_its_starter_is_the_one_of_the_system() {
        let folder = tempfile::tempdir().unwrap();
        let at = |file: &str| folder.path().join(file);
        for package in ["gh", "evil"] {
            std::fs::create_dir_all(at(package)).unwrap();
            for file in ["gh", ".gh-wrapped", ".hub-wrapped"] {
                std::fs::write(at(package).join(file), package).unwrap();
            }
        }
        std::fs::create_dir(at("system")).unwrap();
        std::os::unix::fs::symlink(at("gh/gh"), at("system/gh")).unwrap();
        let is = |running: &str| is_the_same(&at(running), &at("system/gh"));
        assert!(is("gh/gh") && is("gh/.gh-wrapped"));
        for other in ["evil/gh", "evil/.gh-wrapped", "gh/.hub-wrapped", "nothing"] {
            assert!(!is(other), "{other}");
        }
    }

    /// With `bwrap`, `bash` runs at the place of `sleep`. Otherwise a program could sit there in place of the app of 1Password, and Doma Keys would
    /// send it each new login.
    #[test]
    fn nobody_takes_the_place_of_another_program_in_a_view_of_their_own() {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let find = |name: &str| {
            let folders = std::env::var_os("PATH").unwrap_or_default();
            let mut files = std::env::split_paths(&folders).map(|folder| folder.join(name));
            files.find_map(|file| file.canonicalize().ok())
        };
        let in_store = |name: &str| find(name).filter(|file| file.starts_with("/nix/store"));
        let (Some(bash), Some(place)) = (in_store("bash"), in_store("jq")) else {
            return eprintln!("Not tried, because the programs here aren't from the Nix store.");
        };
        let file = |command: &mut Command| {
            let started = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
            let mut child = started.unwrap();
            let mut said = String::new();
            // It says so once it runs, and stays until its input ends.
            let mut out = child.stdout.take().unwrap();
            out.by_ref().take(3).read_to_string(&mut said).unwrap();
            let reader = Reader::default();
            let mut pid = child.id() as i32;
            // `bwrap` waits for what it has started.
            while let Some(below) = reader.children(pid).first() {
                pid = *below;
            }
            let chain = reader.of_pid(pid);
            let of_the_kernel = chain.as_ref().and_then(|chain| chain.first().file.clone());
            let heard = chain.map(|chain| describe(&chain, String::new()));
            drop(child.stdin.take());
            child.wait().unwrap();
            let heard = heard.map(|who| who.programs[0].file.clone());
            of_the_kernel.zip(heard).filter(|_| said == "yes")
        };
        let stays = ["-c", "printf yes; read -r x; true"];
        let honest = file(Command::new(&bash).args(stays)).unwrap();
        assert_eq!(honest, (bash.clone(), bash.display().to_string()));
        let mut lies = Command::new("bwrap");
        lies.args(["--dev-bind", "/", "/", "--ro-bind"]);
        lies.args([&bash, &place, &place]).args(stays);
        match file(&mut lies) {
            Some(lie) => assert_eq!(lie, (place, String::new())),
            None => eprintln!("Not tried, because nobody gets a view of their own here."),
        }
    }
}
