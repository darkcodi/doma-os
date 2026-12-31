//! Puts a link to each of Doma's two style sheets into every profile of Firefox (`nix/firefox` makes them, and
//! `nix/modules/firefox.nix` starts this).
//!
//! Firefox has no other place for them than the folder `chrome` of a profile. The links lead to addresses that stay the same,
//! so an update of Doma changes the look without coming here again.
//!
//! - **What the person has put there stays as it is,** a file or a link, also one that leads nowhere. An empty `userChrome.css`
//!   is enough to have Firefox's own window.
//! - **Nothing else in a profile is touched,** so Firefox can be running.
//! - **What is wrong with one profile is in the log,** and the others get their links.
//!
//! systemd starts this when something happens in a folder with profiles, but it doesn't look there until this has ended. So this
//! waits for more until nothing has happened for a second. Firefox writes its list in several steps.
//!
//! The very first window has the look only if the links are there a moment after its profile. So this waits longer in a folder
//! that has no profile yet, or whose profile has no folder: Firefox makes the one seconds before the other, and this is quicker
//! than another start of itself. The same goes for the folder around it. systemd starts this when that one comes, and wouldn't
//! notice what happens right after.

mod messenger;
mod profiles;
mod watch;

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::time::Duration;
use watch::Watch;

/// By the names that Firefox looks for: its own window, and its own pages.
pub const SHEETS: [&str; 2] = ["userChrome.css", "userContent.css"];

/// Where Firefox may have its profiles: in new homes, and in those from before Firefox 147.
pub fn places(home: &Path, config: Option<PathBuf>) -> Vec<PathBuf> {
    let config = config.filter(|folder| folder.is_absolute());
    let config = config.unwrap_or_else(|| home.join(".config"));
    let mut places = vec![
        config.join("mozilla/firefox"),
        home.join(".mozilla/firefox"),
    ];
    // Isolated, it has a home folder of its own (`services/room`).
    for room in profiles::ROOMS {
        let own = home.join(room);
        places.push(own.join(".config/mozilla/firefox"));
        places.push(own.join(".mozilla/firefox"));
    }
    places
}

/// Gives all profiles in these places the style sheets from the folder `sheets`, also those that come until nothing has
/// happened for as long as `quiet`, or `first` if a place is still without any. With `keys`, a home folder and a file, Firefox also finds the
/// messenger of Doma Keys, wherever it has a profile.
pub fn keep_dressing(
    places: &[PathBuf],
    sheets: &Path,
    keys: Option<(&Path, &Path)>,
    quiet: Duration,
    first: Duration,
) {
    let mut dresser = Dresser {
        sheets,
        keys,
        said: BTreeSet::new(),
    };
    let watch = Watch::new().inspect_err(|e| tracing::warn!("new profiles aren't noticed: {e}"));
    loop {
        // Before looking, so that nothing gets lost between the two.
        let there = watch.as_ref().map_or(0, |watch| watch.follow(places));
        let mut patience = quiet;
        for place in places {
            if !dresser.dress_all(place) && place.parent().is_some_and(Path::is_dir) {
                patience = first;
            }
        }
        let goes_on = watch.as_ref().is_ok_and(|watch| {
            there > 0 && (watch.something_happens(patience) || watch.follow(places) > there)
        });
        if !goes_on {
            return;
        }
    }
}

struct Dresser<'a> {
    sheets: &'a Path,
    keys: Option<(&'a Path, &'a Path)>,
    /// The log has each sentence once.
    said: BTreeSet<String>,
}

impl Dresser<'_> {
    /// Whether there are any, and all of them have their folder.
    fn dress_all(&mut self, place: &Path) -> bool {
        let (profiles, problems) = profiles::in_place(place);
        let mut are_there = !profiles.is_empty();
        for problem in problems {
            self.say(problem);
        }
        if are_there {
            self.link_keys(place);
        }
        for profile in profiles {
            are_there &= profile.is_dir();
            self.dress(&profile);
        }
        are_there
    }

    /// In the home folder that this place is in.
    fn link_keys(&mut self, place: &Path) {
        let Some((own, keys)) = self.keys else { return };
        let room = profiles::room(place);
        let home = room.unwrap_or(own);
        let name = home.display();
        match messenger::link(home, room.is_some(), keys) {
            Ok(messenger::Linked::New) => self.say(format!("Firefox in {name} finds Doma Keys")),
            Ok(messenger::Linked::WasThere) => {}
            Ok(messenger::Linked::IsTheirs) => self.say(format!(
                "Firefox in {name} has something else in place of Doma Keys, and it stays"
            )),
            Err(why) => self.say(format!("Firefox in {name} doesn't find Doma Keys: {why}")),
        }
    }

    fn dress(&mut self, profile: &Path) {
        let name = profile.display();
        // Firefox forgets no profile whose folder is gone, and makes some folders only later.
        let Ok(about) = fs::metadata(profile) else {
            return;
        };
        if !about.is_dir() {
            return self.say(format!("{name} is no folder"));
        }
        if about.uid() != rustix::process::geteuid().as_raw() {
            return self.say(format!("{name} belongs to somebody else"));
        }
        let chrome = profile.join("chrome");
        match fs::create_dir(&chrome) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => {
                return self.say(format!("{} can't be made: {e}", chrome.display()));
            }
            _ => {}
        }
        // A link leads to where somebody keeps style sheets of their own, and Doma has no business there.
        if !fs::symlink_metadata(&chrome).is_ok_and(|about| about.is_dir()) {
            return self.say(format!("{} is no folder, so it stays", chrome.display()));
        }
        for sheet in SHEETS {
            let (from, to) = (self.sheets.join(sheet), chrome.join(sheet));
            let name = to.display();
            // This never replaces anything, and writes nothing if the name is taken.
            match symlink(&from, &to) {
                Ok(()) => self.say(format!("{name} is Doma's")),
                Err(e) if e.kind() != ErrorKind::AlreadyExists => {
                    self.say(format!("{name} can't be made: {e}"));
                }
                Err(_) if fs::read_link(&to).is_ok_and(|found| found == from) => {}
                Err(_) => self.say(format!("{name} is the owner's own, so it stays")),
            }
        }
    }

    fn say(&mut self, sentence: String) {
        if !self.said.contains(&sentence) {
            tracing::info!("{sentence}");
            self.said.insert(sentence);
        }
    }
}
