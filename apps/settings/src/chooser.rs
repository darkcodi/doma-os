//! Picks one file: a wallpaper, a sound, an SSH key, or any other. Or a folder. Shows the folders on the way and the files that fit, and nothing else.

use crate::page::{Cx, Latest};
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

/// More than this in one folder isn't something to pick from. The rest is left out, and the chooser says so.
const MOST: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    Picture,
    Sound,
    /// The private half of an SSH key.
    Key,
    /// Any file that isn't hidden.
    File,
    /// Only folders. **Choose** takes the selected one, or the one that is open.
    Folder,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub folder: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// There are more.
    pub cut: bool,
}

#[derive(Debug)]
pub struct Listed(u64, Result<Listing, String>);

#[derive(Debug)]
pub struct Chooser {
    pub wanted: Wanted,
    folder: PathBuf,
    /// The last one that could be read. Stays in view until the next one is there.
    listing: Listing,
    selected: Option<PathBuf>,
    reading: bool,
    problem: Option<String>,
    /// What is wrong with the file that was chosen last.
    refused: Option<String>,
    /// **Choose** was clicked, which takes a folder and doesn't open it.
    takes: bool,
    /// Hidden folders are in the list, too.
    hidden: bool,
    latest: Latest,
}

impl Chooser {
    /// Starts in a folder, or in the closest one above it that exists.
    pub fn new<M: Send + 'static>(
        wanted: Wanted,
        folder: PathBuf,
        cx: &mut Cx<M>,
        wrap: impl Fn(Listed) -> M + Send + Sync + 'static,
    ) -> Chooser {
        let mut chooser = Chooser {
            wanted,
            folder: folder.clone(),
            listing: Listing {
                entries: Vec::new(),
                cut: false,
            },
            selected: None,
            reading: false,
            problem: None,
            refused: None,
            takes: false,
            hidden: false,
            latest: Latest::default(),
        };
        chooser.read(folder, cx, wrap);
        chooser
    }

    fn read<M: Send + 'static>(
        &mut self,
        folder: PathBuf,
        cx: &mut Cx<M>,
        wrap: impl Fn(Listed) -> M + Send + Sync + 'static,
    ) {
        let (asked, wanted, hidden) = (self.latest.next(), self.wanted, self.hidden);
        self.folder = folder.clone();
        self.selected = None;
        self.problem = None;
        self.refused = None;
        self.reading = true;
        cx.block(move || wrap(Listed(asked, list(&folder, wanted, hidden))));
    }

    pub fn listed(&mut self, listed: Listed) {
        let Listed(asked, result) = listed;
        if !self.latest.is(asked) {
            return;
        }
        self.reading = false;
        match result {
            Ok(listing) => self.listing = listing,
            Err(problem) => {
                self.listing.entries.clear();
                self.problem = Some(problem);
            }
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn entries(&self) -> &[Entry] {
        &self.listing.entries
    }

    /// The line below the list, if there is something to say.
    pub fn note(&self) -> Option<String> {
        if let Some(problem) = self.problem.as_ref().or(self.refused.as_ref()) {
            return Some(problem.clone());
        }
        if self.listing.cut {
            return Some(format!("Only the first {MOST} are listed."));
        }
        if self.reading || !self.listing.entries.is_empty() {
            return None;
        }
        Some(
            match self.wanted {
                Wanted::Picture => "No pictures in here",
                Wanted::Sound => "No WAV files in here",
                Wanted::Key => "No keys in here",
                Wanted::File => "Nothing in here",
                Wanted::Folder => "No folders in here",
            }
            .into(),
        )
    }

    pub fn selected(&self) -> Option<&Path> {
        self.selected.as_deref()
    }

    pub fn select(&mut self, path: &Path) {
        if self.selected() != Some(path) {
            self.refused = None;
        }
        self.selected = Some(path.to_owned());
    }

    /// The file can't be used, for a reason that shows below the list until somebody selects another one.
    pub fn refuse(&mut self, why: String) {
        self.refused = Some(why);
    }

    /// A double click, `Return` or **Choose**. Opens a folder. Returns a file, which ends the choosing.
    pub fn choose<M: Send + 'static>(
        &mut self,
        path: &Path,
        cx: &mut Cx<M>,
        wrap: impl Fn(Listed) -> M + Send + Sync + 'static,
    ) -> Option<PathBuf> {
        if std::mem::take(&mut self.takes) && self.wanted == Wanted::Folder {
            return Some(path.to_owned());
        }
        let entry = self.listing.entries.iter().find(|e| e.path == path)?;
        if !entry.folder {
            return Some(entry.path.clone());
        }
        let folder = entry.path.clone();
        self.read(folder, cx, wrap);
        None
    }

    /// What **Choose** takes now. The next [`Chooser::choose`] does that.
    pub fn take(&mut self) -> Option<PathBuf> {
        self.takes = true;
        self.taken().map(Path::to_owned)
    }

    /// What there is for **Choose**.
    pub fn taken(&self) -> Option<&Path> {
        let open = (self.wanted == Wanted::Folder && !self.reading && self.problem.is_none())
            .then_some(&*self.folder);
        self.selected().or(open)
    }

    /// The folder above.
    pub fn up<M: Send + 'static>(
        &mut self,
        cx: &mut Cx<M>,
        wrap: impl Fn(Listed) -> M + Send + Sync + 'static,
    ) {
        if let Some(above) = self.folder.parent() {
            self.read(above.to_owned(), cx, wrap);
        }
    }

    pub fn is_showing_hidden(&self) -> bool {
        self.hidden
    }

    pub fn show_hidden<M: Send + 'static>(
        &mut self,
        hidden: bool,
        cx: &mut Cx<M>,
        wrap: impl Fn(Listed) -> M + Send + Sync + 'static,
    ) {
        self.hidden = hidden;
        self.read(self.folder.clone(), cx, wrap);
    }

    pub fn can_go_up(&self) -> bool {
        self.folder.parent().is_some()
    }
}

