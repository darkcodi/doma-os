//! Check the file system independently of the service. The Nix sandbox refuses
//! extended attributes, so Doma must leave unmarked copies alone there.
use rustix::fs::{XattrFlags, fsetxattr};
use rustix::io::Errno;
use std::path::Path;

pub fn can_mark_copies(folder: &Path) -> bool {
    let probe = tempfile::tempfile_in(folder).unwrap();
    match fsetxattr(&probe, "user.doma.test", b"1", XattrFlags::empty()) {
        Ok(()) => true,
        Err(Errno::PERM | Errno::NOTSUP) => false,
        Err(error) => panic!("Cannot test extended attributes: {error}"),
    }
}
