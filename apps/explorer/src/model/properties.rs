//! **Properties**: what something is, what happens to it at the next restart, which apps can reach it, and its earlier versions.
//!
//! Ticks and names count when **OK** or **Apply** is pressed. Until then they are wishes. What is so already comes from the
//! profile, also while the window is open.

use super::*;
use crate::kinds::Kind;
use doma_bus::types::FileVersion;

/// What a sheet is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Of {
    /// One thing, or several at once.
    Files,
    Drive(String),
    Trash,
}

/// One of the things a sheet is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct One {
    pub path: PathBuf,
    pub kind: Kind,
    pub folder: bool,
    pub link: Option<PathBuf>,
    pub changed: i64,
}

impl One {
    /// A folder of which nothing else is known here.
    pub fn folder(path: PathBuf) -> One {
        One {
            path,
            kind: Kind::Folder,
            folder: true,
            link: None,
            changed: 0,
        }
    }
}

/// What somebody has ticked and not applied yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Wishes {
    keep: Option<bool>,
    include: Option<bool>,
    encrypted: Option<bool>,
    change: Option<bool>,
    run: Option<bool>,
}

/// A check box of the sheet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tick {
    pub on: bool,
    /// Only some of several have it.
    pub partly: bool,
    /// It follows from something else, so nobody can change it here.
    pub fixed: bool,
    /// What it means, or why it is as it is.
    pub note: String,
}

/// The check boxes of the sheet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ticks {
    pub keep: Tick,
    pub include: Tick,
    pub encrypted: Tick,
}

/// Earlier versions of one file.
#[derive(Debug, Clone, PartialEq)]
pub struct Earlier {
    /// As the profile writes it.
    pub short: String,
    /// `None` while Git is still looking.
    pub versions: Option<Result<Vec<FileVersion>, String>>,
    pub selected: usize,
    /// Whether the file has changes that aren't committed. An older version then gets a name of its own. `None` as long as
    /// nobody has looked.
    pub unsaved: Option<bool>,
    /// The older one is on its way.
    pub busy: bool,
    turn: u64,
}

/// A tab of a sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    General,
    Apps,
    Protected,
    Earlier,
}

impl Tab {
    pub fn name(self) -> &'static str {
        match self {
            Tab::General => "General",
            Tab::Apps => "Apps",
            Tab::Protected => "Protected",
            Tab::Earlier => "Earlier versions",
        }
    }
}

/// A property sheet.
#[derive(Debug, Clone, PartialEq)]
pub struct Properties {
    pub of: Of,
    pub all: Vec<One>,
    /// Which of [`Properties::tabs`].
    pub tab: usize,
    /// What is in the field.
    pub name: String,
    /// Of all of them together. `None` until somebody has looked.
    pub facts: Option<Facts>,
    /// For each of them, as far as it is known.
    sums: Vec<Option<Facts>>,
    /// How large a drive is, and how much of it is free.
    pub space: Option<(u64, u64)>,
    pub earlier: Option<Earlier>,
    /// Which apps can reach it, as soon as somebody wants to know.
    pub reach: Option<Reach>,
    /// What was changed about who may open what is in it.
    pub protect: Option<Protect>,
    wishes: Wishes,
    /// Those that are on their way already.
    sent: Wishes,
    /// One for each of them, from this one on.
    turn: u64,
}

impl Properties {
    fn new(of: Of, all: Vec<One>, turn: u64) -> Properties {
        let mut properties = Properties {
            of,
            tab: 0,
            name: String::new(),
            facts: None,
            sums: vec![None; all.len()],
            space: None,
            earlier: None,
            reach: None,
            protect: None,
            wishes: Wishes::default(),
            sent: Wishes::default(),
            turn,
            all,
        };
        properties.name = properties.called();
        properties
    }

    /// The only thing it is about.
    pub fn one(&self) -> Option<&One> {
        match self.all.as_slice() {
            [one] if self.of == Of::Files => Some(one),
            _ => None,
        }
    }

