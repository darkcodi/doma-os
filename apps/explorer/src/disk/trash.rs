//! The Trash: a place that files can come back from.
//!
//! The format is the [FreeDesktop.org Trash specification](https://specifications.freedesktop.org/trash-spec/latest/), so
//! that other programs and Explorer see the same Trash. Files from the home folder go to `~/.local/share/Trash`, which a new
//! profile keeps. A drive has a Trash of its own, because what is on it leaves with it.

use super::transfer::{self, Answer, Order, Progress, Question, Talk, What};
use super::{Trouble, exists, free_name, is_folder, look, rename_new};
use crate::home::Home;
use crate::kinds::{self, Kind};
use rustix::fs::FileType;
use rustix::io::Errno;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

/// The rules a file had in the profile, so that it gets them back when it comes back.
const RULES: &str = "X-Doma-Rules";

/// One thing in the Trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trashed {
    /// The Trash it is in: a folder with `files/` and `info/`.
    pub trash: PathBuf,
    /// Its name in there.
    pub file: OsString,
    /// Where it was.
    pub from: PathBuf,
    /// Local time as the specification writes it, `2026-12-24T14:05:00`. Sorts like the time.
    pub deleted: String,
    pub kind: Kind,
    pub folder: bool,
    pub link: bool,
    pub size: u64,
    /// How many things are in a folder.
    pub items: Option<u64>,
    /// As it was given to [`Trash::put_as`].
    pub rules: Option<String>,
}

impl Trashed {
    /// Where it is now.
    pub fn place(&self) -> PathBuf {
        self.trash.join("files").join(&self.file)
    }

    /// Whether it is still there, and not another one that has got its name since.
    pub fn is_there(&self) -> bool {
        let info = fs::read_to_string(self.info()).unwrap_or_default();
        exists(&self.place()) && read_info(&info).1.unwrap_or_default() == self.deleted
    }

    fn info(&self) -> PathBuf {
        info_path(&self.trash, &self.file)
    }
}

/// What came out of putting something into the Trash.
#[derive(Debug)]
pub struct Put {
    pub item: Trashed,
    /// Files that are still there as well, because they changed meanwhile.
    pub stayed: Vec<(PathBuf, String)>,
    /// Empty folders that stay until the next restart, because a kept folder is mounted there.
    pub mounts: Vec<PathBuf>,
}

/// Knows where things go.
#[derive(Debug, Clone)]
pub struct Trash {
    home: Home,
    /// The Trash of the home folder.
    own: PathBuf,
    uid: u32,
}

impl Trash {
    /// `data` is `~/.local/share`, or what `XDG_DATA_HOME` says.
    pub fn new(home: Home, data: &Path) -> Self {
        Trash {
            home,
            own: data.join("Trash"),
            uid: rustix::process::getuid().as_raw(),
        }
    }

    /// The Trash of the home folder, for watching it.
    pub fn own(&self) -> &Path {
        &self.own
    }

    /// Puts what is at `path` into the Trash.
    pub fn put(
        &self,
        path: &Path,
        rules: Option<&str>,
        talk: &mut dyn Talk,
    ) -> Result<Put, Trouble> {
        self.put_as(path, path, rules, talk)
    }

