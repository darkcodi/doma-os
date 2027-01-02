//! A saved answer names a path, not a descriptor. Recheck the owner's
//! current object before installing a rule for this group.
use super::Live;
use anyhow::{Result, ensure};
use doma_permissions::{App, Everywhere, FileRule, May, written};
use doma_protected::projects::Projects;
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, fstat, fstatfs, openat2};
use std::{os::fd::OwnedFd, path::Path};

pub(super) fn restore(live: &Live, projects: &mut Projects, home: &Path, owner: u32) -> Result<()> {
    // No await between sampling the service, checking its Gate and admission.
    let (app, all) = live.answers().borrow().clone();
    let grants = saved(&app, &all, home)?;
    if grants.is_empty() {
        return Ok(());
    }
    let root = openat2(
        CWD,
        home,
        DIRECTORY,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )?;
    ensure!(home.parent().is_some() && !matches!(owner, 0 | u32::MAX));
    ensure!(matches!(
        fstatfs(&root)?.f_type,
        libc::BTRFS_SUPER_MAGIC | libc::EXT4_SUPER_MAGIC | libc::TMPFS_MAGIC
    ));
    for line in grants {
        let file = pin(&root, owner, line)?;
        projects.restore(&*live.gate, home, line, file)?;
    }
    Ok(())
}

fn saved<'a>(app: &'a App, all: &Everywhere, home: &Path) -> Result<Vec<&'a FileRule>> {
    let mut grants = Vec::new();
    for line in &app.files {
        if line.until_closed || !matches!(line.may, May::Read | May::ReadAndChange) {
            continue;
        }
        ensure!(app.file_rule(&line.path) == Some(line));
        ensure!(!app.has_closed_inside(all, &line.path));
        ensure!(line.may == May::Read || !app.only_read.iter().any(|r| r.path == line.path));
        grants.push(line);
    }
    if !grants.is_empty() {
        // A room also closes the target of a global exclusion reached by
        // a link or another mount. A lexical Gate alone cannot prove that.
        ensure!(all.closed_folders.is_empty());
        for line in app.files.iter().chain(&app.only_read) {
            ensure!(written(Path::new(&line.path), home).as_ref() == Some(&line.path));
        }
    }
    Ok(grants)
}

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);

fn pin(root: &OwnedFd, owner: u32, line: &FileRule) -> Result<OwnedFd> {
    let relative = line
        .path
        .strip_prefix("~/")
        .ok_or_else(|| anyhow::anyhow!("Outside Home"))?;
    ensure!(!relative.chars().any(char::is_control));
    let mut held = root.try_clone()?;
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        ensure!(!part.is_empty() && !part.starts_with('.'));
        let parent = fstat(&held)?;
        ensure!(parent.st_uid == owner && parent.st_mode & 0o6022 == 0);
        // Case folding would make the name of a nested refusal ambiguous.
        ensure!(rustix::fs::ioctl_getflags(&held)?.bits() & 0x4000_0000 == 0);
        let flags = if parts.peek().is_some() || line.is_folder {
            DIRECTORY
        } else {
            OFlags::PATH | OFlags::CLOEXEC
        };
        held = openat2(
            held,
            part,
            flags,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
        )?;
    }
    let info = fstat(&held)?;
    ensure!(info.st_uid == owner && info.st_mode & 0o6022 == 0);
    if !line.is_folder {
        ensure!(info.st_mode & libc::S_IFMT == libc::S_IFREG && info.st_nlink == 1);
    }
    Ok(held)
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_permissions::{Kind, Level};
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    fn read(path: &str, is_folder: bool) -> FileRule {
        FileRule {
            path: path.into(),
            is_folder,
            may: May::Read,
            last_used: None,
            until_closed: false,
        }
    }

    #[test]
    fn a_saved_grant_never_uses_a_default_temporary_answer_or_exception() -> Result<()> {
        let home = Path::new("/home/one");
        let mut app = App::default();
        let all = Everywhere::default();
        app.levels.insert(Kind::Folders, Level::Yes);
        app.files.push(FileRule {
            until_closed: true,
            ..read("~/visit", true)
        });
        app.files.push(FileRule {
            may: May::No,
            ..read("~/other", true)
        });
        assert!(saved(&app, &all, home)?.is_empty());
        app.files.push(read("~/work", true));
        assert_eq!(saved(&app, &all, home)?, [&app.files[2]]);
        let mut closed = all.clone();
        closed.closed_folders.push("~/work/secret".into());
        assert!(saved(&app, &closed, home).is_err());
        for path in [
            "~/work",
            "~/work/private",
            "/home/one/work/no",
            "~/work//old",
        ] {
            app.files.push(FileRule {
                may: May::No,
                ..read(path, true)
            });
            assert!(saved(&app, &all, home).is_err(), "{path}");
            app.files.pop();
        }
        app.files[2].may = May::ReadAndChange;
        assert_eq!(saved(&app, &all, home)?, [&app.files[2]]);
        app.only_read.push(read("~/work/note", false));
        assert!(saved(&app, &all, home).is_err());
        Ok(())
    }

    #[test]
    fn only_the_original_visible_owner_file_or_folder_is_pinned() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        let owner = rustix::process::geteuid().as_raw();
        let root = openat2(
            CWD,
            home,
            DIRECTORY,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )?;
        let work = home.join("work");
        let note = work.join("note");
        fs::create_dir(&work)?;
        fs::write(&note, "saved")?;
        fs::create_dir_all(home.join(".local/share/doma/rooms"))?;
        fs::create_dir(work.join(".private"))?;
        symlink(&work, home.join("alias"))?;
        symlink(&note, work.join("link"))?;
        let open = |path, folder| pin(&root, owner, &read(path, folder));
        open("~/work", true)?;
        let file = open("~/work/note", false)?;
        for path in [
            "~",
            "~/",
            "/tmp",
            "~/work/note",
            "~//work",
            "~/work/",
            "~/./work",
            "~/work/../work",
            "~/alias",
            "~/.local/share/doma/rooms",
            "~/work/.private",
        ] {
            assert!(open(path, true).is_err(), "{path}");
        }
        for path in [
            "~/work",
            "~/missing",
            "~/alias/note",
            "~/work/link",
            "~/work//note",
        ] {
            assert!(open(path, false).is_err(), "{path}");
        }
        assert!(pin(&root, owner + 1, &read("~/work", true)).is_err());
        fs::hard_link(&note, home.join("double"))?;
        assert!(open("~/work/note", false).is_err());
        fs::rename(&note, work.join("previous"))?;
        fs::write(&note, "substitute")?;
        assert_ne!(
            fstat(&file)?.st_ino,
            fstat(open("~/work/note", false)?)?.st_ino
        );
        fs::set_permissions(&work, fs::Permissions::from_mode(0o777))?;
        assert!(open("~/work/note", false).is_err());
        Ok(())
    }
}
