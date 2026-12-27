//! Everyday work: rename, duplicate, cut, copy, paste, and what goes to the Trash. With progress and questions.

use super::undo::Done;
use super::*;
use crate::disk::transfer::{Answer, Order, Progress, Question, What};
use crate::words;
use doma_profile::FileRule;
use serde::{Deserialize, Serialize};

/// How long something may take before it shows its progress in a window.
const PATIENCE: u64 = 400;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkKind {
    #[default]
    Copy,
    Move,
    Trash,
    /// To another device of the private network.
    Send,
}

/// Something that copies or moves files right now.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub kind: WorkKind,
    /// What it takes, for a sentence.
    pub names: Vec<String>,
    /// The folder it goes to.
    pub into: PathBuf,
    /// The device it goes to, if it is sent.
    pub device: Device,
    pub progress: Progress,
    pub question: Option<Question>,
    /// Whether one answer can count for more than one file.
    pub several: bool,
    /// The answer counts for all further ones.
    pub for_all: bool,
    /// Somebody has closed the progress window. The work goes on.
    pub hidden: bool,
    pub stopping: bool,
    /// It has taken long enough for a window, but a question is open. The progress shows once that is answered.
    pub(super) late: bool,
    /// The window it began in.
    pub(super) parent: Option<String>,
    /// A kept folder that gets another place, from and to.
    pub(super) relocates: bool,
    pub(super) whence: Whence,
}

/// Why files are copied or moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Whence {
    Here,
    /// The files as they were cut. The clipboard is empty afterwards.
    Clipboard,
    /// It takes something back, and isn't something new to take back.
    Undo,
}

impl Job {
    /// `Copy 3 items`
    pub fn title(&self) -> String {
        let what = words::those(&self.names);
        match self.kind {
            WorkKind::Copy => format!("Copy {what}"),
            WorkKind::Move => format!("Move {what}"),
            WorkKind::Trash => format!("Move {what} to the Trash"),
            WorkKind::Send => format!("Send {what} to {}", self.device.name),
        }
    }

    /// The line above the bar.
    pub fn doing(&self) -> String {
        if self.stopping {
            return "Stopping".into();
        }
        if self.progress.counting {
            return format!(
                "Counting the files, {} so far",
                words::number(self.progress.files)
            );
        }
        if self.progress.name.is_empty() {
            return "Getting ready".into();
        }
        self.progress.name.clone()
    }

    /// The line below the bar.
    pub fn amount(&self) -> String {
        let p = &self.progress;
        if p.counting || p.files == 0 {
            return String::new();
        }
        format!(
            "{} of {}, {} of {}",
            words::number(p.files_done),
            words::counted(p.files, "file", "files"),
            words::size(p.bytes_done),
            words::size(p.bytes)
        )
    }

    /// 0 to 100. By size, and by number for files that are empty.
    pub fn percent(&self) -> u8 {
        let p = &self.progress;
        let (done, all) = if p.bytes > 0 {
            (p.bytes_done, p.bytes)
        } else {
            (p.files_done, p.files)
        };
        (u128::from(done.min(all)) * 100)
            .checked_div(u128::from(all))
            .unwrap_or(0) as u8
    }
}

impl Default for Job {
    /// Work that has just begun, and doesn't know yet how much there is to do.
    fn default() -> Self {
        Job {
            kind: WorkKind::default(),
            names: Vec::new(),
            into: PathBuf::new(),
            device: Device::default(),
            progress: Progress {
                counting: true,
                ..Progress::default()
            },
            question: None,
            several: false,
            for_all: false,
            hidden: false,
            stopping: false,
            late: false,
            parent: None,
            relocates: false,
            whence: Whence::Here,
        }
    }
}

/// The rules that go into the Trash with a file, and come back with it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub(super) struct SavedRules {
    /// Paths below the file, starting with a slash. The file itself is empty.
    pub keep: Vec<String>,
    pub files: BTreeMap<String, FileRule>,
}

impl Explorer {
    pub fn works(&self) -> &BTreeMap<u64, Job> {
        &self.works
    }

    // Names.

    /// The name of what is selected turns into a field.
    pub(super) fn start_rename(&mut self, key: &str) {
        if let [path] = self.chosen(key).as_slice() {
            let name = path.file_name().map(crate::home::shown).unwrap_or_default();
            self.frame_mut(key).renaming = Some(Rename {
                path: path.clone(),
                name,
                busy: false,
            });
        }
    }

