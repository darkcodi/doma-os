//! Where everything is on a Doma computer. Tests put all of it into a temporary folder.

use crate::error::{Error, Result};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// Folders and programs the helper works with. They come from the command line, which only the unit that starts the
/// helper decides, and never from a caller.
#[derive(Debug, Clone, clap::Args)]
pub struct Places {
    /// The helper's own folder. Only root may write to it.
    #[arg(long, global = true, default_value = "/var/lib/doma/activation")]
    pub state: PathBuf,
    /// The folder with the system profile and its generations.
    #[arg(long, global = true, default_value = "/nix/var/nix/profiles")]
    pub profiles: PathBuf,
    /// The Nix store.
    #[arg(long, global = true, default_value = "/nix/store")]
    pub store: PathBuf,
    /// The system that is running.
    #[arg(long, global = true, default_value = "/run/current-system")]
    pub running: PathBuf,
    /// The system the computer was started with. Its kernel is the one that runs.
    #[arg(long, global = true, default_value = "/run/booted-system")]
    pub booted: PathBuf,
    /// One folder for each signed-in user, named after the user ID.
    #[arg(long, global = true, default_value = "/run/user")]
    pub users: PathBuf,
    /// The variables of the firmware, a file for each.
    #[arg(long, global = true, default_value = "/sys/firmware/efi/efivars")]
    pub firmware: PathBuf,
    /// What systemd-boot has to start, on the partition that the computer starts from.
    #[arg(long, global = true, default_value = "/boot/loader/entries")]
    pub entries: PathBuf,
    /// The folder with the programs `nix`, `nix-env` and `nix-store`.
    #[arg(long, global = true, default_value = "/run/current-system/sw/bin")]
    pub nix: PathBuf,
    /// The folder with the programs `systemd-run` and `systemctl`.
    #[arg(long, global = true, default_value = "/run/current-system/sw/bin")]
    pub systemd: PathBuf,
    /// Where programs run that need a unit of their own.
    #[arg(long, global = true, value_enum, default_value = "system")]
    pub units: Units,
}

/// Who runs the programs that need a unit of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Units {
    /// The system's service manager. For the helper, which is root.
    System,
    /// The user's own service manager. For a program that uses the library in a session.
    User,
    /// Nobody: programs are started directly. For tests and installers without systemd. Nothing then limits memory or
    /// priority.
    None,
}

impl Units {
    fn name(self) -> &'static str {
        match self {
            Units::System => "system",
            Units::User => "user",
            Units::None => "none",
        }
    }
}

impl Default for Places {
    /// The places on an installed computer.
    fn default() -> Places {
        let programs = PathBuf::from("/run/current-system/sw/bin");
        Places {
            state: "/var/lib/doma/activation".into(),
            profiles: "/nix/var/nix/profiles".into(),
            store: "/nix/store".into(),
            running: "/run/current-system".into(),
            booted: "/run/booted-system".into(),
            users: "/run/user".into(),
            firmware: "/sys/firmware/efi/efivars".into(),
            entries: "/boot/loader/entries".into(),
            nix: programs.clone(),
            systemd: programs,
            units: Units::System,
        }
    }
}

impl Places {
    /// The same places again, for a program that this one starts.
    pub fn arguments(&self) -> Vec<OsString> {
        let mut arguments = Vec::new();
        for (name, value) in [
            ("--state", &self.state),
            ("--profiles", &self.profiles),
            ("--store", &self.store),
            ("--running", &self.running),
            ("--booted", &self.booted),
            ("--users", &self.users),
            ("--firmware", &self.firmware),
            ("--entries", &self.entries),
            ("--nix", &self.nix),
            ("--systemd", &self.systemd),
        ] {
            arguments.push(name.into());
            arguments.push(value.into());
        }
        arguments.push("--units".into());
        arguments.push(self.units.name().into());
        arguments
    }

    /// The system profile. A link to the generation that starts by default.
    pub fn profile(&self) -> PathBuf {
        self.profiles.join("system")
    }

    /// Checks that a path names something directly in the store, such as `/nix/store/<hash>-nixos-system-desktop`.
    ///
    /// Every store path that is about to be run or recorded goes through here, also those that Nix printed.
    pub fn in_store(&self, path: &Path) -> Result<PathBuf> {
        let odd = || Error::failed(format!("{} isn't a path in the Nix store.", path.display()));
        let name = path.strip_prefix(&self.store).map_err(|_| odd())?;
        let mut parts = name.components();
        let (Some(Component::Normal(name)), None) = (parts.next(), parts.next()) else {
            return Err(odd());
        };
        let name = name.to_str().ok_or_else(odd)?;
        if !is_store_name(name) {
            return Err(odd());
        }
        Ok(self.store.join(name))
    }
}

/// 32 characters of Nix's own base 32, a dash and a name from a small set of characters.
fn is_store_name(name: &str) -> bool {
    let Some((hash, rest)) = name.split_at_checked(32) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix('-') else {
        return false;
    };
    hash.bytes().all(|byte| {
        byte.is_ascii_digit() || (byte.is_ascii_lowercase() && !b"eotu".contains(&byte))
    }) && !rest.is_empty()
        && name.len() <= 211 + 33
        && rest
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+-._?=".contains(&byte))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Places inside one folder.
    pub(crate) fn inside(folder: &Path) -> Places {
        Places {
            state: folder.join("state"),
            profiles: folder.join("profiles"),
            store: folder.join("store"),
            running: folder.join("run/current-system"),
            booted: folder.join("run/booted-system"),
            users: folder.join("run/user"),
            firmware: folder.join("efivars"),
            entries: folder.join("entries"),
            nix: folder.join("bin"),
            systemd: folder.join("bin"),
            units: Units::None,
        }
    }

    #[test]
    fn only_paths_directly_in_the_store_count() {
        let places = Places {
            store: "/nix/store".into(),
            ..inside(Path::new("/tmp"))
        };
        let hash = "1zwi6bgrgmvrb4z318v1xwxyv4rm8fl6";
        let good = format!("/nix/store/{hash}-nixos-system-desktop-26.11");
        assert_eq!(places.in_store(Path::new(&good)).unwrap(), Path::new(&good));
        for bad in [
            format!("{good}/bin"),
            format!("/nix/store/../../tmp/{hash}-x"),
            format!("/nix/store/{hash}"),
            format!("/nix/store/{hash}-"),
            format!("/nix/store/{hash}-a b"),
            format!("/nix/store/{hash}-a\n"),
            "/nix/store/eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee-x".into(),
            "/nix/store/--option-aaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            "/nix/store".into(),
            "/etc/passwd".into(),
            String::new(),
        ] {
            assert!(places.in_store(Path::new(&bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn places_survive_the_way_to_another_program() {
        use clap::Parser;
        #[derive(Parser)]
        struct Line {
            #[command(flatten)]
            places: Places,
        }
        let places = inside(Path::new("/tmp/a b"));
        let line = std::iter::once("x".into()).chain(places.arguments());
        assert_eq!(
            format!("{:?}", Line::parse_from(line).places),
            format!("{places:?}")
        );
        // Without arguments, the command line and the library agree.
        assert_eq!(
            format!("{:?}", Line::parse_from(["x"]).places),
            format!("{:?}", Places::default())
        );
    }
}
