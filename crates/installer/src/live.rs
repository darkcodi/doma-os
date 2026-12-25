//! The home folder of the live desktop.

use crate::error::{Error, Result, at};
use crate::extra::{Part, unpack_shared};
use crate::folder::copy_all;
use crate::job::Job;
use crate::places::Places;
use std::path::Path;

/// Where Doma looks for the profile in a home folder.
const PROFILE: &str = ".config/doma";
/// Files that came along with a profile, below its folder.
const ALONG: &str = "home";

/// Puts the profile on the drive into the new home folder of whoever runs this, with the files that belong to it. What was
/// added in the review stays on the drive, because it may be encrypted. The installer asks for its passphrase.
pub fn fill(places: &Places, home: &Path, job: &Job) -> Result<()> {
    let profile = home.join(PROFILE);
    if profile.exists() {
        return Err(Error::other("This home folder has a profile already."));
    }
    let above = profile.parent().unwrap_or(home);
    std::fs::create_dir_all(above).map_err(at(above))?;
    let new = above.join(".doma-new");
    let _ = std::fs::remove_dir_all(&new);
    unpack_shared(&crate::drive::bundle(places), Part::Everything, &new, job)?;
    std::fs::rename(&new, &profile).map_err(at(&profile))?;
    let along = profile.join(ALONG);
    match along.is_dir() {
        true => copy_all(&along, home, |_| true),
        false => Ok(()),
    }
}
