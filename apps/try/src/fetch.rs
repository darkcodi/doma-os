//! The download of the image.

use crate::computer::Places;
use crate::image::Image;
use crate::stop::Stop;
use doma_download::{Trouble, Watch, agent, part_of};
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub have: u64,
    pub size: u64,
    /// `None` until it is known how fast it goes.
    pub left: Option<Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    Arriving(Progress),
    /// Everything is there and is compared with the checksum.
    Checking,
}

/// Why there is no image. What has arrived is still there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    Stopped,
    /// In plain words, a whole sentence.
    Because(String),
}

/// Nobody reads faster.
const PACE: Duration = Duration::from_millis(500);
/// The first moments say little about the speed.
const WARM: Duration = Duration::from_secs(3);

struct Going<'a> {
    stop: &'a Stop,
    say: &'a mut dyn FnMut(News),
    size: u64,
    have: u64,
    /// When the first new byte came, and how much was there before.
    since: Option<(Instant, u64)>,
    said: Option<Instant>,
}

impl Watch for Going<'_> {
    fn is_stopped(&self) -> bool {
        self.stop.is_stopped()
    }

    fn pause(&self, time: Duration) -> bool {
        self.stop.pause(time)
    }

    fn arrived(&mut self, bytes: u64) {
        let now = Instant::now();
        let (start, before) = *self.since.get_or_insert((now, self.have + bytes));
        self.have = (self.have + bytes).min(self.size);
        if self.said.is_some_and(|said| now - said < PACE) {
            return;
        }
        self.said = Some(now);
        let (took, came) = (now - start, self.have.saturating_sub(before));
        let left = (took >= WARM && came > 0)
            .then(|| took.mul_f64((self.size - self.have) as f64 / came as f64));
        (self.say)(News::Arriving(Progress {
            have: self.have,
            size: self.size,
            left,
        }));
    }

    fn checking(&mut self) {
        (self.say)(News::Checking);
    }
}

/// Fetches the image, or what is missing of it, and compares it with its checksum. Returns where it is.
pub fn fetch(
    image: &Image,
    places: &Places,
    stop: &Stop,
    say: &mut dyn FnMut(News),
) -> Result<PathBuf, Failed> {
    let place = places.downloads.join(image.name());
    forget_others(places, image);
    let mut going = Going {
        stop,
        say,
        size: image.size,
        have: 0,
        since: None,
        said: None,
    };
    let done = image.wanted().fetch(&agent(), &place, &mut going);
    done.map(|()| place).map_err(|trouble| match trouble {
        Trouble::Stopped => Failed::Stopped,
        Trouble::Network(why) => Failed::Because(format!("The connection failed: {why}.")),
        Trouble::Disk(_, error) if error.kind() == std::io::ErrorKind::StorageFull => {
            Failed::Because("There is no room left on the disk.".into())
        }
        Trouble::Disk(path, error) => Failed::Because(format!(
            "The download can't be written to {}: {error}.",
            path.display()
        )),
    })
}

/// Images of other versions are of no use to this app, and they are large.
fn forget_others(places: &Places, image: &Image) {
    let own = PathBuf::from(image.name());
    let own = [part_of(&own), own];
    let Ok(all) = std::fs::read_dir(&places.downloads) else {
        return;
    };
    for file in all.flatten() {
        let name = PathBuf::from(file.file_name());
        let is_image = name.to_string_lossy().starts_with("doma-");
        if is_image && !own.contains(&name) {
            let _ = std::fs::remove_file(file.path());
        }
    }
}
