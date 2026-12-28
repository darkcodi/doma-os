//! **Keep after restart** and **Stop keeping**, from the click to the rule.
//!
//! Explorer asks the profile service, which asks the folder helper. The rule is written once every file is safe, so until then
//! a folder stays **Temporary** and shows how far it is. Two sources say how it goes: the job of the profile service, and
//! the folder helper itself, which names the programs that have files open, each with its PID. They are rows under the bar, and
//! no message box. Either of them can be late, or end.

use super::*;
use doma_bus::types::{Job, JobState};

/// Where a folder is on its way into persistent storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    Copying,
    Checking,
    /// Programs have files open in it. They have to close them first.
    Waiting(Vec<String>),
    Switching,
    /// The files are safe. Only the rule is missing here, because the profile hasn't been read again.
    Kept,
}

/// A folder on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keeping {
    pub phase: Phase,
    percent: u8,
    job: Option<String>,
}

impl Keeping {
    fn new() -> Self {
        Keeping {
            phase: Phase::Copying,
            percent: 0,
            job: None,
        }
    }

    /// Of the whole way, 0 to 100.
    pub fn percent(&self) -> u8 {
        self.percent
    }

    /// What it does at the moment.
    pub fn words(&self) -> String {
        match &self.phase {
            Phase::Copying => format!("Copying the files, {}%", self.percent),
            Phase::Checking => format!("Checking the copy, {}%", self.percent),
            Phase::Waiting(programs) if programs.is_empty() => {
                "Waiting for a program to close its files".into()
            }
            Phase::Waiting(programs) => {
                let mut names: Vec<&str> = Vec::new();
                for (name, _) in programs.iter().map(|entry| split_entry(entry)) {
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                let its = if programs.len() == 1 { "its" } else { "their" };
                format!("Waiting for {} to close {its} files", words::names(&names))
            }
            Phase::Switching | Phase::Kept => format!("Switching over, {}%", self.percent),
        }
    }

    /// One row for each process that is waited for, as they came: `cargo (38219)`. At most 6, then how many more.
    pub fn waits(&self) -> Vec<String> {
        let Phase::Waiting(programs) = &self.phase else {
            return Vec::new();
        };
        let mut rows: Vec<String> = programs
            .iter()
            .take(6)
            .map(|entry| format!("\u{2022} {entry}"))
            .collect();
        if programs.len() > 6 {
            rows.push(format!("\u{2022} and {} more", programs.len() - 6));
        }
        rows
    }

    /// Never goes back. A folder that changes meanwhile is copied more than once, and nobody has to watch that.
    fn reaches(&mut self, percent: u8) {
        self.percent = self.percent.max(percent.min(99));
    }
}

/// A kept folder that gets another name or place. It is mounted, so the system can't simply rename it: its files are copied,
/// the copy is kept, and only then the originals go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Relocation {
    pub work: u64,
    pub from: PathBuf,
    pub to: PathBuf,
    /// The rules that end, as the profile writes them.
    pub old_rules: Vec<String>,
    /// Folders that aren't kept yet.
    pub waiting: BTreeSet<String>,
}

use crate::words;

/// `cargo (38219)` is the name and the PID. Names can have brackets and spaces, so the PID is taken from the end. An entry
/// without a PID is only a name.
fn split_entry(entry: &str) -> (&str, Option<u32>) {
    let entry = entry.trim();
    if let Some(rest) = entry.strip_suffix(')')
        && let Some((name, pid)) = rest.rsplit_once(" (")
        && let Ok(pid) = pid.parse::<u32>()
    {
        return (name.trim(), Some(pid));
    }
    (entry, None)
}

impl Explorer {
    pub fn keeping(&self) -> &BTreeMap<String, Keeping> {
        &self.keeping
    }

    pub(super) fn keep(&mut self, key: &str) {
        let Some(folder) = self.folder(key) else {
            return;
        };
        let chosen = folder.chosen().into_iter();
        let temporary = chosen.filter(|entry| folder.state_of(&entry.name).0.is_temporary());
        let these = temporary
            .map(|entry| (folder.path.join(&entry.name), entry.folder))
            .collect();
        self.keep_these(Some(key), these);
    }

    /// Paths, and whether they are folders.
    pub(super) fn keep_these(&mut self, key: Option<&str>, these: Vec<(PathBuf, bool)>) {
        let (folders, files): (Vec<_>, Vec<_>) = these.into_iter().partition(|(_, folder)| *folder);
        for (path, _) in folders {
            match self.home.short(&path) {
                Some(short) => self.start_keeping(short),
                None => self.sorry(
                    &format!("Keep {}", name_of(&path)),
                    format!("{} can't be kept.", name_of(&path)),
                    "Its name isn't text, so no profile can hold it. Rename it first.",
                ),
            }
        }
        if !files.is_empty() {
            self.offer_for_files(key, files.into_iter().map(|(path, _)| path).collect());
        }
    }

