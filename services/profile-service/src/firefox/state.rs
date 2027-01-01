//! Firefox and everything around it in this service. Whoever shows the profile or changes it says so here, and nobody waits for an answer: what a look
//! finds is kept for **Your changes**, for the question and for the downloads.
//!
//! | What happens | Who calls |
//! | --- | --- |
//! | Somebody wants to know what isn't committed, or has changed a file | [`look`] |
//! | The owner has clicked on **Discard** or **Get changes** | [`clicked`], with what this has changed |
//! | The owner goes to another version | [`goes_to`], before it is there |
//! | Somebody else did one of these | [`look`], so what opens something is asked about |
//! | The service starts | [`begin`], and then [`stay`] |

use super::look::{About, Fetched, Firefox, Looked, Why};
use super::{question, store, watch};
use crate::answers::place_of;
use crate::automatic::{self, Window};
use crate::error::Result;
use crate::places::Places;
use crate::protected::say_here;
use crate::service::{News, Now, Service, Writer};
use doma_bus::types::Uncommitted;
use doma_firefox::look::{Chosen, Memory, Question, Which};
use doma_firefox::words::Sentence;
use doma_firefox::{BOOKMARKS, Key, Part, Read, SETTINGS, changes, is_blank, is_silent, read};
use doma_history::{
    FIREFOX_KEY, FIRST_BOOKMARKS_KEY, FIRST_SETTINGS_KEY, Moved, Root, Texts,
    differences_in_firefox,
};
use doma_profile::Difference;
use std::cell::{OnceCell, RefCell};
use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::Notify;

/// So long a sign-in waits for the first look, so that a Firefox that opens with it finds everything in its place.
const AT_THE_START: Duration = Duration::from_secs(3);

/// The state of this module in the [`Service`].
pub struct State {
    /// `None` for everybody but the real service.
    pub(super) firefox: Option<Arc<Firefox>>,
    known: Mutex<Known>,
    /// Rings when somebody has to be asked.
    asks: Notify,
    /// Rings when something has to be fetched, and when there may be a network for that.
    gets: Notify,
}

/// What the looks so far have said.
#[derive(Default)]
struct Known {
    says: Vec<Sentence>,
    question: Option<(Question, Memory)>,
    opens: Option<Chosen>,
    get: BTreeSet<String>,
    fetched: Fetched,
    /// Both files at the last look. `None`: nobody has looked yet.
    files: Option<[Option<Stamp>; 2]>,
    /// What a window has shown before somebody clicks on **Get changes**.
    shown: Vec<Difference>,
}

/// Size, time and inode.
type Stamp = (u64, i64, i64, u64);

/// It is about bookmarks, which not every look reads.
fn needs_bookmarks(one: &Sentence) -> bool {
    matches!(
        one,
        Sentence::LeftOut(_)
            | Sentence::SyncHasBookmarks
            | Sentence::CantCarryBookmarks
            | Sentence::BookmarksNeverArrived
            | Sentence::Unreadable(Part::Bookmarks)
    )
}

impl State {
    pub fn of(places: &Places) -> State {
        State {
            firefox: Firefox::of(places).map(Arc::new),
            known: Mutex::default(),
            asks: Notify::new(),
            gets: Notify::new(),
        }
    }

    fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// For **Your changes**, one sentence each.
    pub fn says(&self) -> Vec<String> {
        self.known().says.iter().map(ToString::to_string).collect()
    }

    /// Another Firefox may take part than before: an app has come or gone, or it may do everything now. Or the guard knows this service only now.
    pub fn is_another(&self) {
        if let Some(firefox) = &self.firefox {
            firefox.is_another();
        }
    }

    /// There may be a way to the internet now.
    pub fn network_changed(&self) {
        if !self.known().get.is_empty() {
            self.gets.notify_one();
        }
    }

    /// A window of Doma shows what **Get changes** would do.
    pub fn shows(&self, all: impl Iterator<Item = Difference>) {
        self.known().shown = all.filter(opens).collect();
    }

    /// Whether the owner has seen all of it that opens something.
    pub fn was_shown(&self, all: &[Difference]) -> bool {
        let known = self.known();
        all.iter()
            .filter(|one| opens(one))
            .all(|one| known.shown.contains(one))
    }

