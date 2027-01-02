//! Which Firefox takes part, and which of its profiles: the `firefox` from nixpkgs that the Start menu opens, in the home folder that it gets there,
//! with the profile that it opens if nobody says anything. All others are left alone.

use super::folder::Folder;
use crate::places::Places;
use crate::sets;
use doma_firefox::look::{Chosen, Memory, Stamp};
use doma_firefox_files::profiles_ini::{Choice, Profile, chosen};
use doma_firefox_files::{File as Kind, Trouble, reader};
use doma_guard::files::{Thing, room_home};
use doma_permissions::files::Here;
use doma_who::Fellow;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// How the Start menu, a room and the answers of the owner call it.
const APP: &str = "firefox";
const DESKTOP_FILE: &str = "share/applications/firefox.desktop";

/// Where it keeps its profiles. It takes the first one only if that is there already.
const OLD_PLACE: &str = ".mozilla/firefox";
const PLACE: &str = ".config/mozilla/firefox";

/// The Firefox that a service looks after.
#[derive(Debug, Clone)]
pub struct Theirs {
    /// The home folder with it.
    pub home: PathBuf,
    /// Where its extensions come from. Tests have another one.
    pub store: String,
}

impl Theirs {
    pub fn at(home: PathBuf) -> Theirs {
        Theirs {
            home,
            store: super::store::STORE.into(),
        }
    }
}

/// The Firefox of the owner, if this is the one service that looks after it: [`Places::firefox`]. The real one of their session, with
/// the usual profile. **The home folder is the one of the account,** because everybody can have systemd start this program with another one.
pub fn of_the_owner(places: &Places) -> Option<Theirs> {
    let me = rustix::process::getuid().as_raw();
    let home = doma_who::Reader::default().home_of(me)?;
    let own = i32::try_from(std::process::id()).ok()?;
    let is_real = matches!(
        doma_who::fellow(own, Some("doma-profile-service")),
        Fellow::Part | Fellow::Service
    );
    let is_usual = std::env::var_os("DOMA_SCREEN").is_none()
        && places.home == home
        && places.profile == home.join(".config/doma")
        && places.state == home.join(".local/state/doma");
    (is_real && is_usual).then(|| Theirs::at(home))
}

/// The Firefox behind the entry in the Start menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The home folder that it gets, below that of the owner. Empty if it is the same.
    pub home: String,
    /// Such as `162.0.2`.
    pub version: String,
}

/// `None`: there is none, or nobody can say how it starts.
pub fn installed(places: &Places) -> Option<Installed> {
    // The set of the owner stands before the system, as in `XDG_DATA_DIRS`.
    let set = sets::present(places).map(|set| set.path.join(DESKTOP_FILE));
    let in_set = set.filter(|file| file.exists());
    let in_system = || {
        let file = places.system.join("sw").join(DESKTOP_FILE);
        file.exists().then_some(file)
    };
    let needs_room = in_set.is_some();
    let file = in_set.or_else(in_system)?;
    let home = match needs_room && !uses_owner_home(places)? {
        true => room_home(APP),
        // A system app or a local Firefox still using its home from an older Doma.
        false => String::new(),
    };
    Some(Installed {
        home,
        version: version(&file)?,
    })
}

/// A local record from an older Doma. A list of Yes answers never selects another Firefox profile.
/// `None`: the answer is there, and nobody can read it.
fn uses_owner_home(places: &Places) -> Option<bool> {
    let own = places.own().ok()?.folder("permissions").ok()?;
    let Some(folder) = own else {
        return Some(false);
    };
    let here = Here::read(&folder.way()).ok()?;
    match here.apps.get(APP) {
        None => Some(false),
        Some(answers) => answers.as_ref().map(|app| app.everything),
    }
}

/// From the package that the entry is from, which nobody but root can write.
fn version(desktop_file: &Path) -> Option<String> {
    let entry = desktop_file.canonicalize().ok()?;
    let package = entry.ancestors().nth(3)?;
    let about = std::fs::read_to_string(package.join("lib/firefox/application.ini")).ok()?;
    let mut lines = about.lines();
    let version = lines.find_map(|line| line.strip_prefix("Version="))?;
    Some(version.trim().into())
}

/// The one that takes part. Its folder is there and open.
#[derive(Debug)]
pub struct Target {
    pub chosen: Chosen,
    /// Firefox opens this one by now, and somebody has things of their own in there. See [`Choice::opens`].
    pub opens: Option<Chosen>,
    pub folder: Folder,
    pub place: Place,
}

/// The folder with all profiles.
#[derive(Debug)]
pub struct Place {
    /// The home folder of the owner.
    owner: Folder,
    /// The one that this Firefox sees as its own, below that of the owner. Empty if it is the same.
    home: String,
    /// Below that one.
    pub name: &'static str,
    /// Of the Firefox that is installed.
    pub version: String,
}

impl Place {
    fn below(&self, name: &str) -> String {
        match self.home.as_str() {
            "" => name.into(),
            home => format!("{home}/{name}"),
        }
    }

    /// `None`: it isn't there.
    pub fn folder(&self) -> io::Result<Option<Folder>> {
        self.owner.folder(&self.below(self.name))
    }

    pub fn make(&self) -> io::Result<Folder> {
        self.owner.make(&self.below(self.name))
    }

