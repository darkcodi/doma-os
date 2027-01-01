//! What Doma remembers about Firefox, what one look at it gets, and what it decides: the rules, without a file and without a clock.
//! `services/profile-service/src/firefox` does what they decide.
//!
//! ```text
//! the service                                                      the rules
//! ───────────                                                      ─────────
//! reads the memory, both files and Firefox  ── Memory, Sight ───▶  look
//! 1. saves Decision::first                  ◀─ Decision ─────────  change nothing themselves
//! 2. writes both files of the profile
//! 3. saves Decision::then
//! 4. asks, if there is a Question           ── Question, Answer ▶  answered, once more from 1
//! 5. writes the Plan into Firefox, once it is closed:
//!    makes all new files beside the old ones
//!    saves what the step is about           ── Plan, ready ─────▶  begin
//!    puts them in their place
//!    reads again, and saves                 ── FirefoxNow ──────▶  written
//! ```
//!
//! After a crash in the middle of 5, [`resume`] says how the step ends. Before that, a look doesn't compare this Firefox.
//!
//! What the service does beside that:
//!
//! - **A click agrees only to what it has changed,** because another line in the same file can still wait for an answer. After **Discard** and **Get
//!   changes** in a window of Doma, that is an [`Answer::Yes`] to a [`Question`] with the difference. Before the owner goes to an earlier version, it
//!   is [`Memory::goes_to`]. If anybody else did it, or at the end of a visit, the memory hears nothing of it: whatever counted before is known anyway.
//! - **Discard** of a file that no version has yet takes the file away and turns its switch off. A missing file alone would say nothing. Both are one
//!   step in `crates/history`, so no look can come in between.
//! - A switch that the owner turns on in a window of Doma goes into [`Memory::switches`], too. Otherwise a look asks about it.
//! - Right before the first file gets to its place, under Firefox's lock, it looks once more. If the plan is another one, somebody has clicked since,
//!   and the step begins again.
//!
//! The four sets are called the same everywhere:
//!
//! | Set | Is | Where |
//! | --- | --- | --- |
//! | `W` | what the file says: a wish | [`FileNow::Says`] |
//! | `A` | what counts, because the owner has agreed to it | [`Memory::agreed`], [`Memory::agreed_bookmarks`] |
//! | `C` | what Firefox had at the last look | [`Seen::settings`], [`Seen::bookmarks`] |
//! | `F` | what Firefox has now | [`FirefoxNow`] |

mod containers;
mod import;
mod marks;
mod rules;
mod settings;
mod steps;

pub use import::{Progress, last_piece, progress};
pub use rules::{answered, look};
pub use steps::{Resume, begin, resume, taken_back, written};

use crate::bookmarks::Tree;
use crate::key::Key;
use crate::value::{Changes, Extension, Known, Settings, Unknown, Value};
use crate::words::Sentence;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// The form of the [`Memory`]. A memory with a higher number is from a newer Doma, and then this one does nothing at all.
pub const VERSION: u32 = 1;

/// So many texts are remembered that need no question.
pub const TEXTS: usize = 2000;

/// So often Firefox may stop in the middle of an import before Doma gives up.
pub const ROUNDS: u32 = 3;

