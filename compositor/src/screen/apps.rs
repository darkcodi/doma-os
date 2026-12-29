//! What Doma's own programs say about themselves on `desktop.sock`: the trees of their windows, and when they have handled
//! what they were sent.
//!
//! [`crate::desktop`] has the connections and passes on what concerns this module. Nothing is asked before a step has to know
//! it, so programs aren't woken only because `doma screen` could look at them.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
    time::{Duration, Instant},
};

use doma_desktop::ProgramId;
use doma_screens::{Code, Refusal, protocol::Node};

/// A program that got no input itself may take this long to answer. After that nobody waits for it any more, so that a taskbar
/// that hangs doesn't stop a test of Explorer.
const BYSTANDER: Duration = Duration::from_secs(1);
/// The one that did get input may take this long. A step gives up before that and says who doesn't answer. After it, the
/// program counts as one that hangs, and later steps with other programs go on without it.
const RECIPIENT: Duration = Duration::from_millis(doma_screens::ANSWER.as_millis() as u64 + 1000);
/// This many trees of windows that are closed don't matter.
const SPARE: usize = 32;

/// Which window of a program is meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Key {
    /// The key that the program has set itself, as a tag of the window or the namespace of a layer.
    Window(String),
    /// The lock screen or the greeter on this display. It has no key on the Wayland side.
    Cover(String),
    /// The question what an app may do. All of them have the same name on the Wayland side, and there is one at a time.
    Question,
}

/// How well a program's trees are known to be what it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Word {
    /// It has said so, and nothing has happened since.
    Good,
    /// It has got input, drawn or sent a tree since. It has to be asked.
    Old,
    /// It has been asked.
    Asked {
        request: u64,
        since: Instant,
        /// Something has happened after the question, so the answer won't be enough.
        again: bool,
    },
}

#[derive(Debug)]
struct Program {
    pid: u32,
    app: String,
    trees: HashMap<String, Arc<Node>>,
    /// With more, the ones of closed windows are thrown away.
    most_trees: usize,
    word: Word,
    /// It was asked once more, because a window of it was about to open.
    twice: bool,
    /// Windows that were there when it last said that it had told everything. One without a tree describes nothing.
    told: BTreeSet<u64>,
}

/// All programs on `desktop.sock` that could have windows.
#[derive(Debug, Default)]
pub(super) struct Apps {
    programs: BTreeMap<ProgramId, Program>,
    /// An action that a program was asked to do.
    invoked: Option<(ProgramId, u64)>,
    refusal: Option<Refusal>,
}

/// What a program has said about a window.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Said {
    /// Nobody describes it: a third-party app.
    Nothing,
    /// The tree, and whether it is what the window shows now. Without a tree, it is on its way.
    Tree(Option<Arc<Node>>, bool),
}

/// Whether everybody has answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Busy {
    No,
    Yes,
    /// Yes, and at that time nobody waits any longer.
    Until(Instant),
}

impl Apps {
    pub fn came(&mut self, id: ProgramId, pid: u32, app: &str) {
        self.programs.insert(
            id,
            Program {
                pid,
                app: app.to_owned(),
                trees: HashMap::new(),
                most_trees: SPARE,
                word: Word::Old,
                twice: false,
                told: BTreeSet::new(),
            },
        );
    }

    pub fn went(&mut self, id: ProgramId) {
        let gone = self.programs.remove(&id);
        if self.invoked.is_some_and(|(program, _)| program == id) {
            self.invoked = None;
            let app = gone.map_or("The app".into(), |program| program.app);
            self.refusal = Some(Refusal::new(
                Code::Crashed,
                format!("{app} ended before it answered."),
            ));
        }
    }

    /// `windows` lists the keys of all windows that a process has.
    pub fn tree(
        &mut self,
        id: ProgramId,
        window: String,
        root: Node,
        windows: impl FnOnce(u32) -> BTreeSet<String>,
    ) {
        let Some(program) = self.programs.get_mut(&id) else {
            return;
        };
        program.trees.insert(window, Arc::new(root));
        // Programs don't say when a window is closed. A tree can come before its window, so a few without one are kept.
        if program.trees.len() > program.most_trees {
            let windows = windows(program.pid);
            program.trees.retain(|window, _| windows.contains(window));
            program.most_trees = program.trees.len() * 2 + SPARE;
        }
        // The picture that belongs to it may still be on its way. An answer that is due comes after both.
        if program.word == Word::Good {
            program.word = Word::Old;
        }
    }

