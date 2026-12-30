//! What happens to the files: they are put away, an earlier version takes their place, and they come back. Runs with the rights of
//! the owner, as [`crate::look`] does.
//!
//! **Nothing is ever lost.** A file is copied and on the disk before it goes. If that fails, because the disk is full for example, it
//! stays in its folder under a name that nobody reads.

use crate::look::{Below, Content, Form, print, read};
use crate::settings::{self, Name};
use rustix::fs::{AtFlags, CWD, RenameFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Where it goes. This folder is always kept, and Explorer can show it.
pub const FOLDER: &str = ".local/state/doma/put-away";
/// The end of a name that nobody reads.
const AWAY: &str = ".put-away";

/// One file that is copied to [`FOLDER`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Save {
    pub path: Below,
    /// Its name in the folder.
    pub to: String,
}

/// What takes the place of something that goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Take {
    /// A whole file. `text` is what it said when somebody looked.
    File {
        path: Below,
        text: Option<String>,
        /// An earlier version, in hexadecimal digits, and who may do what with it.
        instead: Option<(String, u32)>,
    },
    /// It stays in its folder, under another name.
    Rename { path: Below },
    /// Settings with their earlier value, or without one.
    Settings {
        path: Below,
        format: settings::Format,
        changes: Vec<(Name, Option<Value>)>,
    },
}

/// Something comes back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Bring {
    pub path: Below,
    pub form: Form,
    /// Where it is now, below the home folder.
    pub from: Option<Below>,
    /// Its text must still have this checksum.
    pub text: Option<String>,
    pub mode: u32,
    /// The checksum of what is in its place, if Doma has put that there. Anything else is somebody's work and is saved first.
    pub older: Option<String>,
}

#[derive(Debug)]
pub struct Acts<'a> {
    pub home: &'a Path,
    pub git: &'a Path,
}

type Result<T> = std::result::Result<T, String>;

fn say(what: &str, path: &Path) -> impl Fn(io::Error) -> String {
    let what = format!("{what} {}", path.display());
    move |error| format!("{what}: {error}")
}

