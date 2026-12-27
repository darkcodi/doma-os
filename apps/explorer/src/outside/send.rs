//! Files on their way to another device of the private network, one after the other.

use crate::disk::transfer::Progress;
use crate::home::name_of;
use crate::model::{Device, Sent};
use doma_platform::tailscale::{Sort, Status, Tailscale, TailscaleState};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::{oneshot, watch};

/// How often progress is told, at most.
const EVERY: Duration = Duration::from_millis(50);

/// The devices that take files now. `None` if this computer isn't connected.
pub fn devices(state: &TailscaleState) -> Option<Vec<Device>> {
    let device = |device: &doma_platform::tailscale::Device| Device {
        id: device.id.clone(),
        name: device.name.clone(),
        icon: match device.sort {
            Sort::Phone => "phone",
            Sort::Computer | Sort::Other => "computer",
        },
    };
    (state.status == Status::On).then(|| state.targets().map(device).collect())
}

/// Sends all of them, or as many as there are until somebody stops it. One that can't be read holds up no other one, but
/// without the device, the rest isn't tried.
pub async fn send(
    tailscale: &dyn Tailscale,
    device: &str,
    files: Vec<PathBuf>,
    mut stop: oneshot::Receiver<()>,
    tell: impl Fn(Progress),
) -> Sent {
    let state = tailscale.state();
    let mut done = Sent::default();
    // The folder may be on a drive that takes its time.
    let look = move || {
        let size = |file: &PathBuf| std::fs::metadata(file).map_or(0, |about| about.len());
        let sizes: Vec<u64> = files.iter().map(size).collect();
        files.into_iter().zip(sizes).collect::<Vec<_>>()
    };
    let files = tokio::task::spawn_blocking(look).await.unwrap_or_default();
    let mut progress = Progress {
        files: files.len() as u64,
        bytes: files.iter().map(|(_, size)| size).sum(),
        ..Progress::default()
    };
    let mut before = 0;
    let mut gone = None;
    for (file, size) in files {
        if let Some(why) = &gone {
            done.left.push((file, String::clone(why)));
            continue;
        }
        progress.name = name_of(&file);
        tell(progress.clone());
        let (sent, mut heard) = watch::channel(0);
        let follow = async {
            while heard.changed().await.is_ok() {
                progress.bytes_done = before + (*heard.borrow_and_update()).min(size);
                tell(progress.clone());
                tokio::time::sleep(EVERY).await;
            }
        };
        let result = tokio::select! {
            result = tailscale.send(device, &file, &sent) => result,
            // It only ends with `sent`.
            () = follow => continue,
            Ok(()) = &mut stop => {
                done.stopped = true;
                return done;
            }
        };
        if let Err(e) = result {
            let why = e.to_string();
            let there = |state: &TailscaleState| state.targets().any(|one| one.id == device);
            if !there(&state.borrow()) {
                gone = Some(why.clone());
            }
            done.left.push((file, why));
        }
        before += size;
        progress.bytes_done = before;
        progress.files_done += 1;
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_platform::tailscale::FakeTailscale;
    use std::sync::Mutex;

    fn wait<T>(work: impl Future<Output = T>) -> T {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let work = async { tokio::time::timeout(Duration::from_secs(20), work).await };
        runtime.block_on(work).unwrap()
    }

    /// `a.txt` with 3 bytes, `b.txt` with 5, and a folder.
    fn files() -> (tempfile::TempDir, [PathBuf; 3]) {
        let home = tempfile::tempdir().unwrap();
        let [a, b, folder] = ["a.txt", "b.txt", "folder"].map(|name| home.path().join(name));
        std::fs::write(&a, "abc").unwrap();
        std::fs::write(&b, "abcde").unwrap();
        std::fs::create_dir(&folder).unwrap();
        (home, [a, b, folder])
    }

    #[test]
    fn one_file_that_does_not_go_holds_up_no_other_one() {
        let (_home, [a, b, folder]) = files();
        let tailscale = FakeTailscale::new();
        let told = Mutex::new(Vec::new());
        let (_keep, stop) = oneshot::channel();
        let all = vec![folder.clone(), a, b];
        let tell = |progress| told.lock().unwrap().push(progress);
        let done = wait(send(&tailscale, "n-desktop", all, stop, tell));
        let why = "folder is a folder. Only files can be sent.".to_owned();
        assert_eq!(done.left, [(folder, why)]);
        let to = |name: &str| ("n-desktop".to_owned(), name.to_owned());
        assert_eq!(tailscale.sent(), [to("a.txt"), to("b.txt")]);
        let told = told.into_inner().unwrap();
        let last = told.last().unwrap();
        assert_eq!(
            (last.name.as_str(), last.files, last.files_done),
            ("b.txt", 3, 2)
        );
    }

    #[test]
    fn nothing_more_is_tried_without_the_device() {
        let (_home, [a, b, _]) = files();
        let tailscale = FakeTailscale::new();
        tailscale.online("n-desktop", false);
        let (_keep, stop) = oneshot::channel();
        let all = vec![a.clone(), b.clone()];
        let done = wait(send(&tailscale, "n-desktop", all, stop, |_| ()));
        let why = "desktop is offline.".to_owned();
        assert_eq!(done.left, [(a, why.clone()), (b, why)]);
        assert_eq!(tailscale.script().calls().len(), 1);
    }

    #[test]
    fn it_can_be_stopped() {
        let (_home, [a, ..]) = files();
        let tailscale = FakeTailscale::new();
        let _gate = tailscale.script().hold();
        let (now, stop) = oneshot::channel();
        let now = Mutex::new(Some(now));
        // Somebody stops it as soon as it says that it has begun.
        let tell = |_| {
            if let Some(now) = now.lock().unwrap().take() {
                now.send(()).unwrap();
            }
        };
        let done = wait(send(&tailscale, "n-desktop", vec![a], stop, tell));
        assert!(done.stopped);
        assert_eq!(tailscale.sent(), []);
    }
}
