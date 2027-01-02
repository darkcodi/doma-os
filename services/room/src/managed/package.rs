//! An opt-in proof for a signed Debian app with Electron bundled in
//! usr/lib/<package>. Never read executable files from its installed tree.
use super::Broker;
use anyhow::{Result, ensure};
use doma_launch_proof::{
    RECORDS,
    launch::{Verified, digest, verify},
    protected,
};
use rustix::fs::{Mode, OFlags, ResolveFlags, openat2};
use rustix::process::{DumpableBehavior, Gid, Resource, Uid, set_dumpable_behavior};
use std::{
    fs::{self, File, Permissions},
    io,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, PermissionsExt, chown},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::TempDir;

pub(super) struct Package {
    pub image: Verified,
    pub resources: File,
    _stage: TempDir,
}

fn drop_rights(uid: u32, gid: u32) -> Result<()> {
    ensure!(![0, u32::MAX].contains(&uid) && ![0, u32::MAX].contains(&gid));
    let uid = Uid::from_raw(uid);
    let gid = Gid::from_raw(gid);
    rustix::thread::set_thread_groups(&[])?;
    rustix::thread::set_thread_res_gid(gid, gid, gid)?;
    rustix::thread::set_thread_res_uid(uid, uid, uid)?;
    Ok(())
}

/// The managed example calls this before starting any threads. Its working
/// directory is behind a root-only parent. No descriptor or working directory
/// is exposed to another process of the same user while unpacking.
pub fn read_package(uid: u32, gid: u32, name: &str, version: &str) -> Result<()> {
    doma_limits::inherit_nothing()?;
    drop_rights(uid, gid)?;
    rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::KILL))?;
    set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    doma_limits::at_most(&[
        (Resource::As, 3 << 30),
        (Resource::Core, 0),
        (Resource::Cpu, 120),
    ])?;
    let file = File::from(rustix::io::dup(std::io::stdin())?);
    doma_downloads::read_deb(file, name, version)?;
    Ok(())
}

// Check the type before opening for data. The name may be swapped at any
// time, but the descriptor always denotes the object that we inspected.
fn input(home: &File, uid: u32, relative: &Path) -> io::Result<File> {
    let pin = File::from(openat2(
        home,
        relative,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
    )?);
    let info = pin.metadata()?;
    if !info.is_file() || info.uid() != uid || info.nlink() != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    File::open(format!("/proc/thread-self/fd/{}", pin.as_raw_fd()))
}

// The isolated reader has exited, and no other process can cross the
// private parent. Reject links at every level, including the package root.
fn tree(folder: &Path, name: &str) -> Result<PathBuf> {
    ensure!(Path::new(name).file_name().is_some_and(|part| part == name));
    let mut root = folder.to_owned();
    for part in ["usr", "lib", name] {
        root.push(part);
        ensure!(fs::symlink_metadata(&root)?.is_dir());
    }
    Ok(root)
}

fn inspect(
    path: &Path,
    owner: u32,
    depth: usize,
    seal: &impl Fn(&Path, u32) -> Result<()>,
) -> Result<()> {
    let info = fs::symlink_metadata(path)?;
    ensure!(depth <= 64 && info.uid() == owner && info.mode() & 0o6022 == 0);
    if info.is_dir() {
        for entry in fs::read_dir(path)? {
            inspect(&entry?.path(), owner, depth + 1, seal)?;
        }
    } else {
        ensure!(info.is_file() && info.nlink() == 1);
    }
    seal(
        path,
        if info.is_dir() || info.mode() & 0o111 != 0 {
            0o555
        } else {
            0o444
        },
    )
}

// Only after inspecting every component of the private extraction. These
// digests bind the final launch paths to that signed package's contents.
fn contents(root: &Path, name: &str) -> Result<(String, String)> {
    let archive = root.join("resources/app.asar");
    let info = fs::symlink_metadata(&archive)?;
    ensure!(info.is_file() && info.len() > 0);
    let image = root.join(name);
    let info = fs::symlink_metadata(&image)?;
    ensure!(info.is_file() && info.mode() & 0o111 != 0);
    Ok((digest(File::open(image)?)?, digest(File::open(archive)?)?))
}

