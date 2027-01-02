//! The trusted launcher selects the exact output of nix/rooms/fhs.nix.
//! Bind the directory over NixOS's /lib64 stub only in the child. The
//! executable grant and execveat still name the verified Electron file.
mod elf;

use super::{Verified, protected, refused};
use elf::Elf;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ffi::CString,
    fs::File,
    io,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};

const LOADER: &str = "ld-linux-x86-64.so.2";
const INTERPRETER: &str = "/lib64/ld-linux-x86-64.so.2";

fn libraries(output: &Path) -> io::Result<PathBuf> {
    let hash = output
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_suffix("-doma-usual-linux"))
        .ok_or_else(refused)?;
    if !cfg!(target_arch = "x86_64")
        || output.parent() != Some(Path::new("/nix/store"))
        || hash.len() != 32
        || !hash
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return Err(refused());
    }
    let libs = output.join("usr/lib64");
    if libs.canonicalize()?.as_os_str() != libs.as_os_str() {
        return Err(refused());
    }
    Ok(libs)
}

fn installed(path: &Path) -> io::Result<PathBuf> {
    let real = path.canonicalize()?;
    if !real.starts_with("/nix/store") || !real.is_file() {
        return Err(refused());
    }
    Ok(real)
}

fn paths(value: Option<&str>) -> io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for folder in value
        .filter(|v| !v.is_empty())
        .into_iter()
        .flat_map(|s| s.split(':'))
    {
        let path = Path::new(folder);
        if !path.starts_with("/nix/store")
            || folder.contains('$')
            || path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            return Err(io::Error::other(format!(
                "Untrusted library search path {folder}"
            )));
        }
        paths.push(path.to_owned());
    }
    Ok(paths)
}

// Limit this proof to a bundled Electron with $ORIGIN and libffmpeg.
// No relative names, writable search paths, fallbacks to the host's
// cache or a private libc. Follow the store libraries' own search lists.
fn electron(app: &Elf) -> io::Result<()> {
    if app.interpreter.as_deref() != Some(INTERPRETER)
        || app.rpath.as_deref() != Some("$ORIGIN")
        || app.runpath.is_some()
        || !app.needed.iter().any(|name| name == "libffmpeg.so")
        || !app.needed.iter().any(|name| name == LOADER)
    {
        return Err(refused());
    }
    Ok(())
}

fn versions(
    required: Vec<(String, String)>,
    found: &BTreeMap<String, BTreeSet<String>>,
) -> io::Result<()> {
    for (name, version) in required {
        if !found.get(&name).is_some_and(|defs| defs.contains(&version)) {
            return Err(io::Error::other(format!("Missing {version} in {name}")));
        }
    }
    Ok(())
}

fn closure(file: &File, folder: &Path, libs: &Path) -> io::Result<usize> {
    let app = Elf::read(file)?;
    electron(&app)?;
    let loader = installed(&libs.join(LOADER))?;
    if loader.file_name().is_none_or(|s| s != LOADER) || folder.join("glibc-hwcaps").try_exists()? {
        return Err(refused());
    }
    let mut queue = VecDeque::from([(app, true)]);
    let mut found = BTreeMap::new();
    while let Some((image, bundled)) = queue.pop_front() {
        let search = if bundled {
            if [image.rpath.as_deref(), image.runpath.as_deref()]
                .into_iter()
                .flatten()
                .any(|s| s != "$ORIGIN")
            {
                return Err(refused());
            }
            vec![libs.to_owned()]
        } else {
            let mut search = paths(image.rpath.as_deref())?;
            search.push(libs.to_owned());
            search.extend(paths(image.runpath.as_deref())?);
            search
        };
        for name in image.needed {
            let absolute = !bundled
                && Path::new(&name).starts_with("/nix/store")
                && !name.split('/').any(|s| s == "..");
            if name.len() > 255
                || name.contains('$')
                || !absolute && (!name.starts_with("lib") && name != LOADER || name.contains('/'))
                || found.len() >= 256
            {
                return Err(io::Error::other(format!("Invalid library name {name}")));
            }
            if found.contains_key(&name) {
                continue;
            }
            let local = folder.join(&name);
            let bundled = name == "libffmpeg.so";
            let path = if absolute {
                installed(Path::new(&name))?
            } else if bundled {
                if !local.symlink_metadata()?.is_file() {
                    return Err(refused());
                }
                local
            } else {
                if local.try_exists()? {
                    return Err(io::Error::other(format!("The package shadows {name}")));
                }
                let path = search
                    .iter()
                    .map(|p| p.join(&name))
                    .find(|p| p.is_file())
                    .ok_or_else(|| io::Error::other(format!("Missing {name}")))?;
                installed(&path)?
            };
            let mut dependency = Elf::read(&File::open(&path)?)
                .map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?;
            found.insert(name, std::mem::take(&mut dependency.provides));
            queue.push_back((dependency, bundled));
        }
        versions(image.requires, &found)?;
    }
    Ok(found.len())
}

