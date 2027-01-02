//! May it?

use crate::address::{self, Pattern, Place};
use crate::path;
use crate::questions::{Request, Verdict};
use crate::types::{Address, App, Everywhere, FileRule, From, Kind, Level, May, Program};
use std::net::IpAddr;

/// So many programs that nobody has decided about are kept. An app can think of any number of names.
const MOST_PROGRAMS: usize = 500;

impl std::convert::From<Level> for Verdict {
    fn from(level: Level) -> Verdict {
        match level {
            Level::No => Verdict::No,
            Level::Ask => Verdict::Ask,
            Level::Yes => Verdict::Yes,
        }
    }
}

impl Request {
    /// The same in the one form that the rules know: paths and names tidied, a number at home as a device at home. `None`: no app gets
    /// this, because it leads to this computer itself or means nothing.
    pub fn tidy(&self) -> Option<Request> {
        let addressed = |name: &Option<String>, ip: &Option<IpAddr>| {
            let mut ip = ip.map(address::canonical);
            let mut name = name.as_deref();
            // Somebody has looked up a number as if it were a name.
            if let Some(number) = name.and_then(address::number) {
                (name, ip) = (None, ip.or(Some(number)));
            }
            let name = match name {
                Some(name) => Some(address::name(name)?),
                None => None,
            };
            let is_here = ip.map(|ip| address::place(ip, &[])) == Some(Place::Computer)
                || name.as_deref().is_some_and(address::is_this_computer);
            (!is_here).then_some((name, ip))
        };
        Some(match self {
            Request::Internet { name, ip, port } => {
                let (name, ip) = addressed(name, ip)?;
                let port = *port;
                let at_home = match (ip, &name) {
                    (Some(ip), _) => address::place(ip, &[]) == Place::Home,
                    (None, Some(name)) => address::at_home_by_name(name),
                    (None, None) => false,
                };
                match at_home {
                    true => Request::Home { name, ip, port },
                    false => Request::Internet { name, ip, port },
                }
            }
            Request::Home { name, ip, port } => {
                let (name, ip) = addressed(name, ip)?;
                let port = *port;
                Request::Home { name, ip, port }
            }
            Request::File {
                path,
                is_folder,
                change,
            } => Request::File {
                path: path::tidy(path)?,
                is_folder: *is_folder,
                change: *change,
            },
            other => other.clone(),
        })
    }
}

impl Everywhere {
    /// Whether no isolated app gets this path, whatever it is allowed.
    pub fn closes(&self, path: &str) -> bool {
        path::never(path)
            || self
                .closed_folders
                .iter()
                .any(|folder| path::covers(folder, path))
    }
}

impl App {
    /// What the answers so far say to a request.
    pub fn verdict(&self, everywhere: &Everywhere, request: &Request) -> Verdict {
        match request {
            Request::Camera if everywhere.camera_off => return Verdict::No,
            Request::Microphone if everywhere.microphone_off => return Verdict::No,
            _ if self.everything => return Verdict::Yes,
            _ => {}
        }
        let Some(request) = request.tidy() else {
            return Verdict::No;
        };
        match &request {
            Request::File { path, change, .. } => match everywhere.closes(path) {
                true => Verdict::No,
                false => self.file(path, *change),
            },
            Request::Internet { name, ip, .. } | Request::Home { name, ip, .. } => {
                let kind = request.kind();
                match best_address(self.lines(kind), name.as_deref(), *ip) {
                    Some(line) if self.lines(kind)[line].allow => Verdict::Yes,
                    Some(_) => Verdict::No,
                    None => self.level(kind).into(),
                }
            }
            Request::Program { program, from, .. } => self.program(program, *from),
            Request::Open { with, .. } => self.open_level(with).into(),
            Request::Screen | Request::Camera | Request::Microphone | Request::Clipboard => {
                self.level(request.kind()).into()
            }
        }
    }

    /// The lines of [`Kind::Internet`] or [`Kind::Home`].
    pub(crate) fn lines(&self, kind: Kind) -> &[Address] {
        match kind {
            Kind::Home => &self.at_home,
            _ => &self.addresses,
        }
    }

    pub(crate) fn lines_mut(&mut self, kind: Kind) -> &mut Vec<Address> {
        match kind {
            Kind::Home => &mut self.at_home,
            _ => &mut self.addresses,
        }
    }

    /// The line that counts for a file or folder: the longest one that fits. One that ends with the app goes before the same one that
    /// stays, and else the more careful one.
    pub fn file_rule(&self, path: &str) -> Option<&FileRule> {
        best_file(&self.files, path).map(|(_, line)| &self.files[line])
    }

    fn file(&self, path: &str, change: bool) -> Verdict {
        let refused = || best_file(&self.only_read, path).map(|(length, _)| length);
        let Some((length, line)) = best_file(&self.files, path) else {
            let is_hidden = path::parts(path).is_none_or(|parts| path::is_hidden(&parts));
            return match is_hidden {
                true => Verdict::No,
                false => self.level(Kind::Folders).into(),
            };
        };
        match self.files[line].may {
            May::No => Verdict::No,
            May::EmptyFolder => Verdict::EmptyFolder,
            May::Read if !change => Verdict::Yes,
            // Reading is no permission to change.
            May::Read if refused().is_some() || self.level(Kind::Folders) == Level::No => {
                Verdict::No
            }
            May::Read => Verdict::Ask,
            May::ReadAndChange if change && refused() > Some(length) => Verdict::No,
            May::ReadAndChange => Verdict::Yes,
        }
    }