    /// Where Firefox keeps what it can make anew. `None`: it isn't there.
    pub fn cache(&self, profile: &str) -> io::Result<Option<Folder>> {
        let cache = format!(".cache/mozilla/firefox/{profile}/startupCache");
        self.owner.folder(&self.below(&cache))
    }

    /// The deepest folder on the way to the profiles that is there, and the name of the next one.
    pub fn as_far_as_there(&self) -> io::Result<(Folder, Option<String>)> {
        let mut folder = self.owner.again()?;
        for part in self.below(self.name).split('/') {
            match folder.folder(part)? {
                Some(next) => folder = next,
                None => return Ok((folder, Some(part.into()))),
            }
        }
        Ok((folder, None))
    }
}

#[derive(Debug)]
pub enum Found {
    /// There is no such Firefox.
    Nobody,
    /// Doma leaves it alone, and there is nothing to say about that: Home Manager looks after it, or nobody can say which profile it opens.
    Alone(Place),
    /// This Firefox was never open.
    Never(Place),
    Here(Box<Target>),
}

/// What `profiles.ini` said, and which one that was.
#[derive(Debug, Default)]
pub struct Profiles(Mutex<Option<(Stamp, Vec<Profile>)>>);

impl Profiles {
    fn read(&self, folder: &Folder) -> io::Result<Option<Vec<Profile>>> {
        let Some((file, stamp)) = folder.open(Kind::Profiles.name())? else {
            return Ok(None);
        };
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((known, profiles)) = &*last
            && *known == stamp
        {
            return Ok(Some(profiles.clone()));
        }
        let damaged = |why: Trouble| io::Error::new(ErrorKind::InvalidData, why);
        let profiles = reader::profiles(&file).map_err(damaged)?;
        *last = Some((stamp, profiles.clone()));
        Ok(Some(profiles))
    }
}

/// `owner`: the home folder of the owner. `memory` says which ones have taken part before. `is_fresh`: whether nobody has anything of their own in there.
pub fn find(
    owner: &Folder,
    installed: Option<&Installed>,
    profiles: &Profiles,
    memory: &Memory,
    is_fresh: &IsFresh<'_>,
) -> io::Result<Found> {
    let Some(installed) = installed else {
        return Ok(Found::Nobody);
    };
    let place = |name| -> io::Result<Place> {
        Ok(Place {
            owner: owner.again()?,
            home: installed.home.clone(),
            name,
            version: installed.version.clone(),
        })
    };
    let (old, new) = (place(OLD_PLACE)?, place(PLACE)?);
    let mut elsewhere = None;
    let place = match old.folder() {
        Ok(None) => new,
        Ok(Some(_)) => {
            elsewhere = Some(new);
            old
        }
        Err(error) if error.kind() == ErrorKind::InvalidData => return Ok(Found::Alone(old)),
        Err(error) => return Err(error),
    };
    match chosen_in(&place, elsewhere.as_ref(), profiles, memory, is_fresh) {
        Ok(In::Never) => Ok(Found::Never(place)),
        Ok(In::Nobody) => Ok(Found::Alone(place)),
        Ok(In::This(choice, folder)) => Ok(Found::Here(Box::new(Target {
            chosen: choice.takes_part,
            opens: choice.opens,
            folder,
            place,
        }))),
        // A link, as Home Manager makes them, a damaged list, or something that belongs to somebody else.
        Err(error) if error.kind() == ErrorKind::InvalidData => {
            tracing::debug!("Firefox is left alone: {error}");
            Ok(Found::Alone(place))
        }
        Err(error) => Err(error),
    }
}

/// Says it for the folder of a profile, by its name in this place.
pub type IsFresh<'a> = dyn Fn(&Place, &Folder, &str) -> bool + 'a;

/// What a folder with profiles has for this.
enum In {
    Never,
    Nobody,
    This(Choice, Folder),
}

/// `elsewhere`: the other place, where this Firefox doesn't look.
fn chosen_in(
    place: &Place,
    elsewhere: Option<&Place>,
    profiles: &Profiles,
    memory: &Memory,
    is_fresh: &IsFresh<'_>,
) -> io::Result<In> {
    let Some(folder) = place.folder()? else {
        return Ok(In::Never);
    };
    let Some(list) = profiles.read(&folder)? else {
        // It will begin anew here. What is in the other place is from another time, and nobody knows whether somebody misses it.
        let other = elsewhere.map(Place::folder).transpose()?.flatten();
        let has_others = other.map(|other| other.has(Kind::Profiles.name()));
        return Ok(match has_others.transpose()? {
            Some(true) => In::Nobody,
            _ => In::Never,
        });
    };
    let is_there = |name: &str| matches!(folder.folder(name), Ok(Some(_)));
    let is_fresh = |name: &str| match folder.folder(name) {
        Ok(Some(profile)) => is_fresh(place, &profile, name),
        _ => false,
    };
    let Some(choice) = chosen(&list, memory, is_there, is_fresh) else {
        return Ok(In::Nobody);
    };
    let name = &choice.takes_part.folder;
    // Every program may write a file with such a name.
    let is_open = Thing::of(APP).is_some_and(|thing| thing.leaves_open(name));
    Ok(match folder.folder(name)? {
        Some(profile) if !is_open => In::This(choice, profile),
        _ => In::Nobody,
    })
}
