//! Protected files, as far as Explorer has to do with them. The guard keeps the list (`docs/PROTECTED_FILES.md`), and the kernel refuses all
//! programs that aren't on it. Explorer itself may always open everything.
//!
//! - The tab **Protected** in the properties of a folder. What is changed there counts with **OK** or **Apply**.
//! - A folder that gets another name or place takes its line on the list along.
//! - What goes to the Trash stays protected there.
//! - What gets into the profile from a protected folder is encrypted, unless somebody takes the tick away.
//!
//! **Explorer never tells the guard that somebody has opened a file.** Every program can have it open something, so that says nothing about
//! the owner.

use super::*;
use doma_guard::files::{Rules, Seen, State, Step, folder_id, in_words, is_folder};
use doma_protected_windows::picker::Wanted;
use doma_protected_windows::{Apps, Picker, Who};
use std::sync::Arc;

/// Explorer couldn't open it itself.
const SOMEBODY_ELSE: &str = "it belongs to the system or to somebody else";
const REFUSED: &str = "it is protected, and Doma isn't sure that it is you. Try again in a moment";

/// What is protected, for work that goes on without the windows.
#[derive(Debug, Clone, PartialEq)]
pub struct Closed {
    /// `None` if nobody knows.
    rules: Option<Rules>,
    home: Home,
}

/// What protects a file.
#[derive(PartialEq)]
enum By<'a> {
    Thing(&'a str),
    /// Only the guard knows where something in the Trash is from, so all of it counts as protected here.
    Trash,
}

impl Closed {
    fn by(&self, path: &Path) -> Option<By<'_>> {
        let rules = self.rules.as_ref().filter(|rules| rules.on)?;
        let is_trash = |folder: &Path| {
            let above = folder.parent().and_then(Path::file_name);
            let above = above.unwrap_or_default().to_string_lossy();
            folder.ends_with("files") && (above == "Trash" || above.starts_with(".Trash"))
        };
        if path.ancestors().any(is_trash) {
            return Some(By::Trash);
        }
        let short = self.home.short(path);
        let short = short.or_else(|| path.to_str().map(str::to_owned))?;
        rules.thing_of(&short).map(By::Thing)
    }

    /// Whether what comes out of this archive is as protected beside it as the archive itself.
    pub(super) fn stays_closed_beside(&self, archive: &Path) -> bool {
        match self.by(archive) {
            None => true,
            Some(By::Trash) => false,
            by => archive.parent().is_some_and(|folder| self.by(folder) == by),
        }
    }

    /// Somebody wants to unpack `archive`, and the file is really at `real`. Its name can lead elsewhere since then.
    pub fn may_unpack(&self, archive: &Path, real: &Path) -> Result<(), String> {
        let by = self.by(real);
        match by.is_none() || real == archive || by == self.by(archive) {
            true => Ok(()),
            false => Err(REFUSED.into()),
        }
    }
}

/// What was changed on the tab, and what only counts for a folder that isn't on the list yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Protect {
    on: Option<bool>,
    who: Option<Who>,
    /// Who has something open in there. `None` until the guard has said it.
    using: Option<Vec<Seen>>,
    turn: u64,
}

/// What the tab shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Protects {
    pub tick: Tick,
    pub who: Who,
    /// The line of the list in Control Panel, if this folder has one or belongs to one.
    pub thing: Option<String>,
    /// Nobody knows it, in a sentence. Nothing else is there then.
    pub gone: Option<String>,
}

/// The window **Allow a program**.
#[derive(Debug, Clone, PartialEq)]
pub struct Pick {
    /// The window with the tab.
    sheet: String,
    pub picker: Picker,
    /// `None` until somebody has read which ones there are.
    pub apps: Option<Arc<Apps>>,
}

impl Explorer {
    /// The guard has said what is protected, or it is gone.
    pub(super) fn protection_is(&mut self, state: Result<Box<State>, Sentence>) {
        self.guarded = Some(state.map(|state| *state));
    }

