//! Extracting and compressing. The work itself is in a process of its own, which is this program once more with [`HELPER`]:
//! a stranger's archive can end it, but not Explorer and the desktop. **Stop** ends it at any moment.
//!
//! It may also be taken over by such an archive. So it gives up everything but that and the new folder before it reads the first byte,
//! see `doma_archives`, and what it says is only believed as far as it can be shown.
//!
//! Everything is made under a hidden name beside its place, as a copy is. So nobody sees half of it, and nothing is left if it
//! is stopped.

use super::transfer::{self, Talk};
use super::{Trouble, UNFINISHED, free_name, rename_new, unique};
use crate::words;
use doma_archives::{self as archives, Error, Report};
use rustix::io::Errno;
use rustix::process::{Resource, Signal};
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant};

/// The argument with which this program does nothing but read or write one archive.
pub const HELPER: &str = "--archive";
/// More memory than this no archive needs that somebody can use on another computer.
const MEMORY: u64 = 3 << 30;
/// Nothing that it says is longer. A line without an end would fill the memory of Explorer.
const LONGEST: u64 = 1 << 20;
/// How long a stop takes at most. Nothing wakes up for it unless an archive is being worked on.
const LOOK: Duration = Duration::from_millis(100);

/// A path can have any bytes, and JSON can't.
#[derive(Debug, Serialize, Deserialize)]
struct Raw(Vec<u8>);

impl Raw {
    fn of(path: &Path) -> Raw {
        Raw(path.as_os_str().as_bytes().to_vec())
    }

    fn path(self) -> PathBuf {
        OsString::from_vec(self.0).into()
    }
}

#[derive(Debug, Serialize, Deserialize)]
enum Task {
    Unpack {
        archive: Raw,
        /// The numbers of the file that Explorer has opened. Another one by that name isn't what somebody wanted.
        is: (u64, u64),
        into: Raw,
        password: Option<String>,
        language: String,
    },
    Pack {
        items: Vec<Raw>,
        out: Raw,
    },
}

#[derive(Debug, Serialize, Deserialize)]
enum Said {
    Progress(archives::Progress),
    Done(Result<Report, Error>),
}

/// Why nothing came out of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// It needs a password, or another one than that.
    Password {
        wrong: bool,
    },
    Rar,
    /// The end of a sentence, as in [`Trouble`].
    Because(String),
    Stopped,
}

/// What came out of it.
#[derive(Debug, PartialEq, Eq)]
pub struct Made {
    pub path: PathBuf,
    /// What was left out, and what else there is to know.
    pub notes: Vec<(PathBuf, String)>,
}

/// This process works on one archive, and ends. What to do comes as a line, and so does everything it has to say.
pub fn help() -> ExitCode {
    // Without the Explorer that asked for it, nobody wants it.
    let _ = rustix::process::set_parent_process_death_signal(Some(Signal::KILL));
    let _ = doma_limits::inherit_nothing();
    let _ = doma_limits::at_most(&[(Resource::As, MEMORY), (Resource::Core, 0)]);
    doma_log::start(doma_log::APPS);
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return ExitCode::FAILURE;
    }
    let Ok(task) = serde_json::from_str::<Task>(&line) else {
        return ExitCode::FAILURE;
    };
    let say = |said: &Said| {
        let line = serde_json::to_string(said).unwrap_or_default();
        let mut out = std::io::stdout().lock();
        if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
            std::process::exit(1);
        }
    };
    let mut told: Option<Instant> = None;
    let mut tell = |progress: &archives::Progress| {
        if told.is_none_or(|told| told.elapsed() >= transfer::EVERY) {
            told = Some(Instant::now());
            say(&Said::Progress(progress.clone()));
        }
    };
    let result = match task {
        Task::Unpack {
            archive,
            is,
            into,
            password,
            language,
        } => {
            let order = archives::Order {
                archive: archive.path(),
                into: into.path(),
                password,
                language,
                most: None,
            };
            let same = File::open(&order.archive).and_then(|file| match id(&file)? == is {
                true => Ok(file),
                false => Err(Errno::NOENT.into()),
            });
            same.map_err(Error::from)
                .and_then(|file| archives::unpack_file(file, &order, &mut tell))
        }
        Task::Pack { items, out } => {
            let items: Vec<PathBuf> = items.into_iter().map(Raw::path).collect();
            File::create_new(out.path())
                .map_err(Error::from)
                .and_then(|out| archives::pack(&items, &out, UNFINISHED, &mut tell))
        }
    };
    say(&Said::Done(result));
    ExitCode::SUCCESS
}