    /// `Scratch`, or `Builds, …` for several.
    pub fn called(&self) -> String {
        match self.all.as_slice() {
            [] => String::new(),
            [one] => name_of(&one.path),
            [first, ..] => format!("{}, …", name_of(&first.path)),
        }
    }

    /// Whether its rights can be changed: a file of one's own.
    pub fn has_rights(&self) -> bool {
        self.one().is_some_and(|one| !one.folder) && self.facts.as_ref().is_some_and(|f| f.own)
    }

    /// Can be changed, and can run as a program.
    pub fn rights(&self) -> (bool, bool) {
        let facts = self.facts.clone().unwrap_or_default();
        (
            self.wishes.change.unwrap_or(facts.change),
            self.wishes.run.unwrap_or(facts.run),
        )
    }

    /// A folder can be reached by apps, and a single file or folder has earlier versions.
    pub fn tabs(&self) -> &'static [Tab] {
        match self.one() {
            Some(one) if one.folder => &[Tab::General, Tab::Apps, Tab::Protected, Tab::Earlier],
            Some(_) => &[Tab::General, Tab::Earlier],
            None => &[Tab::General],
        }
    }

    /// The tab in front.
    pub fn front(&self) -> Tab {
        self.tabs().get(self.tab).copied().unwrap_or(Tab::General)
    }
}

impl Explorer {
    /// The name of a sheet.
    pub(super) fn title_of_properties(&self, properties: &Properties) -> String {
        let name = match &properties.of {
            Of::Files => match properties.one() {
                Some(one) => self.name_of_place(&Place::Folder(one.path.clone())),
                None => properties.called(),
            },
            Of::Drive(id) => self.drive_title(id),
            Of::Trash => "Trash".into(),
        };
        format!("{name} Properties")
    }

    /// Opens the sheet of what is selected in a window, or of its folder.
    pub(super) fn show_properties(&mut self, key: &str) {
        let Some(folder) = self.folder(key) else {
            return;
        };
        let mut all: Vec<One> = folder
            .chosen()
            .iter()
            .map(|entry| One {
                path: folder.path.join(&entry.name),
                kind: entry.kind,
                folder: entry.folder,
                link: entry.link.clone(),
                changed: entry.changed,
            })
            .collect();
        if all.is_empty() {
            let disk = self.disk_mounted_at(&folder.path);
            if let Some(id) = disk.map(|disk| disk.id.clone()) {
                return self.show_properties_of_drive(Some(key), &id);
            }
            all.push(One::folder(folder.path.clone()));
        }
        self.show_properties_of(Some(key), all);
    }

    pub(super) fn show_properties_of(&mut self, parent: Option<&str>, all: Vec<One>) {
        let names: Vec<String> = all.iter().map(|one| self.home.key(&one.path)).collect();
        let key = format!("properties:{}", names.join(":"));
        let turn = self.next + 1;
        self.next += all.len() as u64;
        let asks: Vec<Ask> = all
            .iter()
            .enumerate()
            .map(|(at, one)| Ask::Measure {
                path: one.path.clone(),
                turn: turn + at as u64,
            })
            .collect();
        self.show_sheet(parent, key, Properties::new(Of::Files, all, turn), asks);
    }

    /// The sheet of what is selected in the computer, or of the place itself.
    pub(super) fn show_properties_of_node(&mut self, parent: Option<&str>, node: &Node) {
        match node {
            Node::Drive(id) => self.show_properties_of_drive(parent, id),
            Node::Place(Place::Trash) => self.show_properties_of_trash(parent),
            Node::Place(Place::Folder(path)) => {
                match self.disk_mounted_at(path).map(|drive| drive.id.clone()) {
                    Some(id) => self.show_properties_of_drive(parent, &id),
                    None => self.show_properties_of(parent, vec![One::folder(path.clone())]),
                }
            }
            Node::Place(Place::Computer) => self.ask(Ask::About),
            Node::Place(Place::Cleared) => self.ask(Ask::Settings("storage".into())),
        }
    }