/// The checksum of a text or a file, taken from the bytes in memory and never from the disk.
pub fn checksum(bytes: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Everything that Doma keeps about Firefox, in `~/.config/mozilla/firefox/doma/`. Only add fields, with a default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Memory {
    pub version: u32,
    /// Grows by one with each write. A copy of it is in `~/.local/state/doma`. If this one is smaller, somebody has restored a backup, and then
    /// nobody knows what Firefox had: see [`Memory::forget_firefox`].
    pub number: u64,
    /// `A` for `firefox.toml`.
    pub agreed: Settings,
    /// The highest number that a container in `A` ever had. None is given out twice, because an earlier version still has the first one.
    pub last_container: u32,
    /// `A` for `firefox-bookmarks.toml`. `None`: there were never any.
    pub agreed_bookmarks: Option<Tree>,
    /// Each `firefox.toml` that needs no question. An older Doma had both files in one list, `texts`. Nobody reads that one any more, and the file that
    /// is there is known again after one look.
    pub settings_texts: Texts,
    /// Each `firefox-bookmarks.toml` that needs none. **Never the two together:** each file can be read as the other one and says something else then,
    /// such as that every bookmark is gone.
    pub bookmark_texts: Texts,
    /// What the owner has said no to. The same wish isn't asked about again before the next sign-in.
    pub refused: Option<Refused>,
    /// The switches at the last look.
    pub switches: Switches,
    /// The Firefox that takes part.
    pub firefox: Option<Chosen>,
    /// `C` and everything else about each Firefox that has taken part, by the name of its folder.
    pub seen: BTreeMap<String, Seen>,
    /// While somebody looks at an earlier version.
    pub visit: Option<Visit>,
}

impl Memory {
    /// The owner goes from the `firefox.toml` that is there `now` to this one of an earlier version, and has seen what that changes. So it counts without
    /// a question, unless a line in it is one that waits for an answer now: the owner hasn't seen that one as a change.
    pub fn goes_to(&mut self, now: &str, text: &str) {
        // With a line that this Doma doesn't know, a newer one could find something in there that nobody has seen.
        let Some(new) = crate::read(text).ok().filter(|new| new.is_whole) else {
            return;
        };
        let is_same = |(key, wish): (&Key, &Option<Value>)| {
            crate::value::is_like(new.known.settings.get(key), wish.as_ref())
        };
        let waits = || {
            crate::read(now).map_or(true, |now| {
                let open = crate::changes(&self.agreed, &now.known.settings);
                open.iter().any(is_same)
            })
        };
        if crate::is_silent(now) || self.settings_texts.knows(&checksum(now)) || !waits() {
            self.settings_texts.learn(checksum(text));
        }
    }

    /// Nobody knows any more what any Firefox had. The next look is a first contact, and takes nothing out of it.
    ///
    /// The number that says so is in an open file. So the profile gives no right back that somebody has just taken away in Firefox.
    pub fn forget_firefox(&mut self) {
        for seen in self.seen.values_mut() {
            seen.forgotten = seen.settings.take().or(seen.forgotten.take());
            seen.bookmarks = None;
        }
    }
}

/// [Checksums](checksum) of texts that Doma has written or that the owner has agreed to on this computer, the newest last. Everything in such a text
/// counts without a question.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Texts(VecDeque<String>);

impl Texts {
    /// Whether a text needs no question.
    pub fn knows(&self, checksum: &str) -> bool {
        self.0.iter().any(|known| known == checksum)
    }

    /// Only if nothing in it waits for an answer.
    pub fn learn(&mut self, checksum: String) {
        self.0.retain(|known| *known != checksum);
        self.0.push_back(checksum);
        while self.0.len() > TEXTS {
            self.0.pop_front();
        }
    }
}

/// Both [switches](crate::Switch) below `[firefox]` in `firefox.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Switches {
    pub settings: bool,
    pub bookmarks: bool,
}

impl Default for Switches {
    fn default() -> Switches {
        Switches {
            settings: true,
            bookmarks: true,
        }
    }
}

/// Neither, one, or both of the two files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Which {
    pub settings: bool,
    pub bookmarks: bool,
}

/// What the owner has said no to, or hasn't answered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Refused {
    /// [`Sight::sign_in`] at that time.
    pub sign_in: String,
    /// The wishes and not the text, or one more space would be asked about again.
    pub settings: Changes,
    pub bookmarks: Option<Tree>,
    /// The switches that somebody wanted to turn on.
    pub turns_on: Which,
}

/// Which folder below `firefox/` it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Chosen {
    /// Its name, such as `7u5t2la1.default`.
    pub folder: String,
    /// `StoreID` in `profiles.ini`, the same for all profiles of Firefox's own menu. While it is the same, another `Default=1` isn't followed.
    pub store: Option<String>,
}