    /// Puts something into the Trash that was at another place before, and will go back there.
    pub fn put_as(
        &self,
        path: &Path,
        from: &Path,
        rules: Option<&str>,
        talk: &mut dyn Talk,
    ) -> Result<Put, Trouble> {
        let stat = look(path)?;
        if self.own.starts_with(path) {
            return Err(Trouble::new("the Trash itself is in it"));
        }
        let (trash, top) = self.for_path(from, &stat)?;
        let wanted = from
            .file_name()
            .ok_or_else(|| Trouble::new("it has no name"))?;
        let from_text = match &top {
            Some(top) => from.strip_prefix(top).unwrap_or(from),
            None => from,
        };
        let deleted = doma_toolkit::local_time()
            .strftime("%Y-%m-%dT%H:%M:%S")
            .to_string();
        let info = write_info(from_text, &deleted, rules);
        let file = self.reserve(&trash, wanted, &info)?;
        let item = Trashed {
            file: file.clone(),
            from: from.to_owned(),
            deleted,
            rules: rules.map(String::from),
            ..describe(&trash, &file, &stat)
        };
        let place = item.place();
        let give_up = |why: Trouble| {
            let _ = fs::remove_file(item.info());
            Err(why)
        };
        let mounted = !super::mounts_at(path).is_empty();
        match if mounted {
            Err(Errno::XDEV)
        } else {
            rename_new(path, &place)
        } {
            Ok(()) => Ok(Put {
                item,
                stayed: Vec::new(),
                mounts: Vec::new(),
            }),
            Err(Errno::XDEV | Errno::BUSY) => {
                let order = Order {
                    what: What::Move,
                    items: vec![(path.to_owned(), file)],
                    into: trash.join("files"),
                    free_names: false,
                    hold: false,
                };
                let mut whole = Whole {
                    talk,
                    refused: None,
                };
                let done = transfer::run(&order, self, &mut whole);
                if done.landed.is_empty() {
                    return give_up(whole.why(done.left));
                }
                Ok(Put {
                    item,
                    stayed: done.stayed,
                    mounts: done.mounts,
                })
            }
            Err(e) => give_up(e.into()),
        }
    }

    /// Which Trash this belongs to. For a drive also its topmost folder, because paths in there start from it.
    fn for_path(
        &self,
        path: &Path,
        stat: &rustix::fs::Stat,
    ) -> Result<(PathBuf, Option<PathBuf>), Trouble> {
        let own = || {
            make(&self.own).map_err(|e| Trouble(format!("the Trash can't be opened: {e}")))?;
            Ok((self.own.clone(), None))
        };
        if self.home.has(path) {
            return own();
        }
        let near = self.own.ancestors().find_map(|folder| look(folder).ok());
        if near.is_some_and(|near| near.st_dev == stat.st_dev) {
            return own();
        }
        // The topmost folder of this drive.
        let mut top = path
            .parent()
            .ok_or_else(|| Trouble::new("it is a whole drive"))?;
        let device = look(top)?.st_dev;
        while let Some(above) = top.parent() {
            if look(above)?.st_dev != device {
                break;
            }
            top = above;
        }
        let no_trash = |e: Trouble| Trouble(format!("this drive has no Trash: {e}"));
        // One that the drive's owner has set up for everybody. The sticky bit keeps people from taking each other's.
        let common = top.join(".Trash");
        let trash = match look(&common) {
            Ok(stat) if is_folder(&stat) && stat.st_mode & 0o1000 != 0 => {
                common.join(self.uid.to_string())
            }
            _ => top.join(format!(".Trash-{}", self.uid)),
        };
        make(&trash).map_err(no_trash)?;
        Ok((trash, Some(top.to_owned())))
    }