    /// The sheet of a drive says how full it is.
    pub(super) fn show_properties_of_drive(&mut self, parent: Option<&str>, id: &str) {
        let place = self.disk(id).and_then(|drive| drive.mounted.clone());
        let turn = self.turn();
        self.show_sheet(
            parent,
            format!("properties:drive:{id}"),
            Properties::new(Of::Drive(id.into()), Vec::new(), turn),
            place.map(|path| Ask::Space { path, turn }),
        );
    }

    pub(super) fn show_properties_of_trash(&mut self, parent: Option<&str>) {
        let turn = self.turn();
        let sheet = Properties::new(Of::Trash, Vec::new(), turn);
        self.show_sheet(parent, "properties:trash".into(), sheet, [Ask::Trash]);
    }

    /// A sheet stays in front of the window it was opened in, and goes with it.
    fn show_sheet(
        &mut self,
        parent: Option<&str>,
        key: String,
        properties: Properties,
        asks: impl IntoIterator<Item = Ask>,
    ) {
        if self.window(&key).is_some() {
            self.raise = Some(key);
            return;
        }
        asks.into_iter().for_each(|ask| self.ask(ask));
        self.windows.push(Window {
            key,
            parent: parent.map(String::from),
            what: Show::Properties(Box::new(properties)),
        });
    }

    pub(super) fn sheets_mut(&mut self) -> impl Iterator<Item = &mut Properties> {
        self.windows
            .iter_mut()
            .filter_map(|window| match &mut window.what {
                Show::Properties(properties) => Some(&mut **properties),
                _ => None,
            })
    }

    pub(super) fn sheet(&self, key: &str) -> Option<&Properties> {
        match &self.window(key)?.what {
            Show::Properties(properties) => Some(properties),
            _ => None,
        }
    }

    pub(super) fn sheet_mut(&mut self, key: &str) -> Option<&mut Properties> {
        match &mut self.window_mut(key)?.what {
            Show::Properties(properties) => Some(properties),
            _ => None,
        }
    }

    // What the world says.

    pub(super) fn measured(&mut self, turn: u64, facts: Facts) {
        for sheet in self.sheets_mut() {
            let Some(at) = turn.checked_sub(sheet.turn).map(|at| at as usize) else {
                continue;
            };
            let Some(sum) = sheet.sums.get_mut(at) else {
                continue;
            };
            *sum = Some(facts.clone());
            let mut whole = facts.clone();
            whole.sum = Default::default();
            whole.more = false;
            for sum in &sheet.sums {
                let Some(sum) = sum else {
                    whole.more = true;
                    continue;
                };
                whole.sum.files += sum.sum.files;
                whole.sum.folders += sum.sum.folders;
                whole.sum.bytes += sum.sum.bytes;
                whole.more |= sum.more;
            }
            sheet.facts = Some(whole);
        }
    }

    pub(super) fn has_space(&mut self, turn: u64, all: u64, free: u64) {
        for sheet in self.sheets_mut().filter(|sheet| sheet.turn == turn) {
            sheet.space = Some((all, free));
        }
    }

    /// Something has another name now, or didn't get it.
    pub(super) fn sheets_follow(&mut self, from: &Path, to: &Path) {
        for sheet in self.sheets_mut() {
            for one in &mut sheet.all {
                if let Some(new) = follow(&one.path, from, to) {
                    one.path = new;
                }
            }
        }
    }

    /// Something couldn't be changed. The sheets show again what is so.
    pub(super) fn sheets_as_they_are(&mut self) {
        let mut asks = Vec::new();
        for sheet in self.sheets_mut() {
            sheet.wishes = Wishes::default();
            sheet.sent = Wishes::default();
            sheet.name = sheet.called();
            for (at, one) in sheet.all.iter().enumerate() {
                asks.push(Ask::Measure {
                    path: one.path.clone(),
                    turn: sheet.turn + at as u64,
                });
            }
        }
        asks.into_iter().for_each(|ask| self.ask(ask));
    }

    // The ticks.

