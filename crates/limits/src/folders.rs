//! Which files a thread still reaches (Landlock).

use landlock::{
    ABI, Access, AccessFs, BitFlags, CompatLevel, Compatible, PathBeneath, Ruleset, RulesetAttr,
    RulesetCreatedAttr, RulesetError, make_bitflags, path_beneath_rules,
};
use std::{os::fd::BorrowedFd, path::PathBuf};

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
