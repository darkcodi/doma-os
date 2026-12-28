//! Where Doma itself comes from: the question that chooses it, and what is new there.

use super::*;
use crate::offers::{self, Place};
use crate::words::size;
use doma_bus::types::BuildsAt;
use doma_profile::{At, OFFICIAL_REPOSITORY, Origin, repository_address, repository_name};
use jiff::{Timestamp, ZonedDateTime};

/// What a menu can show without becoming a book.
const MOST: usize = 20;
const MOST_BRANCHES: usize = 200;
/// About the changes on a branch, in letters.
const LONGEST_NEWS: usize = 160;
/// Why something didn't work, in letters.
const LONGEST_REASON: usize = 220;
/// Said before somebody chooses that.
const COMPILES: &str = "Update compiles Doma on this computer, which takes long.";

/// The answers to "Where does Doma come from?"
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    #[default]
    Releases,
    Branch,
    ForkReleases,
    ForkBranch,
    Folder,
}

impl Source {
    pub fn is_fork(self) -> bool {
        matches!(self, Source::ForkReleases | Source::ForkBranch)
    }
    fn is_branch(self) -> bool {
        matches!(self, Source::Branch | Source::ForkBranch)
    }
}

/// The window **Doma build**.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct OriginDialog {
    pub source: Source,
    /// Of the official repository, if somebody chose one.
    branch: Option<String>,
    /// As somebody typed it.
    pub repository: String,
    /// The same for the fork.
    their_branch: Option<String>,
    pub folder: String,
    #[serde(skip)]
    pub step: OriginStep,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum OriginStep {
    #[default]
    Choosing,
    /// Goes on by itself once the newest release is known.
    Waiting,
    /// The profile is changing, or the folder is being read.
    Working,
    Failed(Failure),
}

/// What stands below the chosen source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remark {
    pub text: String,
    pub trouble: bool,
    pub busy: bool,
}

/// What is new, below **Doma build**. A button that could do nothing isn't there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Newer {
    pub title: String,
    pub text: String,
    pub busy: bool,
    /// How far the new version is on its way.
    pub percent: Option<u8>,
    /// That can be stopped. `Some(false)` if somebody has done so already.
    pub stop: Option<bool>,
    pub others: bool,
    pub check: bool,
    pub update: bool,
}

/// A line in the menu of **Other versions…**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub text: String,
    /// What the profile has to say for it. `None` if the line is only words.
    pub build: Option<String>,
}

impl OriginDialog {
    fn of(origin: Option<Origin>) -> OriginDialog {
        let mut dialog = OriginDialog::default();
        let official = origin.as_ref().is_none_or(Origin::is_official);
        match origin {
            None | Some(Origin::Release(_)) => {}
            Some(Origin::Folder(folder)) => {
                dialog.source = Source::Folder;
                // The service may only say that there is one.
                if folder.starts_with(['/', '~']) {
                    dialog.folder = folder;
                }
            }
            Some(Origin::Repository { address, at }) => {
                dialog.source = match (official, &at) {
                    (true, At::Release(_)) => Source::Releases,
                    (true, _) => Source::Branch,
                    (false, At::Release(_)) => Source::ForkReleases,
                    (false, _) => Source::ForkBranch,
                };
                let branch = match at {
                    At::Branch(name) => Some(name),
                    _ => None,
                };
                if official {
                    dialog.branch = branch;
                } else {
                    dialog.their_branch = branch;
                    dialog.repository = repository_name(&address).into();
                }
            }
        }
        dialog
    }

    /// The repository of one of the sources. `None` if it isn't typed yet.
    fn address(&self, source: Source) -> Option<String> {
        match source {
            Source::Releases | Source::Branch => Some(OFFICIAL_REPOSITORY.into()),
            Source::ForkReleases | Source::ForkBranch => repository_address(&self.repository),
            Source::Folder => None,
        }
    }