impl Broker {
    /// Only the trusted launcher supplies the exact catalog name, version
    /// and immutable usual-linux output selected by the system.
    /// Use the returned image with launch_xdg only after the separate profile
    /// checks have passed. The broker keeps the tree for the entire group.
    pub fn downloaded(
        &self,
        name: &str,
        version: &str,
        gid: u32,
        usual_linux: &Path,
    ) -> Result<&Verified> {
        let uid = self.group.owner();
        let id = &self.group.identity().app;
        ensure!(self.package.get().is_none() && doma_downloads::debian_id(id));
        let reader = std::env::current_exe()?;
        ensure!(protected(&reader)?.is_file());
        let parent = Path::new(RECORDS);
        ensure!(protected(parent)?.is_dir());
        let stage = tempfile::Builder::new()
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(parent)?;
        let home = File::open(&self.home)?;
        ensure!(home.metadata()?.uid() == uid && self.home.canonicalize()? == self.home);
        let deb = doma_debian::installed(id, name, version, stage.path(), |relative| {
            std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        drop_rights(uid, gid).map_err(io::Error::other)?;
                        input(&home, uid, relative)
                    })
                    .join()
                    .map_err(|_| io::Error::other("Could not open the installed package."))?
            })
        })?;
        let private = stage.path().join("unpack");
        fs::create_dir(&private)?;
        chown(&private, Some(uid), Some(gid))?;
        let status = Command::new(reader)
            .env_clear()
            .current_dir(&private)
            .arg("--read-package")
            .arg(uid.to_string())
            .arg(gid.to_string())
            .args([name, version])
            .stdin(File::open(&deb.file)?)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        ensure!(status.success(), "Could not unpack the verified package.");
        let root = tree(&private, name)?;
        inspect(&root, uid, 0, &|path, mode| {
            chown(path, Some(0), Some(0))?;
            fs::set_permissions(path, Permissions::from_mode(mode))?;
            Ok(())
        })?;
        let (runtime, archive) = contents(&root, name)?;
        let folder = stage.path().join("app");
        fs::rename(root, &folder)?;
        fs::remove_dir_all(private)?;
        fs::remove_file(deb.file)?;
        let image = Verified::open(id, &folder.join(name), &runtime)?.with_runtime(usual_linux)?;
        let asar = folder.join("resources/app.asar");
        ensure!(protected(&asar)?.is_file());
        verify(File::open(asar)?, &archive)?;
        let resources = File::open(folder)?;
        fs::set_permissions(stage.path(), Permissions::from_mode(0o711))?;
        ensure!(
            self.package
                .set(Package {
                    image,
                    resources,
                    _stage: stage
                })
                .is_ok()
        );
        Ok(&self.package.get().unwrap().image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_package_cannot_borrow_another_apps_files() -> Result<()> {
        let stage = tempfile::tempdir()?;
        let root = stage.path().join("usr/lib/example");
        let uid = stage.path().metadata()?.uid();
        let home = File::open(stage.path())?;
        fs::create_dir_all(root.join("resources"))?;
        let image = root.join("example");
        let archive = root.join("resources/app.asar");
        fs::write(&image, b"runtime")?;
        fs::set_permissions(&image, Permissions::from_mode(0o755))?;
        ensure!(contents(&root, "example").is_err());
        fs::write(&archive, b"one")?;
        let look = || inspect(&root, uid, 0, &|_, _| Ok(()));
        look()?;
        let (runtime, original) = contents(&root, "example")?;
        verify(File::open(&image)?, &runtime)?;
        let relative = archive.strip_prefix(stage.path())?;
        let mut first = input(&home, uid, relative)?;
        fs::rename(&archive, stage.path().join("old"))?;
        fs::write(&archive, b"two")?;
        ensure!(io::read_to_string(&mut first)? == "one");
        ensure!(verify(File::open(&archive)?, &original).is_err());
        fs::write(&image, b"another runtime")?;
        ensure!(verify(File::open(&image)?, &runtime).is_err());
        fs::hard_link(&archive, stage.path().join("alias"))?;
        ensure!(look().is_err() && input(&home, uid, relative).is_err());
        fs::remove_file(&archive)?;
        symlink(stage.path().join("old"), &archive)?;
        ensure!(look().is_err() && input(&home, uid, relative).is_err());
        symlink("example", root.with_file_name("other"))?;
        ensure!(tree(stage.path(), "other").is_err());
        ensure!(tree(stage.path(), "../lib/example").is_err());
        ensure!(input(&home, uid, Path::new("../outside")).is_err());
        Ok(())
    }

    /// A disposable copy of public repository data and original/0.deb.
    /// The child never starts the packaged code or touches a user profile.
    #[test]
    #[ignore = "needs a copied signed publisher cache, gpgv and a public .deb"]
    fn offline_publisher_and_bundled_runtime() -> Result<()> {
        let name = std::env::var("DOMA_DEB_NAME")?;
        let version = std::env::var("DOMA_DEB_VERSION")?;
        if std::env::var_os("DOMA_DEB_READER").is_some() {
            let file = File::from(rustix::io::dup(std::io::stdin())?);
            doma_downloads::read_deb(file, &name, &version)?;
            return Ok(());
        }
        let id = std::env::var("DOMA_DEB_ID")?;
        let home = File::open(std::env::var_os("DOMA_DEB_FIXTURE").unwrap())?;
        let uid = rustix::process::geteuid().as_raw();
        ensure!(uid != 0);
        let output = tempfile::tempdir()?;
        let read = |path: &Path| input(&home, uid, path);
        ensure!(doma_debian::installed(&id, "other", &version, output.path(), read).is_err());
        ensure!(doma_debian::installed(&id, &name, "other", output.path(), read).is_err());
        let deb = doma_debian::installed(&id, &name, &version, output.path(), read)?;
        let files = tempfile::tempdir()?;
        let status = Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "managed::package::tests::offline_publisher_and_bundled_runtime",
            ])
            .env("DOMA_DEB_READER", "1")
            .current_dir(files.path())
            .stdin(File::open(deb.file)?)
            .status()?;
        ensure!(status.success());
        let root = tree(files.path(), &name)?;
        inspect(&root, uid, 0, &|_, _| Ok(()))?;
        let (runtime, archive) = contents(&root, &name)?;
        let executable = root.join(&name);
        verify(File::open(&executable)?, &runtime)?;
        verify(File::open(root.join("resources/app.asar"))?, &archive)?;
        let output = PathBuf::from(std::env::var_os("DOMA_DEB_RUNTIME").unwrap());
        let count = doma_launch_proof::launch::check_runtime(&executable, &output)?;
        let codec = root.join("libffmpeg.so");
        fs::rename(&codec, root.join("missing"))?;
        ensure!(doma_launch_proof::launch::check_runtime(&executable, &output).is_err());
        symlink(root.join("missing"), codec)?;
        ensure!(doma_launch_proof::launch::check_runtime(&executable, &output).is_err());
        eprintln!("Verified {count} shared objects, including the ELF loader");
        eprintln!(
            "Verified {name} {version}, runtime {} bytes, app.asar {} bytes",
            fs::metadata(executable)?.len(),
            fs::metadata(root.join("resources/app.asar"))?.len()
        );
        Ok(())
    }
}
