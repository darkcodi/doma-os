use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::NamedTempFile;

/// TCP port for both address families.
pub const PORT: u16 = 42173;

/// A computer the user chose. The key is public. Never follow a changed key at
/// the same IP silently; adding that computer again checks ownership afresh.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub address: SocketAddr,
    pub name: String,
    pub(crate) key: String,
    pub(crate) tailscale: bool,
}

#[derive(Debug, Clone)]
pub struct State {
    pub(crate) root: PathBuf,
    pub(crate) cache: PathBuf,
    pub(crate) standalone: bool,
    pub(crate) editor: Option<std::sync::Arc<crate::preferences::Editor>>,
}

pub(crate) fn private(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)
        .with_context(|| format!("Cannot create {}", path.display()))
}

pub(crate) fn millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(crate) fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut temp = NamedTempFile::new_in(path.parent().context("A folder is missing")?)?;
    temp.write_all(bytes)?;
    temp.persist(path)?;
    Ok(())
}

pub(crate) fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => Ok(result?),
    }
}

fn directory(override_var: &str, xdg: &str, fallback: &str) -> Result<PathBuf> {
    if let Some(path) = env::var_os(override_var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Ok(path);
    }
    let base = env::var_os(xdg)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(fallback)))
        .context("No home folder for build settings")?;
    Ok(base.join("doma/builds"))
}

pub(crate) fn computer() -> String {
    let name = fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let name = name.trim();
    if name.is_empty() {
        "Doma".to_owned()
    } else {
        name.to_owned()
    }
}

impl State {
    /// Discovering paths is cheap, even when a local Cargo command goes straight
    /// through. Avoid leaving directories on a computer that never uses builds.
    pub fn discover() -> Result<Self> {
        Ok(Self {
            root: directory("DOMA_BUILD_STATE", "XDG_STATE_HOME", ".local/state")?,
            cache: directory("DOMA_BUILD_CACHE", "XDG_CACHE_HOME", ".cache")?,
            standalone: false,
            editor: None,
        })
    }

    pub fn new(root: PathBuf, cache: PathBuf) -> Self {
        Self {
            root,
            cache,
            standalone: true,
            editor: None,
        }
    }

    pub fn remote(&self) -> Result<Option<Server>> {
        let paired = self.paired()?;
        if self.managed()? {
            let expected = self.preferred_remote()?;
            return Ok(paired.filter(|server| Some(server.address) == expected));
        }
        Ok(paired)
    }

    pub(crate) fn paired(&self) -> Result<Option<Server>> {
        let path = self.root.join("remote.json");
        match File::open(&path) {
            Ok(file) => Ok(Some(serde_json::from_reader(file).context(
                "The build server settings could not be read. Add the server again.",
            )?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn disconnect(&self) -> Result<()> {
        let mut settings = self.settings()?;
        if settings.mode == crate::BuildMode::Remote {
            settings.mode = crate::BuildMode::Normal;
        }
        self.set_destination(&settings, None)?;
        remove(&self.root.join("remote.json"))
    }

    /// The optional port lets two servers coexist in tests. A bare IPv6 address
    /// always uses the default port, including when its last group is decimal.
    pub fn connect(&self, address: &str, code: Option<&str>) -> Result<Server> {
        self.connect_with(address, code, self.settings()?.connected())
    }

    /// As [`Self::connect`], and from then on no other computer can build here.
    pub fn connect_alone(&self, address: &str, code: Option<&str>) -> Result<Server> {
        let settings = crate::Settings {
            incoming: false,
            ..self.settings()?.connected()
        };
        self.connect_with(address, code, settings)
    }

    fn connect_with(
        &self,
        address: &str,
        code: Option<&str>,
        settings: crate::Settings,
    ) -> Result<Server> {
        let address = address.trim();
        let address = address
            .parse::<IpAddr>()
            .map(|ip| SocketAddr::new(ip, PORT))
            .or_else(|_| address.parse::<SocketAddr>())
            .context("Enter the IP address of the build server.")?;
        ensure!(
            address.port() != 0 && !address.ip().is_unspecified() && !address.ip().is_multicast(),
            "Enter the IP address of the build server."
        );
        let code = code.map(str::trim).filter(|s| !s.is_empty());
        let server = crate::auth::pair(self, address, code)?;
        let path = self.root.join("remote.json");
        let old = fs::read(&path).ok();
        atomic(&path, &serde_json::to_vec(&server)?)?;
        if let Err(error) = self.set_destination(&settings, Some(address)) {
            if let Some(bytes) = old {
                atomic(&path, &bytes)?;
            } else {
                remove(&path)?;
            }
            return Err(error);
        }
        Ok(server)
    }
}