    /// Takes the answer to a question of this module. `shown` are the windows the program has now. `opening` says that another one
    /// has no picture yet.
    ///
    /// A program can only draw a new window once it has heard how large that is. So the first answer comes without it, and the
    /// second one with it.
    pub fn done(
        &mut self,
        id: ProgramId,
        done: doma_desktop::Done,
        shown: impl FnOnce(u32) -> BTreeSet<u64>,
        opening: impl FnOnce(u32) -> bool,
    ) {
        let Some(program) = self.programs.get_mut(&id) else {
            return;
        };
        if self.invoked == Some((id, done.request)) {
            self.invoked = None;
            if let Err(refusal) = done.into_result() {
                self.refusal = Some(in_words_of_the_screen(refusal));
            }
        } else if let Word::Asked { request, again, .. } = program.word
            && request == done.request
        {
            // One that can't answer this question gives the same answer every time, so it counts as well.
            program.twice = !program.twice && opening(program.pid);
            program.word = match again || program.twice {
                true => Word::Old,
                false => Word::Good,
            };
            program.told = shown(program.pid);
        } else if let Err(refusal) = done.into_result() {
            // Such as a look file with a mistake in it.
            tracing::warn!("{}: {refusal}", program.app);
            self.refusal = Some(in_words_of_the_screen(refusal));
        }
    }

    /// Every program has something new to handle, or could have.
    pub fn all_have_news(&mut self) {
        for program in self.programs.values_mut() {
            program.has_news();
        }
    }

    /// This process has drawn something.
    pub fn drew(&mut self, pid: u32) {
        for program in self.programs.values_mut() {
            if program.pid == pid {
                program.has_news();
            }
        }
    }

    /// The one connection of a process that describes its windows. As long as none has, it could be any of them.
    fn describers(&self) -> impl Iterator<Item = (ProgramId, &Program)> {
        self.programs
            .iter()
            .filter(|(_, program)| {
                !program.trees.is_empty()
                    || !self
                        .programs
                        .values()
                        .any(|other| other.pid == program.pid && !other.trees.is_empty())
            })
            .map(|(id, program)| (*id, program))
    }

    fn describer(&self, pid: u32) -> Option<(ProgramId, &Program)> {
        self.describers().find(|(_, program)| program.pid == pid)
    }

    pub fn describes(&self, pid: Option<u32>) -> bool {
        pid.is_some_and(|pid| self.describer(pid).is_some())
    }

    pub fn pid(&self, id: ProgramId) -> Option<u32> {
        self.programs.get(&id).map(|program| program.pid)
    }

    /// The name a process has given itself.
    pub fn name(&self, pid: u32) -> Option<&str> {
        let mut named = self.programs.values().filter(|p| p.pid == pid);
        named.next().map(|program| program.app.as_str())
    }

    /// All processes with their names.
    pub fn processes(&self) -> impl Iterator<Item = (u32, &str)> {
        self.programs.values().map(|p| (p.pid, p.app.as_str()))
    }

    pub fn said(&self, pid: Option<u32>, window: u64, key: &Key) -> Said {
        let Some((_, program)) = pid.and_then(|pid| self.describer(pid)) else {
            return Said::Nothing;
        };
        let tree = program.tree_of(key).map(|(_, tree)| Arc::clone(tree));
        let good = program.word == Word::Good;
        if tree.is_none() && program.told.contains(&window) {
            return Said::Nothing;
        }
        let known = good && tree.is_some();
        Said::Tree(tree, known)
    }

    /// Whether somebody hasn't answered yet. `to` is the process that got the last input, and when.
    ///
    /// Programs without a window count, too: Search opens one when it hears of a tap on `Super`.
    pub fn busy(&self, to: Option<(u32, Instant)>, now: Instant) -> Busy {
        if self.invoked.is_some() {
            return Busy::Yes;
        }
        let mut until: Option<Instant> = None;
        for (_, program) in self.describers() {
            match program.word {
                Word::Good => {}
                Word::Old => return Busy::Yes,
                Word::Asked { since, .. } => {
                    let end = match to {
                        Some((pid, at)) if pid == program.pid => at + RECIPIENT,
                        _ => since + BYSTANDER,
                    };
                    if end > now {
                        until = until.max(Some(end));
                    }
                }
            }
        }
        until.map_or(Busy::No, Busy::Until)
    }

