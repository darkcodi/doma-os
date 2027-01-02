//! Which files a thread still reaches, and which programs it may start (Landlock).

use landlock::{
    ABI, Access, AccessFs, BitFlags, CompatLevel, Compatible, PathBeneath, Ruleset, RulesetAttr,
    RulesetCreatedAttr, RulesetError, make_bitflags, path_beneath_rules,
};
use std::{
    fs::File,
    io,
    os::{
        fd::BorrowedFd,
        unix::{ffi::OsStringExt, fs::FileExt},
    },
    path::{Path, PathBuf},
};

/// Everything that Linux 6.2 can refuse. An older kernel lacks a part that matters here, and then there is nothing.
const KNOWN: ABI = ABI::V3;

/// From now on, this thread reads only these files and folders, and changes only what is in the folder `into`, where it makes
/// files, folders and links. It still learns whether something else exists, but not what is in it.
///
/// Rights, owners and times are not a part of this. They are up to [`only`](crate::only).
pub fn folders(
    read: impl IntoIterator<Item = PathBuf>,
    into: Option<BorrowedFd>,
) -> Result<(), RulesetError> {
    let look: BitFlags<AccessFs> = make_bitflags!(AccessFs::{ReadFile | ReadDir});
    let work = make_bitflags!(AccessFs::{
        WriteFile | Truncate | MakeReg | MakeDir | MakeSym | RemoveFile | Refer
    });
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(KNOWN))?
        .create()?
        .add_rules(path_beneath_rules(read, look))?
        .add_rules(
            into.into_iter()
                .map(|into| Ok::<_, RulesetError>(PathBeneath::new(into, look | work))),
        )?
        .restrict_self()?;
    Ok(())
}

/// From now on, this thread and whatever it starts can start only these programs.
///
/// It is a hurdle and no wall. These programs need the loader of the C library, and that one runs whatever somebody names. But all of
/// it has the same limits. Without any program there is no loader either.
pub(crate) fn programs(these: &[PathBuf]) -> Result<(), RulesetError> {
    let loaders = these.iter().filter_map(|program| loader(program).ok()?);
    let all: Vec<PathBuf> = loaders.chain(these.iter().cloned()).collect();
    Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::Execute | AccessFs::Refer)?
        .create()?
        .add_rules(path_beneath_rules(all, AccessFs::Execute))?
        // Otherwise nothing can be moved from one folder to another, not even into the Trash.
        .add_rules(path_beneath_rules(["/"], AccessFs::Refer))?
        .restrict_self()?;
    Ok(())
}

/// What the kernel starts to start this program: `PT_INTERP` of an ELF file for 64 bits.
pub fn loader(program: &Path) -> io::Result<Option<PathBuf>> {
    let file = File::open(program)?;
    let mut head = [0; 64];
    file.read_exact_at(&mut head, 0)?;
    if !head.starts_with(b"\x7fELF\x02\x01") {
        return Ok(None);
    }
    let number = |bytes: &[u8]| {
        bytes
            .iter()
            .rev()
            .fold(0u64, |all, byte| all << 8 | u64::from(*byte))
    };
    let (table, count) = (number(&head[32..40]), number(&head[56..58]));
    for n in 0..count {
        let mut part = [0; 56];
        file.read_exact_at(&mut part, table + n * 56)?;
        if number(&part[..4]) == 3 {
            let mut name = vec![0; number(&part[32..40]).min(4096) as usize];
            file.read_exact_at(&mut name, number(&part[8..16]))?;
            name.retain(|byte| *byte != 0);
            return Ok(Some(std::ffi::OsString::from_vec(name).into()));
        }
    }
    Ok(None)
}
