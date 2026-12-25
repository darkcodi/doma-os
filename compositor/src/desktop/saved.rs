//! What outlives this compositor: the windows, for the next one of the same session, and their places, for good.
//!
//! | File in `--state` | Holds | Read |
//! | --- | --- | --- |
//! | `places.json` | Where the windows of an app were last, by app and key | Always |
//! | `windows.json` | All windows, their stacks and workspaces | By a compositor of the same session |
//!
//! After a sign-in, nobody comes back for the windows of yesterday, so they are only taken over within one session. The process
//! that started both compositors tells which one it is.
//!
//! **When the desktop is replaced, Doma's own apps end first,** so that they can save. By the time this compositor is stopped,
//! their windows have closed, and they are the very ones that are about to come back. A window therefore counts for a moment
//! longer if its program has gone, too.
//!
//! Both files are written when a window has opened, closed or moved, and not only at the end: a compositor that crashes can't
//! save. That happens on another thread, because the disk may be slow and the next frame doesn't wait.

use std::{
    fs, io,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::mpsc,
    thread::JoinHandle,
    time::{Duration, Instant},
};

use serde::de::DeserializeOwned;
use serde_json::Value;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::{
    state::State,
    wm::{SavedPlaces, SavedStack, SavedWindows, WindowId, Wm},
};

const PLACES: &str = "places.json";
const WINDOWS: &str = "windows.json";

/// The session manager gives apps 10 seconds to save and end before it stops the compositor.
const JUST_NOW: Duration = Duration::from_secs(15);

/// Apps that are still running have connected again long before this. A window that opens later is a new one.
const EXPECTED: Duration = Duration::from_secs(30);

#[derive(Debug, Default)]
pub(super) struct Saved {
    folder: Option<PathBuf>,
    session: String,
    /// Something is different from the files.
    changed: bool,
    /// Windows that have closed just now.
    closed: Vec<Closed>,
    writer: Option<Writer>,
}

#[derive(Debug)]
struct Closed {
    pid: Option<u32>,
    at: Instant,
    /// How all windows were with this one.
    before: SavedWindows,
}

/// Writes files on a thread that sleeps until there is one.
#[derive(Debug)]
struct Writer {
    files: mpsc::Sender<(PathBuf, Vec<u8>)>,
    thread: JoinHandle<()>,
}

impl Writer {
    fn start() -> io::Result<Writer> {
        let (files, to_write) = mpsc::channel::<(PathBuf, Vec<u8>)>();
        let thread = std::thread::Builder::new()
            .name("saving".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                while let Ok(file) = to_write.recv() {
                    let mut files = vec![file];
                    files.extend(to_write.try_iter());
                    // Only the last version of each counts.
                    for (at, (path, text)) in files.iter().enumerate() {
                        if !files[at + 1..].iter().any(|(later, _)| later == path) {
                            write(path, text);
                        }
                    }
                }
            })?;
        Ok(Writer { files, thread })
    }
}

/// Replaces a file in one step, so that there is always a whole one, also after a power cut.
fn write(path: &Path, text: &[u8]) {
    let new = path.with_extension("new");
    let done = (|| {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(text)?;
        file.sync_all()?;
        fs::rename(&new, path)
    })();
    if let Err(error) = done {
        tracing::warn!(
            "Where the windows are can't be saved in {}: {error}",
            path.display()
        );
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(error) => {
            tracing::warn!("{} can't be read: {error}", path.display());
            return None;
        }
    };
    serde_json::from_slice(&text)
        .inspect_err(|error| {
            tracing::warn!(
                "{} is ignored, because it is damaged: {error}",
                path.display()
            )
        })
        .ok()
}

/// Which session this is: the process that started this compositor, and when that one was started. It stays from sign-in to
/// sign-out.
fn session() -> String {
    let pid = rustix::process::getppid().map_or(0, |pid| pid.as_raw_nonzero().get());
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    // The name before the bracket can hold anything. The start is the 22nd field, and the 20th after the name.
    let started = stat
        .rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().nth(19))
        .unwrap_or("0");
    format!("{pid}-{started}")
}

