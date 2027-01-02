//! The active set selects an entry, but it cannot say which app a program
//! belongs to. Both names must come from one independently proven output.
use super::{FileId, Store, apart};
use doma_permissions::Source;
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2, readlinkat};
use std::{
    ffi::OsStr,
    fs::File,
    io::Read,
    os::{fd::AsFd, unix::ffi::OsStrExt, unix::fs::MetadataExt},
    path::{Path, PathBuf},
};

const DESKTOP: &str = "share/applications";

fn simple(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._+".contains(&c))
}

/// Only the main entry. No shell, options, alternate handler or working
/// directory. A file or URL placeholder disappears on an ordinary open.
fn command(text: &str) -> Option<&str> {
    let mut inside = false;
    let mut found = false;
    let mut keys = std::collections::BTreeMap::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
            if inside && found {
                return None;
            }
            found |= inside;
        } else if inside {
            let (key, value) = line.split_once('=')?;
            if keys.insert(key.trim_end(), value.trim_start()).is_some() {
                return None;
            }
        }
    }
    if keys.get("Type") != Some(&"Application")
        || keys.get("Name")?.is_empty()
        || ["Terminal", "Hidden", "NoDisplay", "DBusActivatable"]
            .iter()
            .any(|k| keys.get(k).is_some_and(|v| *v != "false"))
        || ["Path", "X-Doma-Root", "X-Doma-App-Dir", "X-Doma-Exec"]
            .iter()
            .any(|k| keys.contains_key(k))
    {
        return None;
    }
    let mut words = keys.get("Exec")?.split_ascii_whitespace();
    let program = words.next()?;
    if !matches!(words.next(), None | Some("%F" | "%f" | "%U" | "%u"))
        || words.next().is_some()
        || keys.get("TryExec").is_some_and(|v| *v != program)
    {
        return None;
    }
    Some(program)
}

/// Never follow a link out of an untrusted app set. Even a directory in it
/// could lead to a device, a private file or a drive that does not answer.
fn open(path: &Path, flags: OFlags) -> Option<File> {
    openat2(
        CWD,
        path,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
    .ok()
    .map(File::from)
}

fn link(folder: &File, name: &str) -> Option<PathBuf> {
    let path = readlinkat(folder, name, Vec::new()).ok()?;
    Some(PathBuf::from(OsStr::from_bytes(path.as_bytes())))
}

fn regular(path: &Path, limit: u64) -> Option<File> {
    let file = open(path, OFlags::RDONLY | OFlags::NONBLOCK)?;
    let info = file.metadata().ok()?;
    (info.is_file() && info.mode() & 0o6222 == 0 && info.len() <= limit).then_some(file)
}

impl Store {
    /// The system bus accepts only an ID. No package, executable or digest
    /// from the caller enters the decision.
    pub(in crate::files) fn installed(&self, app: &str) -> Option<(String, String, String)> {
        if app.len() > 200
            || !simple(app)
            || !doma_permissions::is_app(app)
            || Source::of(app) != Source::Nixpkgs
        {
            return None;
        }
        let set = self.nix.own_apps()?;
        if set.parent()? != self.folder {
            return None;
        }
        let dirs = OFlags::PATH | OFlags::DIRECTORY;
        let entries = open(&set.join(DESKTOP), dirs)?;
        // The session also maps "folder/name.desktop" to "folder-name".
        // Leave even a possible second interpretation to its room.
        for (at, _) in app.match_indices('-') {
            if !matches!(
                rustix::fs::statat(&entries, &app[..at], rustix::fs::AtFlags::SYMLINK_NOFOLLOW),
                Err(rustix::io::Errno::NOENT)
            ) {
                return None;
            }
        }
        let name = format!("{app}.desktop");
        let entry = link(&entries, &name)?;
        let output = entry
            .strip_prefix(&self.folder)
            .ok()?
            .components()
            .next()?
            .as_os_str()
            .to_str()?;
        apart(output, "x")?;
        let package = self.folder.join(output);
        if entry.as_os_str() != package.join(DESKTOP).join(name).as_os_str() {
            return None;
        }
        let pin = open(&package, dirs)?;
        let FileId(_, inode, birth) = FileId::of(pin.as_fd())?;
        if !self
            .prove(&[output.to_owned()].into())
            .real
            .contains(output)
        {
            return None;
        }
        let mut text = String::new();
        regular(&entry, 256 << 10)?.read_to_string(&mut text).ok()?;
        let exec = command(&text)?;
        let short = exec.rsplit('/').next()?;
        let program = package.join("bin").join(short);
        if !simple(short)
            || (short != exec && OsStr::new(exec) != program.as_os_str())
            || link(&open(&set.join("bin"), dirs)?, short)?.as_os_str() != program.as_os_str()
        {
            return None;
        }
        let file = regular(&program, 512 << 20)?;
        let mut start = Vec::new();
        (&file).take(1 << 20).read_to_end(&mut start).ok()?;
        if file.metadata().ok()?.mode() & 0o111 == 0
            || !start.starts_with(b"\x7fELF\x02\x01")
            || !super::executable(&start)
            || memchr::memmem::find(&start, b"makeCWrapper '").is_some()
        {
            return None;
        }
        let digest = doma_launch_proof::launch::digest(start.as_slice().chain(file)).ok()?;
        if self.id(output)? != (inode, birth) || self.nix.own_apps()? != set {
            return None;
        }
        Some((app.into(), program.to_str()?.into(), digest))
    }
}