/// `hidden` is about folders.
fn list(folder: &Path, wanted: Wanted, hidden: bool) -> Result<Listing, String> {
    let read = fs::read_dir(folder).map_err(|error| match error.kind() {
        ErrorKind::NotFound => "This folder doesn't exist.".to_owned(),
        ErrorKind::PermissionDenied => "You may not look into this folder.".to_owned(),
        _ => format!("This folder can't be read: {error}"),
    })?;
    let mut entries = Vec::new();
    let mut cut = false;
    for entry in read.flatten() {
        let path = entry.path();
        // Whatever isn't text can't go into a profile either.
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        // Links are followed, because this is only about looking.
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let fits = if meta.is_dir() {
            hidden || !name.starts_with('.')
        } else {
            meta.is_file()
                && match wanted {
                    Wanted::Picture => !name.starts_with('.') && is_picture(&name),
                    Wanted::Sound => is_sound(&name),
                    Wanted::Key => is_key(&path),
                    Wanted::File => !name.starts_with('.'),
                    Wanted::Folder => false,
                }
        };
        if !fits {
            continue;
        }
        if entries.len() == MOST {
            cut = true;
            break;
        }
        entries.push(Entry {
            name,
            path,
            folder: meta.is_dir(),
        });
    }
    entries.sort_by_cached_key(|entry| (!entry.folder, entry.name.to_lowercase()));
    Ok(Listing { entries, cut })
}

/// By its name. Whether it really is one shows when it is decoded.
pub fn is_picture(name: &str) -> bool {
    doma_pictures::can_show(Path::new(name))
}

/// The same for a sound.
pub fn is_sound(name: &str) -> bool {
    !name.starts_with('.') && name.to_ascii_lowercase().ends_with(".wav")
}