    /// Takes a name by writing down where the file comes from. Nobody else can take the same one.
    fn reserve(&self, trash: &Path, wanted: &OsStr, info: &str) -> Result<OsString, Trouble> {
        let files = trash.join("files");
        // Room for `.trashinfo`.
        let mut wanted = wanted.to_owned();
        if wanted.len() > 240 {
            wanted = OsString::from_vec(wanted.as_bytes()[..240].to_vec());
        }
        let mut name = free_name(&files, &wanted);
        for _ in 0..10_000 {
            let new = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(info_path(trash, &name));
            match new {
                Ok(mut file) => {
                    let written = file
                        .write_all(info.as_bytes())
                        .and_then(|()| file.sync_data());
                    if let Err(e) = written {
                        let _ = fs::remove_file(info_path(trash, &name));
                        return Err(e.into());
                    }
                    if exists(&files.join(&name)) {
                        let _ = fs::remove_file(info_path(trash, &name));
                    } else {
                        return Ok(name);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
            name = next_name(&name);
        }
        Err(Trouble::new(
            "the Trash is full of files by that name. Empty it first",
        ))
    }

    /// Everything in the Trash of the home folder and in those of these drives. The last one that went in comes first.
    pub fn list(&self, drives: &[PathBuf]) -> Result<Vec<Trashed>, Trouble> {
        let mut all = self.list_one(&self.own, None)?;
        for top in drives {
            for trash in [
                top.join(".Trash").join(self.uid.to_string()),
                top.join(format!(".Trash-{}", self.uid)),
            ] {
                // A drive that can't be read has nothing to show.
                all.extend(self.list_one(&trash, Some(top)).unwrap_or_default());
            }
        }
        all.sort_by(|a, b| b.deleted.cmp(&a.deleted).then_with(|| a.file.cmp(&b.file)));
        Ok(all)
    }

    fn list_one(&self, trash: &Path, top: Option<&Path>) -> Result<Vec<Trashed>, Trouble> {
        // On a drive, somebody else could have put links in these places.
        for folder in [trash.to_owned(), trash.join("files")] {
            match look(&folder) {
                Ok(stat) if is_folder(&stat) => {}
                Ok(_) | Err(Errno::NOENT | Errno::NOTDIR) => return Ok(Vec::new()),
                Err(e) => return Err(e.into()),
            }
        }
        let mut items = Vec::new();
        for entry in fs::read_dir(trash.join("files"))? {
            let file = entry?.file_name();
            let Ok(stat) = look(&trash.join("files").join(&file)) else {
                continue;
            };
            if super::is_unfinished(&file) {
                continue;
            }
            let info = fs::read_to_string(info_path(trash, &file)).unwrap_or_default();
            let (from, deleted, rules) = read_info(&info);
            let base = top.unwrap_or(Path::new("/"));
            // Without a word about where it came from, it goes home. A drive can't send anything outside of itself.
            let from = from
                .filter(|from| from.is_absolute() == top.is_none() && is_plain(from))
                .map(|from| base.join(from))
                .unwrap_or_else(|| top.unwrap_or(self.home.path()).join(&file));
            let mut item = describe(trash, &file, &stat);
            if item.folder {
                item.items = super::read::count(&item.place(), true);
            }
            items.push(Trashed {
                from,
                deleted: deleted.unwrap_or_default(),
                rules,
                ..item
            });
        }
        Ok(items)
    }

    /// Puts something back where it was, and says where that is now. If its folder is gone, it is made again. If its name is
    /// taken, it gets another one.
    pub fn put_back(&self, item: &Trashed) -> Result<PathBuf, Trouble> {
        let folder = item
            .from
            .parent()
            .ok_or_else(|| Trouble::new("nobody knows where it was"))?;
        let name = item
            .from
            .file_name()
            .ok_or_else(|| Trouble::new("nobody knows its name"))?;
        fs::create_dir_all(folder).map_err(|e| {
            Trouble(format!(
                "the folder it was in can't be made again: {}",
                Trouble::from(e)
            ))
        })?;
        let place = item.place();
        if !item.is_there() {
            return Err(Trouble::new("it isn't in the Trash any more"));
        }
        let to = loop {
            let to = folder.join(free_name(folder, name));
            match rename_new(&place, &to) {
                Ok(()) => break to,
                Err(Errno::EXIST | Errno::NOTEMPTY) => {}
                Err(Errno::XDEV) => {
                    let order = Order {
                        what: What::Move,
                        items: vec![(place.clone(), name.to_owned())],
                        into: folder.to_owned(),
                        free_names: true,
                        hold: false,
                    };
                    let mut whole = Whole {
                        talk: &mut Quiet,
                        refused: None,
                    };
                    let done = transfer::run(&order, self, &mut whole);
                    match done.landed.into_iter().next() {
                        Some((_, to)) => break to,
                        None => return Err(whole.why(done.left)),
                    }
                }
                Err(e) => return Err(e.into()),
            }
        };
        let _ = fs::remove_file(item.info());
        Ok(to)
    }

    /// Erases something for good. This is the only place in Explorer that does.
    pub fn erase(&self, item: &Trashed) -> Result<(), Trouble> {
        let place = item.place();
        match look(&place) {
            Ok(stat) if is_folder(&stat) => {
                transfer::make_removable(&place);
                fs::remove_dir_all(&place)?;
            }
            Ok(_) => fs::remove_file(&place)?,
            Err(Errno::NOENT) => {}
            Err(e) => return Err(e.into()),
        }
        // Last, so that something that is only half erased is still in the list.
        let _ = fs::remove_file(item.info());
        Ok(())
    }
}

/// Moving something into the Trash is all or nothing: a file that can't be copied keeps the rest where it is.
struct Whole<'a> {
    talk: &'a mut dyn Talk,
    refused: Option<String>,
}

impl Whole<'_> {
    /// Why nothing came out of it.
    fn why(self, left: Vec<(PathBuf, String)>) -> Trouble {
        let why = self
            .refused
            .or_else(|| left.into_iter().next().map(|(_, why)| why));
        Trouble(why.unwrap_or_else(|| "it was stopped".into()))
    }
}

impl Talk for Whole<'_> {
    fn progress(&mut self, progress: &Progress) {
        self.talk.progress(progress);
    }
    fn ask(&mut self, question: Question) -> (Answer, bool) {
        let why = match question {
            Question::Stuck { why, .. } => why,
            Question::Taken { name, .. } => format!("{name} is there already"),
        };
        self.refused.get_or_insert(why);
        (Answer::Stop, true)
    }
    fn stopped(&self) -> bool {
        self.talk.stopped()
    }
}