/// Static inspection of a disposable, unprivileged copy. This confers
/// no authority to select or execute the program or its libraries.
pub fn check_runtime(program: &Path, output: &Path) -> io::Result<usize> {
    closure(
        &File::open(program)?,
        program.parent().ok_or_else(refused)?,
        &libraries(output)?,
    )
}

pub(super) struct Runtime {
    _libraries: File,
    source: CString,
    pub setting: CString,
}

impl Verified {
    /// Called only on the root-owned sealed extraction. The launcher
    /// supplies the exact store output, never a link in the user's home.
    pub fn with_runtime(mut self, output: &Path) -> io::Result<Self> {
        let libs = libraries(output)?;
        let folder = self.path.parent().ok_or_else(refused)?;
        if !protected(Path::new("/lib64"))?.is_dir()
            || !protected(&libs)?.is_dir()
            || !protected(&installed(&libs.join(LOADER))?)?.is_file()
            || !protected(&folder.join("libffmpeg.so"))?.is_file()
        {
            return Err(refused());
        }
        let directory = File::open(&libs)?;
        if !rustix::fs::fstatvfs(&directory)?
            .f_flag
            .contains(rustix::fs::StatVfsMountFlags::RDONLY)
        {
            return Err(refused());
        }
        closure(&self.file, folder, &libs)?;
        self.runtime = Some(Runtime {
            source: CString::new(format!("/proc/self/fd/{}", directory.as_raw_fd()))?,
            setting: CString::new(format!("LD_LIBRARY_PATH={}", libs.display()))?,
            _libraries: directory,
        });
        Ok(self)
    }
}

impl Runtime {
    pub fn bind(&self) -> bool {
        let none = std::ptr::null::<libc::c_char>();
        // SAFETY: only raw syscalls and strings prepared before clone.
        unsafe {
            libc::syscall(
                libc::SYS_mount,
                self.source.as_ptr(),
                c"/lib64".as_ptr(),
                none,
                libc::MS_BIND,
                none,
            ) == 0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interpreter_and_its_search_paths_cannot_come_from_the_user() -> io::Result<()> {
        let mut app = Elf {
            interpreter: Some(INTERPRETER.into()),
            rpath: Some("$ORIGIN".into()),
            needed: vec!["libffmpeg.so".into(), LOADER.into()],
            ..Default::default()
        };
        electron(&app)?;
        app.interpreter = Some("/tmp/ld.so".into());
        assert!(electron(&app).is_err());
        app.interpreter = Some(INTERPRETER.into());
        app.runpath = Some("$ORIGIN:/tmp".into());
        assert!(electron(&app).is_err());
        for bad in [
            "/home/app",
            ".",
            "/nix/store/../user",
            "/nix/store/x:",
            "$ORIGIN",
        ] {
            assert!(paths(Some(bad)).is_err());
        }
        assert!(libraries(Path::new("/home/app/usual-linux")).is_err());
        assert!(installed(Path::new("/dev/null")).is_err());
        Ok(())
    }

    #[test]
    fn an_incompatible_library_keeps_the_app_in_its_room() -> io::Result<()> {
        let name = "libc.so.6".to_owned();
        let available = BTreeMap::from([(name.clone(), BTreeSet::from(["GLIBC_2.25".to_owned()]))]);
        versions(vec![(name.clone(), "GLIBC_2.25".into())], &available)?;
        assert!(versions(vec![(name, "GLIBC_2.26".into())], &available).is_err());
        assert!(versions(vec![("libm.so.6".into(), "GLIBC_2.25".into())], &available).is_err());
        Ok(())
    }
}