    /// Something was typed into a field.
    pub fn typed(&mut self, key: &str, id: &str, text: &str) {
        let text = || text.to_owned();
        match (id, self.window_mut(key).map(|window| &mut window.what)) {
            ("unlock.password", Some(Show::Unlock(unlock))) => {
                unlock.password = Password::new(text());
            }
            ("properties.name", Some(Show::Properties(sheet))) => sheet.name = text(),
            ("explorer.rename.name", _) => {
                if let Some(rename) = &mut self.frame_mut(key).renaming {
                    rename.name = text();
                }
            }
            ("explorer.address", _) => self.frame_mut(key).address = Some(text()),
            ("explorer.search.words", _) => {
                if let Some(search) = &mut self.frame_mut(key).search {
                    search.words = text();
                }
            }
            _ => {}
        }
    }

    /// The name in the field counts, or it doesn't. A name that can't be is said, and the old one stays.
    pub fn end_rename(&mut self, key: &str, yes: bool) {
        let Some(rename) = self.frame_mut(key).renaming.take().filter(|_| yes) else {
            return;
        };
        let problem = self.name_problem(&rename);
        if self.can_rename(&rename) {
            self.rename(rename.path, rename.name.trim());
        } else if !problem.is_empty() {
            let old = name_of(&rename.path);
            let parent = Some(key).filter(|key| *key != DESK);
            let title = format!("Rename {old}");
            let more = format!("{old} keeps its name.");
            self.alert(parent, Alert::note(title, problem.into(), more));
        }
    }