fn id(file: &File) -> std::io::Result<(u64, u64)> {
    let about = file.metadata()?;
    Ok((about.dev(), about.ino()))
}

/// Unpacks an archive into a new folder in `into`, which has its name. If it has just one thing at the top, that is all there
/// is. `may` hears where the file really is that has opened under this name, and says why nothing may come out of it.
pub fn unpack(
    archive: &Path,
    into: &Path,
    password: Option<&str>,
    may: &dyn Fn(&Path) -> Result<(), String>,
    program: &Path,
    talk: &mut dyn Talk,
) -> Result<Made, Refused> {
    // It stays open until the end, so no other file gets its numbers.
    let file = File::open(archive).map_err(because)?;
    let real = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).map_err(because)?;
    may(&real).map_err(Refused::Because)?;
    let hidden = into.join(format!("{UNFINISHED}{:016x}", unique()));
    fs::create_dir(&hidden).map_err(because)?;
    let mut language = ["LC_ALL", "LC_CTYPE", "LANG"].iter();
    let language = language.find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()));
    let task = Task::Unpack {
        archive: Raw::of(archive),
        is: id(&file).map_err(because)?,
        into: Raw::of(&hidden),
        password: password.map(String::from),
        language: language.unwrap_or_default(),
    };
    let made = run(&task, &hidden, program, talk).and_then(|report| {
        let only = archives::only_one(&hidden).map_err(because)?;
        let notes = notes(archive, &report);
        let Some(only) = only else {
            // Nothing at all is a message, too.
            let why = match notes.first() {
                Some((path, why)) => format!("{}: {why}", crate::home::name_of(path)),
                None => "it is empty".into(),
            };
            return Err(Refused::Because(why));
        };
        let (from, name) = match only {
            Some(only) => {
                let name = only.file_name().unwrap_or_default().to_owned();
                (only, name)
            }
            None => (hidden.clone(), archives::stem(archive).into()),
        };
        let path = place(&from, into, &name)?;
        Ok(Made { path, notes })
    });
    transfer::clean_up(None, Some(hidden));
    made
}

/// Makes a ZIP of these files in `into`. `name` is what it is called if nothing else is.
pub fn pack(
    items: &[PathBuf],
    into: &Path,
    name: &OsStr,
    program: &Path,
    talk: &mut dyn Talk,
) -> Result<Made, Refused> {
    let hidden = into.join(format!("{UNFINISHED}{:016x}", unique()));
    let task = Task::Pack {
        items: items.iter().map(|item| Raw::of(item)).collect(),
        out: Raw::of(&hidden),
    };
    let made = run(&task, &hidden, program, talk).and_then(|report| {
        let path = place(&hidden, into, name)?;
        let notes = notes(&path, &report);
        Ok(Made { path, notes })
    });
    transfer::clean_up(None, Some(hidden));
    made
}

/// Gives what is complete its name, or the next one that is free.
fn place(from: &Path, into: &Path, name: &OsStr) -> Result<PathBuf, Refused> {
    loop {
        let path = into.join(free_name(into, name));
        match rename_new(from, &path) {
            Ok(()) => return Ok(path),
            // Somebody was quicker.
            Err(Errno::EXIST) => {}
            Err(e) => return Err(Refused::Because(Trouble::from(e).0)),
        }
    }
}