    /// The programs that have to be asked before anybody can go on.
    ///
    /// `windows` are all windows with their processes.
    pub fn to_ask(&self, windows: &[(u64, u32)]) -> Vec<ProgramId> {
        self.describers()
            .filter(|(_, program)| {
                match program.word {
                    Word::Old => true,
                    // A window has come since, and nothing was said about it.
                    Word::Good => windows
                        .iter()
                        .any(|(window, pid)| *pid == program.pid && !program.told.contains(window)),
                    Word::Asked { .. } => false,
                }
            })
            .map(|(id, _)| id)
            .collect()
    }

    pub fn asked(&mut self, id: ProgramId, request: u64, now: Instant) {
        if let Some(program) = self.programs.get_mut(&id) {
            program.word = Word::Asked {
                request,
                since: now,
                again: false,
            };
        }
    }

    /// Who has to do an action of a control in this window, and the program's own key for it.
    pub fn who_does(&self, pid: Option<u32>, key: &Key) -> Option<(ProgramId, String)> {
        let (id, program) = self.describer(pid?)?;
        let (window, _) = program.tree_of(key)?;
        Some((id, window.clone()))
    }

    pub fn invoked(&mut self, id: ProgramId, request: u64) {
        self.invoked = Some((id, request));
        self.refusal = None;
    }

    pub fn take_refusal(&mut self) -> Option<Refusal> {
        self.refusal.take()
    }

    /// Everybody who could have windows.
    pub fn all(&self) -> Vec<ProgramId> {
        self.programs.keys().copied().collect()
    }
}

impl Program {
    fn has_news(&mut self) {
        match &mut self.word {
            Word::Good => self.word = Word::Old,
            Word::Old => {}
            Word::Asked { again, .. } => *again = true,
        }
    }

    fn tree_of(&self, key: &Key) -> Option<(&String, &Arc<Node>)> {
        match key {
            Key::Window(key) => self.trees.get_key_value(key),
            // `ask-9` and `ask-10`: the last one. Those before it are over, but no program says so.
            Key::Question => {
                let numbered = self.trees.iter();
                numbered.max_by(|(one, _), (other, _)| (one.len(), one).cmp(&(other.len(), other)))
            }
            // `lock@DP-1`, or a program that has only one.
            Key::Cover(display) => self
                .trees
                .iter()
                .find(|(key, _)| {
                    let on = key.rsplit_once('@').map(|(_, display)| display);
                    on == Some(display.as_str())
                })
                .or_else(|| self.trees.iter().next().filter(|_| self.trees.len() == 1)),
        }
    }
}