    /// What is wrong with a new name. Empty if nothing is.
    pub fn name_problem(&self, rename: &Rename) -> &'static str {
        let name = rename.name.trim();
        let old = rename.path.file_name().unwrap_or_default();
        let folder = self
            .folders()
            .find(|(_, folder)| Some(&*folder.path) == rename.path.parent());
        if name.is_empty() {
            ""
        } else if name.contains('/') {
            "A name can't have a slash in it."
        } else if name == "." || name == ".." {
            "That name means something else."
        } else if name.len() > 255 {
            "That name is too long."
        } else if folder.is_some_and(|(_, folder)| folder.is_taken(name, old)) {
            "There is one by that name already."
        } else {
            ""
        }
    }

    pub fn can_rename(&self, rename: &Rename) -> bool {
        !rename.busy && !rename.name.trim().is_empty() && self.name_problem(rename).is_empty()
    }

    pub(super) fn rename(&mut self, from: PathBuf, name: &str) {
        let to = from.with_file_name(name);
        if to != from {
            self.ask(Ask::Rename { from, to });
        }
    }

    /// Renames something without the question, as if somebody had answered it.
    #[doc(hidden)]
    pub fn rename_for_test(&mut self, key: &str, name: &str, new: &str) {
        self.select(key, [OsString::from(name)]);
        if let [path] = self.chosen(key).as_slice() {
            self.rename(path.clone(), new);
        }
    }

    pub(super) fn has_renamed(&mut self, from: &Path, to: &Path, result: Result<(), String>) {
        match result {
            Ok(()) => {
                if self.undo.renaming.take().as_deref() != Some(to) {
                    self.did(Done::Renamed {
                        from: from.to_owned(),
                        to: to.to_owned(),
                    });
                }
                self.entries_follow(from, to);
                self.moved(from, to);
                self.appears(to);
                if let Some(folder) = to.parent() {
                    self.find_again(folder);
                }
            }
            Err(why) => {
                let name = name_of(from);
                self.sorry(
                    &format!("Rename {name}"),
                    format!("{name} keeps its name."),
                    &sentence(&why),
                );
            }
        }
    }

    /// A kept folder is mounted, and the system can't rename that. So it moves like to another drive.
    pub(super) fn rename_by_copy(&mut self, from: PathBuf, to: PathBuf) {
        let (Some(into), Some(name)) = (
            to.parent().map(Path::to_owned),
            to.file_name().map(OsStr::to_owned),
        ) else {
            return;
        };
        let order = Order {
            what: What::Move,
            items: vec![(from, name)],
            into,
            free_names: false,
            hold: true,
        };
        self.start(order, None, Whence::Here);
    }

    // Copying and moving.

    pub(super) fn duplicate(&mut self, key: &str) {
        let paths = self.chosen(key);
        let Some(into) = self.folder(key).map(|folder| folder.path.clone()) else {
            return;
        };
        let items: Vec<(PathBuf, OsString)> = paths
            .into_iter()
            .filter_map(|path| {
                let name = crate::disk::copy_name(path.file_name()?);
                Some((path, name))
            })
            .collect();
        let order = Order {
            what: What::Copy,
            items,
            into,
            free_names: true,
            hold: false,
        };
        self.start(order, Some(key), Whence::Here);
    }

    pub(super) fn take(&mut self, key: &str, cut: bool) {
        let paths = self.chosen(key);
        if !paths.is_empty() {
            self.clip = Some(Clip { paths, cut });
        }
    }

    /// What was copied or cut here, and which of the two, for the clipboard of all programs.
    pub fn clipboard(&self) -> Option<(&[PathBuf], bool)> {
        self.clip
            .as_ref()
            .map(|clip| (clip.paths.as_slice(), clip.cut))
    }

    /// The clipboard of all programs holds files or something else, from here or from another program.
    pub fn clipboard_holds(&mut self, files: bool, own: bool) {
        if !(files && own) {
            self.clip = None;
        }
        self.others_clip = files && !own;
    }

    pub fn can_paste(&self) -> bool {
        self.clip.is_some() || self.others_clip
    }

    /// Whether the other program has to be asked for the files before they can be pasted.
    pub fn pastes_from_others(&self) -> bool {
        self.others_clip
    }

    /// Puts files of another program into this folder.
    pub fn paste_from_others(&mut self, key: &str, paths: Vec<PathBuf>, cut: bool) {
        let Some(into) = self.folder(key).map(|folder| folder.path.clone()) else {
            return;
        };
        let what = if cut { What::Move } else { What::Copy };
        self.transfer(paths, into, what, Some(key), Whence::Here);
    }

    pub(super) fn paste(&mut self, key: &str) {
        let (Some(clip), Some(folder)) = (self.clip.clone(), self.folder(key)) else {
            return;
        };
        let into = folder.path.clone();
        let what = if clip.cut { What::Move } else { What::Copy };
        let whence = if clip.cut {
            Whence::Clipboard
        } else {
            Whence::Here
        };
        self.transfer(clip.paths, into, what, Some(key), whence);
    }

    /// Files go into a folder that somebody has chosen.
    pub(super) fn bring_into(
        &mut self,
        key: Option<&str>,
        paths: Vec<PathBuf>,
        into: PathBuf,
        copy: bool,
    ) {
        let what = if copy { What::Copy } else { What::Move };
        self.transfer(paths, into, what, key, Whence::Here);
    }

    /// Files were dropped on a folder. Within Doma that moves them, and with `Ctrl` it copies them.
    pub fn drop_into(&mut self, key: Option<&str>, paths: Vec<PathBuf>, into: &Path, copy: bool) {
        // What is on a drive usually belongs there.
        let far = |path: &PathBuf| self.drive_at(path) != self.drive_at(into);
        let what = if copy || paths.iter().any(far) {
            What::Copy
        } else {
            What::Move
        };
        self.transfer(paths, into.to_owned(), what, key, Whence::Here);
    }

    /// The drive that a path is on. `None` is this computer's own.
    fn drive_at(&self, path: &Path) -> Option<&str> {
        let holds = |drive: &&Drive| {
            let place = drive.mounted.as_deref();
            place.is_some_and(|place| is_in(path, place))
        };
        self.drives
            .iter()
            .find(holds)
            .map(|drive| drive.id.as_str())
    }

    fn transfer(
        &mut self,
        paths: Vec<PathBuf>,
        into: PathBuf,
        what: What,
        key: Option<&str>,
        whence: Whence,
    ) {
        let here = |path: &PathBuf| path.parent() == Some(&*into);
        let items: Vec<(PathBuf, OsString)> = paths
            .into_iter()
            // A move to where it is already changes nothing.
            .filter(|path| what == What::Copy || !here(path))
            .filter_map(|path| {
                let name = path.file_name()?.to_owned();
                Some((path, name))
            })
            .collect();
        if items.is_empty() {
            return;
        }
        // Whoever copies a file to the folder it is in wants two of them.
        let free_names = what == What::Copy && items.iter().all(|(path, _)| here(path));
        let hold = what == What::Move && items.iter().any(|(path, _)| self.has_kept(path));
        self.start(
            Order {
                what,
                items,
                into,
                free_names,
                hold,
            },
            key,
            whence,
        );
    }

    /// Files go back to where they were, from where they are now.
    pub(super) fn move_back(&mut self, files: Vec<(PathBuf, PathBuf)>) {
        for (was, is) in files {
            let (Some(into), Some(name)) = (was.parent(), was.file_name()) else {
                continue;
            };
            let order = Order {
                what: What::Move,
                into: into.to_owned(),
                items: vec![(is.clone(), name.to_owned())],
                free_names: false,
                hold: self.has_kept(&is),
            };
            self.start(order, None, Whence::Undo);
        }
    }

    /// Whether this is a kept folder, or has one in it.
    fn has_kept(&self, path: &Path) -> bool {
        match (&self.rules, self.home.short(path)) {
            (Some(rules), Some(short)) => !rules.kept_at(&short).is_empty(),
            _ => false,
        }
    }

    /// Moves files into a folder, from a question.
    pub(super) fn move_into(&mut self, paths: Vec<PathBuf>, into: PathBuf) {
        self.transfer(paths, into, What::Move, None, Whence::Here);
    }

    fn start(&mut self, order: Order, key: Option<&str>, whence: Whence) {
        if order.items.is_empty() {
            return;
        }
        // Each kept folder is copied, kept and removed on its own.
        if order.hold && order.items.len() > 1 {
            for item in order.items.clone() {
                let hold = self.has_kept(&item.0);
                self.start(
                    Order {
                        items: vec![item],
                        hold,
                        ..order.clone()
                    },
                    key,
                    whence,
                );
            }
            return;
        }
        let work = self.turn();
        let kind = match order.what {
            What::Copy => WorkKind::Copy,
            What::Move => WorkKind::Move,
        };
        self.works.insert(
            work,
            Job {
                kind,
                names: order.items.iter().map(|(path, _)| name_of(path)).collect(),
                into: order.into.clone(),
                parent: key.map(String::from),
                relocates: order.hold,
                whence,
                ..Job::default()
            },
        );
        self.ask(Ask::Transfer { work, order });
        self.wait_for(work);
    }

    pub(super) fn wait_for(&mut self, work: u64) {
        let token = self.turn();
        self.waits.insert(token, Wait::Work(work));
        self.ask(Ask::Wait {
            ms: PATIENCE,
            token,
        });
    }

    /// It takes long enough to be worth a window.
    pub(super) fn show_work(&mut self, id: u64) {
        let asks = self.has_question();
        if let Some(work) = self.works.get_mut(&id) {
            // A window that opens now would cover the question, and take the keyboard from it.
            work.late = asks;
        }
        let Some(work) = self.works.get(&id).filter(|_| !asks) else {
            return;
        };
        let key = format!("work-{id}");
        if work.hidden || self.window(&key).is_some() {
            return;
        }
        let parent = work
            .parent
            .clone()
            .filter(|parent| self.window(parent).is_some());
        self.windows.push(Window {
            key,
            parent,
            what: Show::Progress(id),
        });
    }

    pub(super) fn progressed(&mut self, id: u64, progress: Progress) {
        if let Some(work) = self.works.get_mut(&id) {
            work.several |= progress.files > 1;
            work.progress = progress;
        }
    }

    pub(super) fn stop(&mut self, id: u64) {
        if let Some(work) = self.works.get_mut(&id)
            && !work.stopping
        {
            work.stopping = true;
            let kind = work.kind;
            if work.question.is_some() {
                self.answer(id, Answer::Stop);
            }
            self.ask(match kind {
                WorkKind::Send => Ask::StopSending(id),
                _ => Ask::Stop(id),
            });
        }
    }

    // Questions.

    fn has_question(&self) -> bool {
        let asks = |window: &Window| matches!(window.what, Show::Question(_));
        self.windows.iter().any(asks)
    }

    pub(super) fn asked(&mut self, id: u64, question: Question) {
        let Some(work) = self.works.get_mut(&id) else {
            // Nobody knows this work any more. It mustn't wait for ever.
            self.ask(Ask::Answer {
                work: id,
                answer: Answer::Stop,
                all: true,
            });
            return;
        };
        work.several |= work.names.len() > 1;
        work.question = Some(question);
        work.for_all = false;
        let parent = work
            .parent
            .clone()
            .filter(|parent| self.window(parent).is_some());
        self.windows.push(Window {
            key: format!("question-{id}"),
            parent,
            what: Show::Question(id),
        });
    }

    pub(super) fn click_question(&mut self, id: u64, control: &str) {
        let answer = match control {
            "question.skip" => Answer::Skip,
            "question.keep-both" => Answer::KeepBoth,
            "question.replace" => Answer::Replace,
            "question.merge" => Answer::Merge,
            "question.try-again" => Answer::TryAgain,
            "question.stop" => {
                self.stop(id);
                return;
            }
            "question.for-all" => {
                if let Some(work) = self.works.get_mut(&id) {
                    work.for_all = !work.for_all;
                }
                return;
            }
            _ => return,
        };
        self.answer(id, answer);
    }

    pub(super) fn answer(&mut self, id: u64, answer: Answer) {
        self.windows
            .retain(|window| !matches!(window.what, Show::Question(work) if work == id));
        if let Some(work) = self.works.get_mut(&id)
            && work.question.take().is_some()
        {
            // To try everything again and again isn't an answer.
            let all = work.for_all && answer != Answer::TryAgain;
            self.ask(Ask::Answer {
                work: id,
                answer,
                all,
            });
        }
        if !self.has_question() {
            let late = self.works.iter().filter(|(_, work)| work.late);
            for id in late.map(|(id, _)| *id).collect::<Vec<_>>() {
                self.wait_for(id);
            }
        }
    }

    // The end.

    pub(super) fn transferred(&mut self, id: u64, done: Outcome) {
        let Some(work) = self.works.remove(&id) else {
            return;
        };
        self.windows.retain(
            |window| !matches!(window.what, Show::Question(w) | Show::Progress(w) if w == id),
        );
        for place in done.leftovers {
            self.leftovers.insert(place);
        }
        match work.kind {
            WorkKind::Copy => {
                let new = |(_, to): &&(PathBuf, PathBuf)| !done.merged.contains(to);
                self.copies_stay_closed(done.landed.iter().filter(new).cloned().collect());
            }
            WorkKind::Trash => {
                for (from, _) in &done.landed {
                    if let Some(above) = from.parent() {
                        self.leave_folders_in(from, &Place::Folder(above.to_owned()));
                    }
                    self.entries_leave(from);
                }
                let shows =
                    |window: &Window| window.key == DESK || matches!(window.what, Show::Trash(_));
                if self.windows.iter().any(shows) {
                    self.ask(Ask::Trash);
                    // The first thing that is thrown away makes the folder of the Trash.
                    self.watch_anew();
                }
            }
            WorkKind::Move if done.held => {
                for (from, to) in done.landed.clone() {
                    self.relocate(id, from, to);
                }
            }
            WorkKind::Move => {
                for (from, to) in &done.landed {
                    self.entries_follow(from, to);
                    self.moved(from, to);
                }
                debug_assert!(!work.relocates || self.relocations.iter().all(|r| r.work != id));
            }
            // That ends with `has_sent`.
            WorkKind::Send => return,
        }
        if work.whence == Whence::Clipboard {
            self.clip = None;
        }
        if work.whence != Whence::Undo {
            self.did(match work.kind {
                WorkKind::Copy if !done.merged.is_empty() => Done::Copied(Vec::new()),
                WorkKind::Copy => {
                    Done::Copied(done.landed.iter().map(|(_, to)| to.clone()).collect())
                }
                // A kept folder isn't there yet, and what was merged can't be told apart any more.
                WorkKind::Move if done.held || !done.merged.is_empty() => Done::Moved(Vec::new()),
                WorkKind::Move => Done::Moved(done.landed.clone()),
                WorkKind::Trash | WorkKind::Send => {
                    Done::Trashed(done.landed.iter().map(|(_, to)| to.clone()).collect())
                }
            });
        }
        // Where they came from, and where they are.
        let sources: BTreeSet<PathBuf> = done
            .landed
            .iter()
            .filter_map(|(from, _)| from.parent().map(Path::to_owned))
            .collect();
        if work.kind != WorkKind::Trash {
            let new: Vec<PathBuf> = done
                .landed
                .iter()
                .map(|(_, to)| to.clone())
                .filter(|to| to.parent() == Some(&*work.into))
                .collect();
            self.all_appear(&new);
        }
        for source in sources {
            self.read_again(&source);
            self.find_again(&source);
        }
        if !done.notes.is_empty() {
            let title = work.title();
            let text = match done.landed.is_empty() {
                true => format!("{} stayed where it was.", words::those(&work.names)),
                false => "Not everything went as planned.".into(),
            };
            let notes = done
                .notes
                .iter()
                .take(5)
                .map(|(path, why)| format!("{}: {why}.", name_of(path)));
            let mut more = notes.collect::<Vec<_>>().join("\n");
            if done.notes.len() > 5 {
                more.push_str(&format!("\nAnd {} more.", done.notes.len() - 5));
            }
            self.alert(work.parent.as_deref(), Alert::note(title, text, more));
        }
    }

    // The Trash.

    pub(super) fn trash_chosen(&mut self, key: &str) {
        let paths = self.chosen(key);
        self.throw_away(Some(key), paths);
    }

    /// Files were dropped on the Trash.
    pub fn throw_away(&mut self, key: Option<&str>, paths: Vec<PathBuf>) {
        self.put_into_trash(key, paths, Whence::Here);
    }

    /// The same for what is taken back.
    pub(super) fn throw_away_silently(&mut self, paths: Vec<PathBuf>) {
        self.put_into_trash(None, paths, Whence::Undo);
    }

    fn put_into_trash(&mut self, key: Option<&str>, paths: Vec<PathBuf>, whence: Whence) {
        if paths.is_empty() {
            return;
        }
        let items: Vec<(PathBuf, Option<String>)> = paths
            .iter()
            .map(|path| (path.clone(), self.rules_for_trash(path)))
            .collect();
        let work = self.turn();
        self.works.insert(
            work,
            Job {
                kind: WorkKind::Trash,
                names: paths.iter().map(|path| name_of(path)).collect(),
                parent: key.map(String::from),
                whence,
                ..Job::default()
            },
        );
        self.ask(Ask::ToTrash { work, items });
        self.wait_for(work);
    }

    /// The rules a file takes along, so that they come back with it.
    fn rules_for_trash(&self, path: &Path) -> Option<String> {
        let rules = self.rules.as_ref()?;
        let short = self.home.short(path)?;
        if !rules.concerns(&short) {
            return None;
        }
        let short = short.trim_end_matches('/');
        let below = |path: String| {
            path.strip_prefix(short)
                .map(|rest| rest.trim_end_matches('/').to_owned())
        };
        let saved = SavedRules {
            keep: rules.kept_at(short).into_iter().filter_map(below).collect(),
            files: rules
                .entries_at(short)
                .into_iter()
                .filter_map(|(entry, rule)| Some((below(entry)?, rule)))
                .collect(),
        };
        serde_json::to_string(&saved).ok()
    }

    /// Gives a file its rules back, under the name it has now.
    pub(super) fn rules_come_back(&mut self, saved: &str, path: &Path) {
        let Ok(saved) = serde_json::from_str::<SavedRules>(saved) else {
            return;
        };
        let Some(short) = self.home.short(path) else {
            return;
        };
        // It was written by us, but it lay in a folder that every program can write to.
        let safe = |rest: &str| {
            rest.is_empty() || (rest.starts_with('/') && !rest.split('/').any(|part| part == ".."))
        };
        let changes: Vec<doma_profile::Change> = saved
            .files
            .iter()
            .filter(|(rest, _)| safe(rest))
            .map(|(rest, rule)| doma_profile::Change::SetFile {
                path: format!("{short}{rest}"),
                include: Some(rule.include),
                encrypted: Some(rule.encrypted),
                computers: doma_profile::Computers::All,
            })
            .collect();
        if !changes.is_empty() {
            self.ask(Ask::Apply {
                changes,
                about: name_of(path),
            });
        }
        for rest in saved.keep.iter().filter(|rest| safe(rest)) {
            self.start_keeping(format!("{short}{rest}"));
        }
    }
}
