//! Only checked, premultiplied pixels cross the cache boundary. Each file
//! starts with its width and height, or is empty for a missing logo.
use super::{SIDE, Site};
use doma_toolkit::Picture;
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::PathBuf,
    time::Duration,
};

const LIMIT: usize = 256;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const MAX: u64 = 2 + 4 * (SIDE as u64) * (SIDE as u64);

pub(super) struct Cache(PathBuf);

impl Cache {
    pub(super) fn open(dir: PathBuf) -> io::Result<Self> {
        if !dir
            .parent()
            .and_then(|p| p.symlink_metadata().ok())
            .is_some_and(|m| m.is_dir())
        {
            return Err(io::ErrorKind::NotFound.into());
        }
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(e)
                if e.kind() == io::ErrorKind::AlreadyExists && dir.symlink_metadata()?.is_dir() =>
            {
                fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
            }
            Err(e) => return Err(e),
        }
        Ok(Self(dir))
    }

    pub(super) fn read(&self, site: &Site) -> Option<Option<Picture>> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.0.join(site.domain()))
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > MAX {
            return None;
        }
        let age = meta.modified().ok()?.elapsed().ok()?;
        if meta.len() == 0 {
            return (age < DAY).then_some(None);
        }
        if age >= DAY * 30 {
            return None;
        }
        let mut data = Vec::new();
        file.take(MAX + 1).read_to_end(&mut data).ok()?;
        let [w, h, bytes @ ..] = &data[..] else {
            return None;
        };
        let (width, height) = (u32::from(*w), u32::from(*h));
        if !(1..=SIDE).contains(&width)
            || !(1..=SIDE).contains(&height)
            || bytes.len() != (width * height * 4) as usize
        {
            return None;
        }
        let pixels = bytes.as_chunks::<4>().0;
        if pixels.iter().any(|[r, g, b, a]| r > a || g > a || b > a) {
            return None;
        }
        Some(Some(Picture {
            width,
            height,
            pixels: pixels.to_vec().into(),
        }))
    }

    pub(super) fn write(&self, site: &Site, picture: Option<&Picture>) -> io::Result<()> {
        let mut files = Vec::new();
        for entry in fs::read_dir(&self.0)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                files.push((entry.metadata()?.modified()?, entry.path()));
            }
        }
        if files.len() >= LIMIT {
            files.sort_unstable();
            for (_, path) in files.iter().take(files.len() + 1 - LIMIT) {
                fs::remove_file(path)?;
            }
        }
        let mut file = tempfile::NamedTempFile::new_in(&self.0)?;
        if let Some(picture) = picture {
            file.write_all(&[picture.width as u8, picture.height as u8])?;
            file.write_all(picture.bytes())?;
        }
        file.persist(self.0.join(site.domain()))?;
        Ok(())
    }
}
