//! The three requests that only Btrfs understands. This and [`crate::mounter`] hold all of the crate's unsafe code.

use rustix::fd::BorrowedFd;
use rustix::io::{self, Errno};
use rustix::ioctl::{Getter, Opcode, Setter, ioctl, opcode};
use std::ffi::CStr;

const BTRFS: u8 = 0x94;
const READ_ONLY: u64 = 1 << 1;
/// The inode number of the top of every subvolume.
const TOP: u64 = 256;

/// `struct btrfs_ioctl_vol_args`.
#[repr(C)]
struct VolumeArgs {
    fd: i64,
    name: [u8; 4088],
}

const SNAP_DESTROY: Opcode = opcode::write::<VolumeArgs>(BTRFS, 15);
const SUBVOL_GETFLAGS: Opcode = opcode::read::<u64>(BTRFS, 25);
const SUBVOL_SETFLAGS: Opcode = opcode::write::<u64>(BTRFS, 26);

/// Removes a whole subvolume at once, however many files it holds. Fails if it isn't one, or if it has others in it.
pub fn remove_subvolume(folder: BorrowedFd<'_>, name: &CStr) -> io::Result<()> {
    let bytes = name.to_bytes();
    let mut args = VolumeArgs {
        fd: 0,
        name: [0; 4088],
    };
    // One byte stays zero.
    if bytes.len() >= args.name.len() || bytes.contains(&b'/') {
        return Err(Errno::INVAL);
    }
    args.name[..bytes.len()].copy_from_slice(bytes);
    // SAFETY: BTRFS_IOC_SNAP_DESTROY reads a `btrfs_ioctl_vol_args`, which `VolumeArgs` mirrors, and keeps no pointer.
    unsafe { ioctl(folder, Setter::<SNAP_DESTROY, VolumeArgs>::new(args)) }
}

/// Takes read-only off the snapshot that this folder is the top of. Nobody can remove files from it otherwise. Does
/// nothing for any other folder.
pub fn make_writable(folder: BorrowedFd<'_>) -> io::Result<()> {
    if crate::disk::stat_open(folder)?.inode != TOP {
        return Ok(());
    }
    // SAFETY: BTRFS_IOC_SUBVOL_GETFLAGS writes one u64.
    let flags = unsafe { ioctl(folder, Getter::<SUBVOL_GETFLAGS, u64>::new()) }?;
    if flags & READ_ONLY != 0 {
        // SAFETY: BTRFS_IOC_SUBVOL_SETFLAGS reads one u64.
        unsafe {
            ioctl(
                folder,
                Setter::<SUBVOL_SETFLAGS, u64>::new(flags & !READ_ONLY),
            )
        }?;
    }
    Ok(())
}
