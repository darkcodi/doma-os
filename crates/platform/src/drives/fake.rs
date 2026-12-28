//! Drives that exist only in memory.

use super::{Access, BuiltIn, Drive, Drives, DrivesState, Sort, Volume, words};
use crate::Result;
use crate::fake::{Script, Stage};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;

/// A computer without any drives in it.
#[derive(Debug)]
pub struct FakeDrives {
    stage: Stage<DrivesState>,
    more: Mutex<More>,
}

#[derive(Debug)]
struct More {
    /// Where volumes get their folders.
    folder: PathBuf,
    /// Passwords of encrypted volumes, and what is behind them: label and format.
    passwords: BTreeMap<String, (String, String, String)>,
    /// Volumes with files that a program uses.
    in_use: BTreeSet<String>,
    before: Option<DrivesState>,
    /// Its folders are the drives.
    follows: bool,
}

impl Default for FakeDrives {
    fn default() -> FakeDrives {
        FakeDrives::new("/run/media/amber")
    }
}

impl FakeDrives {
    /// Volumes open in this folder, under their name. The fake doesn't create anything there.
    pub fn new(folder: impl Into<PathBuf>) -> FakeDrives {
        FakeDrives {
            stage: Stage::new(DrivesState {
                available: true,
                ..DrivesState::default()
            }),
            more: Mutex::new(More {
                folder: folder.into(),
                passwords: BTreeMap::new(),
                in_use: BTreeSet::new(),
                before: None,
                follows: false,
            }),
        }
    }

    /// Every folder in there is a drive that is plugged in, by its name. Making one plugs it in, and renaming or removing it
    /// pulls it out. All programs of a virtual screen see the same drives this way.
    pub fn following(folder: impl Into<PathBuf>) -> std::io::Result<Arc<FakeDrives>> {
        let folder = folder.into();
        std::fs::create_dir_all(&folder)?;
        let watched = inotify::init(CreateFlags::CLOEXEC)?;
        let flags = WatchFlags::CREATE | WatchFlags::DELETE | WatchFlags::MOVE;
        inotify::add_watch(&watched, &folder, flags | WatchFlags::ONLYDIR)?;
        let drives = Arc::new(FakeDrives::new(&folder));
        drives.more().follows = true;
        drives.look(&folder);
        let follower = Arc::downgrade(&drives);
        std::thread::Builder::new()
            .name("fake-drives".into())
            .spawn(move || {
                let mut buffer = [std::mem::MaybeUninit::uninit(); 4096];
                let mut reader = inotify::Reader::new(watched, &mut buffer);
                while reader.next().is_ok() {
                    let Some(drives) = follower.upgrade() else {
                        return;
                    };
                    drives.look(&folder);
                }
            })?;
        Ok(drives)
    }