/// Nobody to talk to.
pub struct Quiet;

impl Talk for Quiet {
    fn progress(&mut self, _: &Progress) {}
    fn ask(&mut self, _: Question) -> (Answer, bool) {
        (Answer::Stop, true)
    }
    fn stopped(&self) -> bool {
        false
    }
}

fn describe(trash: &Path, file: &OsStr, stat: &rustix::fs::Stat) -> Trashed {
    let folder = is_folder(stat);
    let link = FileType::from_raw_mode(stat.st_mode) == FileType::Symlink;
    Trashed {
        trash: trash.to_owned(),
        file: file.to_owned(),
        from: PathBuf::new(),
        deleted: String::new(),
        kind: if folder {
            Kind::Folder
        } else {
            // Everybody may run a link, but it is no program.
            kinds::kind_of(&file.to_string_lossy(), !link && stat.st_mode & 0o111 != 0)
        },
        folder,
        link,
        size: stat.st_size.try_into().unwrap_or(0),
        items: None,
        rules: None,
    }
}

fn info_path(trash: &Path, file: &OsStr) -> PathBuf {
    let mut name = file.to_owned();
    name.push(".trashinfo");
    trash.join("info").join(name)
}

fn next_name(name: &OsStr) -> OsString {
    let text = name.to_string_lossy();
    let (stem, ending) = kinds::stem(&text);
    format!("{stem} {:04x}{ending}", super::unique() & 0xffff).into()
}

/// Makes the folders of a Trash. Only the owner may look into them.
fn make(trash: &Path) -> Result<(), Trouble> {
    for folder in [trash.to_owned(), trash.join("files"), trash.join("info")] {
        match fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
        {
            Ok(()) => {}
            Err(e) => return Err(e.into()),
        }
        if !is_folder(&look(&folder)?) {
            return Err(Trouble::new("a link is in its place"));
        }
    }
    Ok(())
}

/// Whether a path has nothing in it but names.
fn is_plain(path: &Path) -> bool {
    path.components()
        .all(|part| matches!(part, Component::Normal(_) | Component::RootDir))
}

