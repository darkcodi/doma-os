//! Private copies of pictures and the Inbox messages that display them.
//! Each file belongs to one receiving account, folder incarnation and UID.
//! This cache never answers the question of whether to contact a site.
use crate::{
    Id, Message,
    message::account,
    storage::{self, Storage},
};
use rustix::fs::{Mode, OFlags};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const FILES: usize = 2048;
const BYTES: u64 = 256 << 20;
const BODY: usize = 8 << 20;
const SIDE: u32 = 1024;
const CHECKSUM: usize = 32;

pub struct CachedPicture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[u8; 4]>,
}

pub struct PictureCache {
    dir: PathBuf,
    id: Id,
    saved_message: bool,
    space: (usize, u64),
}

impl PictureCache {
    pub fn open(id: &Id) -> Option<Self> {
        Self::in_account(&Storage(storage::home().ok()?).folder(&id.account), id)
    }

    /// The caller must already have an account folder. In particular, a late
    /// download cannot recreate one after the account has been removed.
    pub fn in_account(folder: &Path, id: &Id) -> Option<Self> {
        if id.all_mail
            || account(&id.account).ok()? != id.account
            || !folder.symlink_metadata().ok()?.is_dir()
        {
            return None;
        }
        Some(Self {
            id: id.clone(),
            dir: folder.join("pictures"),
            saved_message: false,
            space: (0, 0),
        })
    }

    pub fn available_for(&self, id: &Id) -> bool {
        *id == self.id && self.dir.symlink_metadata().is_ok_and(|meta| meta.is_dir())
    }

    fn key(&self, url: &str) -> String {
        let mut hash = Sha256::new();
        hash.update(self.id.validity.to_le_bytes());
        hash.update(self.id.uid.to_le_bytes());
        hash.update(self.id.account.as_bytes());
        hash.update([0]);
        hash.update(url.as_bytes());
        hex::encode(hash.finalize())
    }

    fn read(&self, url: &str, limit: usize) -> Option<Vec<u8>> {
        if !self.dir.symlink_metadata().ok()?.is_dir() {
            return None;
        }
        let key = self.key(url);
        let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
        let mut file =
            File::from(rustix::fs::open(self.dir.join(&key), flags, Mode::empty()).ok()?);
        let meta = file.metadata().ok()?;
        let size = usize::try_from(meta.len()).ok()?.checked_sub(CHECKSUM)?;
        if !meta.is_file() || size > limit || meta.permissions().mode() & 0o077 != 0 {
            return None;
        }
        let mut checksum = [0; CHECKSUM];
        file.read_exact(&mut checksum).ok()?;
        let mut data = vec![0; size];
        file.read_exact(&mut data).ok()?;
        let digest = Sha256::new()
            .chain_update(key)
            .chain_update(&data)
            .finalize();
        (digest[..] == checksum).then_some(data)
    }

    pub(crate) fn message(&self) -> Option<Message> {
        let data = self.read("", BODY)?;
        let (mut message, html): (Message, String) = serde_json::from_slice(&data).ok()?;
        if message.header.id != self.id || html.is_empty() || html.len() > 2 << 20 {
            return None;
        }
        message.html = Some(html.into());
        Some(message)
    }

    pub fn picture(&self, url: &str, available: usize) -> Option<CachedPicture> {
        let limit = available.min((SIDE * SIDE * 4) as usize);
        let data = self.read(url, limit + 16)?;
        let (header, bytes) = data.split_first_chunk::<16>()?;
        let width = u32::from_le_bytes(header[..4].try_into().ok()?);
        let height = u32::from_le_bytes(header[4..8].try_into().ok()?);
        let until = u64::from_le_bytes(header[8..].try_into().ok()?);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        let pixels = bytes.as_chunks::<4>().0;
        if until <= now || !valid(width, height, pixels) || pixels.len() * 4 != bytes.len() {
            return None;
        }
        Some(CachedPicture {
            width,
            height,
            pixels: pixels.to_vec(),
        })
    }

    /// Called by the downloader only after the isolated reader has succeeded.
    /// Store the HTML explicitly here. It remains absent from drafts and search.
    pub fn save(
        &mut self,
        message: &Message,
        url: &str,
        image: (u32, u32, &[[u8; 4]]),
        until: u64,
    ) -> io::Result<()> {
        let (width, height, pixels) = image;
        let html = message.html.as_deref().ok_or(io::ErrorKind::InvalidInput)?;
        if message.header.id != self.id || url.is_empty() || !valid(width, height, pixels) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        self.write(
            url,
            &[
                &width.to_le_bytes(),
                &height.to_le_bytes(),
                &until.to_le_bytes(),
                pixels.as_flattened(),
            ],
        )?;
        if !self.saved_message && message.body.len() + html.len() <= BODY {
            let data = serde_json::to_vec(&(message, html))?;
            if data.len() <= BODY {
                self.write("", &[&data])?;
            }
            self.saved_message = true;
        }
        Ok(())
    }

    fn write(&mut self, url: &str, parts: &[&[u8]]) -> io::Result<()> {
        let size = (CHECKSUM + parts.iter().map(|part| part.len()).sum::<usize>()) as u64;
        if self.space.0 == 0 || self.space.1 < size {
            match fs::DirBuilder::new().mode(0o700).create(&self.dir) {
                Ok(()) => {}
                Err(e)
                    if e.kind() == io::ErrorKind::AlreadyExists
                        && self.dir.symlink_metadata()?.is_dir() =>
                {
                    fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))?;
                }
                Err(e) => return Err(e),
            }
            self.space = room(&self.dir, size, FILES, BYTES)?;
        }
        self.space.0 -= 1;
        self.space.1 -= size;
        let key = self.key(url);
        let mut hash = Sha256::new().chain_update(&key);
        for part in parts {
            hash.update(part);
        }
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        file.write_all(&hash.finalize())?;
        for part in parts {
            file.write_all(part)?;
        }
        file.persist(self.dir.join(key))?;
        Ok(())
    }
}

