//! Only after a trusted first start. Never repair or adopt an existing tree.
use super::*;
use crate::etc::random_id;
use rustix::fs::{RenameFlags, mkdirat, openat, renameat_with};
use std::{fs::File, io::Write};

fn create(parent: &OwnedFd, name: &str, uid: u32) -> io::Result<OwnedFd> {
    mkdirat(parent, name, Mode::RWXU)?;
    directory(parent, Path::new(name), uid)
}

pub(crate) fn initialize(
    who: &Identity,
    home: BorrowedFd<'_>,
    answers: &App,
) -> io::Result<Staged> {
    let uid = check(who, home, answers)?;
    if !answers.decided || answers.from_before.is_some() {
        return Err(denied());
    }
    let mut rooms = home.try_clone_to_owned()?;
    for name in ROOMS {
        rooms = match create(&rooms, name, uid) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                directory(&rooms, Path::new(name), uid)?
            }
            result => result?,
        };
    }
    // A dangling link, an empty directory or an unreadable profile is a
    // conflict too. NOREPLACE below is decisive if two launches race.
    if !matches!(
        below(&rooms, Path::new(&who.app), OFlags::PATH),
        Err(Errno::NOENT)
    ) {
        return Err(denied());
    }
    let name = format!(".new-{}", random_id()?);
    let room = create(&rooms, &name, uid)?;
    create(&room, "empty", uid)?;
    let private = create(&room, "home", uid)?;
    create(&private, ".config", uid)?;
    create(&private, ".cache", uid)?;
    let local = create(&private, ".local", uid)?;
    create(&local, "share", uid)?;
    create(&local, "state", uid)?;
    let mut machine = File::from(openat(
        &room,
        "machine-id",
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    machine.write_all(random_id()?.as_bytes())?;
    machine.sync_all()?;
    let staged = inspect_room(who, home, uid, room)?;
    // Grant only the pinned objects. Launch checks their final names again.
    // Never recursively delete by name on error: it may no longer be ours.
    renameat_with(
        &rooms,
        &name,
        &rooms,
        who.app.as_str(),
        RenameFlags::NOREPLACE,
    )?;
    Ok(staged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    fn first() -> (Identity, App) {
        let who = Identity {
            app: "one".into(),
            group: 1,
        };
        let mut app = App::new(&who.app);
        app.decided = true;
        (who, app)
    }

    #[test]
    fn a_new_profile_persists_without_copying_other_logins() -> io::Result<()> {
        let fixture = tempfile::tempdir()?;
        let home = fixture.path();
        let dir = File::open(home)?;
        let (who, app) = first();
        fs::create_dir(home.join(".config"))?;
        fs::write(home.join(".config/login"), "owner")?;
        let rooms = home.join(".local/share/doma/rooms");
        let room = rooms.join(&who.app);
        assert!(prepare(&who, dir.as_fd(), &app).is_err());
        let staged = initialize(&who, dir.as_fd(), &app)?;
        assert!(staged.file(Path::new(".config/login")).is_err());
        for folder in ROOTS {
            assert!(
                fs::read_dir(room.join("home").join(folder))?
                    .next()
                    .is_none()
            );
        }
        let id = fs::read_to_string(room.join("machine-id"))?;
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        fs::write(room.join("home/.config/session"), "saved")?;
        assert!(initialize(&who, dir.as_fd(), &app).is_err());
        let again = prepare(&who, dir.as_fd(), &app)?;
        assert_eq!(
            fstat(&staged.machine)?.st_ino,
            fstat(&again.machine)?.st_ino
        );
        again.file(Path::new(".config/session"))?;
        assert_eq!(fs::read_to_string(room.join("machine-id"))?, id);
        assert_eq!(fs::read_to_string(home.join(".config/login"))?, "owner");
        assert_eq!(fs::read_dir(rooms)?.count(), 1);
        Ok(())
    }

    #[test]
    fn a_link_an_old_answer_or_an_incomplete_profile_blocks_creation() -> io::Result<()> {
        let fixture = tempfile::tempdir()?;
        let home = fixture.path();
        let dir = File::open(home)?;
        let (who, mut app) = first();
        let launch = |app: &App| initialize(&who, dir.as_fd(), app);
        app.from_before = Some(true);
        assert!(launch(&app).is_err());
        app.from_before = None;
        app.decided = false;
        assert!(launch(&app).is_err());
        app.decided = true;
        app.everything = true;
        assert!(launch(&app).is_err());
        assert!(fs::read_dir(home)?.next().is_none());
        app.everything = false;
        let other = tempfile::tempdir()?;
        symlink(other.path(), home.join(".local"))?;
        assert!(launch(&app).is_err());
        assert!(fs::read_dir(other.path())?.next().is_none());
        fs::remove_file(home.join(".local"))?;
        let room = home.join(".local/share/doma/rooms/one");
        fs::create_dir_all(&room)?;
        assert!(launch(&app).is_err());
        assert!(fs::read_dir(&room)?.next().is_none());
        fs::write(room.join("machine-id"), "broken")?;
        assert!(launch(&app).is_err());
        assert_eq!(fs::read_to_string(room.join("machine-id"))?, "broken");
        assert_eq!(fs::read_dir(&room)?.count(), 1);
        Ok(())
    }
}