    /// Only folders can be kept. For a file there are two other ways.
    fn offer_for_files(&mut self, key: Option<&str>, files: Vec<PathBuf>) {
        let names: Vec<String> = files.iter().map(|file| name_of(file)).collect();
        let those = words::those(&names);
        let kept = self.a_kept_folder();
        let (it, both) = if files.len() == 1 {
            ("it", "")
        } else {
            ("them", "")
        };
        let more = match &kept {
            Some(folder) => format!(
                "Move {it} to a kept folder, such as {}, or include {it} in your repo. Both survive a restart.{both}",
                name_of(folder)
            ),
            None => format!("Include {it} in your repo, or keep the folder {it} should be in."),
        };
        let mut buttons = vec![
            AlertButton::plain("Cancel", Then::Nothing),
            AlertButton::plain("Include in repository", Then::Include(files.clone())),
        ];
        if let Some(folder) = kept {
            buttons.push(AlertButton::main(
                &format!("Move to {}", name_of(&folder)),
                Then::MoveInto(files, folder),
            ));
        }
        self.alert(
            key,
            Alert {
                title: format!("Keep {those}"),
                icon: "folder",
                text: "Only folders can be kept.".into(),
                more,
                buttons,
            },
        );
    }

    /// Documents, or another kept folder that people put files into.
    fn a_kept_folder(&self) -> Option<PathBuf> {
        let rules = self.rules.as_ref()?;
        let plain = |rule: &&String| !rule.contains("/.") && rule.len() > 2;
        let usual = rules.folders.iter().find(|rule| *rule == "~/Documents");
        let rule = usual.or_else(|| rules.folders.iter().find(plain))?;
        self.home.long(rule)
    }

    pub(super) fn start_keeping(&mut self, short: String) {
        if !self.keeping.contains_key(&short) {
            self.keeping.insert(short.clone(), Keeping::new());
            // Somebody took it out of the Trash again at once. The service does both at the same time, so the rule would go
            // away after it was written, and the folder with the next restart.
            if !self.stopping.contains_key(&short) {
                self.ask(Ask::Keep(short));
            }
        }
    }

    pub(super) fn ask_to_stop_keeping(&mut self, short: String) {
        *self.stopping.entry(short.clone()).or_default() += 1;
        self.ask(Ask::StopKeeping(short));
    }

    pub(super) fn keep_started(&mut self, folder: &str, job: Result<String, String>) {
        match job {
            Ok(id) => {
                if let Some(keeping) = self.keeping.get_mut(folder) {
                    keeping.job = Some(id.clone());
                }
                // It may have ended before anybody knew what it was called.
                if let Some(job) = self.early_jobs.remove(&id) {
                    self.job_changed(job);
                }
            }
            Err(why) => self.keeping_failed(folder, &why),
        }
    }

    pub(super) fn job_changed(&mut self, job: Job) {
        let known = self
            .keeping
            .iter()
            .find(|(_, keeping)| keeping.job.as_ref() == Some(&job.id));
        let Some(folder) = known.map(|(folder, _)| folder.clone()) else {
            // Only as long as an answer is missing, or this would grow for ever.
            if job.kind == "keep" && self.keeping.values().any(|keeping| keeping.job.is_none()) {
                self.early_jobs.insert(job.id.clone(), job);
            }
            return;
        };
        if self.keeping.values().all(|keeping| keeping.job.is_some()) {
            self.early_jobs.clear();
        }
        match job.state {
            JobState::Running | JobState::Waiting => {
                if let (Some(keeping), Some(percent)) = (self.keeping.get_mut(&folder), job.percent)
                {
                    keeping.reaches(percent);
                }
            }
            JobState::Done => self.is_kept(&folder),
            JobState::Failed => {
                let why = job.error.unwrap_or(job.text);
                self.keeping_failed(&folder, &why);
            }
            JobState::Cancelled => {
                self.keeping.remove(&folder);
                self.relocation_failed(&folder, "it was stopped");
            }
        }
    }

