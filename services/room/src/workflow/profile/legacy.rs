//! The private folders made by an ordinary room before an app uses XDG.
use super::*;
use crate::run::share_profile;
use std::fs::{self, File};
use std::os::unix::fs::{DirBuilderExt, symlink};

fn room(home: &Path) -> io::Result<(Identity, App, std::path::PathBuf)> {
    let who = Identity {
        app: "one".into(),
        group: 1,
    };
    let mut app = App::new(&who.app);
    app.decided = true;
    let room = home.join(".local/share/doma/rooms/one");
    let _lease = share_profile(&room)?;
    for path in ["empty", "home/.config", "home/.cache", "home/.local"] {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(room.join(path))?;
    }
    crate::etc::machine_id(&room.join("machine-id")).unwrap();
    fs::write(room.join("home/.config/session"), "login")?;
    Ok((who, app, room))
}

#[test]
fn only_a_verified_reopen_completes_the_ordinary_room() -> io::Result<()> {
    for used in [None, Some("share"), Some("state")] {
        let home = tempfile::tempdir()?;
        let dir = File::open(home.path())?;
        let (who, app, room) = room(home.path())?;
        let local = room.join("home/.local");
        let id = room.join("machine-id");
        let machine = File::open(&id)?;
        let original = fs::read(&id)?;
        let login = File::open(room.join("home/.config/session"))?;
        if let Some(name) = used {
            fs::create_dir(local.join(name))?;
            fs::write(local.join(name).join("saved"), "old")?;
        }
        let launch = || reopen(&who, dir.as_fd(), &app);
        assert!(prepare(&who, dir.as_fd(), &app).is_err());
        let busy = share_profile(&room)?;
        assert_eq!(launch().err().unwrap().kind(), io::ErrorKind::WouldBlock);
        drop(busy);
        assert_eq!(fs::read_dir(&local)?.count(), usize::from(used.is_some()));
        let ready = launch()?;
        assert!(share_profile(&room).is_err());
        assert_eq!(fstat(&ready.machine)?.st_ino, fstat(&machine)?.st_ino);
        assert_eq!(fs::read(id)?, original);
        let session = ready.file(Path::new(".config/session"))?;
        assert_eq!(fstat(session)?.st_ino, fstat(login)?.st_ino);
        for (name, pin) in ["share", "state"].into_iter().zip(&ready.roots[2..]) {
            let path = local.join(name);
            assert_eq!(fstat(pin)?.st_ino, rustix::fs::stat(&path)?.st_ino);
            if Some(name) == used {
                assert_eq!(fs::read(path.join("saved"))?, b"old");
            } else {
                assert_eq!(fstat(pin)?.st_mode & 0o777, 0o700);
                assert!(fs::read_dir(path)?.next().is_none());
            }
        }
        drop(ready);
        prepare(&who, dir.as_fd(), &app)?;
    }
    Ok(())
}

#[test]
fn a_conflict_or_incomplete_room_stays_untouched() -> io::Result<()> {
    let home = tempfile::tempdir()?;
    let dir = File::open(home.path())?;
    let (who, mut app, room) = room(home.path())?;
    let private = room.join("home");
    let local = private.join(".local");
    let id = room.join("machine-id");
    let original = fs::read(&id)?;
    let refused = |app: &App| -> io::Result<()> {
        assert!(reopen(&who, dir.as_fd(), app).is_err());
        assert!(!local.join("share").try_exists()?);
        assert_eq!(fs::read(private.join(".config/session"))?, b"login");
        Ok(())
    };
    app.decided = false;
    refused(&app)?;
    app.decided = true;
    fs::remove_dir(private.join(".cache"))?;
    refused(&app)?;
    assert!(!private.join(".cache").try_exists()?);
    fs::create_dir(private.join(".cache"))?;
    fs::write(&id, "broken")?;
    refused(&app)?;
    assert_eq!(fs::read(&id)?, b"broken");
    fs::write(&id, &original)?;
    fs::create_dir(home.path().join(".config"))?;
    let owner = home.path().join(".config/session");
    fs::write(&owner, "owner login")?;
    refused(&app)?;
    fs::rename(&owner, home.path().join("saved"))?;
    let state = local.join("state");
    symlink(home.path(), &state)?;
    refused(&app)?;
    assert_eq!(fs::read_link(&state)?, home.path());
    fs::remove_file(&state)?;
    fs::create_dir(&state)?;
    symlink(home.path(), state.join("nested"))?;
    refused(&app)?;
    assert_eq!(fs::read(home.path().join("saved"))?, b"owner login");
    assert_eq!(fs::read(id)?, original);
    Ok(())
}
