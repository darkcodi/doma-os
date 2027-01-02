//! Read and wait on the same open file so an exit cannot be lost between them.
use super::Group;
use std::{
    fs::File,
    io::{self, Seek},
    os::fd::{AsFd, AsRawFd, BorrowedFd, RawFd},
    path::Path,
};

pub struct Events(File);

impl Group {
    pub fn events(&self) -> io::Result<Events> {
        Events::open(self.folder())
    }
}

impl Events {
    pub(super) fn open(folder: &Path) -> io::Result<Self> {
        File::open(folder.join("cgroup.events")).map(Self)
    }

    /// Check once on opening and again after each priority notification.
    pub fn empty(&self) -> io::Result<bool> {
        let mut file = &self.0;
        file.rewind()?;
        let state = io::read_to_string(file)?;
        let mut fields = state.lines().filter_map(|s| s.strip_prefix("populated "));
        match (fields.next(), fields.next()) {
            (Some("0"), None) => Ok(true),
            (Some("1"), None) => Ok(false),
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "cgroup.events")),
        }
    }
}

impl AsFd for Events {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl AsRawFd for Events {
    fn as_raw_fd(&self) -> RawFd {
        self.0.as_raw_fd()
    }
}

#[test]
fn only_an_explicit_empty_group_ends_the_wait() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("cgroup.events");
    std::fs::write(&path, "populated 1\nfrozen 0\n")?;
    let events = Events::open(dir.path())?;
    assert!(!events.empty()?);
    for state in ["", "frozen 0", "populated 01", "populated 0\npopulated 1"] {
        std::fs::write(&path, state)?;
        assert!(events.empty().is_err());
    }
    std::fs::write(&path, "frozen 0\npopulated 0\n")?;
    assert!(events.empty()?);
    Ok(())
}
