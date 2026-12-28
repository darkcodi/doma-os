//! What runs with all rights: `doma-try --start`, which the window starts through pkexec, and which asks for the password.
//!
//! It believes nothing that it is told, because any program could have started it. It looks at the computer again, copies the
//! image to a place that only root can write to, compares **that copy** with the checksum, and starts nothing else.
//!
//! The two sides say one JSON object per line. The window says [`ToStart`], and this says [`FromStart`]:
//!
//! 1. `Start`, with the tick, the click and the place of the image. This prepares everything and says how far it is, and
//!    then `Ready`. **Nothing is loaded yet,** and nobody was signed out.
//! 2. `Go`. Either at once, or once the person is signed out. The window may be the first to close then, while another program
//!    still asks whether to save. So its end says nothing, and this waits for the end of the whole session.
//! 3. Only now is Doma loaded and started. If anything stops before the end, it is taken out of memory again. Otherwise the next
//!    restart would start it by surprise.

use crate::computer::{Computer, Places, checks};
use crate::image::Image;
use crate::power::{Consent, Power};
use crate::stop::Stop;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use tempfile::TempDir;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToStart {
    Start {
        /// The tick at "I have saved my work".
        has_saved: bool,
        /// The click on **Start Doma**.
        clicked_start: bool,
        image: PathBuf,
    },
    Go(When),
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum When {
    Now,
    /// Once this process has ended, the first one of the session.
    SignedOut {
        leader: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FromStart {
    /// In percent.
    Preparing(u8),
    Ready,
    Loading,
    /// All programs are closing now.
    Starting,
    Stopped,
    Failed(String),
}

/// On the image: where the kernel is and what it is told, for `try` and for `install` (`nix/iso/memory.nix`).
pub const ENTRIES: &str = "start-from-linux.toml";

#[derive(Debug, Deserialize)]
struct Entry {
    kernel: String,
    initrd: String,
    words: String,
}

/// Why it didn't work last time, for the next window. The first one is gone by then.
pub const NOTE: &str = "run/doma-try.txt";
/// The image begins here in the archive.
pub const IMAGE_AT: u64 = 4096;

/// If somebody thinks better of signing out after the window was closed, Doma doesn't start hours later.
pub const PATIENCE: Duration = Duration::from_secs(5 * 60);

/// What this needs, and what tests replace.
pub struct Start {
    pub power: Arc<dyn Power>,
    pub places: Places,
    pub image: Image,
    pub stop: Stop,
    /// How long the session may go on after the window was closed.
    pub patience: Duration,
}

/// What it hears.
enum Heard {
    Said(ToStart),
    /// The window is gone, after it has said that its person signs out.
    Closed,
    SessionOver(io::Result<()>),
    Stop,
}

enum End {
    Stopped,
    Because(String),
}

fn because(what: &str) -> impl FnOnce(io::Error) -> End {
    move |error| End::Because(format!("{what}: {error}."))
}

impl Start {
    /// Does what the window asks for, until the computer is handed over or something stops. True if it was handed over.
    pub fn serve(&self, from: impl Read + Send + 'static, mut to: impl Write) -> bool {
        let note = self.places.root.join(NOTE);
        let _ = std::fs::remove_file(&note);
        let (tell, heard) = channel();
        let own = tell.clone();
        self.stop.then(move || drop(own.send(Heard::Stop)));
        listen(from, tell.clone(), self.stop.clone());
        let mut say = |what: FromStart| {
            // Nobody may be there any more. That is no reason to stop, since `listen` hears of it.
            if let Ok(mut line) = serde_json::to_vec(&what) {
                line.push(b'\n');
                let _ = to.write_all(&line).and_then(|()| to.flush());
            }
        };
        match self.start(&heard, &tell, &mut say) {
            Ok(()) => return true,
            Err(End::Stopped) => say(FromStart::Stopped),
            Err(End::Because(why)) => {
                let _ = std::fs::write(&note, &why);
                say(FromStart::Failed(why));
            }
        }
        false
    }

    fn start(
        &self,
        heard: &Receiver<Heard>,
        tell: &Sender<Heard>,
        say: &mut dyn FnMut(FromStart),
    ) -> Result<(), End> {
        let (power, image, stop) = (&*self.power, &self.image, &self.stop);
        let Ok(Heard::Said(ToStart::Start {
            has_saved,
            clicked_start,
            image: file,
        })) = heard.recv()
        else {
            return Err(End::Stopped);
        };
        let yes = Consent::given(has_saved, clicked_start)
            .ok_or_else(|| End::Because("Nobody has said that their work is saved.".into()))?;
        // What is there of the download already takes no more room.
        let places = Places {
            downloads: file.parent().unwrap_or(Path::new("/")).to_owned(),
            ..self.places.clone()
        };
        if let Some(wrong) = checks(&Computer::read(&places, image), image)
            .into_iter()
            .find(|check| !check.is_fine)
        {
            return Err(End::Because(format!("{}: {}.", wrong.name, wrong.value)));
        }
        let work = tempfile::Builder::new()
            .prefix("doma-try.")
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir_in(&places.work)
            .map_err(because("There is no place to prepare Doma"))?;
        let entry = prepare(&file, work.path(), say, power, image, stop)?;

        say(FromStart::Ready);
        self.wait(heard, tell)?;
        say(FromStart::Loading);
        let (kernel, archive) = (work.path().join("kernel"), work.path().join("archive"));
        if let Err(error) = power.load(&yes, &kernel, &archive, &entry.words) {
            let _ = power.unload();
            return Err(because("This Linux couldn't load Doma into memory")(error));
        }
        self.hand_over(&yes, work, say).map_err(|end| {
            // From here on, a restart would start Doma.
            let Err(error) = power.unload() else {
                return end;
            };
            let why = match end {
                End::Because(why) => why + " ",
                End::Stopped => String::new(),
            };
            End::Because(format!(
                "{why}Doma is still in memory, so the next restart may start it: {error}."
            ))
        })
    }

    /// Doma is in memory now.
    fn hand_over(
        &self,
        yes: &Consent,
        work: TempDir,
        say: &mut dyn FnMut(FromStart),
    ) -> Result<(), End> {
        if self.stop.is_stopped() {
            return Err(End::Stopped);
        }
        // Its place on the disk is free again before anything ends.
        work.close()
            .map_err(because("The disk can't be cleaned up"))?;
        say(FromStart::Starting);
        self.power
            .hand_over(yes)
            .map_err(because("This Linux couldn't hand the computer over"))
    }

    /// Until the window says go, and until its person is signed out if it says so.
    fn wait(&self, heard: &Receiver<Heard>, tell: &Sender<Heard>) -> Result<(), End> {
        let mut ends = None;
        loop {
            let news = match ends {
                Some(at) => {
                    heard.recv_timeout(Instant::saturating_duration_since(&at, Instant::now()))
                }
                None => heard.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match news {
                Ok(Heard::Said(ToStart::Go(When::Now))) => break,
                Ok(Heard::Said(ToStart::Go(When::SignedOut { leader }))) => {
                    let (power, tell) = (self.power.clone(), tell.clone());
                    std::thread::spawn(move || {
                        let over = power.wait_for_end(leader);
                        let _ = tell.send(Heard::SessionOver(over));
                    });
                }
                Ok(Heard::Closed) => ends = Some(Instant::now() + self.patience),
                Ok(Heard::SessionOver(over)) => {
                    over.map_err(because("Nobody can say when you are signed out"))?;
                    break;
                }
                Ok(Heard::Said(_) | Heard::Stop) | Err(_) => return Err(End::Stopped),
            }
        }
        match self.stop.is_stopped() {
            true => Err(End::Stopped),
            false => Ok(()),
        }
    }
}

/// Hears what the window says, on a thread of its own. Whatever it says or doesn't say any more, this stops, unless it has said
/// before that its person signs out.
fn listen(from: impl Read + Send + 'static, tell: Sender<Heard>, stop: Stop) {
    std::thread::spawn(move || {
        let mut signs_out = false;
        // No line is as long as this.
        for line in BufReader::new(from.take(1 << 20)).lines() {
            let line = line.ok();
            let line = line.and_then(|line| serde_json::from_str(&line).ok());
            match line {
                Some(ToStart::Stop) | None => {
                    signs_out = false;
                    break;
                }
                Some(line) => {
                    signs_out = matches!(line, ToStart::Go(When::SignedOut { .. }));
                    let _ = tell.send(Heard::Said(line));
                }
            }
        }
        match signs_out {
            true => drop(tell.send(Heard::Closed)),
            false => stop.now(),
        }
    });
}

/// Makes the archive that the kernel gets, and puts the kernel beside it.
///
/// The kernel unpacks every archive that it finds in the file, one after the other: first one with the image in it, in the
/// format that `cpio` calls newc, and then Doma's own. `nix/iso/memory.nix` looks for `/doma.iso`. The image comes first,
/// because only from the image, once it is checked, can be said what the rest is.
fn prepare(
    file: &Path,
    work: &Path,
    say: &mut dyn FnMut(FromStart),
    power: &dyn Power,
    image: &Image,
    stop: &Stop,
) -> Result<Entry, End> {
    let changed = || {
        End::Because(
            "The downloaded image isn't the right one any more. Go back, and download it again."
                .into(),
        )
    };
    // Whatever is there instead, such as a pipe that never ends, nobody waits for it.
    let nonblocking = rustix::fs::OFlags::NONBLOCK.bits() as i32;
    let from = File::options()
        .read(true)
        .custom_flags(nonblocking)
        .open(file)
        .map_err(because("The downloaded image can't be read"))?;
    let about = from
        .metadata()
        .map_err(because("The downloaded image can't be read"))?;
    if !about.is_file() || about.len() != image.size {
        return Err(changed());
    }

    let disk = || because("Doma can't be prepared");
    let path = work.join("archive");
    let mut archive = File::create_new(&path).map_err(disk())?;
    let head = entry("doma.iso", 0o100444, image.size);
    archive
        .seek(SeekFrom::Start(IMAGE_AT - head.len() as u64))
        .map_err(disk())?;
    archive.write_all(&head).map_err(disk())?;
    // What is hashed is what was written, and nobody else can write there.
    let mut done = 0;
    let mut last = None;
    let copy = Copy {
        from: from.take(image.size),
        to: &mut archive,
    };
    let hashed = doma_download::hash(copy, |bytes| {
        done += bytes;
        let percent = (done * 100 / image.size) as u8;
        if last != Some(percent) {
            last = Some(percent);
            say(FromStart::Preparing(percent));
        }
        !stop.is_stopped()
    });
    match hashed.map_err(disk())? {
        None => return Err(End::Stopped),
        Some((size, sha256)) if size == image.size && sha256 == image.sha256.to_lowercase() => {}
        Some(_) => return Err(changed()),
    }
    let end = entry("TRAILER!!!", 0, 0);
    archive
        .set_len((IMAGE_AT + image.size).next_multiple_of(4))
        .and_then(|()| archive.seek(SeekFrom::End(0)))
        .and_then(|_| archive.write_all(&end))
        .map_err(disk())?;

    let drive = work.join("image");
    std::fs::create_dir(&drive).map_err(disk())?;
    power
        .mount(&path, IMAGE_AT, image.size, &drive)
        .map_err(because("The image can't be opened"))?;
    let taken = take(&drive, &mut archive, &work.join("kernel"));
    power
        .unmount(&drive)
        .map_err(because("The image can't be closed"))?;
    let entry = taken.map_err(because("Something is missing in the image"))?;
    if stop.is_stopped() {
        return Err(End::Stopped);
    }
    Ok(entry)
}

/// Takes the kernel and Doma's own archive out of the image.
fn take(drive: &Path, archive: &mut File, kernel: &Path) -> io::Result<Entry> {
    let text = std::fs::read_to_string(drive.join(ENTRIES))?;
    let mut entries: HashMap<String, Entry> = toml::from_str(&text).map_err(io::Error::other)?;
    let entry = entries.remove("try").ok_or(io::ErrorKind::NotFound)?;
    let inside = |path: &str| drive.join(path.trim_start_matches('/'));
    std::fs::copy(inside(&entry.kernel), kernel)?;
    // Zeros between two archives don't count, and some parts of the second one have to begin at a round place.
    let from = archive.seek(SeekFrom::End(0))?.next_multiple_of(4096);
    archive.set_len(from)?;
    archive.seek(SeekFrom::Start(from))?;
    io::copy(&mut File::open(inside(&entry.initrd))?, archive)?;
    Ok(entry)
}

/// The head of one file in an archive, filled up to four bytes.
fn entry(name: &str, mode: u32, size: u64) -> Vec<u8> {
    let named = name.len() + 1;
    let numbers = [
        0,
        mode,
        0,
        0,
        1,
        0,
        size as u32,
        0,
        0,
        0,
        0,
        named as u32,
        0,
    ];
    let mut head = b"070701".to_vec();
    for number in numbers {
        head.extend(format!("{number:08X}").bytes());
    }
    head.extend(name.bytes());
    head.push(0);
    head.resize(head.len().next_multiple_of(4), 0);
    head
}

/// Writes down everything that is read.
struct Copy<R, W> {
    from: R,
    to: W,
}

impl<R: Read, W: Write> Read for Copy<R, W> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.from.read(buffer)?;
        self.to.write_all(&buffer[..count])?;
        Ok(count)
    }
}
