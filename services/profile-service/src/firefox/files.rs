//! What Firefox has now, read from its files. This service only opens them. What is in them, `doma-firefox-reader` finds out, which has no rights.
//!
//! **Whatever can't be read is unknown, and never "not there".** A file is left out only if there is none. A link, a file that is refused and one that
//! changes all the time end the look at this Firefox.

use super::folder::{Folder, stamp_of};
use super::lock::{self, State};
use super::who::Target;
use doma_firefox::look::{BookmarksNow, FirefoxNow, Seen, Stamp};
use doma_firefox::{Known, Part};
use doma_firefox_files::reader::{self, Open};
use doma_firefox_files::{File as Kind, Found, Place, Trouble, profiles_ini};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, ErrorKind};
use std::sync::{Mutex, PoisonError};

pub(super) type Stamps = BTreeMap<Kind, Stamp>;

/// So often Firefox may write while somebody reads.
const TRIES: usize = 5;

const BOOKMARKS: [Kind; 3] = [Kind::Bookmarks, Kind::BookmarksLog, Kind::Prefs];

/// What was read last, so that files that nobody has written since aren't read again.
#[derive(Debug, Default)]
pub struct Last {
    one: Mutex<OfOne>,
    /// Whether nobody has anything of their own in the profile with this path, and how its files were.
    fresh: Mutex<Option<(String, Stamps, bool)>>,
}

#[derive(Debug, Default)]
struct OfOne {
    place: Place,
    settings: Option<(Stamps, Found)>,
    bookmarks: Option<(Stamps, BookmarksNow)>,
}

/// What a look at one Firefox gives.
#[derive(Debug)]
pub enum Got {
    Now(Box<FirefoxNow>),
    /// A newer Firefox had it open last. Nobody knows what is in its files, and the one that is installed doesn't open it.
    Newer,
    /// Somebody else looks after it, such as Home Manager with its links.
    Alone,
    /// Firefox writes all the time, or a part of Doma is missing. Nothing moves, and the next look tries again.
    NotNow(Trouble),
}

fn open(folder: &Folder, kinds: &[Kind]) -> io::Result<BTreeMap<Kind, (File, Stamp)>> {
    let mut open = BTreeMap::new();
    for kind in kinds {
        if let Some(file) = folder.open(kind.name())? {
            open.insert(*kind, file);
        }
    }
    Ok(open)
}

/// How the files are now, without opening them.
pub(super) fn stamps(folder: &Folder, kinds: &[Kind]) -> io::Result<Stamps> {
    let mut stamps = Stamps::new();
    for kind in kinds {
        if let Some(about) = folder.stat(kind.name())? {
            stamps.insert(*kind, stamp_of(&about));
        }
    }
    Ok(stamps)
}