    fn place(&self, source: Source) -> Option<Place> {
        Some(place(&self.address(source)?, ""))
    }
}

fn place(address: &str, branch: &str) -> Place {
    let official = address.eq_ignore_ascii_case(OFFICIAL_REPOSITORY);
    Place {
        repository: if official { "" } else { address }.into(),
        branch: branch.into(),
    }
}

/// Who is asked: `GitHub`, or `codeberg.org`.
fn host(address: &str) -> String {
    if repository_name(address) != address {
        return "GitHub".into();
    }
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split('/').next().unwrap_or_default();
    short(host.rsplit('@').next().unwrap_or_default())
}

/// `Fork, next branch`, and where that is: `mira/doma`.
fn origin_words(origin: &Origin) -> (String, String) {
    let (address, at) = match origin {
        Origin::Release(_) => {
            let own = repository_name(OFFICIAL_REPOSITORY);
            return ("Official releases".into(), own.into());
        }
        Origin::Folder(folder) => {
            // The service may only say that there is one.
            let place = match folder.starts_with(['/', '~']) {
                true => plain(folder),
                false => String::new(),
            };
            return ("Folder".into(), place);
        }
        Origin::Repository { address, at } => (address, at),
    };
    let whose = if origin.is_official() {
        "Official"
    } else {
        "Fork"
    };
    let words = match at {
        // The lock file says which code this is, and nobody has compared it with the release.
        At::Release(name) if origin.is_official() => {
            format!("Doma {}, not an official release", short(name))
        }
        At::Release(_) => format!("{whose} releases"),
        At::Default => format!("{whose}, main branch"),
        At::Branch(name) => format!("{whose}, {} branch", short(name)),
        At::Commit(commit) => format!("{whose}, commit {}", words::short_revision(commit)),
    };
    (words, words::address(repository_name(address)))
}

/// Others wrote what is in there.
fn tidy(mut builds: BuildsAt) -> BuildsAt {
    // A branch goes into the profile by its name. One that can't be shown as it is could pretend to be another one.
    builds.branches.retain(|name| {
        plain(name) == *name
            && (1..=100).contains(&name.chars().count())
            && !name.starts_with('-')
            && !name.contains(char::is_whitespace)
    });
    builds.branches.truncate(MOST_BRANCHES);
    for list in [&mut builds.releases, &mut builds.commits] {
        list.truncate(MOST);
        for build in list {
            build.title = short(&build.title);
        }
    }
    builds
}

/// `Today`, `Yesterday` or `12 December`, and the time.
fn day(time: &str, now: &ZonedDateTime) -> Option<(String, String)> {
    let then: Timestamp = time.parse().ok()?;
    let then = then.to_zoned_datetime(now.time_zone().clone());
    let day = match now.date().since(then.date()).ok()?.get_days() {
        // A clock that was wrong for a while says "tomorrow".
        ..=0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => date(&then, now),
    };
    Some((day, then.strftime("%H:%M").to_string()))
}

fn date(then: &ZonedDateTime, now: &ZonedDateTime) -> String {
    let form = if then.year() == now.year() {
        "%-d %B"
    } else {
        "%-d %B %Y"
    };
    then.strftime(form).to_string()
}

/// `today 09:12`, or `21 December`: since when the computer has been running. It stays true while the window is open, and
/// nothing has to count.
pub fn since(then: &ZonedDateTime, now: &ZonedDateTime) -> String {
    match day(&then.timestamp().to_string(), now) {
        Some((day, clock)) if day == "Today" || day == "Yesterday" => {
            format!("{} {clock}", day.to_lowercase())
        }
        Some((day, _)) => day,
        None => String::new(),
    }
}

/// Says when and not how long ago, because nothing wakes up only to keep a text true.
fn checked(time: &str, now: &ZonedDateTime) -> Option<String> {
    let (day, clock) = day(time, now)?;
    Some(match day.as_str() {
        "Today" | "Yesterday" => format!("Checked {} {clock}.", day.to_lowercase()),
        _ => format!("Checked on {day}."),
    })
}