    /// News from the folder helper itself.
    pub(super) fn moving(&mut self, folder: &str, step: Moving, done: u64, total: u64) {
        let Some(keeping) = self.keeping.get_mut(folder) else {
            return;
        };
        if keeping.phase == Phase::Kept {
            return;
        }
        let part = |of: u64| (of * done.min(total)).checked_div(total).unwrap_or(0) as u8;
        let (phase, percent) = match step {
            Moving::Copying => (Phase::Copying, part(62)),
            Moving::Checking => (Phase::Checking, 62 + part(34)),
            Moving::Waiting(programs) => (Phase::Waiting(programs), 99),
            Moving::Switching => (Phase::Switching, 97),
        };
        keeping.reaches(percent);
        if keeping.phase == phase {
            return;
        }
        keeping.phase = phase.clone();
    }

    /// The files are safe and the rule is written.
    fn is_kept(&mut self, folder: &str) {
        if let Some(keeping) = self.keeping.get_mut(folder) {
            // Shows Kept as soon as the profile says so, and nothing else in between.
            keeping.phase = Phase::Kept;
            keeping.percent = 99;
        }
        self.lapsing.remove(folder);
        self.ask(Ask::Setup);
        // Another folder is mounted at the same path now.
        self.watch_anew();
        if let Some(path) = self.home.long(folder) {
            let open: Vec<PathBuf> = self
                .folders()
                .map(|(_, open)| open.path.clone())
                .filter(|open| is_in(open, &path))
                .collect();
            for open in open {
                self.read_again(&open);
            }
        }
        let relocated = self
            .relocations
            .iter()
            .position(|r| r.waiting.contains(folder));
        if let Some(at) = relocated {
            self.relocations[at].waiting.remove(folder);
            if self.relocations[at].waiting.is_empty() {
                let relocation = self.relocations.remove(at);
                self.finish_relocation(relocation);
            }
        }
    }

    fn keeping_failed(&mut self, folder: &str, why: &str) {
        self.keeping.remove(folder);
        if self.relocation_failed(folder, why) {
            return;
        }
        let name = short_name(folder);
        self.sorry(
            &format!("Keep {name}"),
            format!("{name} couldn't be kept."),
            &sentence(why),
        );
    }

    /// The profile service has ended, or is there again.
    pub(super) fn service(&mut self, there: bool) {
        if there {
            self.ask(Ask::Setup);
            self.ask(Ask::Status);
            return;
        }
        let lost: Vec<String> = std::mem::take(&mut self.keeping).into_keys().collect();
        self.early_jobs.clear();
        for folder in &lost {
            self.relocation_failed(folder, "the part of Doma that keeps folders has stopped");
        }
        if !lost.is_empty() {
            let names: Vec<String> = lost.iter().map(|folder| short_name(folder)).collect();
            self.sorry(
                &format!("Keep {}", words::those(&names)),
                format!("Doma lost sight of {} on the way.", words::names(&names)),
                "The part of Doma that keeps folders has stopped. No file is lost. Try again, or restart the \
                 computer: what has begun is finished then.",
            );
        }
    }

    /// Once the profile has been read, folders that just became kept say so by themselves.
    pub(super) fn rules_changed(&mut self) {
        self.keeping
            .retain(|_, keeping| keeping.phase != Phase::Kept);
        if let Some(rules) = &self.rules {
            self.lapsing
                .retain(|folder| rules.lasting(folder).is_temporary());
        }
    }

    pub(super) fn stop_copying(&mut self, key: &str) {
        for short in self.chosen_short(key) {
            self.cancel_keeping(&short);
        }
    }

    pub(super) fn cancel_keeping(&mut self, short: &str) {
        if let Some(job) = self
            .keeping
            .get(short)
            .and_then(|keeping| keeping.job.clone())
        {
            self.ask(Ask::Cancel(job));
        }
    }

    pub(super) fn stop_keeping(&mut self, key: &str) {
        self.stop_keeping_these(self.chosen_short(key));
    }

    pub(super) fn stop_keeping_these(&mut self, folders: Vec<String>) {
        let Some(rules) = &self.rules else { return };
        let own = folders.into_iter().filter(|short| rules.has_rule(short));
        let own: Vec<String> = own.collect();
        for short in own {
            self.ask_to_stop_keeping(short);
        }
    }

    pub(super) fn has_stopped_keeping(&mut self, folder: &str, result: Result<(), String>) {
        if let Some(left) = self.stopping.get_mut(folder) {
            *left -= 1;
            if *left == 0 {
                self.stopping.remove(folder);
                if self.keeping.contains_key(folder) {
                    // Wanted again since, so whether it has stopped makes no difference.
                    self.ask(Ask::Keep(folder.to_owned()));
                    return;
                }
            }
        }
        match result {
            Ok(()) => {
                // Says when the files go. Until then, nothing changes for them.
                self.lapsing.insert(folder.to_owned());
                self.ask(Ask::Setup);
            }
            Err(why) => {
                let name = short_name(folder);
                self.sorry(
                    &format!("Stop keeping {name}"),
                    format!("{name} is still kept."),
                    &sentence(&why),
                );
            }
        }
    }