fn write_info(from: &Path, deleted: &str, rules: Option<&str>) -> String {
    let mut text = format!(
        "[Trash Info]\nPath={}\nDeletionDate={deleted}\n",
        encode(from.as_os_str().as_bytes())
    );
    if let Some(rules) = rules {
        // Other programs skip keys they don't know.
        text.push_str(&format!("{RULES}={}\n", encode(rules.as_bytes())));
    }
    text
}

fn read_info(text: &str) -> (Option<PathBuf>, Option<String>, Option<String>) {
    let (mut from, mut deleted, mut rules) = (None, None, None);
    for line in text
        .lines()
        .skip_while(|line| *line != "[Trash Info]")
        .skip(1)
    {
        if line.starts_with('[') {
            break;
        }
        // The first one counts, says the specification.
        match line.split_once('=') {
            Some(("Path", path)) if from.is_none() => {
                from = Some(PathBuf::from(OsString::from_vec(decode(path))))
                    .filter(|p| !p.as_os_str().is_empty());
            }
            Some(("DeletionDate", date)) if deleted.is_none() => {
                deleted = Some(date.trim().to_owned())
            }
            Some((RULES, own)) if rules.is_none() => rules = String::from_utf8(decode(own)).ok(),
            _ => {}
        }
    }
    (from, deleted, rules)
}

/// Any byte but the plainest as `%20`.
fn encode(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
            text.push(char::from(byte));
        } else {
            // Writing to a string can't fail.
            let _ = write!(text, "%{byte:02X}");
        }
    }
    text
}