// What the view shows

impl About {
    pub fn origin(&self) -> Option<&OriginDialog> {
        self.origin.as_ref()
    }

    /// The running Doma build: what kind of source it has, and where that is.
    pub fn build(&self) -> (String, String) {
        match self.sources.ready() {
            // The name alone proves nothing: a fork can call itself 1.0.
            Some(s) if !s.official_build && is_official_build(&s.build) => (
                format!("Doma {}, not an official release", s.build),
                String::new(),
            ),
            Some(s) => origin_words(&Origin::of(&s.build)),
            None => (String::new(), String::new()),
        }
    }

    /// `1.0`, or where another build comes from. The name of a release alone proves nothing.
    pub fn version(&self) -> String {
        match self.sources.ready() {
            Some(sources) if sources.official_build => sources.build.clone(),
            _ => self.build().0,
        }
    }

    /// `4f1c9e2, 20 December 2026`: the commit that runs, as far as anybody knows it.
    pub fn commit(&self, now: &ZonedDateTime) -> String {
        let Some(sources) = self.sources.ready() else {
            return String::new();
        };
        let revision = sources.build_revision.as_deref().map(words::short_revision);
        let time = sources
            .build_time
            .as_deref()
            .and_then(|time| time.parse::<Timestamp>().ok());
        let day = time.map(|time| {
            let day = time.to_zoned_datetime(now.time_zone().clone());
            day.strftime("%-d %B %Y").to_string()
        });
        let parts: Vec<String> = revision.map(plain).into_iter().chain(day).collect();
        parts.join(", ")
    }

    /// The branches of a source, and which of them is the chosen one. There is `main` even if nobody has told any.
    pub fn branches(&self, source: Source) -> (Vec<String>, usize) {
        let mut chosen = None;
        let mut list = Vec::new();
        if let Some(dialog) = &self.origin {
            chosen = match source {
                Source::ForkBranch => dialog.their_branch.clone(),
                _ => dialog.branch.clone(),
            };
            let builds = dialog
                .place(source)
                .and_then(|p| self.offers.get(&p)?.ready());
            list.extend(builds.into_iter().flat_map(|b| b.branches.iter().cloned()));
        }
        if let Some(chosen) = &chosen
            && !list.contains(chosen)
        {
            list.insert(0, chosen.clone());
        }
        if list.is_empty() {
            list.push("main".into());
        }
        let at = list.iter().position(|name| Some(name) == chosen.as_ref());
        (list, at.unwrap_or(0))
    }

    fn branch(&self, source: Source) -> String {
        let (mut branches, at) = self.branches(source);
        branches.swap_remove(at)
    }

    /// `Official, main branch`
    pub fn branch_words(&self, source: Source) -> String {
        let whose = if source.is_fork() { "Fork" } else { "Official" };
        format!("{whose}, {} branch", short(&self.branch(source)))
    }

    /// What the chosen source is missing, or what Doma is waiting for.
    pub fn remark(&self) -> Option<Remark> {
        let dialog = self.origin.as_ref()?;
        let source = dialog.source;
        let say = |text: String, trouble, busy| {
            Some(Remark {
                text,
                trouble,
                busy,
            })
        };
        let Some(address) = dialog.address(source) else {
            let typed = source.is_fork() && !dialog.repository.trim().is_empty();
            let how = "Type it as owner/name, or as an address.";
            return typed.then(|| say(how.into(), false, false))?;
        };
        let branch = source.is_branch();
        match self.offers.get(&place(&address, ""))? {
            Load::Loading => {
                let what = if branch { "branches" } else { "releases" };
                say(
                    format!("Asking {} for its {what}.", host(&address)),
                    false,
                    true,
                )
            }
            Load::Failed(failure) => {
                let mut text = plain(&failure.text);
                // Where nothing is, there is no main branch either.
                if branch && failure.code != Code::NotFound {
                    text = format!("{text} You can still use {}.", short(&self.branch(source)));
                }
                say(text, true, false)
            }
            Load::Ready(builds) if !branch && builds.releases.is_empty() => {
                let name = words::address(repository_name(&address));
                let text = format!(
                    "There is no release at {name} yet. Its main branch has the newest changes."
                );
                say(text, true, false)
            }
            Load::Ready(_) => None,
        }
    }

