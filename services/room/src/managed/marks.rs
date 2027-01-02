//! A socket can outlive both its creating process and the first broker.
//! Reserve a mark for this boot before attaching its cgroup program. A
//! sparse file's length advances atomically, even if the broker is killed.
use doma_launch_proof::{RECORDS, protected};
use std::{
    fs::File,
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

pub(super) fn allocate() -> io::Result<u32> {
    let root = Path::new(RECORDS);
    protected(root)?;
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .mode(0o600)
        .open(root.join(".socket-marks"))?;
    let info = file.metadata()?;
    if !info.is_file() || info.uid() != 0 || info.nlink() != 1 || info.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    reserve(file)
}

fn reserve(file: File) -> io::Result<u32> {
    file.lock()?;
    let next = u32::try_from(file.metadata()?.len())
        .ok()
        .and_then(|last| last.checked_add(1))
        .ok_or_else(|| io::Error::other("No unused socket marks left"))?;
    file.set_len(u64::from(next))?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broker_restart_and_exhaustion_never_recycle_a_mark() -> io::Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        assert_eq!(reserve(file.reopen()?)?, 1);
        assert_eq!(reserve(file.reopen()?)?, 2);
        file.as_file().set_len(u64::from(u32::MAX) - 1)?;
        assert_eq!(reserve(file.reopen()?)?, u32::MAX);
        assert!(reserve(file.reopen()?).is_err());
        assert_eq!(file.as_file().metadata()?.len(), u64::from(u32::MAX));
        Ok(())
    }
}
