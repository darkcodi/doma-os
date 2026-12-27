//! Where a stand-in may work: on a virtual screen and nowhere else.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The screen that this program belongs to.
#[derive(Debug, Clone)]
pub struct Screen {
    pub home: PathBuf,
    /// Doma's own state in that home, `DOMA_STATE`.
    pub state: PathBuf,
    /// What `/persistent` is on a real computer.
    pub persistent: PathBuf,
    /// What `/nix/store` is, see [`crate::store`].
    pub store: PathBuf,
    /// The owner's links to sets of apps, `/nix/var/nix/profiles/per-user/<owner>` on a real computer.
    pub apps: PathBuf,
    /// What the screen is called, `DOMA_SCREEN`.
    pub name: String,
    pub user: String,
}

impl Screen {
    /// Refuses everywhere else. A stand-in must never take a name on the owner's bus or touch the owner's files.
    pub fn here() -> Result<Screen, String> {
        let get = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let Some(name) = get("DOMA_SCREEN") else {
            return Err(
                "doma-fake stands in for parts of Doma on a virtual screen, and this isn't one: DOMA_SCREEN isn't set."
                    .into(),
            );
        };
        let folder = |name: &str| {
            get(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = folder("HOME").ok_or("HOME has to name the home folder of the screen.")?;
        let state = folder("DOMA_STATE").unwrap_or_else(|| home.join(".local/state/doma"));
        // Both kinds of screens have these beside the home folder.
        let beside = |variable: &str, name: &str| {
            folder(variable).unwrap_or_else(|| home.parent().unwrap_or(&home).join(name))
        };
        let persistent = beside("DOMA_PERSISTENT", "persistent");
        let store = beside("DOMA_STORE", "store");
        let apps = beside("DOMA_APPS", "apps");
        let user = get("USER")
            .and_then(|name| name.into_string().ok())
            .filter(|name| !name.contains('/') && !name.starts_with('.'))
            .unwrap_or_else(|| "doma".into());
        Ok(Screen {
            home,
            state,
            persistent,
            store,
            apps,
            name: name.to_string_lossy().into_owned(),
            user,
        })
    }

    /// Something else that belongs to this screen, next to its home folder.
    pub fn beside(&self, name: &str) -> PathBuf {
        self.home.parent().unwrap_or(&self.home).join(name)
    }

    /// Whether the home folder is one that was made for a screen. The folder around a real one, such as `/home`, belongs
    /// to root.
    pub fn check_home(&self) -> Result<(), String> {
        let around = self.home.parent().unwrap_or(Path::new("/"));
        let me = rustix::process::geteuid().as_raw();
        match std::fs::metadata(around) {
            Ok(found) if found.uid() == me => Ok(()),
            Ok(_) => Err(format!(
                "{} isn't the home folder of a virtual screen, so nothing in it gets moved.",
                self.home.display()
            )),
            Err(e) => Err(format!("{} can't be read: {e}.", around.display())),
        }
    }

    /// Now, or the time at which the screen's clock stands still.
    pub fn now(&self) -> jiff::Timestamp {
        std::env::var("DOMA_CLOCK")
            .ok()
            .and_then(|clock| clock.parse().ok())
            .unwrap_or_else(jiff::Timestamp::now)
    }
}

/// The address of a bus from this variable. Without one, a program would look for the owner's.
pub fn bus(variable: &str) -> Result<String, String> {
    let address = std::env::var(variable).unwrap_or_default();
    if address.is_empty() {
        return Err(format!(
            "{variable} isn't set. It has to name the bus of the virtual screen."
        ));
    }
    if is_a_real_bus(&address, rustix::process::getuid().as_raw()) {
        return Err(format!(
            "{variable} names a bus of this computer and not that of a virtual screen."
        ));
    }
    Ok(address)
}

fn is_a_real_bus(address: &str, user: u32) -> bool {
    let of_the_user = format!("unix:path=/run/user/{user}/bus");
    address
        .split([',', ';'])
        .any(|part| part == of_the_user || part.ends_with("/run/dbus/system_bus_socket"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buses_of_this_computer_are_known() {
        for real in [
            "unix:path=/run/user/1000/bus",
            "unix:path=/run/user/1000/bus,guid=0123",
            "unix:path=/x;unix:path=/run/user/1000/bus",
            "unix:path=/run/dbus/system_bus_socket",
            "unix:path=/var/run/dbus/system_bus_socket",
        ] {
            assert!(is_a_real_bus(real, 1000), "{real}");
        }
        for own in [
            "unix:path=/run/user/1000/doma-screens/files/run/bus",
            "unix:path=/tmp/x/bus.sock,guid=0123",
        ] {
            assert!(!is_a_real_bus(own, 1000), "{own}");
        }
    }
}