    /// Somebody still types the address of a fork. `Return` then ends that, and nothing more.
    pub fn is_typing(&self) -> bool {
        let dialog = self.origin.as_ref().filter(|d| d.source.is_fork());
        dialog.is_some_and(|dialog| {
            let place = dialog.place(dialog.source);
            place.is_none_or(|place| !self.offers.contains_key(&place))
        })
    }

    pub fn can_use_source(&self) -> bool {
        let Some(dialog) = &self.origin else {
            return false;
        };
        if matches!(dialog.step, OriginStep::Waiting | OriginStep::Working) {
            return false;
        }
        match dialog.place(dialog.source) {
            None => dialog.source == Source::Folder && !dialog.folder.trim().is_empty(),
            // Without a release, there is nothing to use. What isn't known yet can still turn up.
            Some(place) => {
                self.chosen_build().is_some()
                    || !matches!(self.offers.get(&place), Some(Load::Ready(_)))
            }
        }
    }

    /// Where Doma comes from by now. What the profile says counts, even before it is active.
    fn present(&self) -> Option<Origin> {
        let running = self.sources.ready().map(|s| Origin::of(&s.build));
        match (running, &self.setup) {
            // No profile can name a folder.
            (Some(Origin::Folder(folder)), _) => Some(Origin::Folder(folder)),
            (_, Some(setup)) => Some(Origin::of(&setup.build)),
            (running, None) => running,
        }
    }

    /// What goes into the profile for the chosen source. `None` while nobody knows the newest release.
    fn chosen_build(&self) -> Option<String> {
        let dialog = self.origin.as_ref()?;
        let address = dialog.address(dialog.source)?;
        if dialog.source.is_branch() {
            let at = At::Branch(self.branch(dialog.source));
            return Some(Origin::Repository { address, at }.build());
        }
        // Who follows the releases already goes on from the present one.
        let present = match self.present() {
            Some(Origin::Release(build)) if dialog.source == Source::Releases => Some(build),
            Some(Origin::Repository { address: a, at })
                if a == address && dialog.source == Source::ForkReleases =>
            {
                matches!(at, At::Release(_)).then(|| Origin::Repository { address: a, at }.build())
            }
            _ => None,
        };
        present.or_else(|| {
            let releases = &self.offers.get(&place(&address, ""))?.ready()?.releases;
            // One for testers, such as 1.1-rc1, is only taken if there is no other.
            let finished = releases.iter().find(|build| !build.title.contains('-'));
            Some(finished.or(releases.first())?.build.clone())
        })
    }