/// Takes over the windows of the compositor before this one. Has to run before the first window opens.
pub(super) fn start(state: &mut State, folder: Option<PathBuf>) {
    let Some(folder) = folder else { return };
    // The session manager has made it, and somebody who starts this program by hand usually hasn't.
    if let Err(error) = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&folder)
    {
        return tracing::warn!(
            "Windows and their places are forgotten, because {} can't be made: {error}",
            folder.display()
        );
    }
    let session = session();
    let places: SavedPlaces = read(&folder.join(PLACES)).unwrap_or_default();
    let windows = read::<Value>(&folder.join(WINDOWS))
        // A version that doesn't write the session wrote it for this one, as far as anybody knows.
        .filter(|saved| saved.get("session").is_none_or(|of| *of == *session))
        .and_then(|saved| serde_json::from_value::<SavedWindows>(saved).ok());
    let mut wm = windows.map_or_else(Wm::new, Wm::restore);
    wm.restore_places(places);
    let (frame, tab) = state.decor.usual();
    wm.set_usual_frame(frame, tab);
    if wm.missing().next().is_some() {
        let timer = Timer::from_duration(EXPECTED);
        let armed = state.loop_handle.insert_source(timer, |_, _, state| {
            state.windows.wm.forget_missing();
            state.windows_changed();
            TimeoutAction::Drop
        });
        if let Err(error) = armed {
            tracing::warn!("Windows from before are expected forever: {error}");
        }
    }
    state.windows.wm = wm;
    // It doesn't know the displays yet.
    state.arrange_windows();
    state.desktop.saved = Saved {
        folder: Some(folder),
        session,
        ..Saved::default()
    };
}

/// Adds the windows that were there before and aren't any more, each in its old stack.
fn put_back(now: &mut SavedWindows, before: SavedWindows) {
    let has = |stack: &SavedStack, id: u64| stack.windows.iter().any(|window| window.id == id);
    for (at, old) in before.stacks.into_iter().enumerate() {
        let is_there = |id: u64| now.stacks.iter().any(|stack| has(stack, id));
        let lost: Vec<u64> = old
            .windows
            .iter()
            .map(|it| it.id)
            .filter(|id| !is_there(*id))
            .collect();
        if lost.is_empty() {
            continue;
        }
        if before.active.is_some_and(|active| lost.contains(&active)) {
            now.active = before.active;
        }
        // Others of the stack may still be open.
        let rest = now
            .stacks
            .iter_mut()
            .find(|stack| old.windows.iter().any(|window| has(stack, window.id)));
        let Some(rest) = rest else {
            now.stacks.insert(at.min(now.stacks.len()), old);
            continue;
        };
        if lost.contains(&old.front) {
            rest.front = old.front;
        }
        for (at, window) in old.windows.into_iter().enumerate() {
            if lost.contains(&window.id) {
                rest.windows.insert(at.min(rest.windows.len()), window);
            }
        }
    }
}

impl State {
    /// Something that should be saved is different.
    pub(super) fn save_soon(&mut self) {
        self.desktop.saved.changed = self.desktop.saved.folder.is_some();
    }

    pub(super) fn keep_for_a_moment(&mut self, id: WindowId) {
        let saved = &mut self.desktop.saved;
        if saved.folder.is_none() {
            return;
        }
        saved.closed.retain(|closed| closed.at.elapsed() < JUST_NOW);
        if let Some(info) = self.windows.wm.info(id) {
            saved.closed.push(Closed {
                pid: info.pid,
                at: Instant::now(),
                before: self.windows.wm.save(),
            });
        }
    }

    /// All windows, and those that have closed just now together with their program.
    fn windows_of_all_programs(&mut self) -> SavedWindows {
        let connected = self.connected_processes();
        let is_gone = |pid: Option<u32>| {
            pid.and_then(|pid| i32::try_from(pid).ok())
                .is_none_or(|pid| !connected.contains(&pid))
        };
        let mut windows = self.windows.wm.save();
        // The last one first: what was there before it closed has everything that closed later.
        for closed in std::mem::take(&mut self.desktop.saved.closed)
            .into_iter()
            .rev()
        {
            if closed.at.elapsed() < JUST_NOW && is_gone(closed.pid) {
                put_back(&mut windows, closed.before);
            }
        }
        windows
    }