    fn list(&self) -> Option<&State> {
        self.guarded.as_ref()?.as_ref().ok()
    }

    pub(super) fn closed(&self) -> Closed {
        Closed {
            rules: self.list().map(|state| state.rules.clone()),
            home: self.home.clone(),
        }
    }

    /// What a file belongs to, if something protects it.
    pub fn protected_as(&self, path: &Path) -> Option<&str> {
        self.list()?.rules.thing_of(&self.home.short(path)?)
    }

    /// The owner's own folders on the list that are in this one, or are this one.
    fn protected_below(&self, folder: &Path) -> Vec<&str> {
        let (Some(state), Ok(id)) = (self.list(), self.id_of(folder)) else {
            return Vec::new();
        };
        let own = state.rules.things.keys().filter(|thing| is_folder(thing));
        own.filter(|thing| {
            let rest = thing.strip_prefix(id.as_str());
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
        .map(String::as_str)
        .collect()
    }

    /// `~/Documents`, also for a folder that can't be on the list.
    fn id_of(&self, folder: &Path) -> Result<String, ()> {
        let short = self.home.short(folder);
        let path = || folder.to_str().map(str::to_owned);
        short.or_else(path).ok_or(())
    }

    /// Whether something in here is protected, so that a copy of it in the profile should be encrypted.
    pub(super) fn has_protected(&self, path: &Path) -> bool {
        self.list().is_some_and(|state| state.rules.on)
            && (self.protected_as(path).is_some() || !self.protected_below(path).is_empty())
    }

    // Following along.

    /// A folder has another name or place, and what is on the list goes with it.
    pub(super) fn protection_follows(&mut self, from: &Path, to: &Path) {
        let Ok(old) = self.id_of(from) else { return };
        let mut below = self.protected_below(from);
        // One in another one goes with that.
        let all = below.clone();
        below.retain(|thing| {
            let around = |other: &&&str| {
                let rest = thing.strip_prefix(**other);
                rest.is_some_and(|rest| rest.starts_with('/'))
            };
            !all.iter().any(|other| around(&other))
        });
        let steps: Vec<Step> = below
            .into_iter()
            .filter_map(|thing| {
                let rest = thing[old.len()..].trim_start_matches('/');
                let to = match rest {
                    "" => to.to_owned(),
                    rest => to.join(rest),
                };
                Some(Step::Move {
                    from: thing.to_owned(),
                    to: folder_id(self.home.path(), &to).ok()?,
                })
            })
            .collect();
        if !steps.is_empty() {
            self.ask(Ask::Protect(steps));
        }
    }

    /// These are in the Trash now: where they were, and where they are.
    pub(super) fn protection_in_trash(&mut self, landed: &[(PathBuf, PathBuf)]) {
        let mut trashed = Vec::new();
        for (from, to) in landed {
            if let Some(thing) = self.protected_as(from) {
                trashed.push((thing.to_owned(), to.clone()));
                continue;
            }
            let Ok(old) = self.id_of(from) else { continue };
            for thing in self.protected_below(from) {
                let rest = thing[old.len()..].trim_start_matches('/');
                trashed.push((thing.to_owned(), to.join(rest)));
            }
        }
        if !trashed.is_empty() {
            self.ask(Ask::Trashed(trashed));
        }
    }

    /// The system says the same about somebody else's files as about protected ones.
    pub(super) fn say_what_is_protected(&self, done: &mut Outcome) {
        for (path, why) in &mut done.notes {
            if why.contains(SOMEBODY_ELSE) && self.protected_as(path).is_some() {
                *why = why.replace(SOMEBODY_ELSE, REFUSED);
            }
        }
    }

    // The tab.

    /// What the tab shows, with what was changed and not applied yet.
    pub fn protects(&self, sheet: &Properties) -> Protects {
        let mut shown = Protects::default();
        let state = match &self.guarded {
            Some(Ok(state)) => state,
            Some(Err(why)) => {
                shown.gone = Some(why.clone());
                return shown;
            }
            None => return shown,
        };
        let Some(one) = sheet.one() else { return shown };
        let wishes = sheet.protect.clone().unwrap_or_default();
        let row = |thing: &str| state.rows.iter().find(|row| row.id == thing);
        let id = folder_id(self.home.path(), &one.path);
        let short = self.id_of(&one.path).unwrap_or_default();
        let around = state.rules.thing_of(&short);
        let own = id.as_ref().ok().and_then(|id| row(id));
        if let Some(row) = own {
            shown.tick.on = wishes.on.unwrap_or(true);
            shown.who = wishes.who.unwrap_or_else(|| Who::of(row, &state.rules));
            shown.thing = Some(row.id.clone());
        } else if let Err(why) = id {
            // A part of one of the usual things, or a folder that everything needs.
            shown.tick.fixed = true;
            shown.tick.note = why;
            if let Some(row) = around.and_then(row) {
                shown.tick.on = true;
                shown.tick.note = format!("This folder belongs to {}.", row.words);
                shown.who = Who::of(row, &state.rules);
                shown.thing = Some(row.id.clone());
            }
        } else {
            shown.tick.on = wishes.on.unwrap_or(false);
            let using = wishes.using.unwrap_or_default();
            shown.who = wishes.who.unwrap_or_else(|| Who::suggested(&using));
            if let Some(around) = around {
                shown.tick.note = format!(
                    "It is protected with {}. With a tick, it has a list of its own.",
                    in_words(around)
                );
                shown.thing = Some(around.to_owned());
            }
        }
        if !state.on {
            shown.tick.note = "Protection is turned off for all files.".into();
        } else if !state.trouble.is_empty() {
            shown.tick.note = state.trouble.clone();
        }
        shown
    }

    /// What **OK** sends.
    fn protection_wanted(&self, sheet: &Properties) -> Vec<Step> {
        let (Some(wishes), Some(state)) = (&sheet.protect, self.list()) else {
            return Vec::new();
        };
        let one = sheet
            .one()
            .map(|one| folder_id(self.home.path(), &one.path));
        let Some(Ok(id)) = one else {
            return Vec::new();
        };
        let shown = self.protects(sheet);
        let row = state.rows.iter().find(|row| row.id == id);
        match (row, shown.tick.on) {
            (Some(_), false) => vec![Step::Open { thing: id }],
            (Some(row), true) if wishes.who.is_some() => {
                shown.who.steps_from(&Who::of(row, &state.rules), &id)
            }
            (None, true) => vec![Step::Add {
                folder: id,
                programs: shown.who.programs(),
            }],
            _ => Vec::new(),
        }
    }

    pub(super) fn wants_protection(&self, sheet: &Properties) -> bool {
        !self.protection_wanted(sheet).is_empty()
    }

    pub(super) fn apply_protection(&mut self, key: &str) {
        let steps = self
            .sheet(key)
            .map(|sheet| self.protection_wanted(sheet))
            .unwrap_or_default();
        if !steps.is_empty() {
            self.ask(Ask::Protect(steps));
        }
    }

    /// The list has changed as somebody wanted, or not.
    pub(super) fn has_protected_it(&mut self, result: Result<(), Sentence>) {
        for sheet in self.sheets_mut() {
            if let Some(protect) = &mut sheet.protect {
                (protect.on, protect.who) = (None, None);
            }
        }
        if let Err(why) = result {
            let words = "The list of protected files stays as it was.".to_owned();
            self.sorry("Protected files", words, &why);
        }
    }

    /// The tab is in front for the first time.
    pub(super) fn look_who_uses(&mut self, key: &str) {
        let turn = self.turn();
        let Some(sheet) = self.sheet_mut(key).filter(|sheet| sheet.protect.is_none()) else {
            return;
        };
        sheet.protect = Some(Protect {
            turn,
            ..Protect::default()
        });
        let folder = sheet.one().map(|one| one.path.clone());
        if let Some(folder) = folder {
            self.ask(Ask::Using { folder, turn });
        }
    }

    pub(super) fn know_who_uses(&mut self, turn: u64, using: Vec<Seen>) {
        let mut all = self.sheets_mut().filter_map(|sheet| sheet.protect.as_mut());
        if let Some(protect) = all.find(|protect| protect.turn == turn) {
            protect.using = Some(using);
        }
    }

    pub(super) fn click_protect(&mut self, key: &str, id: &str) {
        let Some(shown) = self.sheet(key).map(|sheet| self.protects(sheet)) else {
            return;
        };
        if id == "properties.protect.list" {
            let page = shown.thing.as_deref().map(doma_protected_windows::address);
            let page = page.unwrap_or_else(|| doma_protected_windows::address(""));
            let page = page.trim_start_matches("doma:settings/");
            return self.ask(Ask::Settings(page.trim_end_matches('/').to_owned()));
        }
        if shown.gone.is_some() || shown.tick.fixed {
            return;
        }
        if id == "properties.protect.allow" {
            return self.pick_program(key);
        }
        let Some(protect) = self.sheet_mut(key).and_then(|own| own.protect.as_mut()) else {
            return;
        };
        if id == "properties.protect" {
            protect.on = Some(!shown.tick.on);
        } else if let Some(at) = id.strip_prefix("properties.protect.who.") {
            let mut who = shown.who;
            let at = at
                .parse()
                .ok()
                .and_then(|at: usize| who.choices.get_mut(at));
            if let Some(choice) = at {
                choice.on = !choice.on;
                protect.who = Some(who);
            }
        }
    }

    // The window with the programs.

    fn pick_program(&mut self, key: &str) {
        let one = self.sheet(key).and_then(|sheet| sheet.one());
        let Some(folder) = one.and_then(|one| self.id_of(&one.path).ok()) else {
            return;
        };
        let turn = self.turn();
        self.windows.push(Window {
            key: format!("pick-{turn}"),
            parent: Some(key.into()),
            what: Show::Pick(Box::new(Pick {
                sheet: key.into(),
                picker: Picker::new(&folder),
                apps: None,
            })),
        });
        self.ask(Ask::Programs);
    }

    pub fn pick(&self, key: &str) -> Option<&Pick> {
        match &self.window(key)?.what {
            Show::Pick(pick) => Some(pick),
            _ => None,
        }
    }

    pub fn pick_mut(&mut self, key: &str) -> Option<&mut Pick> {
        match &mut self.window_mut(key)?.what {
            Show::Pick(pick) => Some(pick),
            _ => None,
        }
    }

    pub(super) fn know_programs(&mut self, apps: Arc<Apps>) {
        for window in &mut self.windows {
            if let Show::Pick(pick) = &mut window.what {
                pick.apps = Some(apps.clone());
            }
        }
    }

    pub fn look_at_program(&mut self, key: &str, turn: u64, wanted: Wanted) {
        let window = key.to_owned();
        if let Some(apps) = self.pick(key).and_then(|pick| pick.apps.clone()) {
            self.ask(Ask::LookAt {
                window,
                turn,
                apps,
                wanted,
            });
        }
    }

    pub(super) fn looked_at(&mut self, key: &str, turn: u64, seen: Result<Seen, Sentence>) {
        if let Some(pick) = self.pick_mut(key) {
            pick.picker.has_seen(turn, seen);
        }
    }

    /// The program gets its tick on the tab, and counts with **OK**.
    pub fn take_program(&mut self, key: &str, seen: &Seen) {
        let Some(sheet) = self.pick(key).map(|pick| pick.sheet.clone()) else {
            return;
        };
        self.close(key);
        let Some(mut who) = self.sheet(&sheet).map(|own| self.protects(own).who) else {
            return;
        };
        who.add(seen);
        if let Some(protect) = self.sheet_mut(&sheet).and_then(|own| own.protect.as_mut()) {
            protect.who = Some(who);
            // Without the tick for the folder, this one would say nothing.
            protect.on = Some(true);
        }
    }
}