    fn take(&self, service: &Service, looked: Looked, why: Why, files: [Option<Stamp>; 2]) {
        let mut known = self.known();
        let mut says = looked.says;
        if why == Why::News {
            let old = known.says.iter().filter(|one| needs_bookmarks(one));
            let old: Vec<Sentence> = old.filter(|one| !says.contains(one)).cloned().collect();
            says.extend(old);
        }
        let before = known.files.replace(files);
        let is_new = known.says != says
            || looked.changed != Which::default()
            || before.is_some_and(|before| before != files);
        // The memory knows these by now, until Firefox was open once more. Then it is time to try again, whoever looks first.
        for seen in looked.memory.seen.values() {
            known
                .fetched
                .nowhere
                .retain(|id| !seen.failed.contains_key(&Key::Extension(id.clone())));
        }
        known.says = says;
        known.question = looked.question.map(|question| (question, looked.memory));
        known.opens = looked.opens;
        known.get = looked.get;
        if known.question.is_some() || known.opens.is_some() {
            self.asks.notify_one();
        }
        if !known.get.is_empty() {
            self.gets.notify_one();
        }
        drop(known);
        if is_new {
            service.tell(News::Status);
        }
    }

    // For the question.

    pub(super) async fn is_asked(&self) {
        self.asks.notified().await;
    }

    pub(super) fn question(&self) -> Option<(Question, Memory)> {
        self.known().question.clone()
    }

    pub(super) fn opens(&self) -> Option<Chosen> {
        self.known().opens.clone()
    }

    // For the downloads.

    /// Waits until something has to be fetched.
    pub(super) async fn wanted(&self) -> BTreeSet<String> {
        self.gets.notified().await;
        self.known().get.clone()
    }

    pub(super) fn keep(&self, id: &str, file: &[u8]) -> Result<()> {
        match &self.firefox {
            Some(firefox) => firefox.keep_extension(id, file),
            None => Ok(()),
        }
    }

    /// `searches`: whether it wants to be the default search engine. `None`: it didn't come.
    pub(super) fn came(&self, id: &str, searches: Option<bool>) {
        let fetched = &mut self.known().fetched;
        match searches {
            Some(searches) => _ = fetched.here.insert(id.into(), searches),
            None => _ = fetched.nowhere.insert(id.into()),
        }
    }
}

/// The folder of this computer in the profile. `None`: it has no place there.
pub(super) fn folder(service: &Service) -> Option<PathBuf> {
    let Now::Good(loaded) = service.now() else {
        return None;
    };
    place_of(service, &loaded, SETTINGS)?
        .parent()
        .map(Into::into)
}

fn stamp(folder: &Root, file: &str) -> Option<Stamp> {
    let about = std::fs::symlink_metadata(folder.way().join(file)).ok()?;
    Some((about.size(), about.mtime(), about.mtime_nsec(), about.ino()))
}

/// Which changes go into a version by themselves after a click in Firefox: none of a file that no version has yet, and nothing of what is gone by the
/// dozen.
fn commits_itself(key: &str, which: Which) -> bool {
    if [FIRST_SETTINGS_KEY, FIRST_BOOKMARKS_KEY].contains(&key) {
        return false;
    }
    match key.strip_prefix(FIREFOX_KEY) {
        None => false,
        Some("bookmarks") => which.bookmarks,
        Some(rest) => {
            which.settings && !["gone ", "switch "].iter().any(|one| rest.starts_with(one))
        }
    }
}

/// Brings Firefox and the profile together. Whatever fails stands in the log, and the next look finds the same again.
pub fn look(writer: &Writer) {
    look_because(writer, Why::Asked);
}

fn look_because(writer: &Writer, why: Why) {
    if why == Why::End {
        // This one was open, so it is time to try again.
        let fetched = &writer.service.firefox;
        fetched.known().fetched.nowhere.clear();
    }
    run(writer, why, |firefox, about| firefox.look(about));
}