    /// What there is to say about newer versions. `None` while nobody knows, or while another build is on its way.
    pub fn newer(&self, now: &ZonedDateTime) -> Option<Newer> {
        let sources = self.sources.ready()?;
        if self.next_build().is_some() {
            return None;
        }
        let (address, at) = match Origin::of(&sources.build) {
            Origin::Folder(_) => (String::new(), At::Default),
            Origin::Release(build) => (OFFICIAL_REPOSITORY.into(), At::Release(build)),
            Origin::Repository { address, at } => (address, at),
        };
        let folder = address.is_empty();
        let busy = |title: &str, text: String| {
            Some(Newer {
                title: title.into(),
                text,
                busy: true,
                ..Newer::default()
            })
        };
        if self.taking || self.getting.is_some() {
            let title = "Getting the new version";
            let Some(getting) = &self.getting else {
                return busy(title, "You can go on working.".into());
            };
            let mut newer = match self.stopping {
                true => busy(title, "Stopping.".into()),
                false => busy(title, format!("{}. You can go on working.", getting.text)),
            }?;
            newer.percent = getting.percent;
            newer.stop = Some(!self.stopping);
            return Some(newer);
        }
        if matches!(at, At::Commit(_)) {
            return Some(Newer {
                title: "Doma stays at this commit".into(),
                text: "You chose exactly this one.".into(),
                others: true,
                ..Newer::default()
            });
        }
        if self.checking {
            let text = match &self.looking {
                Some(doing) => format!("{doing}."),
                None if folder => "Checking the Doma folder.".into(),
                None => format!("Asking {}.", host(&address)),
            };
            return busy("Looking for a newer version", text);
        }
        let mut newer = Newer {
            others: !folder,
            check: true,
            ..Newer::default()
        };
        let updates = match &self.updates {
            Load::Loading => return None,
            Load::Failed(failure) => {
                newer.title = "Doma can’t say what is new".into();
                newer.text = plain(&failure.text);
                return Some(newer);
            }
            Load::Ready(updates) => updates,
        };
        if folder && !updates.from_folder {
            return Some(Newer {
                title: "This Doma was compiled here".into(),
                text: "To use what has changed in the folder since then, choose it again.".into(),
                ..Newer::default()
            });
        }
        let checked = updates.checked.as_deref().and_then(|c| checked(c, now));
        let Some(update) = updates.list.iter().find(|update| update.name == "doma") else {
            (newer.title, newer.text) = match checked {
                Some(checked) => ("Doma is up to date".into(), checked),
                None => (
                    "Not checked yet".into(),
                    "Check now looks for a newer version.".into(),
                ),
            };
            return Some(newer);
        };
        newer.title = match at {
            _ if folder => "Doma has changed in its folder".into(),
            At::Release(_) => format!("Doma {} is available", short(&update.to)),
            _ => "There are newer changes".into(),
        };
        if updates.compiles {
            let whose = match at {
                At::Release(_) => "its",
                _ => "their",
            };
            newer.title += &format!(", but {whose} finished programs aren’t there yet.");
        }
        let news = update.text.as_deref().map(|text| cut(text, LONGEST_NEWS));
        // Other things that are newer come along, and nobody knows how much they are.
        // The number and its unit stay on one line.
        let size = |bytes| size(bytes).replace(' ', "\u{a0}");
        let download = match (updates.download, update.download) {
            (Some(all), _) => Some(format!("The download is about {}.", size(all))),
            (None, Some(doma)) => Some(format!(
                "Doma’s part of the download is about {}.",
                size(doma)
            )),
            (None, None) => None,
        };
        let text = if updates.compiles || folder {
            vec![Some(COMPILES.into()), checked]
        } else if let Some(why) = &updates.trouble {
            let why = cut(&plain(why), LONGEST_REASON);
            let why = why.trim_end_matches('.');
            let again = "Nothing has changed, and Update tries it again.";
            vec![Some(format!(
                "It didn’t work on this computer: {why}. {again}"
            ))]
        } else {
            vec![news, download, checked]
        };
        let text: Vec<String> = text.into_iter().flatten().collect();
        newer.text = text.join(" ");
        newer.update = true;
        Some(newer)
    }