    fn program(&self, program: &str, from: From) -> Verdict {
        let line = self
            .programs
            .iter()
            .find(|line| line.from == from && line.program == program);
        let level = line
            .and_then(|line| line.answer)
            .unwrap_or_else(|| match from {
                From::App => self.own_programs(),
                From::YourApps => self.level(Kind::Programs),
            });
        level.into()
    }

    /// Older Doma kept both actions together. A previous restriction still applies until the owner answers
    /// separately. A command grant by itself never opens anything in another app.
    pub fn open_level(&self, with: &str) -> Level {
        self.open_with
            .iter()
            .find(|line| line.program == with)
            .and_then(|line| line.answer)
            .or_else(|| {
                self.programs
                    .iter()
                    .find(|line| line.from == From::YourApps && line.program == with)
                    .and_then(|line| line.answer)
                    .filter(|level| *level != Level::Yes)
            })
            .unwrap_or_else(|| self.level(Kind::Programs))
    }

    /// Notes that something was used, for **Last used**, and lists the programs that were started. Returns whether that is news.
    pub fn used(&mut self, request: &Request, now: i64) -> bool {
        let Some(request) = request.tidy() else {
            return false;
        };
        let last = match &request {
            Request::File { path, .. } => {
                best_file(&self.files, path).map(|(_, line)| &mut self.files[line].last_used)
            }
            Request::Internet { name, ip, .. } | Request::Home { name, ip, .. } => {
                let lines = self.lines_mut(request.kind());
                best_address(lines, name.as_deref(), *ip).map(|line| &mut lines[line].last_used)
            }
            Request::Program { program, from, .. } => {
                Some(Self::started(&mut self.programs, program, *from))
            }
            Request::Open { with, .. } => {
                Some(Self::started(&mut self.open_with, with, From::YourApps))
            }
            _ => None,
        };
        last.is_some_and(|last| last.replace(now) != Some(now))
    }

    fn started<'a>(lines: &'a mut Vec<Program>, program: &str, from: From) -> &'a mut Option<i64> {
        let is_it = |line: &Program| line.from == from && line.program == program;
        let found = lines.iter().position(is_it);
        let line = found.unwrap_or_else(|| {
            let undecided = lines.iter().filter(|line| line.answer.is_none());
            if undecided.count() >= MOST_PROGRAMS {
                let oldest = lines.iter().enumerate();
                let oldest = oldest
                    .filter(|(_, line)| line.answer.is_none())
                    .min_by_key(|(_, line)| line.last_started);
                if let Some((oldest, _)) = oldest {
                    lines.remove(oldest);
                }
            }
            lines.push(Program {
                program: program.into(),
                from,
                answer: None,
                last_started: None,
                until_closed: false,
            });
            lines.len() - 1
        });
        &mut lines[line].last_started
    }

    /// The app is closed: what was allowed or refused only until then is over. Returns whether there was any.
    pub fn close(&mut self) -> bool {
        let before = self.clone();
        self.for_now.clear();
        self.addresses.retain(|line| !line.until_closed);
        self.at_home.retain(|line| !line.until_closed);
        self.files.retain(|line| !line.until_closed);
        self.only_read.retain(|line| !line.until_closed);
        // That it was started stays in the list.
        for line in self
            .programs
            .iter_mut()
            .chain(&mut self.open_with)
            .filter(|line| line.until_closed)
        {
            (line.answer, line.until_closed) = (None, false);
        }
        *self != before
    }
}

/// The line that counts, and how long it is.
pub(crate) fn best_file(lines: &[FileRule], path: &str) -> Option<(usize, usize)> {
    let path = path::parts(path)?;
    let is_hidden = path::is_hidden(&path);
    let fits = |(place, line): (usize, &FileRule)| {
        let folder = path::parts(&line.path)?;
        let fits = path.starts_with(&folder) && (!is_hidden || folder.len() > 1);
        fits.then_some((folder.len(), line.until_closed, line.may, place))
    };
    let careful = |may: May| match may {
        May::No => 3,
        May::EmptyFolder => 2,
        May::Read => 1,
        May::ReadAndChange => 0,
    };
    lines
        .iter()
        .enumerate()
        .filter_map(fits)
        .max_by_key(|(length, until_closed, may, _)| (*length, *until_closed, careful(*may)))
        .map(|(length, _, _, place)| (length, place))
}

/// The line that counts: the one that names it most exactly, and of two such the no.
pub(crate) fn best_address(
    lines: &[Address],
    name: Option<&str>,
    ip: Option<IpAddr>,
) -> Option<usize> {
    let fits = |(place, line): (usize, &Address)| {
        let exactness = Pattern::read(&line.address).ok()?.fits(name, ip)?;
        Some(((exactness, !line.allow), place))
    };
    let best = lines.iter().enumerate().filter_map(fits).max();
    best.map(|(_, place)| place)
}

impl App {
    /// Whether there is a line for exactly this file or folder. Then the owner has named it, or has chosen it in a file dialog.
    pub fn has_line(&self, path: &str) -> bool {
        let path = path::tidy(path);
        path.is_some() && self.files.iter().any(|line| path::tidy(&line.path) == path)
    }

    /// Whether something below this folder is more closed than the folder itself. Renaming or moving such a folder has to fail: the
    /// rules go by paths, so what is in it would come out from under them.
    pub fn has_closed_inside(&self, everywhere: &Everywhere, folder: &str) -> bool {
        let is_inside = |path: &str| path::covers(folder, path) && !path::covers(path, folder);
        let careful = self
            .files
            .iter()
            .filter(|line| line.may != May::ReadAndChange);
        everywhere.closed_folders.iter().any(|path| is_inside(path))
            || careful
                .chain(&self.only_read)
                .any(|line| is_inside(&line.path))
    }
}