fn because(e: std::io::Error) -> Refused {
    Refused::Because(Trouble::from(e).0)
}

fn notes(archive: &Path, report: &Report) -> Vec<(PathBuf, String)> {
    let mut notes = Vec::new();
    if report.damaged {
        let why = "it is damaged or not complete. What could be read is there";
        notes.push((archive.to_owned(), why.into()));
    }
    let left = report.left.iter();
    notes.extend(
        left.map(|(name, why)| (PathBuf::from(name), format!("{why}, so it was left out"))),
    );
    let more = report.left_count.saturating_sub(report.left.len() as u64);
    if more > 0 {
        let more = words::counted(more, "more was left out", "more were left out");
        notes.push((archive.to_owned(), more));
    }
    notes
}

fn run(task: &Task, hidden: &Path, program: &Path, talk: &mut dyn Talk) -> Result<Report, Refused> {
    let mut child = Command::new(program)
        .arg(HELPER)
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(because)?;
    let line = serde_json::to_string(task).map_err(|e| Refused::Because(e.to_string()))?;
    let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(Refused::Because("it can't be asked for anything".into()));
    };
    // If it is gone already, there is no answer, and that is noticed below.
    let _ = writeln!(input, "{line}");
    drop(input);
    // If it says more than anybody can hear, it has to wait.
    let (say, heard) = sync_channel(16);
    let reader = std::thread::spawn(move || {
        let (mut output, mut line) = (BufReader::new(output), Vec::new());
        let mut next = || {
            line.clear();
            let read = (&mut output).take(LONGEST).read_until(b'\n', &mut line);
            read.is_ok()
                .then(|| serde_json::from_slice::<Said>(&line).ok())?
        };
        while let Some(said) = next() {
            if say.send(said).is_err() {
                break;
            }
        }
    });
    let mut told: Option<Instant> = None;
    let result = loop {
        if talk.stopped() {
            break Err(Refused::Stopped);
        }
        match heard.recv_timeout(LOOK) {
            // It says how far it is a few times each second. More than that is no work for a window.
            Ok(Said::Progress(_))
                if told.is_some_and(|told| told.elapsed() < transfer::EVERY / 2) => {}
            Ok(Said::Progress(progress)) => {
                told = Some(Instant::now());
                talk.progress(&transfer::Progress {
                    counting: progress.counting,
                    files: progress.files,
                    files_done: progress.files_done,
                    bytes: progress.bytes,
                    bytes_done: progress.bytes_done,
                    name: archives::shown(progress.name.as_bytes()),
                    unfinished: Some(hidden.to_owned()),
                });
            }
            Ok(Said::Done(result)) => break result.map(Report::checked).map_err(refused),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                let why = "it is damaged, or takes more memory than there is";
                break Err(Refused::Because(why.into()));
            }
        }
    };
    // It has nothing more to say. Whatever it still does ends here.
    let _ = child.kill();
    let _ = child.wait();
    drop(heard);
    let _ = reader.join();
    result
}

fn refused(e: Error) -> Refused {
    let why = match e {
        Error::Rar => return Refused::Rar,
        Error::NeedsPassword => return Refused::Password { wrong: false },
        Error::WrongPassword => return Refused::Password { wrong: true },
        Error::Unknown => "it isn't an archive, or one of a kind that Doma doesn't know".into(),
        Error::TooMany => "it has more than 2,000,000 files".into(),
        Error::Damaged => "it is damaged or not complete".into(),
        Error::Full {
            needs: Some(needs),
            free,
        } => format!(
            "it needs {}, and the disk has room for {}",
            words::size(needs),
            words::size(free)
        ),
        Error::Full { needs: None, .. } => {
            "it needs more room than the disk has. Some archives are made to fill it".into()
        }
        // Any number, if the helper was taken over.
        Error::Disk(e) => Trouble::from(std::io::Error::from_raw_os_error(e)).0,
    };
    Refused::Because(why)
}