    /// The menu of **Other versions…**.
    pub fn versions(&self, now: &ZonedDateTime) -> Vec<Version> {
        let words = |text: String| vec![Version { text, build: None }];
        let (Some(sources), Some((address, place, releases))) =
            (self.sources.ready(), self.running_place())
        else {
            return Vec::new();
        };
        let builds = match self.offers.get(&place) {
            None | Some(Load::Loading) => return words(format!("Asking {}", host(&address))),
            Some(Load::Failed(failure)) => return words(cut(&failure.text, 90)),
            Some(Load::Ready(builds)) => builds,
        };
        let list = if releases {
            &builds.releases
        } else {
            &builds.commits
        };
        if list.is_empty() {
            return words(match releases {
                true => "There is no release yet".into(),
                false => format!("{} doesn’t list the versions", host(&address)),
            });
        }
        let running = sources.build_revision.as_deref().unwrap_or_default();
        list.iter()
            .map(|build| {
                let time = build.time.as_deref().unwrap_or_default();
                let (name, time) = match releases {
                    true => {
                        let time = time.parse::<Timestamp>().ok();
                        let time = time.map(|t| t.to_zoned_datetime(now.time_zone().clone()));
                        (build.title.clone(), time.map(|time| date(&time, now)))
                    }
                    false => {
                        let time = day(time, now);
                        let time = time.map(|(day, clock)| match day.as_str() {
                            "Today" | "Yesterday" => format!("{day} {clock}"),
                            _ => day,
                        });
                        (plain(words::short_revision(&build.commit)), time)
                    }
                };
                let same = running.len() >= 7 && build.commit.starts_with(running);
                let here = (same || build.build == sources.build).then(|| "(you have it)".into());
                let parts: Vec<String> = [Some(name), time, here].into_iter().flatten().collect();
                Version {
                    text: parts.join("  "),
                    build: Some(build.build.clone()),
                }
            })
            .collect()
    }

    /// Where the other versions of the running build are, and whether they are releases.
    fn running_place(&self) -> Option<(String, Place, bool)> {
        let (address, at) = match Origin::of(&self.sources.ready()?.build) {
            Origin::Release(build) => (OFFICIAL_REPOSITORY.into(), At::Release(build)),
            Origin::Repository { address, at } => (address, at),
            Origin::Folder(_) => return None,
        };
        let branch = match &at {
            At::Branch(name) => name.as_str(),
            _ => "",
        };
        let place = place(&address, branch);
        Some((address, place, matches!(at, At::Release(_))))
    }
}

/// At most this many letters of what somebody else wrote, in one line.
fn cut(text: &str, longest: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    let text = plain(&words.join(" "));
    match text.char_indices().nth(longest) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text,
    }
}

// Choosing another source

impl About {
    pub(super) fn show_origin(&mut self) {
        self.close_dialogs();
        self.offers.clear();
        let dialog = OriginDialog::of(self.present());
        // The menu shows, so it has to know what is in it.
        let ask = dialog.source.is_branch();
        self.origin = Some(dialog);
        if ask {
            self.ask_there();
        }
    }

    /// Something was typed or chosen, so whatever was going on is about something else.
    fn edit(&mut self, change: impl FnOnce(&mut OriginDialog)) {
        if let Some(dialog) = &mut self.origin {
            change(dialog);
            dialog.step = OriginStep::Choosing;
            self.desk
                .forget(|why| matches!(why, Why::Open | Why::Apply));
        }
    }

    pub(super) fn choose_source(&mut self, source: Source) {
        self.edit(|dialog| dialog.source = source);
        self.ask_there();
    }

    pub(super) fn choose_branch(&mut self, at: usize) {
        let Some(source) = self.origin.as_ref().map(|dialog| dialog.source) else {
            return;
        };
        if let Some(name) = self.branches(source).0.into_iter().nth(at) {
            self.edit(|dialog| match source {
                Source::ForkBranch => dialog.their_branch = Some(name),
                _ => dialog.branch = Some(name),
            });
        }
    }

    pub(super) fn type_repository(&mut self, text: String) {
        self.edit(|dialog| {
            if dialog.repository != text {
                dialog.repository = text;
                // It was one of another repository.
                dialog.their_branch = None;
            }
        });
    }

    pub(super) fn type_folder(&mut self, text: String) {
        self.edit(|dialog| dialog.folder = text);
    }

    /// Asks what the chosen repository offers, unless that is known or on its way.
    pub(super) fn ask_there(&mut self) {
        let place = self.origin.as_ref().and_then(|d| d.place(d.source));
        if let Some(place) = place {
            self.ask_at(place);
        }
    }

