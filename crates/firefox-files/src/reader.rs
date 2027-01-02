//! A program of its own for each look and each step, `doma-firefox-reader`. It gives up everything but memory and what is open before it looks at the
//! first byte, and then it ends. So a file that takes it over finds nothing else to take.
//!
//! ```text
//! the profile service                                        doma-firefox-reader
//! ───────────────────                                        ───────────────────
//! opens the files          ── a request, the open files ──▶  gives up everything
//! waits half a minute      ◀─ what was found, or new files ─ reads, and ends
//! ```
//!
//! The service doesn't believe what it says either: the settings go through [`Known::of`] once more.
//!
//! **What this program may do is in [`run`].** A module that needs another call of the kernel gets an error, and has to do without.

use crate::downloads::{self, Downloaded};
use crate::extensions::{self, Manifest, Offer};
use crate::prefs;
use crate::profiles_ini::{self, Profile};
use crate::{
    Contents, File, Found, Place, Prepared, Trouble, Wish, new_profile, places, post, whole,
};
use doma_firefox::look::BookmarksNow;
use doma_firefox::{Key, Known, limits};
use doma_limits::Call;
use rustix::process::{DumpableBehavior, Resource};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const NAME: &str = "doma-firefox-reader";

/// For all of it, from the start of the program to the last byte. A slow laptop with a large profile needs about a second.
const PATIENCE: Duration = Duration::from_secs(30);
/// All files in memory several times over.
const MEMORY: u64 = 2 << 30;

/// The program, and the words that it starts with. Only tests say something here.
static READER: OnceLock<(PathBuf, Vec<String>)> = OnceLock::new();

/// Files that are open for reading. One that isn't there is left out. Each is read from its start, so the same ones do for a look and for a step.
pub type Open<'a> = BTreeMap<File, &'a std::fs::File>;

/// What stands in for a file that is there, but too large or not to be read. Every module calls it damaged, so only its own part is unknown.
const UNREADABLE: &[u8] = b"\0";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Request {
    Look(Place),
    Prepare(Box<Wish>),
    NewProfile(Box<Wish>),
    Bookmarks,
    Address(Downloaded),
    Profiles,
    EndedInOrder,
    Offer,
    Manifest,
}