/// Has the files read while nobody writes into them. Most of them are replaced as a whole, but Firefox writes into its databases, and one thing can be
/// in two files.
pub(super) fn steady<T>(
    folder: &Folder,
    kinds: &[Kind],
    read: impl Fn(&Open<'_>) -> Result<T, Trouble>,
) -> io::Result<Result<(T, Stamps), Trouble>> {
    for _ in 0..TRIES {
        let open = open(folder, kinds)?;
        let before: Stamps = open.iter().map(|(kind, (_, one))| (*kind, *one)).collect();
        let files = open.iter().map(|(kind, (file, _))| (*kind, file)).collect();
        let got = read(&files);
        if stamps(folder, kinds)? == before {
            return Ok(got.map(|got| (got, before)));
        }
    }
    Ok(Err(Trouble::Busy))
}

/// Waits until these files are on the disk as they were read.
pub(super) fn sync(folder: &Folder, names: impl Iterator<Item = String>) -> io::Result<()> {
    for name in names {
        if let Some((file, _)) = folder.open(&name)? {
            file.sync_all()?;
        }
    }
    Ok(())
}

impl Last {
    /// Whether the settings are as they were read last.
    pub fn is_same(&self, folder: &Folder) -> io::Result<bool> {
        let there = stamps(folder, &Kind::SETTINGS)?;
        let last = self.one.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(last
            .settings
            .as_ref()
            .is_some_and(|(files, _)| *files == there))
    }

    /// Whether nobody has anything of their own in a profile that doesn't take part, see [`profiles_ini::is_fresh`].
    pub fn is_fresh(&self, folder: &Folder, place: &Place) -> io::Result<bool> {
        let kinds = Kind::SETTINGS.into_iter().chain(BOOKMARKS);
        let there = stamps(folder, &kinds.collect::<Vec<_>>())?;
        let mut last = self.fresh.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((of, known, is_fresh)) = &*last
            && (of, known) == (&place.folder, &there)
        {
            return Ok(*is_fresh);
        }
        let found = steady(folder, &Kind::SETTINGS, |files| reader::look(files, place))?;
        let Ok((found, _)) = found else {
            return Ok(false);
        };
        let (bookmarks, _) = OfOne::default().bookmarks(folder)?;
        let is_fresh = profiles_ini::is_fresh(&found.known, bookmarks.as_ref());
        *last = Some((place.folder.clone(), there, is_fresh));
        Ok(is_fresh)
    }

    /// `place` is where this Firefox thinks that it is. `seen` is what Doma knows about it.
    pub fn look(
        &self,
        target: &Target,
        place: &Place,
        state: &State,
        seen: Option<&Seen>,
        with_bookmarks: bool,
    ) -> io::Result<Got> {
        match self.now(target, place, state, seen, with_bookmarks) {
            Err(error) if error.kind() == ErrorKind::InvalidData => {
                tracing::debug!("Firefox is left alone: {error}");
                Ok(Got::Alone)
            }
            got => got,
        }
    }

    fn now(
        &self,
        target: &Target,
        place: &Place,
        state: &State,
        seen: Option<&Seen>,
        with_bookmarks: bool,
    ) -> io::Result<Got> {
        let folder = &target.folder;
        let mut last = self.one.lock().unwrap_or_else(PoisonError::into_inner);
        if last.place != *place {
            *last = OfOne {
                place: place.clone(),
                ..OfOne::default()
            };
        }
        let start = lock::start(folder)?;
        let there = stamps(folder, &Kind::SETTINGS)?;
        let known = last.settings.as_ref().filter(|(known, _)| *known == there);
        let (files, found) = match known {
            Some(known) => known.clone(),
            None => match steady(folder, &Kind::SETTINGS, |files| reader::look(files, place))? {
                Ok((found, files)) => {
                    last.settings = Some((files.clone(), found.clone()));
                    (files, found)
                }
                Err(why @ (Trouble::Busy | Trouble::NoReader)) => return Ok(Got::NotNow(why)),
                // It has ended without a word, or one of them is too large.
                Err(_) => {
                    let mut nothing = Found::default();
                    for part in Part::SETTINGS {
                        nothing.known.add(Known::unknown(part));
                    }
                    (there, nothing)
                }
            },
        };
        let own = &target.place.version;
        if found
            .last_version
            .as_ref()
            .is_some_and(|last| profiles_ini::is_newer(last, own))
        {
            return Ok(Got::Newer);
        }
        let mut now = FirefoxNow {
            folder: target.chosen.folder.clone(),
            is_running: !state.is_closed(),
            start,
            known: found.known,
            facts: found.facts,
            ..FirefoxNow::default()
        };
        let mut all = files;
        // Right after an import, before somebody changes the bookmarks that tell whether all of them have come.
        let has_imported = || seen.is_some_and(|seen| seen.import.is_some()) && !found.import_waits;
        if with_bookmarks || has_imported() {
            let (bookmarks, files) = last.bookmarks(folder)?;
            now.bookmarks = bookmarks;
            for (kind, stamp) in files {
                all.entry(kind).or_insert(stamp);
            }
            if start.is_none() && !all.contains_key(&Kind::Bookmarks) {
                // It makes them at its first start. Until then, only Doma has put something there.
                now.bookmarks = Some(BookmarksNow {
                    import_waits: seen.is_some_and(|seen| seen.import.is_some()),
                    ..BookmarksNow::default()
                });
            }
        }
        let all = all.into_iter();
        now.files = all.map(|(kind, one)| (kind.name().into(), one)).collect();
        Ok(Got::Now(Box::new(now)))
    }
}

impl OfOne {
    /// Firefox goes on writing meanwhile. The reader sees to it that what it reads is from one moment.
    fn bookmarks(&mut self, folder: &Folder) -> io::Result<(Option<BookmarksNow>, Stamps)> {
        let there = stamps(folder, &BOOKMARKS)?;
        if let Some((files, now)) = &self.bookmarks
            && *files == there
        {
            return Ok((Some(now.clone()), there));
        }
        let open = open(folder, &BOOKMARKS)?;
        if !open.contains_key(&Kind::Bookmarks) {
            return Ok((None, there));
        }
        let files = open.iter().map(|(kind, (file, _))| (*kind, file)).collect();
        match reader::bookmarks(&files) {
            Ok(now) => {
                let files: Stamps = open.iter().map(|(kind, (_, one))| (*kind, *one)).collect();
                self.bookmarks = Some((files.clone(), now.clone()));
                Ok((Some(now), files))
            }
            Err(why) => {
                tracing::debug!("The bookmarks in Firefox can't be read: {why}");
                Ok((None, there))
            }
        }
    }
}
