//! Only the seven public files of this offline test. The guest verifies the
//! signatures, archive and expiry independently before starting anything.
use super::{Result, Shared, digest};
use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, openat2};
use std::{
    fs::{self, File},
    io::{self, Read},
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::Path,
};

const INDEX: &str = ".cache/doma/debian/amd64";
const REPO: &str = "5e3b9ac68b39c21bd570b484cac4f0fc24f78ba9bed812fc28451d247f5f7f80";
const ARCHIVE: &str =
    ".local/share/doma/downloads/debian.6350c927f86aad234addda4d1e631c02/original/0.deb";

pub(super) fn stage(shared: &Shared, runtime: &Path) -> Result {
    if runtime.parent() != Some(Path::new("/nix/store"))
        || runtime.canonicalize()?.as_os_str() != runtime.as_os_str()
        || !runtime
            .to_str()
            .is_some_and(|s| s.ends_with("-doma-usual-linux"))
        || !runtime.join("usr/lib64/ld-linux-x86-64.so.2").is_file()
    {
        return Err("Expected the canonical Doma runtime in the read-only store.".into());
    }
    let home = File::from(openat2(
        CWD,
        std::env::home_dir().ok_or("Missing home")?,
        OFlags::DIRECTORY | OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )?);
    let cache = Path::new(INDEX);
    let repo = cache.join(REPO);
    for (path, sum) in [
        (
            cache.join("index.yaml"),
            "8629f4b265543607e2d91a9edf605090188095aef59300ea391f902d2039defd",
        ),
        (
            cache.join("index.yaml.asc"),
            "250e9d8d9cbf2d18a3a451bf8b2a5c4c4f22b1876540cb316360000642860a61",
        ),
        (
            repo.join("key"),
            "bd70a5e4a268002704024ceba7f8446024114e94f3f0bdd11c23a9e592be81c6",
        ),
        (
            repo.join("Release"),
            "7b380109e633d4a843766775081340e623bda646fc381c777c95f9f8f21e050e",
        ),
        (
            repo.join("Release.gpg"),
            "a414a80d61028b83da969d88daf51f51d083e5417b69b4aa6f3e8ec8d25c5d0c",
        ),
        (
            repo.join("packages"),
            "caa8d5c56c1437ea47d4447661e40bce621c38d56b8a795aa46bd415bec79981",
        ),
        (
            ARCHIVE.into(),
            "eba23f1f2c15e93b358158a7f6a74507b865f77c7aabdd56d8d7aecab01f06ba",
        ),
    ] {
        copy(shared, &home, &path, sum)?;
    }
    shared.write("claude", runtime.to_str().unwrap())?;
    Ok(())
}

fn copy(shared: &Shared, home: &File, path: &Path, sum: &str) -> Result {
    let pin = File::from(openat2(
        home,
        path,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        // Doma mounts .cache/doma and .local/share separately. Verify every
        // copied byte before placing the file in the guest share.
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
    )?);
    let info = pin.metadata()?;
    let limit = if path == Path::new(ARCHIVE) {
        198_962_680
    } else {
        4 << 20
    };
    if !info.is_file()
        || info.uid() != rustix::process::geteuid().as_raw()
        || info.nlink() != 1
        || info.len() > limit
    {
        return Err("Expected a regular public package file without aliases.".into());
    }
    let source = File::open(format!("/proc/self/fd/{}", pin.as_raw_fd()))?;
    let target = shared.folder().join("work/public").join(path);
    fs::create_dir_all(target.parent().unwrap())?;
    let mut output = tempfile::NamedTempFile::new_in(shared.folder())?;
    if io::copy(&mut source.take(limit + 1), &mut output)? != info.len()
        || digest(output.path())? != sum
    {
        return Err(format!("Public test data changed at {}.", path.display()).into());
    }
    output.persist_noclobber(target)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn only_the_selected_public_bytes_reach_the_guest() -> Result {
        let root = tempfile::tempdir()?;
        let home = File::open(root.path())?;
        let shared = Shared::new(None)?;
        let path = root.path().join("public");
        fs::write(&path, "fixture")?;
        let sum = digest(&path)?;
        let stage = |name: &str| copy(&shared, &home, Path::new(name), &sum);
        stage("public")?;
        fs::write(root.path().join("changed"), "other")?;
        assert!(stage("changed").is_err());
        assert!(!shared.folder().join("work/public/changed").exists());
        symlink(".", root.path().join("alias"))?;
        assert!(stage("alias/public").is_err());
        fs::hard_link(&path, root.path().join("linked"))?;
        assert!(stage("linked").is_err());
        assert!(stage("../outside").is_err());
        Ok(())
    }
}
