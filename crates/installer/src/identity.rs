//! What makes this computer different from every other one: its keys, its number and the owner's password. All of it is
//! new, whatever came along.

use crate::error::{Error, Result, at};
use crate::home::root_file;
use crate::job::Job;
use crate::places::Places;
use crate::plan::random;
use crate::programs::Call;
use crate::secret::Secret;
use std::path::Path;
use yescrypt::{Mode, Params, PasswordHasher, Yescrypt};

/// The password as NixOS stores it. `/etc/shadow` never sees the password itself.
///
/// It costs as much to guess as one from `passwd` (`rounds` in `nix/modules/doma-keys.nix`): 128 MB and about 150 ms. The same password opens
/// Doma Keys, so this must not be the easier place to try it.
pub(crate) fn password_hash(password: &Secret) -> Result<String> {
    let usual = Params::default();
    let cost = Params::new(Mode::default(), usual.n() << 3, usual.r(), usual.p());
    let cost =
        cost.map_err(|error| Error::other(format!("The password can't be stored: {error}.")))?;
    let hash = Yescrypt::from(cost)
        .hash_password_with_salt(password.expose().as_bytes(), &random::<16>()?)
        .map_err(|error| Error::other(format!("The password can't be stored: {error}.")))?;
    Ok(hash.as_str().to_owned())
}

/// `/persistent/doma/accounts/<user>.hash`, for root only.
pub(crate) fn write_password(places: &Places, login: &str, password: &Secret) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let folder = places.persistent().join("doma/accounts");
    std::fs::create_dir_all(&folder).map_err(at(&folder))?;
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o700))
        .map_err(at(&folder))?;
    root_file(
        &folder.join(format!("{login}.hash")),
        format!("{}\n", password_hash(password)?).as_bytes(),
        0o600,
    )
}

/// The number of this installation.
pub(crate) fn write_machine(places: &Places) -> Result<()> {
    let etc = places.persistent().join("system/etc");
    let mut id = random::<16>()?;
    // systemd wants a random UUID, version 4.
    id[6] = id[6] & 0x0f | 0x40;
    id[8] = id[8] & 0x3f | 0x80;
    // The second one is only for `nixos-install`, which names the first entry of the boot menu after it. With another
    // number there, the first update wouldn't recognize that entry, and Doma would have to prove itself again.
    for place in [&etc, &places.target.join("etc")] {
        root_file(
            &place.join("machine-id"),
            format!("{}\n", hex::encode(id)).as_bytes(),
            0o444,
        )?;
    }
    Ok(())
}

/// Makes an SSH key without a passphrase.
pub(crate) fn make_key(places: &Places, path: &Path, comment: &str, job: &Job) -> Result<()> {
    Call::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", comment, "-f"])
        .arg(path)
        .run(places, job, "make a key for this computer")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use yescrypt::PasswordVerifier;

    #[test]
    fn passwords_are_stored_as_nixos_reads_them() {
        let password = Secret::new("geheim");
        let hash = password_hash(&password).unwrap();
        // As `mkpasswd -m yescrypt -R 8` has it.
        assert!(hash.starts_with("$y$jCT$"), "{hash}");
        assert_ne!(hash, password_hash(&password).unwrap());
        assert!(!hash.contains("geheim"));
        // Made with `mkpasswd -m yescrypt`.
        let theirs = "$y$j9T$D06Zo5Pji9VWRtu0hNxMy0$89acdvl.FpmEtiCkXwcfJ3zK5cg7g8mgC84gDCkVjs3";
        assert!(
            Yescrypt::default()
                .verify_password(b"geheim", theirs)
                .is_ok()
        );
        assert!(
            Yescrypt::default()
                .verify_password(b"Geheim", theirs)
                .is_err()
        );
        assert!(
            Yescrypt::default()
                .verify_password(b"geheim", hash.as_str())
                .is_ok()
        );
    }
}
