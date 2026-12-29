//! A checkout can hold independent profiles. Only the local installation chooses which one is writable.
use crate::{Problem, check_computer_name};
use std::fs;
use std::path::{Path, PathBuf};

pub const INSTALLATION: &str = "installation";

fn invalid(path: &Path) -> Problem {
    Problem {
        code: "wrong-installation".into(), file: Some(path.display().to_string()), line: None,
        message: "This isn't the setup for this installation. Check the computer name and installation in local.toml.".into(),
    }
}

/// A host name is a single component. In particular, neither folder may be a link to another setup.
pub fn host_folder(root: &Path, name: &str) -> Result<PathBuf, Problem> {
    check_computer_name(name)?;
    let hosts = root.join("hosts");
    let folder = hosts.join(name);
    for path in [&hosts, &folder] {
        match path.symlink_metadata() {
            Ok(meta) if meta.is_dir() => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(invalid(path)),
        }
    }
    Ok(folder)
}

/// The repository and the computer name when the path is a single setup in hosts/.
pub fn host_of(folder: &Path) -> Option<(&Path, &str)> {
    let hosts = folder.parent()?;
    if hosts.file_name()? != "hosts" {
        return None;
    }
    let name = folder.file_name()?.to_str()?;
    check_computer_name(name).ok()?;
    Some((hosts.parent()?, name))
}

/// A profile at the root is an older profile, or a template on installation media.
pub fn host_names(root: &Path) -> Result<Vec<String>, Problem> {
    let mut names = Vec::new();
    if root.join("doma.toml").symlink_metadata().is_ok() {
        return Ok(names);
    }
    let hosts = root.join("hosts");
    if !hosts.try_exists().map_err(|_| invalid(&hosts))? {
        return Ok(names);
    }
    if !hosts.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(invalid(&hosts));
    }
    for entry in fs::read_dir(&hosts).map_err(|_| invalid(&hosts))? {
        let entry = entry.map_err(|_| invalid(&hosts))?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| invalid(&hosts))?;
        if name.starts_with('.') {
            continue;
        }
        let folder = host_folder(root, &name)?;
        if folder.join("doma.toml").symlink_metadata().is_ok() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

pub fn new_installation() -> std::io::Result<String> {
    fs::read_to_string("/proc/sys/kernel/random/uuid").map(|s| s.trim().to_owned())
}

pub fn installation(folder: &Path) -> Result<String, Problem> {
    let path = folder.join(INSTALLATION);
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= 37)
    {
        return Err(invalid(&path));
    }
    let id = fs::read_to_string(&path).map_err(|_| invalid(&path))?;
    let id = id.trim_end_matches('\n');
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err(invalid(&path));
    }
    Ok(id.into())
}

/// Never guess the writable setup from the hostname, the first folder, or the only folder.
pub fn local_profile(root: &Path, local: &Path) -> Result<PathBuf, Problem> {
    if let Some((checkout, _)) = host_of(root) {
        let bound = local_profile(checkout, local)?;
        if bound != root {
            return Err(invalid(root));
        }
        return Ok(bound);
    }
    #[derive(serde::Deserialize)]
    struct Local {
        computer: Option<String>,
        installation: Option<String>,
    }
    let state = match fs::read_to_string(local) {
        Ok(text) => Some(toml::from_str::<Local>(&text).map_err(|_| invalid(local))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return Err(invalid(local)),
    };
    if let Some(Local {
        computer,
        installation: Some(id),
    }) = state
    {
        let folder = host_folder(root, &computer.ok_or_else(|| invalid(local))?)?;
        if installation(&folder)? != id {
            return Err(invalid(&folder));
        }
        for name in ["assets", "secrets", "home", "hosts"] {
            let path = folder.join(name);
            match path.symlink_metadata() {
                Ok(meta) if name != "hosts" && meta.is_dir() => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                _ => return Err(invalid(&path)),
            }
        }
        return Ok(folder);
    }
    if !root.join("doma.toml").exists() && root.join("hosts").symlink_metadata().is_ok() {
        return Err(invalid(local));
    }
    Ok(root.to_owned())
}
