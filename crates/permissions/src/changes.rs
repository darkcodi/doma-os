//! What comes of a change in a window with answers.

use crate::address::{self, Pattern, Place};
use crate::answers::put_line;
use crate::path;
use crate::questions::{Request, Verdict};
use crate::types::{Address, App, Change, Everywhere, FileRule, From, Kind, Level, May, Program};
use std::net::IpAddr;

impl App {
    /// Applies all of them, or none. The error is a sentence for the owner.
    pub fn apply(&mut self, changes: &[Change]) -> Result<(), String> {
        let mut new = self.clone();
        for change in changes {
            new.apply_one(change)?;
        }
        *self = new;
        Ok(())
    }

    fn apply_one(&mut self, change: &Change) -> Result<(), String> {
        match change {
            Change::Level { kind, level } => {
                self.for_now.remove(kind);
                self.levels.insert(*kind, *level);
                self.forget_noes(*kind);
            }
            Change::OwnPrograms { level } => {
                self.own_programs = Some(*level);
                self.forget_noes(Kind::Programs);
            }
            Change::Address { address } => self.put_address(Kind::Internet, address)?,
            Change::DeviceAtHome { address } => self.put_address(Kind::Home, address)?,
            Change::RemoveAddress { address } => self.remove_address(Kind::Internet, address),
            Change::RemoveDeviceAtHome { address } => self.remove_address(Kind::Home, address),
            Change::File { file } => {
                let path = path::checked(&file.path)?;
                let changes = file.may == May::ReadAndChange;
                self.only_read.retain(|line| {
                    let is_in = match changes {
                        true => path::covers(&path, &line.path),
                        false => line.path == path,
                    };
                    !is_in
                });
                self.files.retain(|line| line.path != path);
                self.from_dialogs.remove(&path);
                put_line(
                    &mut self.files,
                    FileRule {
                        path,
                        ..file.clone()
                    },
                );
                self.forget_noes(Kind::Folders);
            }
            Change::RemoveFile { path } => {
                let path = path::tidy(path).unwrap_or_else(|| path.clone());
                self.files.retain(|line| line.path != path);
                self.from_dialogs.remove(&path);
                self.only_read
                    .retain(|line| !path::covers(&path, &line.path));
                self.forget_noes(Kind::Folders);
            }
            Change::Program { program } => {
                let name = checked_program(&program.program)?;
                self.programs
                    .retain(|line| (line.from, &line.program) != (program.from, &name));
                self.programs.push(Program {
                    program: name,
                    ..program.clone()
                });
                self.forget_noes(Kind::Programs);
            }
            Change::RemoveProgram { program, from } => {
                self.programs
                    .retain(|line| (line.from, &line.program) != (*from, program));
                self.forget_noes(Kind::Programs);
            }
            Change::OpenWith { with, level } => {
                if let Some(level) = level {
                    let name = checked_program(with)?;
                    Self::put_program(&mut self.open_with, &name, From::YourApps, *level, false);
                } else {
                    self.open_with.retain(|line| line.program != *with);
                }
                self.forget_noes(Kind::Programs);
            }
            Change::AllowListed | Change::Everything { on: true } => {
                self.everything = false;
                self.from_before = None;
                self.decided = true;
                for kind in Kind::ALL {
                    self.apply_one(&Change::Level {
                        kind,
                        level: Level::Yes,
                    })?;
                }
            }
            Change::Everything { on: false } => {
                if self.everything {
                    // An app from before isolation has no first-start answers to return to.
                    self.decided &= !self.levels.is_empty();
                    self.everything = false;
                    self.from_before = None;
                }
            }
            Change::Forget => {
                *self = App {
                    app: std::mem::take(&mut self.app),
                    name: std::mem::take(&mut self.name),
                    icon: std::mem::take(&mut self.icon),
                    source: self.source,
                    last_opened: self.last_opened,
                    ..App::default()
                };
            }
        }
        Ok(())
    }

    fn put_address(&mut self, kind: Kind, new: &Address) -> Result<(), String> {
        let read = Pattern::read(&new.address)?;
        let place = match &read {
            Pattern::Number(ip) => address::place(*ip, &[]),
            Pattern::Name(name) | Pattern::Below(name) if address::is_this_computer(name) => {
                Place::Computer
            }
            Pattern::Name(name) if address::at_home_by_name(name) => Place::Home,
            Pattern::Below(name) if address::at_home_by_name(&format!("any.{name}")) => Place::Home,
            _ => Place::Internet,
        };
        match (place, kind) {
            (Place::Computer, _) => {
                return Err(format!(
                    "\"{read}\" is this computer itself. No isolated app reaches it."
                ));
            }
            (Place::Home, Kind::Internet) => {
                return Err(format!(
                    "\"{read}\" is a device at home and not on the internet. Its place is under Devices at home."
                ));
            }
            _ => {}
        }
        let address = read.to_string();
        let lines = self.lines_mut(kind);
        lines.retain(|line| line.address != address);
        lines.push(Address {
            address,
            ..new.clone()
        });
        self.forget_noes(kind);
        Ok(())
    }

