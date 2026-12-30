//! One window after the other, for the questions that programs of the owner ask. A program that asks in a loop is turned away, not given
//! a thousand windows.

use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;
use std::fs::File;
use std::path::{Path, PathBuf};

/// So many can wait, with the one that shows.
const MOST: usize = 8;

/// Kept for as long as the window shows.
#[derive(Debug)]
pub struct Turn {
    _place: File,
    _window: File,
}

/// Waits until no other question shows. `None` without a folder for the session, where nobody else can be told.
pub fn wait() -> Result<Option<Turn>, String> {
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(runtime) => wait_in(&PathBuf::from(runtime).join("doma/questions")).map(Some),
        None => Ok(None),
    }
}

/// The kernel lets go of both files when the program ends, whatever happens to it.
pub fn wait_in(folder: &Path) -> Result<Turn, String> {
    let said = |error: std::io::Error| format!("{} can't be used: {error}", folder.display());
    std::fs::create_dir_all(folder).map_err(said)?;
    let open = |name: String| {
        let mut options = File::options();
        options.create(true).truncate(false).write(true);
        options.open(folder.join(name)).map_err(said)
    };
    let mut place = None;
    for at in 0..MOST {
        let file = open(format!("place-{at}"))?;
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => {
                place = Some(file);
                break;
            }
            Err(Errno::WOULDBLOCK) => {}
            Err(error) => return Err(said(error.into())),
        }
    }
    let Some(place) = place else {
        return Err("too many questions are waiting already".into());
    };
    let window = open("window".into())?;
    loop {
        match flock(&window, FlockOperation::LockExclusive) {
            Ok(()) => break,
            Err(Errno::INTR) => {}
            Err(error) => return Err(said(error.into())),
        }
    }
    Ok(Turn {
        _place: place,
        _window: window,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn one_after_the_other_and_not_too_many() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("questions");
        let first = wait_in(&place).unwrap();
        let (say, said) = channel();
        let others: Vec<_> = (1..MOST)
            .map(|at| {
                let (say, place) = (say.clone(), place.clone());
                std::thread::spawn(move || {
                    let turn = wait_in(&place).unwrap();
                    say.send(at).unwrap();
                    drop(turn);
                })
            })
            .collect();
        // Once all of them wait, there is no place left.
        let refused = loop {
            // A turn that somebody gives back at once is no harm: the first one still shows, so nobody else can have it.
            let taken = (0..MOST).all(|at| {
                let file = File::options()
                    .write(true)
                    .open(place.join(format!("place-{at}")));
                file.is_ok_and(|file| {
                    flock(&file, FlockOperation::NonBlockingLockExclusive).is_err()
                })
            });
            if taken {
                break wait_in(&place).unwrap_err();
            }
            std::thread::yield_now();
        };
        assert!(refused.contains("too many"), "{refused}");
        assert!(said.try_recv().is_err(), "the first one still shows");
        drop(first);
        for other in others {
            other.join().unwrap();
        }
        assert_eq!(said.try_iter().count(), MOST - 1);
    }
}