fn in_words_of_the_screen(refusal: doma_desktop::Refusal) -> Refusal {
    use doma_desktop::code;
    let code = match refusal.code.as_str() {
        code::NOT_FOUND => Code::NotFound,
        code::DISABLED => Code::Disabled,
        code::UNSUPPORTED => Code::Unsupported,
        code::TIMEOUT => Code::Timeout,
        _ => Code::Refused,
    };
    Refusal::new(code, refusal.message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_desktop::{Done, Server};
    use std::os::unix::net::UnixStream;

    /// Numbers for connections can only come from a server.
    struct Ids {
        server: Server,
        streams: Vec<UnixStream>,
    }

    impl Ids {
        fn new() -> Ids {
            Ids {
                server: Server::new().unwrap(),
                streams: Vec::new(),
            }
        }

        fn next(&mut self) -> ProgramId {
            let (ours, theirs) = UnixStream::pair().unwrap();
            self.streams.push(theirs);
            self.server.add(ours).unwrap()
        }
    }

    fn node(name: &str) -> Node {
        Node {
            name: name.into(),
            ..Node::default()
        }
    }

    fn key(name: &str) -> Key {
        Key::Window(name.into())
    }

    fn yes(request: u64) -> Done {
        Done::new(request, Ok(()))
    }

    fn never(_: u32) -> bool {
        false
    }

    const FILES: u32 = 10;
    const TASKBAR: u32 = 20;

    fn homes(_: u32) -> BTreeSet<String> {
        ["~".to_owned()].into()
    }

    #[test]
    fn a_tree_counts_once_its_program_has_answered() {
        let mut ids = Ids::new();
        let (mut apps, files) = (Apps::default(), ids.next());
        let now = Instant::now();
        apps.came(files, FILES, "files");
        assert_eq!(
            apps.said(Some(FILES), 1, &key("~")),
            Said::Tree(None, false)
        );
        apps.tree(files, "~".into(), node("Home"), homes);
        let tree = Some(Arc::new(node("Home")));
        let said = |apps: &Apps| apps.said(Some(FILES), 1, &key("~"));
        assert_eq!(said(&apps), Said::Tree(tree.clone(), false));
        assert_eq!(apps.to_ask(&[(1, FILES)]), [files]);
        apps.asked(files, 4, now);
        assert!(apps.to_ask(&[(1, FILES)]).is_empty());
        let to = Some((FILES, now));
        assert_eq!(apps.busy(to, now), Busy::Until(now + RECIPIENT));
        apps.done(files, yes(3), |_| [1].into(), never);
        assert_eq!(said(&apps), Said::Tree(tree.clone(), false), "another one");
        apps.done(files, yes(4), |_| [1].into(), never);
        assert_eq!(said(&apps), Said::Tree(tree.clone(), true));
        assert_eq!(apps.busy(to, now), Busy::No);

        // Input after the question: the answer doesn't cover it.
        apps.all_have_news();
        apps.asked(files, 5, now);
        apps.all_have_news();
        apps.done(files, yes(5), |_| [1].into(), never);
        assert_eq!(said(&apps), Said::Tree(tree, false));
        assert_eq!(apps.to_ask(&[(1, FILES)]), [files]);
    }

    /// Each question has a key of its own, so that a click on the last one can't reach the next.
    #[test]
    fn a_question_is_found_whatever_its_key_is() {
        let mut ids = Ids::new();
        let (mut apps, ask) = (Apps::default(), ids.next());
        apps.came(ask, FILES, "ask");
        assert_eq!(
            apps.said(Some(FILES), 1, &Key::Question),
            Said::Tree(None, false)
        );
        for (key, app) in [("ask-9", "Krita"), ("ask-10", "GIMP")] {
            apps.tree(ask, key.into(), node(app), |_| BTreeSet::new());
        }
        let tree = Some(Arc::new(node("GIMP")));
        assert_eq!(
            apps.said(Some(FILES), 1, &Key::Question),
            Said::Tree(tree, false)
        );
    }

    #[test]
    fn a_window_that_nothing_is_said_about_describes_nothing() {
        let mut ids = Ids::new();
        let (mut apps, files) = (Apps::default(), ids.next());
        apps.came(files, FILES, "files");
        apps.asked(files, 1, Instant::now());
        apps.done(files, yes(1), |_| [1].into(), never);
        assert_eq!(apps.said(Some(FILES), 1, &key("~")), Said::Nothing);
        // A second one is new, so it may still come.
        assert_eq!(
            apps.said(Some(FILES), 2, &key("/")),
            Said::Tree(None, false)
        );
        assert_eq!(apps.to_ask(&[(1, FILES), (2, FILES)]), [files]);
        assert_eq!(apps.said(Some(99), 3, &key("~")), Said::Nothing);
        assert_eq!(apps.said(None, 3, &key("~")), Said::Nothing);
    }

    #[test]
    fn a_window_that_is_about_to_open_takes_a_second_answer() {
        let mut ids = Ids::new();
        let (mut apps, search) = (Apps::default(), ids.next());
        let now = Instant::now();
        apps.came(search, 40, "search");
        assert_eq!(apps.to_ask(&[]), [search], "also without a window");
        for (request, busy) in [(1, Busy::Yes), (2, Busy::No)] {
            apps.asked(search, request, now);
            apps.done(search, yes(request), |_| BTreeSet::new(), |_| true);
            // One that never shows its window isn't asked for ever.
            assert_eq!(apps.busy(None, now), busy);
        }
    }

    #[test]
    fn a_program_that_hangs_holds_up_only_its_own_input() {
        let mut ids = Ids::new();
        let (files, taskbar) = (ids.next(), ids.next());
        let (mut apps, now) = (Apps::default(), Instant::now());
        apps.came(files, FILES, "files");
        apps.came(taskbar, TASKBAR, "taskbar");
        apps.asked(files, 1, now);
        apps.asked(taskbar, 2, now);
        apps.done(files, yes(1), |_| BTreeSet::new(), never);
        let end = now + BYSTANDER;
        assert_eq!(apps.busy(Some((FILES, now)), now), Busy::Until(end));
        assert_eq!(apps.busy(Some((FILES, now)), end), Busy::No);
        let its_own = Some((TASKBAR, now));
        let limit = now + RECIPIENT;
        assert_eq!(apps.busy(its_own, end), Busy::Until(limit));
        assert_eq!(
            apps.busy(its_own, now + doma_screens::ANSWER),
            Busy::Until(limit)
        );
        assert_eq!(apps.busy(its_own, limit), Busy::No, "it hangs");
    }

    #[test]
    fn only_the_connection_with_the_trees_is_asked() {
        let mut ids = Ids::new();
        let (toolkit, own) = (ids.next(), ids.next());
        let mut apps = Apps::default();
        apps.came(own, TASKBAR, "taskbar");
        apps.came(toolkit, TASKBAR, "taskbar");
        assert_eq!(apps.to_ask(&[(1, TASKBAR)]).len(), 2);
        apps.tree(toolkit, "taskbar".into(), node(""), |_| BTreeSet::new());
        assert_eq!(apps.to_ask(&[(1, TASKBAR)]), [toolkit]);
    }

    #[test]
    fn a_refused_action_says_why() {
        let mut ids = Ids::new();
        let (mut apps, files) = (Apps::default(), ids.next());
        apps.came(files, FILES, "files");
        apps.tree(files, "~".into(), node("Home"), homes);
        let who = apps.who_does(Some(FILES), &key("~"));
        assert_eq!(who, Some((files, "~".into())));
        apps.invoked(files, 7);
        assert_eq!(apps.busy(None, Instant::now()), Busy::Yes);
        let no = doma_desktop::Refusal::new(doma_desktop::code::DISABLED, "Not now.");
        apps.done(
            files,
            Done::new(7, Err::<(), _>(no)),
            |_| BTreeSet::new(),
            never,
        );
        let refusal = apps.take_refusal().unwrap();
        assert_eq!(
            (refusal.code, refusal.message.as_str()),
            (Code::Disabled, "Not now.")
        );

        apps.invoked(files, 8);
        apps.went(files);
        assert_eq!(apps.take_refusal().unwrap().code, Code::Crashed);
        assert_eq!(apps.said(Some(FILES), 1, &key("~")), Said::Nothing);
    }

    #[test]
    fn the_lock_screen_is_found_by_its_display() {
        let mut ids = Ids::new();
        let (mut apps, lock) = (Apps::default(), ids.next());
        apps.came(lock, 30, "lock");
        let of = |apps: &Apps, display: &str| match apps.said(
            Some(30),
            1,
            &Key::Cover(display.into()),
        ) {
            Said::Tree(Some(tree), _) => tree.name.clone(),
            _ => String::new(),
        };
        apps.tree(lock, "lock@DP-1".into(), node("one"), |_| BTreeSet::new());
        assert_eq!(of(&apps, "HDMI-1"), "one", "the only one");
        apps.tree(lock, "lock@HDMI-1".into(), node("two"), |_| BTreeSet::new());
        assert_eq!(of(&apps, "DP-1"), "one");
        assert_eq!(of(&apps, "HDMI-1"), "two");
    }

    #[test]
    fn trees_of_closed_windows_dont_pile_up() {
        let mut ids = Ids::new();
        let (mut apps, files) = (Apps::default(), ids.next());
        apps.came(files, FILES, "files");
        apps.tree(files, "~".into(), node("Home"), homes);
        for number in 0..1000 {
            apps.tree(files, format!("~/{number}"), node(""), homes);
        }
        assert!(apps.programs[&files].trees.len() <= SPARE + 3);
        assert_ne!(apps.said(Some(FILES), 1, &key("~")), Said::Nothing);
    }
}