    fn ask_at(&mut self, place: Place) {
        if matches!(self.offers.get(&place), None | Some(Load::Failed(_))) {
            self.offers.insert(place.clone(), Load::Loading);
            self.ask_offers(offers::Ask::At(place));
        }
    }

    pub(super) fn use_source(&mut self) {
        if !self.can_use_source() {
            return;
        }
        let build = self.chosen_build();
        let present = self.present();
        // A folder that was chosen before and isn't running yet has the same name in the profile.
        let waits = self
            .pending_build()
            .is_some_and(|pending| pending.difference.key == "build");
        // The service of a Doma that is only replaced at the next sign-in.
        let place = self.origin.as_ref().and_then(|d| d.place(d.source));
        let is_older = matches!(
            place.and_then(|place| self.offers.get(&place)),
            Some(Load::Failed(failure)) if failure.code == Code::Unknown
        );
        let Some(dialog) = &mut self.origin else {
            return;
        };
        if dialog.source == Source::Folder {
            let folder = dialog.folder.trim().to_owned();
            if !folder.starts_with(['/', '~']) {
                dialog.step = OriginStep::Failed(Failure::new(
                    Code::Refused,
                    "Type the whole path of the folder, such as ~/src/doma.",
                ));
                return;
            }
            return self.open_own_on(folder);
        }
        match (build, present) {
            (None, _) => {
                dialog.step = OriginStep::Waiting;
                self.ask_there();
            }
            // It would go on using the folder, whatever the profile names.
            (Some(build), Some(Origin::Folder(_))) if is_older => self.open_own_on(build),
            (Some(build), Some(present)) if present.build() == build && !waits => {
                self.origin = None;
                self.check();
            }
            (Some(build), _) => {
                dialog.step = OriginStep::Working;
                self.set_build(build);
            }
        }
    }

    /// Reviews the owner's own profile with this Doma build. **Use this Doma** then makes it so.
    fn open_own_on(&mut self, build: String) {
        if let Some(dialog) = &mut self.origin {
            dialog.step = OriginStep::Working;
        }
        let ask = Ask::Open {
            source: String::new(),
            computer: String::new(),
            build: Some(build),
        };
        self.desk.ask_anew(Why::Open, ask);
    }

    fn set_build(&mut self, build: String) {
        self.note = None;
        let change = Change::Set {
            key: "build".into(),
            value: build.into(),
            computers: Computers::All,
        };
        self.desk.ask_anew(Why::Apply, Ask::Apply(vec![change]));
    }

    // Newer and other versions

    pub(super) fn check(&mut self) {
        if !self.checking
            && !self.taking
            && self.getting.is_none()
            && self.sources.ready().is_some()
        {
            self.note = None;
            self.checking = true;
            self.looking = None;
            self.ask_offers(offers::Ask::Look);
        }
    }

    /// Gets the newer version: downloads it, tries it out and takes it into the profile. Activating it comes next.
    pub(super) fn update(&mut self) {
        if !self.checking && !self.taking && self.getting.is_none() {
            self.note = None;
            self.taking = true;
            let local = self
                .updates
                .ready()
                .is_some_and(|updates| updates.from_folder);
            self.ask_offers(if local {
                offers::Ask::InstallFolder
            } else {
                offers::Ask::Update
            });
        }
    }

    /// **Stop**, while the newer version is being downloaded and tried out. Nothing has changed by then.
    pub(super) fn stop(&mut self) {
        if let Some(job) = self.getting.as_ref().filter(|_| !self.stopping) {
            self.stopping = true;
            self.desk.ask(Why::Stop, Ask::Cancel(job.id.clone()));
        }
    }

    pub(super) fn look_for_versions(&mut self) {
        if let Some((_, place, _)) = self.running_place() {
            if !matches!(self.offers.get(&place), Some(Load::Loading)) {
                self.offers.remove(&place);
            }
            self.ask_at(place);
        }
    }