    /// The check boxes, or nothing where the profile has no say.
    pub fn ticks(&self, properties: &Properties) -> Option<Ticks> {
        if properties.of != Of::Files {
            return None;
        }
        let paths = || properties.all.iter().map(|one| &one.path);
        if paths().any(|path| self.home.is_home(path)) {
            return None;
        }
        let states: Vec<(Lasting, Repo)> = properties
            .all
            .iter()
            .map(|one| {
                if let (Some(rules), Some(short)) = (&self.rules, self.home.short(&one.path)) {
                    (
                        rules.lasting_for(&short, !one.folder && one.link.is_none()),
                        rules.repo(&short),
                    )
                } else {
                    self.state_of(&one.path)
                }
            })
            .collect();
        let elsewhere = |(lasting, _): &(Lasting, Repo)| {
            matches!(lasting, Lasting::Elsewhere | Lasting::Unknown)
        };
        if states.iter().any(elsewhere) {
            return None;
        }
        let wishes = &properties.wishes;
        let tick = |wish: Option<bool>, has: &dyn Fn(&(Lasting, Repo)) -> bool| {
            let count = states.iter().filter(|state| has(state)).count();
            Tick {
                on: wish.unwrap_or(count == states.len()),
                partly: wish.is_none() && count > 0 && count < states.len(),
                ..Tick::default()
            }
        };
        let mut include = tick(wishes.include, &|(_, repo)| repo.is_in());
        let mut encrypted = tick(wishes.encrypted, &|(_, repo)| *repo == Repo::Encrypted);
        let mut keep = tick(wishes.keep, &|(lasting, _)| !lasting.is_temporary());
        include.note = "Your commits have it, and it is always kept.".into();
        encrypted.note = "Nobody else can read it, also not in your repository.".into();
        keep.note = "Without this, it is erased when the computer restarts.".into();
        let short: Vec<String> = paths().filter_map(|path| self.home.short(path)).collect();
        let on_its_way = short.iter().find_map(|short| self.keeping.get(short));
        let has_rule = |short: &String| {
            let rules = self.rules.as_ref();
            rules.is_some_and(|rules| rules.has_rule(short))
        };
        if let Some(keeping) = on_its_way {
            keep.on = true;
            keep.fixed = true;
            keep.note = sentence(&keeping.words());
        } else if include.on {
            keep.on = true;
            keep.partly = false;
            keep.fixed = true;
        } else if let [(Lasting::With(folder), _)] = states.as_slice() {
            keep.fixed = true;
            keep.note = format!("It is kept with {folder}.");
        } else if !states.iter().any(|(lasting, _)| lasting.is_temporary())
            && !short.iter().any(has_rule)
            && !states.iter().all(|(_, repo)| repo.is_in())
        {
            // Such as the folder with Doma's own files.
            keep.fixed = true;
        }
        Some(Ticks {
            keep,
            include,
            encrypted,
        })
    }

    /// Whether there is something to apply.
    pub fn has_wishes(&self, properties: &Properties) -> bool {
        let renamed = properties.one().is_some_and(|_| {
            let name = properties.name.trim();
            !name.is_empty() && name != properties.called()
        });
        let (wishes, facts) = (&properties.wishes, properties.facts.as_ref());
        let differs = |wish: Option<bool>, is: bool| wish.is_some_and(|wish| wish != is);
        let rights = facts.is_some_and(|facts| {
            differs(wishes.change, facts.change) || differs(wishes.run, facts.run)
        });
        let paths = properties.all.iter().map(|one| &one.path);
        let ticks = paths
            .map(|path| self.state_of(path))
            .any(|(lasting, repo)| {
                differs(wishes.keep, !lasting.is_temporary())
                    || differs(wishes.include, repo.is_in())
                    || differs(wishes.encrypted, repo == Repo::Encrypted)
            });
        let reach = properties.reach.as_ref().is_some_and(Reach::is_changed);
        renamed
            || reach
            || self.wants_protection(properties)
            || (*wishes != properties.sent && (rights || ticks))
    }