/// Returns whether it worked.
pub(super) fn run(
    writer: &Writer,
    why: Why,
    work: impl FnOnce(&Firefox, &About<'_>) -> Result<Looked>,
) -> bool {
    let done = try_to(writer, why, work);
    if let Err(failure) = &done {
        tracing::info!("Firefox and the profile stay as they are for now: {failure}");
    }
    done.is_ok()
}

fn try_to(
    writer: &Writer,
    why: Why,
    work: impl FnOnce(&Firefox, &About<'_>) -> Result<Looked>,
) -> Result<()> {
    let service = writer.service;
    let state = &service.firefox;
    let (Some(firefox), Now::Good(loaded)) = (&state.firefox, service.now()) else {
        return Ok(());
    };
    let Some(folder) = folder(service) else {
        return Ok(());
    };
    let folder = Root::open(&folder)?;
    let has_versions = service.places.profile.join(".git").exists();
    let last = OnceCell::new();
    let in_the_last = || {
        let texts = || Ok(service.repository()?.firefox_in_the_last_version()?);
        let texts: Result<Texts> = has_versions
            .then(texts)
            .unwrap_or_else(|| Ok(Texts::default()));
        // If nobody knows, nothing commits itself.
        texts.unwrap_or_default()
    };
    let is_in_a_version = |file: &str| {
        let texts = last.get_or_init(in_the_last);
        match file == BOOKMARKS {
            true => !is_blank(&texts.bookmarks),
            false => !is_silent(&texts.settings),
        }
    };
    let bus = service.session_bus().ok().and_then(|bus| bus.unique_name());
    let sender = bus.map(|name| name.to_string()).unwrap_or_default();
    let click = RefCell::new(None);
    let before_writing = || {
        let window = Window {
            sender: sender.clone(),
            page: "firefox".into(),
        };
        let begun = automatic::begin(service, has_versions.then_some(window));
        *click.borrow_mut() = begun;
    };
    let fetched = state.known().fetched.clone();
    let looked = work(
        firefox,
        &About {
            why,
            folder: &folder,
            is_in_a_version: &is_in_a_version,
            is_visit: service.visiting()?.is_some(),
            sign_in: &automatic::this_session(),
            fetched: &fetched,
            before_writing: &before_writing,
        },
    )?;
    let which = looked.commits_itself;
    if let Some(click) = click.take().filter(|_| which != Which::default()) {
        click.finish_with(service, &loaded, |key| commits_itself(key, which));
    }
    let files = [SETTINGS, BOOKMARKS].map(|file| stamp(&folder, file));
    state.take(service, looked, why, files);
    Ok(())
}

// What the owner has clicked on.

fn opens(one: &Difference) -> bool {
    one.sensitive && one.key.starts_with(FIREFOX_KEY)
}

/// Whether a change is about what somebody has chosen in Firefox, however much of its file can be read.
pub fn is_about(change: &Uncommitted) -> bool {
    let mut files = change.files.iter();
    files.any(|file| {
        let name = file.rsplit('/').next().unwrap_or_default();
        name == SETTINGS || name == BOOKMARKS
    })
}

/// Everything in a step that opens something, for the question to whoever hasn't seen it.
pub fn openings(moved: &Moved) -> Vec<Difference> {
    let (from, to) = (&moved.from, &moved.to);
    let mut all = differences_in_firefox(SETTINGS, &from.settings, &to.settings);
    all.extend(differences_in_firefox(
        BOOKMARKS,
        &from.bookmarks,
        &to.bookmarks,
    ));
    all.retain(opens);
    all
}

/// The owner has seen this step and agreed to it, and the files are there. **It counts for what the step itself has changed,** as long as the file still
/// says it. Whatever else waits in there for an answer goes on waiting.
pub fn clicked(writer: &Writer, moved: &Moved) {
    let Some(firefox) = &writer.service.firefox.firefox else {
        return;
    };
    let known = match is_blank(&moved.from.bookmarks) {
        true => Ok(true),
        false => firefox.knows(&moved.from.bookmarks),
    };
    let question = agreed(moved, known.unwrap_or(false));
    if question == Question::default() {
        return look(writer);
    }
    run(writer, Why::Asked, |firefox, about| {
        firefox.answer(about, &question, doma_firefox::look::Answer::Yes)
    });
}

/// The same as a question that somebody has answered with yes. `knows_bookmarks`: nothing was waiting in the bookmarks before.
fn agreed(moved: &Moved, knows_bookmarks: bool) -> Question {
    let (from, to) = (&moved.from, &moved.to);
    let mut question = Question::default();
    // If one of them can't be read, nobody can say what the step has changed.
    if let (Ok(old), Ok(new)) = (read(&from.settings), read(&to.settings)) {
        let (
            Read {
                known, switches, ..
            },
            after,
        ) = (old, new.switches);
        question.turns_on = Which {
            settings: after.settings && !switches.settings,
            bookmarks: after.bookmarks && !switches.bookmarks,
        };
        // A file that says nothing takes nothing away.
        if !is_silent(&to.settings) {
            question.settings = changes(&known.settings, &new.known.settings);
        }
    }
    if knows_bookmarks && to.bookmarks != from.bookmarks && !is_blank(&to.bookmarks) {
        let new = doma_firefox::read_bookmarks(&to.bookmarks).ok();
        question.bookmarks = new.map(|new| new.tree);
    }
    question
}

/// The owner has agreed to go to this version, and has seen what that changes in Firefox. So its text counts without a question.
pub fn goes_to(service: &Service, version: &str) -> Result<()> {
    let Some(firefox) = &service.firefox.firefox else {
        return Ok(());
    };
    let _writer = service.write()?;
    let texts = service.repository()?.firefox_on_a_visit(version)?;
    let text = texts.map(|texts| texts.settings);
    // With a line that this Doma doesn't know, a newer one could find something in there that nobody has seen.
    match text.filter(|text| read(text).is_ok_and(|read| read.is_whole)) {
        Some(text) => firefox.learns(&[text.as_bytes()]),
        None => Ok(()),
    }
}

// For as long as the service runs.

/// The first look, before anybody can ask this service for something. Returns after 3 seconds at the latest, and the look goes on.
pub async fn begin(service: &Arc<Service>) {
    if service.firefox.firefox.is_none() {
        return;
    }
    let first = async {
        // Otherwise the kernel refuses everything in the folder of Firefox.
        say_here(service).await;
        let look = service.apart(|service| {
            look(&service.write()?);
            Ok(())
        });
        look.await
    };
    match tokio::time::timeout(AT_THE_START, first).await {
        Ok(Ok(())) => {}
        Ok(Err(failure)) => tracing::info!("Nobody has looked at Firefox yet: {failure}"),
        Err(_) => tracing::info!("The first look at Firefox takes long, so nobody waits for it"),
    }
}

/// Looks whenever something happens in Firefox, asks the owner, and gets extensions. Start it once the service is on the bus.
pub async fn stay(service: Arc<Service>) {
    let Some(firefox) = service.firefox.firefox.clone() else {
        return;
    };
    tokio::spawn(question::follow(Arc::clone(&service)));
    tokio::spawn(store::follow(Arc::clone(&service)));
    loop {
        let look = |why| {
            let service = Arc::clone(&service);
            async move {
                let look = service.apart(move |service| {
                    look_because(&service.write()?, why);
                    Ok(())
                });
                if let Err(failure) = look.await {
                    tracing::info!("Nobody has looked at Firefox: {failure}");
                }
            }
        };
        if let Err(failure) = watch::follow(Arc::clone(&firefox), look).await {
            tracing::info!("{failure}");
        }
        // The guard may not have known this service yet.
        firefox.changed.notified().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::Key;

    const PROXY: &str = "[firefox-settings]\n\"network.proxy.type\" = 1\n";

    fn moved(from: &str, to: &str) -> Moved {
        let texts = |settings: &str| Texts {
            settings: settings.into(),
            ..Texts::default()
        };
        Moved {
            from: texts(from),
            to: texts(to),
        }
    }

    #[test]
    fn a_click_counts_for_what_it_has_changed_and_for_nothing_else() {
        let page = "\"browser.startup.page\" = 3\n";
        let question = agreed(&moved(PROXY, &[PROXY, page].concat()), true);
        let keys: Vec<&Key> = question.settings.keys().collect();
        assert_eq!(keys, [&Key::preference("browser.startup.page")]);
        // Nobody can say what was in the broken one, and a file that is gone says nothing.
        assert_eq!(agreed(&moved("[", PROXY), true), Question::default());
        assert_eq!(agreed(&moved(PROXY, ""), true), Question::default());
        let off = "[firefox]\nsettings = false\n";
        let question = agreed(&moved(off, ""), true);
        assert!(question.turns_on.settings && !question.turns_on.bookmarks);
    }

    #[test]
    fn bookmarks_count_only_if_nothing_waited_in_them() {
        let marks = |url: &str| {
            format!("[folders]\ntoolbar = [\n  {{ name = \"Bank\", url = \"{url}\" }},\n]\n")
        };
        let mut moved = moved("", "");
        moved.from.bookmarks = marks("https://bonk.example/");
        moved.to.bookmarks = marks("https://bank.example/");
        assert!(agreed(&moved, true).bookmarks.is_some());
        assert_eq!(agreed(&moved, false), Question::default());
    }

    #[test]
    fn only_single_clicks_commit_themselves() {
        let all = Which {
            settings: true,
            bookmarks: true,
        };
        for (key, which, is_one) in [
            ("in-firefox.site camera https://a.example", all, true),
            ("in-firefox.bookmarks", all, true),
            ("in-firefox.gone extension a@b", all, false),
            ("in-firefox.switch settings", all, false),
            (FIRST_SETTINGS_KEY, all, false),
            (FIRST_BOOKMARKS_KEY, all, false),
            ("permissions.firefox", all, false),
            ("in-firefox.bookmarks", Which::default(), false),
        ] {
            assert_eq!(commits_itself(key, which), is_one, "{key}");
        }
    }
}
