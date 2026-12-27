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
//! that has no profile yet: Firefox makes the one seconds before the other, and this is quicker than another start of itself.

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

/// How long a folder may be there before its first profile, also on a slow computer.
const FIRST: Duration = Duration::from_secs(60);

/// Where Firefox may have its profiles: in new homes, and in those from before Firefox 147.
pub fn places(home: &Path, config: Option<PathBuf>) -> [PathBuf; 2] {
    let config = config.filter(|folder| folder.is_absolute());
    let config = config.unwrap_or_else(|| home.join(".config"));
    [
        config.join("mozilla/firefox"),
        home.join(".mozilla/firefox"),
    ]
}

/// Gives all profiles in these places the style sheets from the folder `sheets`, also those that come until nothing has
/// happened for as long as `quiet`, or for a minute if a place is still without any.
pub fn keep_dressing(places: &[PathBuf], sheets: &Path, quiet: Duration) {
    let mut dresser = Dresser {
        sheets,
        said: BTreeSet::new(),
    };
    let watch = Watch::new().inspect_err(|e| tracing::warn!("new profiles aren't noticed: {e}"));
    loop {
        // Before looking, so that nothing gets lost between the two.
        let there = watch.as_ref().map_or(0, |watch| watch.follow(places));
        let mut patience = quiet;
        for place in places {
            if !dresser.dress_all(place) && place.is_dir() {
                patience = FIRST;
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
    /// The log has each sentence once.
    said: BTreeSet<String>,
}

impl Dresser<'_> {
    /// Whether there are any.
    fn dress_all(&mut self, place: &Path) -> bool {
        let (profiles, problems) = profiles::in_place(place);
        let are_any = !profiles.is_empty();
        for problem in problems {
            self.say(problem);
        }
        for profile in profiles {
            self.dress(&profile);
        }
        are_any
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