fn decode(text: &str) -> Vec<u8> {
    let mut rest = text.as_bytes();
    let mut bytes = Vec::with_capacity(rest.len());
    while let Some((&first, after)) = rest.split_first() {
        let code = after
            .get(..2)
            .filter(|_| first == b'%')
            .and_then(|code| std::str::from_utf8(code).ok())
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        match code {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.push(first);
                rest = after;
            }
        }
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Trash) {
        let dir = tempfile::tempdir().unwrap();
        let trash = Trash::new(Home::new(dir.path()), &dir.path().join(".local/share"));
        (dir, trash)
    }

    fn put(trash: &Trash, path: &Path) -> Trashed {
        trash.put(path, None, &mut Quiet).unwrap().item
    }

    #[test]
    fn there_and_back() {
        let (dir, trash) = setup();
        let notes = dir.path().join("Docs/No tes%20.txt");
        fs::create_dir(dir.path().join("Docs")).unwrap();
        fs::write(&notes, "one").unwrap();
        trash
            .put(&notes, Some("[{\"a\":\"ü\"}]"), &mut Quiet)
            .unwrap();
        assert!(!notes.exists());
        let list = trash.list(&[]).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].from, notes);
        assert_eq!(list[0].rules.as_deref(), Some("[{\"a\":\"ü\"}]"));
        assert_eq!(list[0].kind, Kind::Text);
        // Its folder went away, too.
        fs::remove_dir(dir.path().join("Docs")).unwrap();
        assert_eq!(trash.put_back(&list[0]).unwrap(), notes);
        assert_eq!(fs::read(&notes).unwrap(), b"one");
        assert!(trash.list(&[]).unwrap().is_empty());
        assert_eq!(fs::read_dir(trash.own().join("info")).unwrap().count(), 0);
    }

    #[test]
    fn several_by_one_name_stay_apart() {
        let (dir, trash) = setup();
        let notes = dir.path().join("notes.txt");
        for text in ["one", "two", "three"] {
            fs::write(&notes, text).unwrap();
            put(&trash, &notes);
        }
        let list = trash.list(&[]).unwrap();
        assert_eq!(list.len(), 3);
        assert!(list.iter().all(|item| item.from == notes));
        let mut back: Vec<_> = list
            .iter()
            .map(|item| trash.put_back(item).unwrap())
            .collect();
        back.sort();
        let names: Vec<_> = back
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(names, ["notes 2.txt", "notes 3.txt", "notes.txt"]);
        let mut texts: Vec<_> = back
            .iter()
            .map(|p| fs::read_to_string(p).unwrap())
            .collect();
        texts.sort();
        assert_eq!(texts, ["one", "three", "two"]);
    }

    #[test]
    fn other_programs_can_read_it() {
        let (dir, trash) = setup();
        let notes = dir.path().join("a b.txt");
        fs::write(&notes, "").unwrap();
        let item = put(&trash, &notes);
        let info = fs::read_to_string(item.info()).unwrap();
        let mut lines = info.lines();
        assert_eq!(lines.next(), Some("[Trash Info]"));
        let path = lines.next().unwrap().strip_prefix("Path=").unwrap();
        assert!(
            path.starts_with('/') && path.ends_with("/a%20b.txt"),
            "{path}"
        );
        let date = lines.next().unwrap().strip_prefix("DeletionDate=").unwrap();
        assert!(date.parse::<jiff::civil::DateTime>().is_ok(), "{date}");
    }

    #[test]
    fn a_file_without_a_word_about_it_goes_home() {
        let (dir, trash) = setup();
        make(trash.own()).unwrap();
        fs::write(trash.own().join("files/lost.txt"), "x").unwrap();
        let list = trash.list(&[]).unwrap();
        assert_eq!(list[0].from, dir.path().join("lost.txt"));
        trash.put_back(&list[0]).unwrap();
        assert!(dir.path().join("lost.txt").exists());
    }

    #[test]
    fn erasing_works_on_folders_nobody_may_write_to() {
        let (dir, trash) = setup();
        let folder = dir.path().join("old");
        fs::create_dir_all(folder.join("in")).unwrap();
        fs::write(folder.join("in/a"), "").unwrap();
        rustix::fs::chmod(folder.join("in"), rustix::fs::Mode::from_raw_mode(0o500)).unwrap();
        let item = put(&trash, &folder);
        trash.erase(&item).unwrap();
        assert!(trash.list(&[]).unwrap().is_empty() && !item.place().exists());
        // Twice is fine: another window did it first.
        trash.erase(&item).unwrap();
    }

    #[test]
    fn a_drive_cant_send_files_elsewhere() {
        let (dir, trash) = setup();
        let stick = dir.path().join("stick");
        let bin = stick.join(format!(".Trash-{}", trash.uid));
        make(&bin).unwrap();
        for (name, path) in [
            ("a", "../../evil"),
            ("b", "/etc/passwd"),
            ("c", "fine/c.txt"),
        ] {
            fs::write(bin.join("files").join(name), "x").unwrap();
            fs::write(
                info_path(&bin, OsStr::new(name)),
                format!("[Trash Info]\nPath={path}\n"),
            )
            .unwrap();
        }
        let mut from: Vec<_> = trash
            .list(std::slice::from_ref(&stick))
            .unwrap()
            .into_iter()
            .map(|i| i.from)
            .collect();
        from.sort();
        assert_eq!(
            from,
            [stick.join("a"), stick.join("b"), stick.join("fine/c.txt")]
        );
    }

    #[test]
    fn the_trash_doesnt_go_into_itself() {
        let (dir, trash) = setup();
        make(trash.own()).unwrap();
        for path in [".local", ".local/share/Trash"] {
            assert!(trash.put(&dir.path().join(path), None, &mut Quiet).is_err());
        }
        assert!(trash.own().exists());
    }

    #[test]
    fn a_failure_leaves_nothing_behind() {
        let (dir, trash) = setup();
        assert!(
            trash
                .put(&dir.path().join("gone"), None, &mut Quiet)
                .is_err()
        );
        assert!(
            !trash.own().join("info").exists()
                || fs::read_dir(trash.own().join("info")).unwrap().count() == 0
        );
    }
}