/// What Doma knows about one Firefox.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Seen {
    /// `C`. `None`: nobody has looked at it yet, or nobody knows any more. Then the next look is a first contact.
    pub settings: Option<Settings>,
    /// What couldn't be read at any look so far, or has begun anew: there is no `C` for it. Its first contact is still to come.
    pub unseen: Unknown,
    /// `C` from before [nobody knew any more](Memory::forget_firefox), until the first contact is over.
    pub forgotten: Option<Settings>,
    /// `C` for bookmarks, [as the profile has them](Tree::for_profile).
    pub bookmarks: Option<Tree>,
    /// When its bookmark database was made. If it is another one, Firefox has restored a backup, and there is no `C` for bookmarks.
    pub bookmarks_made: i64,
    /// `browser.migration.version`, the last number of a container, and so on.
    pub facts: Facts,
    /// Written after [this start](FirefoxNow::start), and Firefox hasn't saved it since. If one of these is absent then, this Firefox doesn't take
    /// it.
    pub unstarted: BTreeMap<Key, Option<u64>>,
    /// What `A` says and this Firefox doesn't take. Written again only if it is another wish.
    pub not_here: Changes,
    /// Wishes that didn't work. They are tried again after another start.
    pub failed: BTreeMap<Key, Failed>,
    /// Extensions that are turned off because the profile doesn't have them any more. As long as one is off, it is no change.
    pub parked: BTreeSet<String>,
    /// Extensions that Doma has put there and that Firefox hasn't taken in yet, with what was written about them.
    pub arriving: BTreeMap<String, Extension>,
    /// Containers that Firefox has and the profile hasn't any more: the number in this Firefox, and the one that the profile had for it. Doma removes
    /// none.
    pub own_containers: BTreeMap<u32, u32>,
    /// From the number of a container in the profile to its number here, where they differ.
    pub numbers: BTreeMap<u32, u32>,
    /// Size, time and inode of each file at the last look.
    pub files: BTreeMap<String, Stamp>,
    /// A step that has begun. If it is still there at the start, somebody has to finish it or take it back.
    pub step: Option<Step>,
    /// Bookmarks that are on their way into Firefox.
    pub import: Option<Import>,
    /// The last step that was done, as a [`checksum`]. The same one again without another start wouldn't help and would never end, because each
    /// step wakes the service.
    pub done: Option<String>,
}

/// If none of these has changed, nobody has written the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Stamp {
    pub size: u64,
    /// Nanoseconds since 1970.
    pub changed: i64,
    pub inode: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Failed {
    /// `None`: this key has to go.
    pub wish: Option<Value>,
    /// [The start](FirefoxNow::start) after which it was tried last.
    pub start: Option<u64>,
}

/// Written down before the first file is touched.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Step {
    pub plan: Plan,
    /// [The last start](FirefoxNow::start) before it. After another one, nothing that is ready fits any more.
    pub start: Option<u64>,
    /// Files that are ready beside the old ones: the name of the file, and the [`checksum`] of what is ready. Once the first one is in its place,
    /// the others have to follow, because half of a step is worse than none.
    pub ready: BTreeMap<String, String>,
    /// [`Seen::import`] from before. If the step is taken back, that file is still the one that Firefox takes.
    pub import: Option<Import>,
}

/// An import of bookmarks that Firefox does at its next start. Kept until its last piece was seen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Import {
    /// What was written, with the dates in it, and with what the profile leaves out.
    pub tree: Tree,
    /// `lastModified` of "Mobile Bookmarks" at that time. While it is the same, Firefox has erased nothing. `None`: a new Firefox has none.
    pub before: Option<i64>,
    /// How often it was written. Up to [`ROUNDS`].
    pub rounds: u32,
    /// All of it has arrived, and only the lines in `prefs.js` still have to go.
    pub is_whole: bool,
    /// [`BookmarksNow::mobile_changed`] when somebody has found half of it. While it is the same, that half is what Firefox had at the last look,
    /// and a person can delete something in there.
    pub half: Option<i64>,
    /// An import before this one has erased something and never got to its end. So Firefox has only a part of everything, whatever this one does, until
    /// its last piece was seen.
    pub is_half: bool,
    /// Firefox was opened while Doma put this file in the place of another one, so nobody knows which of the two it took.
    pub is_unsure: bool,
}

