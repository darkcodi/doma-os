//! What is known about the program of an app: where it is, which version, and what else a window about it can say. Everything comes
//! from its desktop file, from names in the Nix store and from one question to Nix, so no folder is counted.
//!
//! **Unfinished.** Apps from Flathub and downloads have no path yet, and neither has a window without an entry in the Start menu.

use crate::service::Answer;
use doma_taskbar::installed::Places;
use doma_taskbar::model::apps::Catalog;
use doma_toolkit::Carried;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const STORE: &str = "/nix/store";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Program {
    /// Where the program really is, behind all links.
    pub path: Option<PathBuf>,
    /// What the app says about itself in a few words.
    pub about: String,
    pub version: String,
    /// The app with everything that it needs, in bytes.
    pub size: Option<u64>,
    /// When this version came to this computer. Seconds since 1970.
    pub since: Option<i64>,
    /// Its entry in the Start menu.
    pub entry: Option<PathBuf>,
    /// The home folder that it has for itself.
    pub home: Option<PathBuf>,
    /// The keys that open it.
    pub keys: String,
    pub is_domas: bool,
}

/// Where the facts come from, and who shows a file.
pub trait Programs: Send + Sync {
    /// Reads the disk, so it needs a thread of its own.
    fn look(&self, app: &str) -> Program;
    /// Opens the folder of a file in Explorer, with the file selected.
    fn show(&self, file: PathBuf) -> Answer<()>;
}

pub fn is_domas(app: &str) -> bool {
    Catalog::own(app).is_some()
}

/// The apps of this computer.
pub struct Here {
    places: Places,
    home: PathBuf,
}

impl Here {
    pub fn new(places: Places, home: PathBuf) -> Here {
        Here { places, home }
    }
}

impl Programs for Here {
    fn look(&self, app: &str) -> Program {
        let is_domas = is_domas(app);
        let starts = self.places.starts(app);
        let found = match (is_domas, &starts) {
            (true, _) => self.places.program(&format!("doma-{app}")),
            (_, Some(starts)) => starts.program.clone(),
            _ => None,
        };
        let path = found.and_then(|path| path.canonicalize().ok());
        let package = path.as_deref().and_then(package);
        let (size, since) = package.as_deref().map(ask_nix).unwrap_or_default();
        let rooms = self.home.join(".local/share/doma/rooms");
        Program {
            version: package.as_deref().and_then(version).unwrap_or_default(),
            path,
            about: starts
                .as_ref()
                .map(|starts| starts.about.clone())
                .unwrap_or_default(),
            size,
            since,
            entry: starts.map(|starts| starts.file),
            home: Some(rooms.join(app).join("home")).filter(|home| !is_domas && home.is_dir()),
            keys: String::new(),
            is_domas,
        }
    }

    fn show(&self, file: PathBuf) -> Answer<()> {
        Box::pin(async move {
            let address = Carried::files([&file]).forms.first().map(|(_, address)| {
                let address = String::from_utf8_lossy(address);
                address.trim().to_owned()
            });
            let files = vec![address.unwrap_or_default()];
            let ask = async {
                let bus = zbus::Connection::session().await?;
                let name = "org.freedesktop.FileManager1";
                let place = "/org/freedesktop/FileManager1";
                bus.call_method(Some(name), place, Some(name), "ShowItems", &(files, ""))
                    .await
            };
            ask.await.map(drop).map_err(|e: zbus::Error| {
                tracing::warn!("The folder can't be shown: {e}");
                crate::service::Fault::new("Explorer doesn't answer.")
            })
        })
    }
}

/// `/nix/store/…-firefox-162.0.2`
fn package(file: &Path) -> Option<PathBuf> {
    let item = file.strip_prefix(STORE).ok()?.components().next()?;
    Some(Path::new(STORE).join(item))
}

/// `162.0.2`: what follows the first dash before a digit, as Nix itself sees it.
pub fn version(package: &Path) -> Option<String> {
    let name = package.file_name()?.to_str()?;
    let (_, name) = name.split_once('-')?;
    let at = name.match_indices('-').find_map(|(at, _)| {
        let next = name.as_bytes().get(at + 1)?;
        next.is_ascii_digit().then_some(at + 1)
    })?;
    Some(name[at..].to_owned())
}

/// `firefox-162.0.2 / bin`: the folder of a file, without what only computers read.
pub fn folder_of(file: &Path) -> String {
    let folder = file.parent().unwrap_or(file);
    let shown = match folder.strip_prefix(STORE) {
        Ok(rest) => rest.to_string_lossy().chars().skip(33).collect(),
        Err(_) => folder.display().to_string(),
    };
    shown.replace('/', " / ")
}

/// How large the package is with everything that it needs, and when it came. Nix has both in its list, and answers at once.
fn ask_nix(package: &Path) -> (Option<u64>, Option<i64>) {
    let mut ask = Command::new("nix");
    ask.args(["--extra-experimental-features", "nix-command"])
        .args(["path-info", "--json", "--json-format", "1", "-S"])
        .arg(package)
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let Ok(answer) = ask.output() else {
        return (None, None);
    };
    let known: serde_json::Value = serde_json::from_slice(&answer.stdout).unwrap_or_default();
    let known = known.as_object().and_then(|all| all.values().next());
    let known = known.cloned().unwrap_or_default();
    (
        known["closureSize"].as_u64(),
        known["registrationTime"].as_i64(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_in_the_store_has_the_version() {
        let version = |name: &str| version(&Path::new(STORE).join(name)).unwrap_or_default();
        let hash = "sdgxhc02473f2mjsjriq30mvb20g7md4";
        assert_eq!(version(&format!("{hash}-firefox-162.0.2")), "162.0.2");
        assert_eq!(version(&format!("{hash}-gtk+3-3.24.52")), "3.24.52");
        assert_eq!(version(&format!("{hash}-1password-8.12.46")), "8.12.46");
        assert_eq!(version(&format!("{hash}-doma-apps")), "");
        let file = Path::new(STORE).join(format!("{hash}-firefox-162.0.2/bin/firefox"));
        assert_eq!(folder_of(&file), "firefox-162.0.2 / bin");
        assert_eq!(
            folder_of(Path::new("/home/ana/bin/x")),
            " / home / ana / bin"
        );
    }
}