    /// Compares what is plugged in with the folders that are there.
    fn look(&self, folder: &Path) {
        let there: BTreeSet<String> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| !name.starts_with('.'))
            .collect();
        let known: BTreeSet<String> = {
            let state = self.stage.state.borrow();
            state.drives.iter().map(|drive| drive.id.clone()).collect()
        };
        known.difference(&there).for_each(|gone| self.pull(gone));
        for name in there.difference(&known) {
            self.plug(Drive {
                id: name.clone(),
                name: String::new(),
                size: 16_000_000_000,
                device: Path::new("/dev/fake").join(name),
                sort: Sort::Usb,
                volumes: vec![Volume {
                    id: format!("{name}-1"),
                    label: name.clone(),
                    size: 16_000_000_000,
                    format: "vfat".into(),
                    read_only: false,
                    access: Access::Closed,
                }],
            });
        }
    }

    pub fn script(&self) -> &Script {
        &self.stage.script
    }

    /// Somebody plugs a drive in.
    pub fn plug(&self, drive: Drive) {
        self.stage.change(|state| {
            state.drives.retain(|other| other.id != drive.id);
            state.drives.push(drive);
            state.drives.sort_by(|a, b| a.device.cmp(&b.device));
        });
    }

    /// The computer has had this disk in it all the time.
    pub fn build_in(&self, disk: BuiltIn) {
        self.stage.change(|state| state.built_in.push(disk));
    }

    /// Somebody pulls it out, without asking first.
    pub fn pull(&self, drive: &str) {
        self.stage
            .change(|state| state.drives.retain(|other| other.id != drive));
    }

    /// The password of a volume that is plugged in locked, and what is behind it.
    pub fn password(&self, volume: &str, password: &str, label: &str, format: &str) {
        let behind = (password.into(), label.into(), format.into());
        self.more().passwords.insert(volume.into(), behind);
    }

    /// A program opens or closes files on a volume.
    pub fn in_use(&self, volume: &str, in_use: bool) {
        match in_use {
            true => self.more().in_use.insert(volume.to_owned()),
            false => self.more().in_use.remove(volume),
        };
    }

    /// The service stops. Every request fails until it starts again.
    pub fn stop(&self) {
        let before = self.stage.state.send_replace(DrivesState::default());
        self.more().before = Some(before);
    }

    pub fn start(&self) {
        let before = self.more().before.take();
        if let Some(before) = before {
            self.stage.state.send_replace(before);
        }
    }

    fn more(&self) -> MutexGuard<'_, More> {
        self.more.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn find(&self, id: &str) -> Result<super::Volume> {
        let state = self.stage.state.borrow();
        if !state.available {
            return Err(words::missing());
        }
        state.volume(id).cloned().ok_or_else(words::gone)
    }

    fn drive(&self, id: &str) -> Result<Drive> {
        let state = self.stage.state.borrow();
        if !state.available {
            return Err(words::missing());
        }
        let mut drives = state.drives.iter();
        let drive = drives
            .find(|drive| drive.id == id || drive.volumes.iter().any(|volume| volume.id == id));
        drive.cloned().ok_or_else(words::gone)
    }

    fn update(&self, id: &str, change: impl FnOnce(&mut super::Volume)) {
        self.stage.change(|state| {
            let drives = state.drives.iter_mut().flat_map(|drive| &mut drive.volumes);
            let built_in = state.built_in.iter_mut();
            let built_in = built_in.flat_map(|disk| &mut disk.volumes);
            if let Some(volume) = drives.chain(built_in).find(|volume| volume.id == id) {
                change(volume);
            }
        });
    }
}

#[async_trait::async_trait]
impl Drives for FakeDrives {
    fn state(&self) -> watch::Receiver<DrivesState> {
        self.stage.state.subscribe()
    }

    async fn mount(&self, id: &str) -> Result<PathBuf> {
        let volume = self.find(id)?;
        match volume.access {
            Access::Open(folder) => return Ok(folder),
            Access::Locked => return Err(words::locked(words::name(&volume.label))),
            Access::Closed => {}
        }
        self.stage.turn(format!("mount {id}")).await?;
        self.find(id)?;
        let name = match volume.label.as_str() {
            "" => id,
            label => label,
        };
        let folder = self.more().folder.join(name);
        self.update(id, |volume| volume.access = Access::Open(folder.clone()));
        Ok(folder)
    }

    async fn unlock(&self, id: &str, password: &str) -> Result<()> {
        let volume = self.find(id)?;
        if volume.access != Access::Locked {
            return Ok(());
        }
        self.stage.turn(format!("unlock {id}")).await?;
        self.find(id)?;
        let behind = self.more().passwords.get(id).cloned();
        match behind {
            Some((right, label, format)) if right == password => {
                self.update(id, |volume| {
                    volume.access = Access::Closed;
                    volume.label = label;
                    volume.format = format;
                });
                Ok(())
            }
            _ => Err(words::wrong_password(words::name(&volume.label))),
        }
    }

    async fn eject(&self, id: &str) -> Result<()> {
        let drive = self.drive(id)?;
        self.stage.turn(format!("eject {}", drive.id)).await?;
        let drive = self.drive(&drive.id)?;
        for volume in &drive.volumes {
            let in_use = self.more().in_use.contains(&volume.id);
            if in_use && matches!(volume.access, Access::Open(_)) {
                return Err(words::in_use(words::name(&volume.label)));
            }
            self.update(&volume.id, |volume| {
                if let Access::Open(_) = volume.access {
                    volume.access = Access::Closed;
                }
            });
        }
        let follows = {
            let more = self.more();
            more.follows.then(|| more.folder.clone())
        };
        if let Some(folder) = follows {
            // The other programs notice it too, and the files are still there.
            let out = folder.join(format!(".{}", drive.id));
            let _ = std::fs::rename(folder.join(&drive.id), out);
        }
        self.pull(&drive.id);
        Ok(())
    }
}