/// A visit to an earlier version. During it, nothing is written into the profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Visit {
    /// `A` from before.
    pub agreed: Settings,
    /// What the visit has changed. At the return, today's profile counts for these, and a click in Firefox for all others. If the owner keeps that
    /// version, a click counts for these, too.
    pub changed: BTreeSet<Key>,
    /// What somebody has clicked in the meantime. It counts at the return, also if it is back to what it was: in between, the profile can have wanted
    /// something else.
    pub clicked: BTreeSet<Key>,
}

/// Facts about a Firefox that are no choice, but that a rule needs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Facts {
    /// `browser.migration.version`. Another one than at the last look: a new Firefox has rewritten
    /// [some settings](crate::list::REWRITTEN_BY_UPDATES) and the toolbar by itself.
    pub migration: Option<i64>,
    /// The highest number that a container ever had. If it is lower than before, an older Firefox has made the file anew, and there is no `C` for
    /// containers.
    pub last_container: Option<u32>,
    /// Extensions with an entry that Firefox hasn't taken in yet, or that somebody is removing. They aren't in [`Known`].
    pub arriving: BTreeSet<String>,
    /// The engines that this Firefox brings, by their ID. Only these can become the default without a click there.
    pub engines: BTreeSet<String>,
    /// What an extension controls, so that nobody can say what the owner wants there: the key, and the ID of the extension.
    pub controlled: BTreeMap<Key, String>,
    pub sync: Sync,
}

/// What Firefox Sync takes along.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Sync {
    pub bookmarks: bool,
    pub extensions: bool,
    pub settings: bool,
}

/// What one look gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sight {
    pub switches: Switches,
    pub settings: FileNow<Known>,
    pub bookmarks: FileNow<Tree>,
    /// `None`: there is none that takes part. The files are compared nevertheless, so that everything is agreed to when one comes.
    pub firefox: Option<FirefoxNow>,
    /// Another one after each sign-in.
    pub sign_in: String,
    /// The owner looks at an earlier version.
    pub is_visit: bool,
}

/// A file of the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileNow<T> {
    /// There is none, or nothing in it: [`is_silent`](crate::is_silent) for `firefox.toml`, and [`is_blank`](crate::is_blank) for the bookmarks.
    /// **It says nothing.**
    Silent,
    /// It can't be read. It stays as it is, and nothing moves.
    Broken,
    Says {
        what: T,
        /// Of the text that was read.
        checksum: String,
        /// Some version has this file already. Until then, nothing in it commits itself.
        is_in_a_version: bool,
        /// Each line in it counts. Otherwise a newer Doma could find a wish in there that nobody has agreed to, so the text is never
        /// [learned](Memory::learn).
        is_whole: bool,
    },
}

/// What Firefox has now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FirefoxNow {
    /// The name of its folder: the key in [`Memory::seen`].
    pub folder: String,
    /// Somebody holds its lock. Then nothing can be written.
    pub is_running: bool,
    /// Another number after each start of Firefox, such as the time of its link `lock`, which each start makes anew. `None`: it was never open.
    pub start: Option<u64>,
    /// `F`.
    pub known: Known,
    /// `F` for bookmarks. `None`: nobody has looked, because Firefox runs, or they can't be read. Then they don't move.
    pub bookmarks: Option<BookmarksNow>,
    pub facts: Facts,
    /// Size, time and inode of the files that were read for this.
    pub files: BTreeMap<String, Stamp>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct BookmarksNow {
    /// All of it, [tidy](Tree::tidy), but not yet [for the profile](Tree::for_profile).
    pub tree: Tree,
    /// `dateAdded` of the root: when the database was made.
    pub made: i64,
    /// `lastModified` of "Mobile Bookmarks", for [`Import::before`].
    pub mobile_changed: i64,
    /// Somebody has bookmarks in there. An import would delete them.
    pub has_mobile: bool,
    /// Something in it would get lost in an import: an address that Firefox can't read, a tag with a comma.
    pub cant_be_carried: bool,
    /// `browser.places.importBookmarksHTML` is on: the import comes at the next start, or somebody else wants one.
    pub import_waits: bool,
    /// `browser.bookmarks.autoExportHTML` is on. It writes over the file for an import.
    pub exports: bool,
}