    /// What is wrong with the name in the field. Empty if nothing is.
    pub fn problem_of(&self, properties: &Properties) -> &'static str {
        match properties.one() {
            Some(one) => self.name_problem(&Rename {
                path: one.path.clone(),
                others: Vec::new(),
                name: properties.name.clone(),
                busy: false,
            }),
            None => "",
        }
    }

    /// Whether the name can be changed: not that of the home folder, or of where a drive begins.
    pub fn has_name_field(&self, properties: &Properties) -> bool {
        properties.one().is_some_and(|one| {
            one.path.parent().is_some()
                && !self.home.is_home(&one.path)
                && !self
                    .drives
                    .iter()
                    .any(|drive| drive.mounted.as_ref() == Some(&one.path))
        })
    }

    pub(super) fn click_properties(&mut self, key: &str, id: &str) {
        let Some(ticks) = self
            .sheet(key)
            .map(|sheet| self.ticks(sheet).unwrap_or_default())
        else {
            return;
        };
        let Some(sheet) = self.sheet_mut(key) else {
            return;
        };
        let (change, run) = sheet.rights();
        let paths: Vec<PathBuf> = sheet.all.iter().map(|one| one.path.clone()).collect();
        let wishes = &mut sheet.wishes;
        match id {
            "properties.change-app" => self.choose_app(key, true),
            "properties.ok" => {
                if self.apply_sheet(key) {
                    self.close(key);
                }
            }
            "properties.apply" => {
                self.apply_sheet(key);
            }
            "properties.cancel" => self.close(key),
            "properties.keep" if !ticks.keep.fixed => wishes.keep = Some(!ticks.keep.on),
            "properties.include" => {
                wishes.include = Some(!ticks.include.on);
                if ticks.include.on {
                    wishes.encrypted = Some(false);
                } else if paths.iter().any(|path| self.has_protected(path)) {
                    // Every program could read the copy in the profile.
                    self.sheet_wants_encryption(key);
                }
            }
            "properties.encrypt" => {
                wishes.encrypted = Some(!ticks.encrypted.on);
                if !ticks.encrypted.on {
                    wishes.include = Some(true);
                }
            }
            "properties.change" => wishes.change = Some(!change),
            "properties.run" => wishes.run = Some(!run),
            "properties.empty" => self.empty_trash(),
            "properties.room" => self.ask(Ask::Settings("storage".into())),
            id if id.starts_with("properties.apps.") => self.click_apps(key, id),
            id if id.starts_with("properties.protect") => self.click_protect(key, id),
            id => self.click_earlier(key, id),
        }
    }

    fn sheet_wants_encryption(&mut self, key: &str) {
        if let Some(sheet) = self.sheet_mut(key) {
            sheet.wishes.encrypted = Some(true);
        }
    }

    /// Does what was ticked and typed. False if the name can't be.
    fn apply_sheet(&mut self, key: &str) -> bool {
        let Some(sheet) = self.sheet(key).cloned() else {
            return false;
        };
        if !self.problem_of(&sheet).is_empty() {
            return false;
        }
        if !self.has_wishes(&sheet) {
            return true;
        }
        self.apply_reach(key);
        self.apply_protection(key);
        if let (Some(one), Some(facts)) = (sheet.one(), &sheet.facts) {
            let (change, run) = sheet.rights();
            if (change, run) != (facts.change, facts.run) {
                self.ask(Ask::Rights {
                    path: one.path.clone(),
                    change,
                    run,
                });
            }
        }
        if sheet.wishes != sheet.sent {
            self.apply_ticks(&sheet);
        }
        let name = sheet.name.trim();
        if let Some(one) = sheet.one()
            && self.has_name_field(&sheet)
            && !name.is_empty()
            && name != name_of(&one.path)
        {
            self.rename(one.path.clone(), name);
        }
        if let Some(sheet) = self.sheet_mut(key) {
            sheet.sent = sheet.wishes;
            if let Some(facts) = &mut sheet.facts {
                facts.change = sheet.wishes.change.unwrap_or(facts.change);
                facts.run = sheet.wishes.run.unwrap_or(facts.run);
            }
        }
        true
    }

    fn apply_ticks(&mut self, sheet: &Properties) {
        let Some(ticks) = self.ticks(sheet) else {
            return;
        };
        let wishes = &sheet.wishes;
        let paths = |wanted: &dyn Fn(Repo) -> bool| -> Vec<PathBuf> {
            let all = sheet.all.iter().map(|one| one.path.clone());
            all.filter(|path| wanted(self.state_of(path).1)).collect()
        };
        let (inside, outside) = (paths(&|repo| repo.is_in()), paths(&|repo| !repo.is_in()));
        if wishes.include == Some(false) {
            if !inside.is_empty() {
                self.set_files(&inside, false, None);
            }
        } else {
            if let Some(encrypted) = wishes.encrypted {
                let is = if encrypted {
                    Repo::Included
                } else {
                    Repo::Encrypted
                };
                let others: Vec<PathBuf> = inside
                    .into_iter()
                    .filter(|path| self.state_of(path).1 == is)
                    .collect();
                if !others.is_empty() {
                    self.set_files(&others, true, Some(encrypted));
                }
            }
            if wishes.include == Some(true) && !outside.is_empty() {
                self.ask_to_include(None, outside, wishes.encrypted);
            }
        }
        if ticks.include.on || ticks.keep.fixed {
            return;
        }
        match wishes.keep {
            Some(true) => {
                let temporary = sheet
                    .all
                    .iter()
                    .filter(|one| self.state_of(&one.path).0.is_temporary())
                    .map(|one| (one.path.clone(), one.folder))
                    .collect();
                self.keep_these(temporary);
            }
            Some(false) => {
                let short = sheet.all.iter();
                let short = short.filter_map(|one| self.home.short(&one.path)).collect();
                self.stop_keeping_these(short);
            }
            None => {}
        }
    }

    // Earlier versions.

    /// Opens the sheet of what is selected at its earlier versions.
    pub(super) fn show_earlier(&mut self, key: &str) {
        self.show_properties(key);
        let Some(sheet) = self.raise.clone().or_else(|| {
            let last = self.windows.last();
            last.map(|window| window.key.clone())
        }) else {
            return;
        };
        let tabs = self.sheet(&sheet).map(Properties::tabs).unwrap_or_default();
        if let Some(at) = tabs.iter().position(|tab| *tab == Tab::Earlier) {
            self.turn_to(&sheet, at);
        }
    }

    /// Another tab of a sheet.
    pub fn turn_to(&mut self, key: &str, tab: usize) {
        let turn = self.turn();
        let short = self
            .sheet(key)
            .and_then(|sheet| sheet.one())
            .filter(|one| !one.folder)
            .and_then(|one| self.home.short(&one.path));
        let Some(sheet) = self.sheet_mut(key) else {
            return;
        };
        sheet.tab = if tab < sheet.tabs().len() { tab } else { 0 };
        let front = sheet.front();
        let known = sheet.earlier.is_some();
        if let (Tab::Earlier, false, Some(short)) = (front, known, short) {
            sheet.earlier = Some(Earlier {
                short: short.clone(),
                versions: None,
                selected: 0,
                unsaved: None,
                busy: false,
                turn,
            });
            self.ask(Ask::Status);
            self.ask(Ask::Versions { path: short, turn });
        }
        if front == Tab::Apps {
            self.look_who_reaches(key);
        }
        if front == Tab::Protected {
            self.look_who_uses(key);
        }
    }

    fn earlier_mut(&mut self) -> impl Iterator<Item = &mut Earlier> {
        self.sheets_mut().filter_map(|sheet| sheet.earlier.as_mut())
    }

    /// Whether a file has changes that nobody has committed. The status names the copies in the repository.
    fn has_changes(&self, short: &str) -> bool {
        let rest = short.strip_prefix("~/").unwrap_or(short);
        let (plain, encrypted) = (format!("home/{rest}"), format!("home/{rest}.age"));
        self.uncommitted
            .iter()
            .any(|file| file == short || file.ends_with(&plain) || file.ends_with(&encrypted))
    }

    /// The changes that aren't committed are known, or known again. An open sheet says what they mean for its file.
    pub(super) fn changes_known(&mut self) {
        let files: Vec<String> = self.earlier_mut().map(|own| own.short.clone()).collect();
        for short in files {
            let has = self.has_changes(&short);
            for earlier in self.earlier_mut().filter(|own| own.short == short) {
                earlier.unsaved = Some(has);
            }
        }
    }

    /// Something was edited or committed while a sheet shows earlier versions.
    pub(super) fn look_for_changes(&mut self) {
        let files: Vec<(String, u64)> = self
            .earlier_mut()
            .map(|own| (own.short.clone(), own.turn))
            .collect();
        if !files.is_empty() {
            self.ask(Ask::Status);
        }
        for (path, turn) in files {
            self.ask(Ask::Versions { path, turn });
        }
    }

    pub(super) fn has_versions(&mut self, turn: u64, result: Result<Vec<FileVersion>, String>) {
        for earlier in self.earlier_mut().filter(|own| own.turn == turn) {
            // Whatever was selected stays selected, although there may be one more above it.
            let id = |versions: &Option<Result<Vec<FileVersion>, String>>, at: usize| {
                let versions = versions.as_ref()?.as_ref().ok()?;
                versions.get(at).map(|own| own.version.id.clone())
            };
            let before = id(&earlier.versions, earlier.selected);
            earlier.versions = Some(result.clone().map_err(|why| sentence(&why)));
            let at = (0..).map_while(|at| id(&earlier.versions, at));
            earlier.selected = at
                .enumerate()
                .find(|(_, id)| Some(id) == before.as_ref())
                .map_or(0, |(at, _)| at);
        }
    }

    fn click_earlier(&mut self, key: &str, id: &str) {
        let Some(earlier) = self.sheet_mut(key).and_then(|own| own.earlier.as_mut()) else {
            return;
        };
        if let Some(at) = id.strip_prefix("properties.version.") {
            earlier.selected = at.parse().unwrap_or(earlier.selected);
            return;
        }
        let Some(Ok(versions)) = &earlier.versions else {
            return;
        };
        let Some(version) = versions.get(earlier.selected).filter(|_| !earlier.busy) else {
            return;
        };
        let (path, version) = (earlier.short.clone(), version.version.id.clone());
        match id {
            "properties.restore" => {
                earlier.busy = true;
                self.ask(Ask::BringBack { path, version });
            }
            "properties.view" => self.ask(Ask::ViewVersion { path, version }),
            "properties.copy" => self.ask(Ask::CopyVersion { path, version }),
            _ => {}
        }
    }

    pub(super) fn select_version(&mut self, key: &str, at: usize) {
        if self.sheet(key).is_some_and(|own| own.front() == Tab::Apps) {
            return self.select_app(key, Some(at));
        }
        if let Some(earlier) = self.sheet_mut(key).and_then(|own| own.earlier.as_mut()) {
            earlier.selected = at;
        }
    }

    pub(super) fn has_brought_back(&mut self, path: &str, result: Result<String, String>) {
        for earlier in self.earlier_mut().filter(|own| own.short == path) {
            earlier.busy = false;
        }
        match result {
            Ok(new) => {
                if let Some(new) = self.home.long(&new) {
                    self.appears(&new);
                }
                // Whether it is new or was there already, only the service knows.
                self.did(undo::Done::Final(undo::BRINGING_BACK));
                self.look_for_changes();
            }
            Err(why) => {
                let name = keep::short_name(path);
                self.sorry(
                    &format!("{name} Properties"),
                    format!("{name} is as it was."),
                    &sentence(&why),
                );
            }
        }
    }

    /// An earlier version is there to look at, or somewhere else.
    pub(super) fn has_version(&mut self, path: &str, result: Result<Option<PathBuf>, String>) {
        match result {
            Ok(Some(file)) => self.ask(Ask::Open(file)),
            Ok(None) => {}
            Err(why) => {
                let name = keep::short_name(path);
                self.sorry(
                    &format!("{name} Properties"),
                    format!("The earlier version of {name} can't be opened."),
                    &sentence(&why),
                );
            }
        }
    }
}