/// A request, and which of the open files is which.
#[derive(Debug, Serialize, Deserialize)]
struct Asked {
    request: Request,
    files: Vec<File>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Answer {
    Look(Box<Found>),
    Prepared {
        /// How long each of the files is that come behind this.
        files: Vec<(File, usize)>,
        forgets_extensions: bool,
        gone: BTreeSet<String>,
        left: BTreeSet<Key>,
    },
    Bookmarks(Box<BookmarksNow>),
    Address(Option<String>),
    Profiles(Vec<Profile>),
    EndedInOrder(bool),
    Offer(Offer),
    Manifest(Manifest),
    Trouble(Trouble),
}

/// What Firefox has now, from the [files with settings](File::SETTINGS).
pub fn look(files: &Open<'_>, place: &Place) -> Result<Found, Trouble> {
    match ask(Request::Look(place.clone()), files)? {
        (Answer::Look(mut found), _) => {
            let Known { settings, unknown } = found.known;
            found.known = Known::of(settings);
            found.known.unknown.add(unknown);
            let Known { settings, unknown } = &mut found.known;
            settings.retain(|key, _| !unknown.has(key));
            Ok(*found)
        }
        other => Err(trouble(&other.0)),
    }
}

/// New files for some wishes, from the same files.
pub fn prepare(files: &Open<'_>, wish: &Wish) -> Result<Prepared, Trouble> {
    let mut new = prepared(ask(Request::Prepare(Box::new(wish.clone())), files)?)?;
    // The service takes these files away, so nobody else may say which.
    let plan = &wish.plan;
    new.gone.retain(|id| {
        let is_unwanted = plan.changes.get(&Key::Extension(id.clone())) == Some(&None);
        is_unwanted && !plan.park.contains(id)
    });
    Ok(new)
}

/// The files of a Firefox profile that doesn't exist yet, without `profiles.ini`.
pub fn new_profile(wish: &Wish) -> Result<Prepared, Trouble> {
    prepared(ask(
        Request::NewProfile(Box::new(wish.clone())),
        &Open::new(),
    )?)
}

/// The bookmarks, from [`File::Bookmarks`], [`File::BookmarksLog`] and [`File::Prefs`], also while Firefox runs.
pub fn bookmarks(files: &Open<'_>) -> Result<BookmarksNow, Trouble> {
    match ask(Request::Bookmarks, files)? {
        (Answer::Bookmarks(mut now), _) => {
            now.tree.tidy();
            match now.tree.marks().len() > limits::BOOKMARKS {
                true => Err(Trouble::TooLarge),
                false => Ok(*now),
            }
        }
        other => Err(trouble(&other.0)),
    }
}

/// Where Firefox got a file from, by [`File::Bookmarks`] and [`File::BookmarksLog`], also while it runs. `None`: it doesn't know it.
pub fn address(files: &Open<'_>, asked: &Downloaded) -> Result<Option<String>, Trouble> {
    match ask(Request::Address(asked.clone()), files)? {
        (Answer::Address(address), _) => Ok(address),
        other => Err(trouble(&other.0)),
    }
}

pub fn profiles(file: &std::fs::File) -> Result<Vec<Profile>, Trouble> {
    match ask(Request::Profiles, &Open::from([(File::Profiles, file)]))? {
        (Answer::Profiles(profiles), _) => Ok(profiles),
        other => Err(trouble(&other.0)),
    }
}

/// Whether Firefox has written everything, from `sessionCheckpoints.json`.
pub fn ended_in_order(file: &std::fs::File) -> Result<bool, Trouble> {
    match ask(
        Request::EndedInOrder,
        &Open::from([(File::Checkpoints, file)]),
    )? {
        (Answer::EndedInOrder(is), _) => Ok(is),
        other => Err(trouble(&other.0)),
    }
}

/// What addons.mozilla.org has answered, from a file in memory.
pub fn offer(file: &std::fs::File) -> Result<Offer, Trouble> {
    match ask(Request::Offer, &Open::from([(File::Offer, file)]))? {
        (Answer::Offer(offer), _) => Ok(offer),
        other => Err(trouble(&other.0)),
    }
}

/// What an extension says about itself, from the file that came.
pub fn manifest(file: &std::fs::File) -> Result<Manifest, Trouble> {
    match ask(Request::Manifest, &Open::from([(File::Download, file)]))? {
        (Answer::Manifest(manifest), _) => Ok(manifest),
        other => Err(trouble(&other.0)),
    }
}

/// An answer to another question is as good as none.
fn trouble(answer: &Answer) -> Trouble {
    match answer {
        Answer::Trouble(why) => *why,
        _ => Trouble::NoReader,
    }
}

fn prepared((answer, mut bytes): (Answer, Vec<u8>)) -> Result<Prepared, Trouble> {
    let Answer::Prepared {
        files,
        forgets_extensions,
        gone,
        left,
    } = answer
    else {
        return Err(trouble(&answer));
    };
    let mut contents = Contents::new();
    // From the end, so that none has to be copied twice.
    for (file, long) in files.into_iter().rev() {
        let start = bytes.len().checked_sub(long).ok_or(Trouble::NoReader)?;
        contents.insert(file, bytes.split_off(start));
    }
    match bytes.is_empty() {
        true => Ok(Prepared {
            contents,
            forgets_extensions,
            gone,
            left,
        }),
        false => Err(Trouble::NoReader),
    }
}

fn ask(request: Request, files: &Open<'_>) -> Result<(Answer, Vec<u8>), Trouble> {
    let missing = |_| Trouble::NoReader;
    let mut command = match READER.get() {
        Some((program, words)) => {
            let mut command = Command::new(program);
            command.args(words);
            command
        }
        None => Command::new(
            doma_beside::program()
                .map_err(missing)?
                .with_file_name(NAME),
        ),
    };
    let (own, its) = UnixStream::pair().map_err(missing)?;
    command
        .env_clear()
        .stdin(OwnedFd::from(its))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let end = Some(Instant::now() + PATIENCE);
    let mut reader = command.spawn().map_err(missing)?;
    // Its end of the socket is only there now, so ours hears it when it ends.
    drop(command);
    let asked = Asked {
        request,
        files: files.keys().copied().collect(),
    };
    let answer = || -> io::Result<(Answer, Vec<u8>)> {
        let open: Vec<_> = files.values().map(|file| file.as_fd()).collect();
        post::send(&own, &asked, &[], &open, end)?;
        let got = post::receive(&own, end)?.ok_or(io::ErrorKind::UnexpectedEof)?;
        Ok((got.message, got.files))
    };
    let answer = answer();
    let _ = reader.kill();
    let _ = reader.wait();
    // It ends without a word if a file is too much for it.
    answer.map_err(|_| Trouble::Damaged)
}

/// The whole program.
pub fn run() -> ExitCode {
    let done = || -> io::Result<()> {
        doma_limits::inherit_nothing()?;
        // Another program of the owner could look into it otherwise.
        rustix::process::set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
        let service = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
        // The service ends this program if it takes too long.
        let Some(asked) = post::receive::<Asked>(&service, None)? else {
            return Ok(());
        };
        doma_limits::at_most(&[
            (Resource::As, MEMORY),
            (Resource::Cpu, PATIENCE.as_secs()),
            (Resource::Core, 0),
        ])?;
        doma_limits::only(&[
            // The answer goes out with it. Never to an address, which would be the fifth of what it gets.
            Call::Without(libc::SYS_sendto, 4),
            // The files, wherever somebody has left their positions. For the bookmarks only some pages of one that Firefox writes into, whether it
            // has done so meanwhile, and a moment of rest.
            Call::Any(libc::SYS_pread64),
            Call::Any(libc::SYS_fstat),
            Call::Any(libc::SYS_clock_nanosleep),
        ])?;
        let Asked { request, files } = asked.message;
        let (answer, contents) = match answer(request, named(files, asked.open)?) {
            Ok(done) => done,
            Err(why) => (Answer::Trouble(why), Contents::new()),
        };
        let files: Vec<&[u8]> = contents.values().map(Vec::as_slice).collect();
        post::send(&service, &answer, &files, &[], None)
    };
    match done() {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

/// Each file with its name. One without an open file would look as if it weren't there, and then everything in it as if somebody had taken it away.
fn named(files: Vec<File>, open: Vec<OwnedFd>) -> io::Result<BTreeMap<File, std::fs::File>> {
    if files.len() != open.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let open = open.into_iter().map(std::fs::File::from);
    Ok(files.into_iter().zip(open).collect())
}

fn answer(
    request: Request,
    mut open: BTreeMap<File, std::fs::File>,
) -> Result<(Answer, Contents), Trouble> {
    let nothing = |answer: Answer| Ok((answer, Contents::new()));
    let given = |prepared: Prepared| {
        let long = |(file, bytes): (&File, &Vec<u8>)| (*file, bytes.len());
        let answer = Answer::Prepared {
            files: prepared.contents.iter().map(long).collect(),
            forgets_extensions: prepared.forgets_extensions,
            gone: prepared.gone,
            left: prepared.left,
        };
        Ok((answer, prepared.contents))
    };
    match request {
        Request::Look(place) => nothing(Answer::Look(Box::new(whole::read(&all(open), &place)))),
        Request::Prepare(wish) => given(whole::prepare(&all(open), &wish)?),
        Request::NewProfile(wish) => given(new_profile::make(&wish)?),
        Request::Bookmarks => {
            let lines = open.remove(&File::Prefs);
            let lines = lines.map(|file| bytes(File::Prefs, file)).transpose()?;
            let lines = prefs::parse(lines.as_deref())?;
            let file = open.get(&File::Bookmarks).ok_or(Trouble::Damaged)?;
            let now = places::read(file, open.get(&File::BookmarksLog), &lines)?;
            nothing(Answer::Bookmarks(Box::new(now)))
        }
        Request::Address(asked) => {
            let file = open.get(&File::Bookmarks).ok_or(Trouble::Damaged)?;
            let log = open.get(&File::BookmarksLog);
            nothing(Answer::Address(downloads::address(file, log, &asked)?))
        }
        Request::Profiles => {
            let file = one(open, File::Profiles)?;
            nothing(Answer::Profiles(profiles_ini::read(&file)?))
        }
        Request::EndedInOrder => {
            let file = one(open, File::Checkpoints)?;
            nothing(Answer::EndedInOrder(whole::ended_in_order(&file)))
        }
        Request::Offer => {
            let file = one(open, File::Offer)?;
            nothing(Answer::Offer(extensions::offer(&file)?))
        }
        Request::Manifest => {
            let file = one(open, File::Download)?;
            nothing(Answer::Manifest(extensions::manifest(&file)?))
        }
    }
}

/// Every file, whole. One that is too large says nothing about the others.
fn all(open: BTreeMap<File, std::fs::File>) -> Contents {
    // Nobody reads all of the history.
    let small = open
        .into_iter()
        .filter(|(file, _)| file.most() < usize::MAX);
    let read = small.map(|(file, open)| {
        let bytes = bytes(file, open).unwrap_or_else(|_| UNREADABLE.to_vec());
        (file, bytes)
    });
    let mut contents: Contents = read.collect();
    // A `-wal` that is so short counts for none at all, and then the zoom would be an old one.
    if contents.get(&File::ZoomLog).map(Vec::as_slice) == Some(UNREADABLE) {
        contents.insert(File::Zoom, UNREADABLE.to_vec());
    }
    contents
}

fn one(mut open: BTreeMap<File, std::fs::File>, file: File) -> Result<Vec<u8>, Trouble> {
    bytes(file, open.remove(&file).ok_or(Trouble::Damaged)?)
}

/// All of a file, unless it is too large. The service has the same file open and shares its position, so nobody asks for that.
fn bytes(file: File, open: std::fs::File) -> Result<Vec<u8>, Trouble> {
    let mut bytes = Vec::new();
    loop {
        let from = bytes.len();
        // Twice as much each time, from 64 KB on.
        bytes.resize(from + from.max(1 << 16), 0);
        let long = match open.read_at(&mut bytes[from..], from as u64) {
            Err(why) if why.kind() == io::ErrorKind::Interrupted => 0,
            Err(_) => return Err(Trouble::Damaged),
            Ok(0) => {
                bytes.truncate(from);
                return Ok(bytes);
            }
            Ok(long) => long,
        };
        bytes.truncate(from + long);
        if bytes.len() > file.most() {
            return Err(Trouble::TooLarge);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_firefox::Part;

    #[test]
    fn a_name_without_its_file_is_refused() {
        let file = || OwnedFd::from(tempfile::tempfile().unwrap());
        let names = vec![File::Prefs, File::Handlers];
        assert_eq!(named(names.clone(), vec![file(), file()]).unwrap().len(), 2);
        assert!(named(names.clone(), vec![file()]).is_err());
        assert!(named(names, vec![file(), file(), file()]).is_err());
    }

    /// Whatever stands in for it, nobody may take it for a file with nothing in it.
    #[test]
    fn a_file_that_nobody_can_read_takes_its_part_along() {
        let place = Place::default();
        for (file, part) in [
            (File::Prefs, Part::Preferences),
            (File::User, Part::Preferences),
            (File::Extensions, Part::Extensions),
            (File::ExtensionPreferences, Part::Extensions),
            (File::ExtensionSettings, Part::Extensions),
            (File::Search, Part::Search),
            (File::Containers, Part::Containers),
            (File::Handlers, Part::Kinds),
            (File::MenuBar, Part::MenuBar),
            (File::Sites, Part::Sites),
            (File::SitesJournal, Part::Sites),
            (File::Zoom, Part::Zoom),
            (File::ZoomLog, Part::Zoom),
        ] {
            // Open, but not for reading.
            let shut = std::fs::OpenOptions::new().write(true).open("/dev/null");
            let lines = tempfile::tempfile().unwrap();
            lines
                .write_all_at(b"// Mozilla User Preferences\n", 0)
                .unwrap();
            // If it is the same one, the last one counts.
            let files = [(File::Prefs, lines), (file, shut.unwrap())];
            let found = whole::read(&all(files.into()), &place);
            assert!(found.known.unknown.parts.contains(&part), "{file:?}");
        }
    }
}

/// For tests. They have no such program beside them, so a test program is its own reader.
#[doc(hidden)]
pub mod testing {
    use super::*;

    const MARK: &str = "--read-files-of-firefox";

    /// Has this test program read the files of its tests. `name` is that of a test in it that does nothing but call [`reader`], with its modules.
    pub fn read_here(name: &str) {
        let own = std::env::current_exe().expect("a test program has a path");
        let words = [
            "--exact",
            name,
            "--nocapture",
            "--test-threads=1",
            "--",
            MARK,
        ];
        let _ = READER.set((own, words.map(String::from).to_vec()));
    }

    /// Reads some files, if that is what this program was started for. In a test run it does nothing.
    pub fn reader() {
        if std::env::args().any(|word| word == MARK) {
            let done = run();
            std::process::exit(i32::from(done != ExitCode::SUCCESS));
        }
    }

    /// Names the program itself, for the tests of the package that has it.
    pub fn read_with(program: PathBuf) {
        let _ = READER.set((program, Vec::new()));
    }
}
