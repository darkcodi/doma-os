//! What the machine is made of: the package of `nix/vm-guest`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// `guest.json` in that package.
#[derive(Debug, Clone, Deserialize)]
pub struct Guest {
    pub crosvm: PathBuf,
    pub bwrap: PathBuf,
    pub kernel: PathBuf,
    /// Every part of the kernel that the machine always needs, in the order to load them.
    pub modules: Vec<PathBuf>,
    /// Only with internet.
    pub network_modules: Vec<PathBuf>,
    /// Shows the windows outside of the machine.
    pub proxy: PathBuf,
    pub xwayland: PathBuf,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Links that the machine has, by where they are.
    #[serde(default)]
    pub links: BTreeMap<String, String>,
    /// Lists of paths in the Nix store, one in each line. What the machine may read:
    pub closure: PathBuf,
    /// And what only crosvm needs, outside of it.
    pub outside: PathBuf,
}

impl Guest {
    pub fn read(package: &Path) -> std::io::Result<Self> {
        let text = std::fs::read(package.join("guest.json"))?;
        Ok(serde_json::from_slice(&text)?)
    }

    pub fn list(file: &Path) -> std::io::Result<Vec<PathBuf>> {
        let list = std::fs::read_to_string(file)?;
        Ok(list
            .lines()
            .filter(|line| !line.is_empty())
            .map(PathBuf::from)
            .collect())
    }
}

/// These paths of the Nix store and everything that they need, as Nix knows it.
pub fn closure_of(paths: &[PathBuf]) -> std::io::Result<Vec<PathBuf>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let asked = std::process::Command::new("nix-store")
        .args(["--query", "--requisites"])
        .args(paths)
        .output()?;
    if !asked.status.success() {
        let why = String::from_utf8_lossy(&asked.stderr).trim().to_owned();
        return Err(std::io::Error::other(format!("nix-store: {why}")));
    }
    Ok(String::from_utf8_lossy(&asked.stdout)
        .lines()
        .map(PathBuf::from)
        .collect())
}