fn valid(width: u32, height: u32, pixels: &[[u8; 4]]) -> bool {
    (1..=SIDE).contains(&width)
        && (1..=SIDE).contains(&height)
        && pixels.len() == (width * height) as usize
        && pixels.iter().all(|&[r, g, b, a]| r.max(g).max(b) <= a)
}

// Scan once per batch while there is space. Count incomplete temporary
// files too, so an interrupted write cannot leave unbounded debris.
fn room(dir: &Path, needed: u64, limit: usize, capacity: u64) -> io::Result<(usize, u64)> {
    let mut files = Vec::new();
    let mut bytes = 0u64;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let meta = entry.metadata()?;
            bytes = bytes.saturating_add(meta.len());
            files.push((meta.modified()?, entry.path(), meta.len()));
        }
    }
    if files.len() >= limit || bytes.saturating_add(needed) > capacity {
        files.sort_unstable_by(|a, b| b.cmp(a));
        while files.len() >= limit || bytes.saturating_add(needed) > capacity {
            let (_, path, size) = files.pop().ok_or(io::ErrorKind::InvalidInput)?;
            fs::remove_file(path)?;
            bytes -= size;
        }
    }
    Ok((limit - files.len(), capacity - bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    const URL: &str = "https://cdn.example/mail?private-key=hidden";
    const RED: [[u8; 4]; 1] = [[255, 0, 0, 255]];

    fn sample() -> Message {
        let mut message = Message::default();
        message.header.id = Id {
            account: "user@example.org".into(),
            validity: 17,
            uid: 3,
            all_mail: false,
        };
        message.html = Some(format!("<img src='{URL}'>").into());
        message
    }

    #[test]
    fn picture_cache_checks_the_message_pixels_and_private_files_on_every_open() {
        let folder = tempfile::tempdir().unwrap();
        let message = sample();
        let id = &message.header.id;
        let open = |id: &Id| PictureCache::in_account(folder.path(), id).unwrap();
        let mut cache = open(id);
        assert!(cache.picture(URL, 4).is_none());
        assert!(
            cache
                .save(&message, URL, (1, 1, &[[2, 0, 0, 1]]), u64::MAX)
                .is_err()
        );
        assert!(
            cache
                .save(&message, URL, (SIDE + 1, 1, &RED), u64::MAX)
                .is_err()
        );
        assert!(!cache.dir.exists());
        cache.save(&message, URL, (1, 1, &RED), u64::MAX).unwrap();
        assert_eq!(open(id).picture(URL, 4).unwrap().pixels, RED);
        assert_eq!(open(id).message().unwrap(), message);
        assert!(open(id).picture(URL, 3).is_none());
        assert!(open(id).picture("https://cdn.example/mail", 4).is_none());
        assert!(
            PictureCache::in_account(
                folder.path(),
                &Id {
                    all_mail: true,
                    ..id.clone()
                }
            )
            .is_none()
        );
        for other in [
            Id {
                account: "second@example.org".into(),
                ..id.clone()
            },
            Id {
                uid: 4,
                ..id.clone()
            },
            Id {
                validity: 18,
                ..id.clone()
            },
        ] {
            assert!(open(&other).message().is_none());
            assert!(open(&other).picture(URL, 4).is_none());
        }
        assert_eq!(
            fs::metadata(&cache.dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        for file in fs::read_dir(&cache.dir).unwrap() {
            let file = file.unwrap();
            assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
            let name = file.file_name();
            assert!(name.as_encoded_bytes().iter().all(u8::is_ascii_hexdigit));
        }
        let saved = cache.dir.join(cache.key(URL));
        let mut data = fs::read(&saved).unwrap();
        data[CHECKSUM] ^= 1;
        fs::write(&saved, &data).unwrap();
        assert!(open(id).picture(URL, 4).is_none());
        fs::write(&saved, &data[..30]).unwrap();
        assert!(open(id).picture(URL, 4).is_none());
        fs::remove_file(&saved).unwrap();
        std::os::unix::fs::symlink(cache.dir.join(cache.key("")), &saved).unwrap();
        assert!(open(id).picture(URL, 4).is_none());
        cache.save(&message, URL, (1, 1, &RED), 1).unwrap();
        assert!(open(id).picture(URL, 4).is_none());
        assert_eq!(open(id).message().unwrap(), message);
        fs::write(cache.dir.join(cache.key("")), b"broken").unwrap();
        assert!(open(id).message().is_none());
    }

    #[test]
    fn picture_cache_evicts_oldest_files_at_both_limits() {
        let dir = tempfile::tempdir().unwrap();
        let add = |name: &str, time| {
            let mut file = File::create(dir.path().join(name)).unwrap();
            file.write_all(&[0; 10]).unwrap();
            file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(time))
                .unwrap();
        };
        add("first", 10);
        add("second", 11);
        add("third", 12);
        assert_eq!(room(dir.path(), 5, 3, 100).unwrap(), (1, 80));
        assert!(!dir.path().join("first").exists());
        assert_eq!(room(dir.path(), 5, 3, 15).unwrap(), (2, 5));
        assert!(!dir.path().join("second").exists());
        assert!(dir.path().join("third").exists());
    }
}