    /// Asks which temporary folders in a window were kept a moment ago, and stay until the next restart.
    pub(super) fn look_for_lapsing(&mut self, path: &Path) {
        if self.rules.is_none() {
            return;
        }
        let Some((_, folder)) = self.folders().find(|(_, folder)| folder.path == path) else {
            return;
        };
        let folders: Vec<String> = folder
            .entries
            .iter()
            .filter(|entry| entry.folder && folder.state_of(&entry.name).0.is_temporary())
            .filter_map(|entry| self.home.short(&folder.path.join(&entry.name)))
            .take(MOST_COUNTED)
            .collect();
        if !folders.is_empty() {
            self.ask(Ask::Lapsing(folders));
        }
    }

    // Kept folders that move.

    /// The copy of a kept folder is complete. Now it has to be as safe as the original.
    pub(super) fn relocate(&mut self, work: u64, from: PathBuf, to: PathBuf) {
        let (Some(rules), Some(old), Some(new)) =
            (&self.rules, self.home.short(&from), self.home.short(&to))
        else {
            // Out of the home folder, such as onto a stick. There is nothing to keep there.
            let old_rules = match (&self.rules, self.home.short(&from)) {
                (Some(rules), Some(old)) => rules.kept_at(&old),
                _ => Vec::new(),
            };
            let waiting = BTreeSet::new();
            self.finish_relocation(Relocation {
                work,
                from,
                to,
                old_rules,
                waiting,
            });
            return;
        };
        let old_rules = rules.kept_at(&old);
        // What is kept with the folder above it needs no rule of its own.
        let waiting: BTreeSet<String> = old_rules
            .iter()
            .filter_map(|rule| {
                Some(format!(
                    "{new}{}",
                    rule.trim_end_matches('/')
                        .strip_prefix(old.trim_end_matches('/'))?
                ))
            })
            .filter(|rule| rules.lasting(rule).is_temporary())
            .collect();
        let relocation = Relocation {
            work,
            from,
            to,
            old_rules,
            waiting: waiting.clone(),
        };
        if waiting.is_empty() {
            self.finish_relocation(relocation);
            return;
        }
        self.relocations.push(relocation);
        for folder in waiting {
            self.start_keeping(folder);
        }
    }

    /// Both are kept now, so the original can go, and its rules with it.
    fn finish_relocation(&mut self, relocation: Relocation) {
        self.ask(Ask::Finish(relocation.work));
        for rule in &relocation.old_rules {
            self.ask_to_stop_keeping(rule.clone());
        }
        self.entries_follow(&relocation.from, &relocation.to);
        self.moved(&relocation.from, &relocation.to);
    }

    /// `true` if the folder was on its way to another name. Then both are still there.
    fn relocation_failed(&mut self, folder: &str, why: &str) -> bool {
        let Some(at) = self
            .relocations
            .iter()
            .position(|r| r.waiting.contains(folder))
        else {
            return false;
        };
        let relocation = self.relocations.remove(at);
        self.ask(Ask::Forget(relocation.work));
        let (from, to) = (
            name_of(&relocation.from),
            self.home.whereabouts(&relocation.to),
        );
        self.sorry(
            &format!("Move {from}"),
            format!("There are two of {from} now."),
            &format!(
                "It was copied to {to}, but the copy couldn't be kept: {}. The original is as it was. Remove the one you \
                 don't need.",
                why.trim_end_matches('.')
            ),
        );
        true
    }
}

/// `Scratch` for `~/Scratch`.
pub(super) fn short_name(short: &str) -> String {
    let name = short
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(short);
    if name == "~" {
        "Home".into()
    } else {
        crate::home::shown(name.as_ref())
    }
}

#[cfg(test)]
mod waiting_tests {
    use super::split_entry;

    #[test]
    fn name_and_pid_are_taken_apart_from_the_end() {
        assert_eq!(split_entry("cargo (38219)"), ("cargo", Some(38219)));
        assert_eq!(split_entry("Odd (name) (7)"), ("Odd (name)", Some(7)));
        assert_eq!(split_entry("Blender"), ("Blender", None));
        assert_eq!(split_entry("Tool (beta)"), ("Tool (beta)", None));
    }
}