    fn remove_address(&mut self, kind: Kind, old: &str) {
        let read = Pattern::read(old).map_or_else(|_| old.into(), |read| read.to_string());
        self.lines_mut(kind).retain(|line| line.address != read);
        self.forget_noes(kind);
    }

    /// The owner has been here, so the next no is a first one again.
    fn forget_noes(&mut self, kind: Kind) {
        let groups: &[&str] = match kind {
            Kind::Internet => &["internet"],
            Kind::Home => &["home"],
            Kind::Folders => &["folders", "changes"],
            Kind::Programs => &["programs", "own-programs", "open-with"],
            Kind::Screen => &["screen"],
            Kind::Camera => &["camera"],
            Kind::Microphone => &["microphone"],
            Kind::Clipboard => &["clipboard"],
        };
        self.noes.retain(|noted, _| {
            let group = noted.split(' ').next().unwrap_or_default();
            !groups.contains(&group)
        });
    }

    /// Whether an app that runs has to be started again for these answers to count. It may hold something that it has no right to any
    /// more: an open file, a connection, a program. And a camera is only there for an app that may use it from its start on. `self` is
    /// how it was.
    pub fn needs_restart(&self, new: &App) -> bool {
        let cameras = [self, new].map(|app| app.level(Kind::Camera) == Level::Yes);
        // An app that still uses the owner's home can't move into a room while it runs.
        self.everything != new.everything
            || cameras == [false, true]
            || self.samples().chain(new.samples()).any(|request| {
                let of = |app: &App| app.verdict(&Everywhere::default(), &request);
                of(self) == Verdict::Yes && of(new) != Verdict::Yes
            })
    }

    /// One request for each case that the answers tell apart.
    pub(crate) fn samples(&self) -> impl Iterator<Item = Request> {
        let addressed = |kind: Kind, name: Option<String>, ip: Option<IpAddr>| match kind {
            Kind::Home => Request::Home {
                name,
                ip,
                port: None,
            },
            _ => Request::Internet {
                name,
                ip,
                port: None,
            },
        };
        let mut samples = vec![
            Request::Screen,
            Request::Camera,
            Request::Microphone,
            Request::Clipboard,
        ];
        for kind in [Kind::Internet, Kind::Home] {
            // One that no line is about.
            samples.push(addressed(kind, Some("any.of.the.others".into()), None));
            samples.push(addressed(kind, None, None));
            for line in self.lines(kind) {
                match Pattern::read(&line.address) {
                    Ok(Pattern::Number(ip)) => samples.push(addressed(kind, None, Some(ip))),
                    Ok(Pattern::AnyNumber) => {
                        let other = Some(IpAddr::from([203, 0, 113, 254]));
                        samples.push(addressed(kind, None, other));
                    }
                    Ok(Pattern::Name(name)) => samples.push(addressed(kind, Some(name), None)),
                    Ok(Pattern::Below(name)) => {
                        samples.push(addressed(kind, Some(format!("one.of.them.{name}")), None));
                        samples.push(addressed(kind, Some(name), None));
                    }
                    _ => {}
                }
            }
        }
        let paths = self.files.iter().chain(&self.only_read);
        let paths = paths.map(|line| line.path.clone());
        for path in paths.chain(["~".into(), "/".into()]) {
            for path in [format!("{path}/one of them"), path] {
                samples.extend([false, true].map(|change| Request::File {
                    path: path.clone(),
                    is_folder: false,
                    change,
                }));
            }
        }
        let program = |program: String, from: From| Request::Program {
            program,
            from,
            command: String::new(),
        };
        // No program has a name with a line break.
        samples.extend([From::App, From::YourApps].map(|from| program("\n".into(), from)));
        let programs = self.programs.iter();
        samples.extend(programs.map(|line| program(line.program.clone(), line.from)));
        let opens = self.open_with.iter().chain(&self.programs);
        samples.extend(opens.map(|line| Request::Open {
            with: line.program.clone(),
            name: String::new(),
            target: String::new(),
        }));
        samples.into_iter()
    }

    /// Only the answers in the window count. Even seven yeses say nothing about the clipboard or the home folder.
    pub fn first_start(&mut self, levels: &std::collections::BTreeMap<Kind, Level>) {
        self.decided = true;
        self.levels.extend(levels);
        self.everything = false;
        self.from_before = None;
    }
}

pub(crate) fn checked_program(name: &str) -> Result<String, String> {
    let name = name.trim();
    let is_fine = !name.is_empty()
        && name.len() <= 255
        && !name.contains('/')
        && !name.chars().any(char::is_control);
    is_fine.then(|| name.to_owned()).ok_or_else(|| {
        format!(
            "\"{}\" is no name of a program. One looks like ffmpeg, without its folder.",
            address::shown(name)
        )
    })
}

impl Everywhere {
    /// The same with its folders in the form of the rules. The error is a sentence for the owner.
    pub fn checked(self) -> Result<Everywhere, String> {
        let mut closed_folders = self
            .closed_folders
            .iter()
            .map(|folder| path::checked(folder))
            .collect::<Result<Vec<_>, _>>()?;
        closed_folders.sort();
        closed_folders.dedup();
        Ok(Everywhere {
            closed_folders,
            ..self
        })
    }
}