    fn files(&self, windows: &SavedWindows) -> Vec<(PathBuf, Vec<u8>)> {
        let Some(folder) = &self.desktop.saved.folder else {
            return Vec::new();
        };
        let mut windows = serde_json::to_value(windows).unwrap_or_default();
        windows["session"] = self.desktop.saved.session.clone().into();
        let places = self.windows.wm.save_places();
        [
            (WINDOWS, serde_json::to_vec_pretty(&windows)),
            (PLACES, serde_json::to_vec_pretty(&places)),
        ]
        .into_iter()
        .filter_map(|(name, text)| Some((folder.join(name), text.ok()?)))
        .collect()
    }

    /// Part of the end of every turn. While a window is held, its place isn't final.
    pub(super) fn settle_saved(&mut self) {
        if !self.desktop.saved.changed || self.windows.wm.dragging().is_some() {
            return;
        }
        self.desktop.saved.changed = false;
        let files = self.files(&self.windows.wm.save());
        let writer = &mut self.desktop.saved.writer;
        if writer.is_none() {
            match Writer::start() {
                Ok(new) => *writer = Some(new),
                Err(error) => return tracing::warn!("Windows are only saved at the end: {error}"),
            }
        }
        if let Some(writer) = writer {
            for file in files {
                // It ends only when this end does.
                let _ = writer.files.send(file);
            }
        }
    }

    /// The last time, and when this returns, it is on the disk.
    pub(super) fn save_now(&mut self) {
        self.desktop.saved.changed = false;
        if let Some(Writer { files, thread }) = self.desktop.saved.writer.take() {
            drop(files);
            if thread.join().is_err() {
                tracing::warn!("Something went wrong while windows were saved.");
            }
        }
        let windows = self.windows_of_all_programs();
        for (path, text) in self.files(&windows) {
            write(&path, &text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wm::SavedWindow;

    fn stack(front: u64, windows: &[u64]) -> SavedStack {
        let window = |id: &u64| SavedWindow {
            id: *id,
            ..SavedWindow::default()
        };
        SavedStack {
            windows: windows.iter().map(window).collect(),
            front,
            ..SavedStack::default()
        }
    }

    fn all(active: u64, stacks: &[SavedStack]) -> SavedWindows {
        SavedWindows {
            stacks: stacks.to_vec(),
            active: Some(active),
            ..SavedWindows::default()
        }
    }

    #[test]
    fn windows_go_back_into_their_stacks() {
        let first = all(3, &[stack(1, &[1]), stack(3, &[2, 3, 4]), stack(5, &[5])]);
        // 3 closed, then 1 and 5. Meanwhile, somebody opened 6 and put 4 before 2.
        let second = all(4, &[stack(1, &[1]), stack(4, &[4, 2]), stack(5, &[5])]);
        let third = all(4, &[stack(4, &[4, 2]), stack(5, &[5])]);
        let mut now = all(6, &[stack(4, &[4, 2]), stack(6, &[6])]);
        for before in [third, second, first] {
            put_back(&mut now, before);
        }
        assert_eq!(
            now,
            all(
                3,
                &[
                    stack(1, &[1]),
                    stack(3, &[4, 3, 2]),
                    stack(5, &[5]),
                    stack(6, &[6])
                ]
            )
        );
    }

    #[test]
    fn nothing_is_put_back_twice() {
        let before = all(1, &[stack(1, &[1, 2])]);
        let mut now = before.clone();
        put_back(&mut now, before.clone());
        assert_eq!(now, before);
        let mut now = SavedWindows::default();
        put_back(&mut now, before.clone());
        put_back(&mut now, before.clone());
        assert_eq!(now, before);
    }
}