    pub(super) fn use_version(&mut self, build: String) {
        if self
            .present()
            .is_some_and(|present| present.build() != build)
        {
            self.set_build(build);
        }
    }

    // Asking and listening

    pub(super) fn ask_offers(&mut self, ask: offers::Ask) {
        self.offers_open.retain(|_, open| *open != ask);
        let ticket = self.next_offer;
        self.next_offer += 1;
        self.offers_open.insert(ticket, ask.clone());
        self.effects.push(Effect::Ask(ticket, ask));
    }

    /// The answer to an [`Effect::Ask`].
    pub fn offered(&mut self, ticket: Ticket, reply: offers::Reply) {
        use offers::{Answer as Told, Ask as Asked};
        // Without it, the same was asked again.
        let Some(ask) = self.offers_open.remove(&ticket) else {
            return;
        };
        let other = || Failure::new(Code::Failed, "Doma’s service answered something else.");
        match (ask, reply) {
            (Asked::At(place), reply) => {
                let builds = match reply {
                    Ok(Told::At(builds)) => Load::Ready(tidy(builds)),
                    Ok(_) => Load::Failed(other()),
                    Err(failure) => Load::Failed(failure),
                };
                self.offers.insert(place.clone(), builds);
                if let Some(dialog) = &mut self.origin
                    && dialog.step == OriginStep::Waiting
                    && dialog.place(dialog.source) == Some(place)
                {
                    dialog.step = OriginStep::Choosing;
                    // If there is none, the dialog says so.
                    if self.chosen_build().is_some() {
                        self.use_source();
                    }
                }
            }
            (Asked::Updates, Ok(Told::Updates(updates))) => self.updates = Load::Ready(updates),
            (Asked::Updates, reply) => {
                // What was found before is still true.
                if self.updates.ready().is_none() {
                    self.updates = Load::Failed(reply.err().unwrap_or_else(other));
                }
            }
            (Asked::Look | Asked::Update | Asked::InstallFolder, Ok(Told::Job(job))) => {
                self.desk.ask(Why::Job(job.clone()), Ask::Job(job));
            }
            (ask, reply) => {
                match ask {
                    Asked::Look => self.checking = false,
                    _ => self.taking = false,
                }
                self.note = Some(reply.err().unwrap_or_else(other));
            }
        }
    }

    /// The job of [`offers::Ask::Look`] or [`offers::Ask::Update`] moved on. Other windows can begin one, too.
    pub(super) fn versions_moved(&mut self, job: Job) {
        let over = !matches!(job.state, JobState::Running | JobState::Waiting);
        let done = job.state == JobState::Done;
        if job.kind == "look-for-updates" {
            // Its end can be told twice, by itself and in the late answer.
            let was = std::mem::replace(&mut self.checking, !over);
            // At first it only says that it looks.
            let doing = self.looking.is_some() || job.text != "Looking for updates";
            self.looking = (doing && !over).then(|| plain(&job.text));
            if over {
                self.ask_offers(offers::Ask::Updates);
            }
            if was && job.state == JobState::Failed {
                self.note = Some(error(job));
            }
        } else if !over {
            self.getting = Some(Job {
                text: plain(&job.text),
                ..job
            });
        } else {
            self.getting = None;
            self.stopping = false;
            // Now it is known what is in it, or why it didn't work.
            self.ask_offers(offers::Ask::Updates);
            // Whoever stopped it knows that nothing has changed.
            if !std::mem::take(&mut self.taking) || job.state == JobState::Cancelled {
                return;
            }
            let is_said_below = matches!(job.code.as_deref(), Some("unfinished" | "not-together"));
            if done
                && job
                    .result
                    .as_ref()
                    .is_some_and(|result| result.get("needs-restart").is_some())
            {
                // A folder was built and switched as part of the update itself.
                self.ask_all();
            } else if done {
                self.desk.ask_anew(Why::Build, Ask::Build);
            } else if !is_said_below {
                self.note = Some(error(job));
            }
        }
    }
}