impl Acts<'_> {
    fn place(&self, path: &Below) -> Result<PathBuf> {
        let path = path.path().ok_or("That isn't a path in the home folder.")?;
        Ok(self.home.join(path))
    }

    fn folder(&self) -> Result<PathBuf> {
        let folder = self.home.join(FOLDER);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .map_err(say("Can't make", &folder))?;
        Ok(folder)
    }

    /// Copies a file. It is on the disk when this returns.
    pub fn save(&self, save: &Save) -> Result<Below> {
        let path = self.place(&save.path)?;
        let folder = self.folder()?;
        let to = folder.join(&save.to);
        // Never larger than what `look` takes for a file.
        let content = match read(&path) {
            Some(Content::Whole(bytes)) => bytes,
            // A link that leads nowhere, or into /dev. What it says is all there is.
            _ => fs::read_link(&path)
                .map_err(say("Can't read", &path))?
                .into_os_string()
                .into_vec(),
        };
        // Nobody can start it by accident.
        write(&to, &content, 0o600).map_err(say("Can't write", &to))?;
        Ok(Below::of(&Path::new(FOLDER).join(&save.to)))
    }

    /// Returns the new name of what stays in its folder.
    pub fn take(&self, take: &Take) -> Result<Option<Below>> {
        match take {
            Take::File {
                path,
                text,
                instead,
            } => {
                let place = self.place(path)?;
                if let Some(text) = text
                    && text_of(&place).as_ref() != Some(text)
                {
                    return Err(format!("{} has just changed.", place.display()));
                }
                match instead
                    .as_ref()
                    .and_then(|(text, mode)| Some((hex::decode(text).ok()?, mode)))
                {
                    // A link goes, and a file takes its place. What it leads to is somebody's work.
                    Some((text, mode)) => write(&place, &text, *mode & 0o777),
                    None => fs::remove_file(&place).and_then(|()| settle(&place)),
                }
                .map_err(say("Can't change", &place))?;
                Ok(None)
            }
            Take::Rename { path } => self.rename(path).map(Some),
            Take::Settings {
                path,
                format,
                changes,
            } => self.change(path, *format, changes).map(|()| None),
        }
    }

    fn change(
        &self,
        path: &Below,
        format: settings::Format,
        changes: &[(Name, Option<Value>)],
    ) -> Result<()> {
        // Through a link, as the program does that owns this file.
        let place = self.place(path)?;
        let place = fs::canonicalize(&place).unwrap_or(place);
        let text = match read(&place) {
            Some(Content::Whole(text)) => text,
            Some(Content::Large(_)) => return Err(format!("{} is too large.", place.display())),
            None => Vec::new(),
        };
        let mode = fs::metadata(&place).map_or(0o600, |about| about.permissions().mode());
        let folder = self.folder()?.join(format!(".work-{}", std::process::id()));
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .map_err(say("Can't make", &folder))?;
        let new = settings::change(format, &text, changes, self.git, &folder);
        let _ = fs::remove_dir_all(&folder);
        let new = new.map_err(say("Can't change", &place))?;
        write(&place, &new, mode & 0o777).map_err(say("Can't write", &place))
    }

    /// Works without any room on the disk, and with everything that has a name.
    fn rename(&self, path: &Below) -> Result<Below> {
        let place = self.place(path)?;
        for number in 1..1000 {
            let mut name = place.clone().into_os_string();
            name.push(AWAY);
            if number > 1 {
                name.push(format!("-{number}"));
            }
            let flags = RenameFlags::NOREPLACE;
            match rustix::fs::renameat_with(CWD, &place, CWD, &name, flags) {
                Ok(()) => {
                    let _ = settle(&place);
                    let name = Path::new(&name)
                        .strip_prefix(self.home)
                        .map_err(|_| "Gone")?;
                    return Ok(Below::of(name));
                }
                Err(rustix::io::Errno::EXIST) => {}
                Err(error) => return Err(say("Can't rename", &place)(error.into())),
            }
        }
        Err(format!(
            "{} has too many others beside it.",
            place.display()
        ))
    }

    /// Returns where something is now that was in its place.
    pub fn bring(&self, bring: &Bring) -> Result<Option<Below>> {
        let place = self.place(&bring.path)?;
        let from = bring
            .from
            .as_ref()
            .map(|from| self.place(from))
            .transpose()?;
        if let Some(folder) = place.parent() {
            fs::create_dir_all(folder).map_err(say("Can't make", folder))?;
        }
        // Its name stays free for it, or is made free, before anything else happens.
        let in_place = match fs::symlink_metadata(&place) {
            Ok(_) if bring.older.is_some() && text_of(&place) == bring.older => None,
            Ok(_) => Some(self.rename(&bring.path)?),
            Err(_) => None,
        };
        match &bring.form {
            Form::Link(to) => {
                let to = crate::look::decode(to).ok_or("That isn't a link.")?;
                let new = beside(&place);
                std::os::unix::fs::symlink(OsStr::from_bytes(&to), &new)
                    .and_then(|()| fs::rename(&new, &place))
                    .and_then(|()| settle(&place))
                    .map_err(say("Can't write", &place))?;
            }
            Form::File => {
                let from = from.ok_or("Nobody knows where it is.")?;
                let text = match read(&from) {
                    Some(Content::Whole(text)) => text,
                    _ => return Err(format!("{} isn't there any more.", from.display())),
                };
                // Any program of the owner can write there. What comes back is what was put away, or nothing.
                if bring.text.is_some() && Some(print(&[&text])) != bring.text {
                    return Err(format!(
                        "{} has changed since it was put away. Look at it, and put it back yourself.",
                        from.display()
                    ));
                }
                write(&place, &text, bring.mode & 0o777).map_err(say("Can't write", &place))?;
            }
            Form::Odd => {
                let from = from.ok_or("Nobody knows where it is.")?;
                fs::rename(&from, &place).map_err(say("Can't rename", &from))?;
            }
            Form::Setting(_) => return Err("A setting comes back into its file.".into()),
        }
        Ok(in_place)
    }

    /// Erases a copy that nobody needs any more, and nothing outside of [`FOLDER`].
    pub fn forget(&self, path: &Below) -> Result<()> {
        let place = self.place(path)?;
        if place.parent() != Some(&self.home.join(FOLDER)) {
            return Err("That isn't put away.".into());
        }
        match fs::remove_file(&place) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(say("Can't erase", &place)(error))
            }
            _ => Ok(()),
        }
    }
}

/// The checksum of a whole file. `None` for everything else.
pub fn text_of(path: &Path) -> Option<String> {
    match read(path)? {
        Content::Whole(text) => Some(print(&[&text])),
        Content::Large(_) => None,
    }
}

fn beside(path: &Path) -> PathBuf {
    let mut name = OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(format!(".doma-{}", std::process::id()));
    path.with_file_name(name)
}

/// Writes a file whole or not at all. A link in its place is replaced, and not followed.
fn write(path: &Path, text: &[u8], mode: u32) -> io::Result<()> {
    let new = beside(path);
    let _ = fs::remove_file(&new);
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(text)?;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.sync_all()?;
        fs::rename(&new, path)
    })();
    if result.is_err() {
        let _ = rustix::fs::unlinkat(CWD, &new, AtFlags::empty());
    }
    result.and_then(|()| settle(path))
}

/// Makes sure that a new name, or none, is on the disk.
fn settle(path: &Path) -> io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    File::open(folder)?.sync_all()
}