/// By its first line. Nothing else of the file is read.
fn is_key(path: &Path) -> bool {
    let mut start = [0; 64];
    let read = File::open(path).and_then(|mut file| file.read(&mut start));
    let start = &start[..read.unwrap_or(0)];
    let text = String::from_utf8_lossy(start);
    text.starts_with("-----BEGIN ")
        && text
            .lines()
            .next()
            .is_some_and(|line| line.contains("PRIVATE KEY"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::{Sender, Wish};
    use std::sync::mpsc;

    fn run(mut cx: Cx<Listed>, chooser: &mut Chooser, answers: &mpsc::Receiver<Listed>) {
        let _ = &mut cx;
        for wish in cx.into_wishes() {
            if let Wish::Block(work) = wish {
                chooser.listed(work());
            }
        }
        while let Ok(listed) = answers.try_recv() {
            chooser.listed(listed);
        }
    }

    fn cx() -> (Cx<Listed>, mpsc::Receiver<Listed>) {
        let (sender, receiver) = mpsc::channel();
        let cx = Cx::new(Sender::new(move |listed| {
            let _ = sender.send(listed);
        }));
        (cx, receiver)
    }

    fn names(chooser: &Chooser) -> Vec<&str> {
        chooser.entries().iter().map(|e| e.name.as_str()).collect()
    }

    fn open(wanted: Wanted, folder: &Path) -> Chooser {
        let (mut context, answers) = cx();
        let mut chooser = Chooser::new(wanted, folder.into(), &mut context, |listed| listed);
        run(context, &mut chooser, &answers);
        chooser
    }

    #[test]
    fn shows_folders_first_and_only_pictures() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        for name in [
            "b.jpg",
            "A.PNG",
            "notes.txt",
            ".hidden.jpg",
            "jpg",
            ".jpg",
            "scan.jpeg",
        ] {
            fs::write(root.join(name), "x").unwrap();
        }
        for name in ["Camera", ".thumbnails", "album.jpg"] {
            fs::create_dir(root.join(name)).unwrap();
        }
        std::os::unix::fs::symlink(root.join("gone"), root.join("broken.jpg")).unwrap();
        let chooser = open(Wanted::Picture, root);
        assert_eq!(
            names(&chooser),
            ["album.jpg", "Camera", "A.PNG", "b.jpg", "scan.jpeg"]
        );
        assert_eq!(chooser.note(), None);
    }

    #[test]
    fn shows_private_keys_and_not_their_public_halves() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        fs::write(
            root.join("id_studio"),
            "-----BEGIN OPENSSH PRIVATE KEY-----\nabc",
        )
        .unwrap();
        fs::write(root.join("id_studio.pub"), "ssh-ed25519 AAAA").unwrap();
        fs::write(root.join("known_hosts"), "codeberg.org ssh-ed25519 AAAA").unwrap();
        fs::write(root.join("empty"), "").unwrap();
        fs::write(root.join("cert.pem"), "-----BEGIN CERTIFICATE-----\n").unwrap();
        assert_eq!(names(&open(Wanted::Key, root)), ["id_studio"]);
    }

    #[test]
    fn walks_through_folders_and_returns_a_file() {
        let home = tempfile::tempdir().unwrap();
        let camera = home.path().join("Camera");
        fs::create_dir(&camera).unwrap();
        fs::write(camera.join("sea.jpg"), "x").unwrap();
        let mut chooser = open(Wanted::Picture, home.path());
        assert_eq!(chooser.note(), None);

        let (mut context, answers) = cx();
        assert_eq!(chooser.choose(&camera, &mut context, |l| l), None);
        run(context, &mut chooser, &answers);
        assert_eq!(chooser.folder(), camera);
        assert_eq!(names(&chooser), ["sea.jpg"]);

        let (mut context, answers) = cx();
        let sea = camera.join("sea.jpg");
        chooser.select(&sea);
        assert_eq!(chooser.selected(), Some(&*sea));
        assert_eq!(chooser.choose(&sea, &mut context, |l| l), Some(sea));
        // Something that isn't in the list can't be chosen.
        assert_eq!(
            chooser.choose(Path::new("/etc/passwd"), &mut context, |l| l),
            None
        );
        chooser.up(&mut context, |l| l);
        run(context, &mut chooser, &answers);
        assert_eq!(chooser.folder(), home.path());
        assert_eq!(chooser.selected(), None);
    }

    #[test]
    fn says_when_there_is_nothing_or_no_folder() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(
            open(Wanted::Picture, home.path()).note().unwrap(),
            "No pictures in here"
        );
        assert_eq!(
            open(Wanted::Key, home.path()).note().unwrap(),
            "No keys in here"
        );
        let gone = home.path().join("gone");
        assert_eq!(
            open(Wanted::Picture, &gone).note().unwrap(),
            "This folder doesn't exist."
        );
    }

    #[test]
    fn a_late_folder_never_replaces_the_one_that_is_open() {
        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join("here.jpg"), "x").unwrap();
        let mut chooser = open(Wanted::Picture, home.path());
        let old = Listing {
            entries: Vec::new(),
            cut: false,
        };
        chooser.listed(Listed(0, Ok(old)));
        assert_eq!(names(&chooser), ["here.jpg"]);
    }
}