/// What comes of a look. The service does it from the top to the bottom, and each step is on the disk before the next. If a file can't be written,
/// it stops there, and the next look finds the same again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Decision {
    /// The old `A` and the old `C`, and what the new texts will be. If the computer stops before both files are written, the next look finds the same
    /// clicks again. If it stops after that, the text that is there now is known, so all of it counts. Nothing has to be saved here if neither file
    /// changes.
    pub first: Memory,
    /// For `firefox.toml`.
    pub settings: Changes,
    /// The whole tree for `firefox-bookmarks.toml`. `None`: it stays as it is.
    pub bookmarks: Option<Tree>,
    /// The change in the file commits itself, as a click in a window of Doma does. Not if much is gone at once, and not before the file is in a
    /// version.
    pub commits_itself: Which,
    /// Everything in the new text counts, so it needs no question later. The service [learns it](Decision::wrote_settings) before it writes the
    /// file. Not while something in it waits for an answer.
    pub is_agreed: Which,
    /// With the new `A` and the new `C`. The files of Firefox that were read have to be on the disk before.
    pub then: Memory,
    pub question: Option<Question>,
    /// What waits for Firefox to close, or can go there now.
    pub plan: Option<Plan>,
    /// For **Your changes**.
    pub says: Vec<Sentence>,
}

/// One question about everything that opens something.
///
/// - **Yes** agrees to exactly this, for each key that the file still says the same about.
/// - **No** takes only these keys back, in the text as it is by then.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Question {
    /// From `A` to `W`, only what waits for the answer. Also what opens nothing by itself but goes with something that does.
    pub settings: Changes,
    /// `W` for bookmarks.
    pub bookmarks: Option<Tree>,
    /// A switch in `firefox.toml` that is on now and was off. It puts private things into an open file, so nothing happens before a yes.
    pub turns_on: Which,
    /// Those whose names the service has to get from addons.mozilla.org before anybody is asked, by their IDs.
    pub extensions: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// Nobody has answered: the window was closed, it crashed, or too many questions wait. Nothing changes, and it is asked again after the next
    /// sign-in.
    Nobody,
}

/// What gets into Firefox while it is closed. All of it is in `A`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Plan {
    /// Only these. The numbers of containers are those of this Firefox. `None` for an extension that isn't in [`Plan::park`]: it hasn't arrived
    /// yet and isn't wanted any more, so its entry goes, and its file with it.
    pub changes: Changes,
    /// What this Firefox has to have afterwards, for what depends on something else, such as the parts of tracking protection.
    pub whole: Settings,
    /// Extensions that are turned off and kept, instead of removed.
    pub park: BTreeSet<String>,
    /// Extensions whose file has to come from addons.mozilla.org first. The step waits for none of them.
    pub get: BTreeSet<String>,
    /// The whole tree for an import, with what the profile leaves out.
    pub bookmarks: Option<Tree>,
    /// An import that was prepared isn't wanted any more, or it is done. Its lines in `prefs.js` go, or the next start erases everything once more.
    pub ends_import: bool,
    /// Numbers of containers that are given out with this step, for [`Seen::numbers`].
    pub numbers: BTreeMap<u32, u32>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
            && self.park.is_empty()
            && self.bookmarks.is_none()
            && !self.ends_import
    }
}

/// The same things in the same order. Those that are gone don't count, and neither do new ones at the end.
fn is_same_order<T: Ord>(old: &[T], new: &[T]) -> bool {
    let there: BTreeSet<&T> = new.iter().collect();
    let common: Vec<&T> = old.iter().filter(|one| there.contains(one)).collect();
    new.iter().take(common.len()).eq(common)
}

#[cfg(test)]
mod tests;
