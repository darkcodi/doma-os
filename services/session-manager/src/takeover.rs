//! Which app opens each kind of link and file, and when Doma has to ask before another one takes it over.
//!
//! These are the rules, without files and without a clock. [`run`] has both, and the window. What comes of it is in
//! `doma-mimeapps.list`, which counts before everything that an app can write or bring. So until somebody says yes, nothing changes.
//!
//! - **What opens a kind now** is the app in `[open-with]` of the profile, or else the one in [`State::opens`].
//! - **A kind without an app** stays without one. Whoever says that it can open it is in the list as removed.
//! - **[`State::knows`] has each pair of an app and a kind that is settled.** What isn't in there is new.

pub mod run;

use doma_bus::handler::{self, Kinds, List};
use doma_profile::is_file_kind;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const LINK: &str = "x-scheme-handler/";
/// Nobody reads more of them in a window. What is beyond that stays as it is.
pub const MOST: usize = 200;

fn is_link(kind: &str) -> bool {
    kind.starts_with(LINK)
}

/// An app that is installed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct App {
    pub name: String,
    /// A name, or the path of a file.
    pub icon: String,
    /// What it says that it can open.
    pub kinds: BTreeSet<String>,
    /// Menus don't show it: a helper.
    pub hidden: bool,
    /// A part of Doma.
    pub own: bool,
}

/// Everything as it is on the computer right now.
#[derive(Debug, Clone, Default)]
pub struct Look {
    pub apps: BTreeMap<String, App>,
    /// `[open-with]`
    pub profile: BTreeMap<String, String>,
    /// All lists, the most important first. The first two are Doma's own and `mimeapps.list` of the owner, also if they aren't there.
    pub lists: Vec<List>,
    /// Is another one as soon as somebody has written `mimeapps.list` again, also with the same words.
    pub stamp: String,
    /// The apps of the profile, and the ID of each that is there.
    pub setup: BTreeMap<String, Option<String>>,
}

impl Look {
    fn is_there(&self, app: &str) -> bool {
        self.apps.contains_key(app)
    }

    fn can(&self, app: &str, kind: &str) -> bool {
        self.apps
            .get(app)
            .is_some_and(|app| app.kinds.contains(kind))
    }

    /// Who gets a kind if nobody has chosen an app for it: what the lists say, the usual app, or the first that says it can.
    fn usual(&self, kind: &str, lists: &[List], may: impl Fn(&str) -> bool) -> Option<String> {
        let may = |id: &&str| self.is_there(id) && may(id);
        let listed = lists.iter().filter_map(|list| list.chosen.get(kind));
        let listed = listed.flatten().map(String::as_str).find(may);
        let first = || {
            let can = self.apps.iter().filter(|(_, app)| app.kinds.contains(kind));
            let can = can.filter(|(id, _)| may(&id.as_str()));
            can.min_by_key(|(_, app)| app.hidden).map(|(id, _)| &**id)
        };
        let found = listed
            .or_else(|| handler::usual(kind, |id| self.can(id, kind)).filter(may))
            .or_else(first);
        found.map(str::to_owned)
    }

    /// What `mimeapps.list` of the owner says, as far as an app is there that can open it.
    fn named(&self) -> BTreeMap<&str, &str> {
        let lines = self.lists.get(1).into_iter().flat_map(|list| &list.chosen);
        let named = lines.filter_map(|(kind, ids)| {
            let app = ids.iter().find(|id| self.is_there(id))?;
            self.can(app, kind).then_some((&**kind, &**app))
        });
        named.collect()
    }
}

/// What Doma remembers, in a file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct State {
    /// `false` if nobody has looked yet. Then everything is right as it is.
    begun: bool,
    /// Who opens each kind, without what the profile says.
    opens: BTreeMap<String, String>,
    /// `[open-with]` at the last look.
    chosen: BTreeMap<String, String>,
    /// Each app, and the kinds of it that are settled.
    knows: BTreeMap<String, BTreeSet<String>>,
    /// Nobody wants to be asked about these again.
    quiet: BTreeSet<String>,
    /// Apps that came with the setup of this computer and aren't there yet.
    awaited: BTreeSet<String>,
    /// The last `mimeapps.list`.
    stamp: String,
    lines: Kinds,
    /// Lines of it that somebody still has to answer.
    named: BTreeMap<String, String>,
}

/// An app that wants to open more than it does.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub app: String,
    pub name: String,
    pub icon: String,
    /// The kinds, and the name of the app that has each now. At most [`MOST`].
    pub kinds: Vec<(String, Option<String>)>,
    /// So many more aren't in there.
    pub more: usize,
}

impl State {
    /// Looks at what has changed, and returns what has to be asked.
    pub fn look(&mut self, now: &Look) -> Vec<Question> {
        if !self.begun {
            self.begin(now);
            return Vec::new();
        }
        self.without_a_choice(now);
        self.let_go(now);
        self.come_with_the_setup(now);
        self.read_lines(now);
        let mut wants: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for (kind, app) in &self.named {
            if let Some((id, _)) = now.apps.get_key_value(app) {
                wants.entry(id).or_default().insert(kind);
            }
        }
        let (mut settled, mut own) = (Vec::new(), Vec::new());
        for (id, app) in &now.apps {
            let known = self.knows.get(id);
            let is_known = |kind: &String| known.is_some_and(|known| known.contains(kind));
            for kind in app.kinds.iter().filter(|kind| !is_known(kind)) {
                let current = self.current(kind, now);
                let may_ask = !app.own && !self.quiet.contains(id);
                let asks = match known {
                    None => is_link(kind) || !app.hidden,
                    // An update. Nobody has to hear that an editor knows another kind of file.
                    Some(_) => is_link(kind) && current.is_none(),
                };
                if may_ask && asks && current.as_deref() != Some(id) {
                    wants.entry(id).or_default().insert(kind);
                } else {
                    settled.push((id, kind));
                }
                if current.is_none()
                    && let Some(doma) = now.usual(kind, &[], |id| now.apps[id].own)
                {
                    own.push((kind, doma));
                }
            }
            if known.is_none() && !wants.contains_key(&**id) {
                self.knows.insert(id.clone(), BTreeSet::new());
            }
        }
        // A new app stays new until somebody has answered.
        for (id, kind) in settled {
            if let Some(known) = self.knows.get_mut(id) {
                known.insert(kind.clone());
            }
        }
        // What Doma can open itself needs no question, and is there before anybody else.
        for (kind, app) in own {
            self.opens.entry(kind.clone()).or_insert(app);
        }
        let questions = wants.into_iter().filter_map(|(id, kinds)| {
            let question = self.question(id, kinds, now);
            (!question.kinds.is_empty()).then_some(question)
        });
        questions.collect()
    }

    /// The answer to a question, after the profile has what somebody has said yes to.
    pub fn answered(&mut self, question: &Question, now: &Look, quiet: bool) {
        // With those that didn't fit into the window.
        let kinds = now.apps.get(&question.app).map(|app| app.kinds.clone());
        let known = self.knows.entry(question.app.clone()).or_default();
        known.extend(kinds.unwrap_or_default());
        self.named.retain(|_, app| *app != question.app);
        if quiet {
            self.quiet.insert(question.app.clone());
        }
    }

    /// What belongs into Doma's own list.
    pub fn list(&self, now: &Look) -> List {
        let mut list = List::default();
        let mut kinds: BTreeSet<&String> = now.profile.keys().chain(self.opens.keys()).collect();
        let lines = now.lists.get(1).into_iter().flat_map(|list| &list.chosen);
        let claims = now.apps.iter().flat_map(|(id, app)| {
            let kinds = app.kinds.iter();
            kinds.map(move |kind| (kind, std::slice::from_ref(id)))
        });
        for (kind, apps) in claims.chain(lines.map(|(kind, apps)| (kind, &**apps))) {
            if !is_file_kind(kind) || self.current(kind, now).is_some() {
                continue;
            }
            let removed = list.removed.entry(kind.clone()).or_default();
            for app in apps {
                if !removed.contains(app) {
                    removed.push(app.clone());
                }
            }
        }
        kinds.retain(|kind| is_file_kind(kind));
        for kind in kinds {
            // An app of the profile may come back at any time.
            let mut apps: Vec<String> = now.profile.get(kind).cloned().into_iter().collect();
            apps.extend(self.current(kind, now).filter(|app| !apps.contains(app)));
            list.chosen.insert(kind.clone(), apps);
        }
        list
    }

    /// Who opens this kind now.
    fn current(&self, kind: &str, now: &Look) -> Option<String> {
        let chosen = now.profile.get(kind);
        if let Some(app) = chosen.filter(|app| now.is_there(app)) {
            return Some(app.clone());
        }
        let remembered = self.opens.get(kind).cloned();
        // The app that somebody has chosen is gone.
        remembered.or_else(|| chosen.and_then(|_| self.next(kind, now)))
    }

    /// Who comes after an app that is gone. What an app has written into `mimeapps.list` doesn't count, because it got a no.
    fn next(&self, kind: &str, now: &Look) -> Option<String> {
        let system = now.lists.get(2..).unwrap_or_default();
        now.usual(kind, system, |id| {
            let known = self.knows.get(id);
            now.apps[id].own || known.is_some_and(|known| known.contains(kind))
        })
    }

    /// The first look: all of it is right as it is.
    fn begin(&mut self, now: &Look) {
        let no = now.lists.first().map(|list| &list.removed);
        // Doma's list begins with what the profile says. Who had the kind before comes after that.
        let mut lists = now.lists.clone();
        if let Some(own) = lists.first_mut() {
            for (kind, app) in &now.profile {
                let apps = own.chosen.entry(kind.clone()).or_default();
                apps.retain(|one| one != app);
            }
        }
        let claimed = now.apps.values().flat_map(|app| &app.kinds);
        let listed = now.lists.iter().flat_map(|list| list.chosen.keys());
        for kind in claimed.chain(listed).filter(|kind| is_file_kind(kind)) {
            // If the file with the state is broken, Doma's list still has the last no.
            let no = no.and_then(|no| no.get(kind));
            let may = |id: &str| no.is_none_or(|no| !no.iter().any(|app| app == id));
            if !self.opens.contains_key(kind)
                && let Some(app) = now.usual(kind, &lists, may)
            {
                self.opens.insert(kind.clone(), app);
            }
        }
        let known = now
            .apps
            .iter()
            .map(|(id, app)| (id.clone(), app.kinds.clone()));
        self.knows = known.collect();
        let missing = now.setup.iter().filter(|(_, id)| id.is_none());
        self.awaited = missing.map(|(app, _)| app.clone()).collect();
        self.remember_lines(now);
        self.chosen.clone_from(&now.profile);
        self.begun = true;
    }

    /// A kind whose line has gone from the profile goes back to the app from before. If there was none, it stays with the one that
    /// somebody had chosen, because that got a yes, and nobody else did.
    fn without_a_choice(&mut self, now: &Look) {
        for (kind, app) in std::mem::replace(&mut self.chosen, now.profile.clone()) {
            if !now.profile.contains_key(&kind) && now.is_there(&app) {
                self.opens.entry(kind).or_insert(app);
            }
        }
    }

    /// An app that is gone, or that can't open a kind any more, makes room for the next one.
    fn let_go(&mut self, now: &Look) {
        let mut gone = BTreeSet::new();
        for (kind, app) in self.opens.clone() {
            // Somebody may have chosen one that doesn't say it can.
            let could = self.knows.get(&app).is_some_and(|all| all.contains(&kind));
            if now.can(&app, &kind) || now.is_there(&app) && !could {
                continue;
            }
            match self.next(&kind, now) {
                Some(next) => self.opens.insert(kind, next),
                None => self.opens.remove(&kind),
            };
            if !now.is_there(&app) {
                gone.insert(app);
            }
        }
        // If it comes back, it has to ask for what it had.
        self.knows.retain(|app, _| !gone.contains(app));
        self.named.retain(|_, app| now.is_there(app));
    }

    /// On a new computer, the apps of the setup can come after the first look. Nobody is asked about those either.
    fn come_with_the_setup(&mut self, now: &Look) {
        for name in self.awaited.clone() {
            let app = now.setup.get(&name);
            if let Some(None) = app {
                continue;
            }
            self.awaited.remove(&name);
            let Some(id) = app.cloned().flatten() else {
                continue;
            };
            let kinds = now.apps.get(&id).map(|app| app.kinds.clone());
            for kind in kinds.iter().flatten() {
                if self.current(kind, now).is_none() {
                    self.opens.insert(kind.clone(), id.clone());
                }
            }
            self.knows
                .entry(id)
                .or_default()
                .extend(kinds.into_iter().flatten());
        }
    }

    /// An app that has been written into `mimeapps.list` wants something, also if the same line was there before.
    fn read_lines(&mut self, now: &Look) {
        let named = now.named();
        if now.stamp != self.stamp {
            let empty = Kinds::new();
            let lines = now.lists.get(1).map_or(&empty, |list| &list.chosen);
            let is_new = |kind: &str| lines.get(kind) != self.lines.get(kind);
            let all = lines.keys().chain(self.lines.keys());
            let same_again = !all.into_iter().any(|kind| is_new(kind));
            let writers: BTreeSet<&str> = named
                .iter()
                .filter(|(kind, _)| same_again || is_new(kind))
                .map(|(_, app)| *app)
                .collect();
            for (kind, app) in named.iter().filter(|(_, app)| writers.contains(*app)) {
                self.named.insert((*kind).to_owned(), (*app).to_owned());
            }
            self.remember_lines(now);
        }
        let mut waiting = std::mem::take(&mut self.named);
        waiting.retain(|kind, app| {
            named.get(&**kind) == Some(&&**app)
                && self.current(kind, now).as_ref() != Some(app)
                && !now.apps[app].own
                && !self.quiet.contains(app)
        });
        self.named = waiting;
    }

    fn remember_lines(&mut self, now: &Look) {
        self.stamp.clone_from(&now.stamp);
        self.lines = now.lists.get(1).cloned().unwrap_or_default().chosen;
    }

    fn question(&self, id: &str, kinds: BTreeSet<&str>, now: &Look) -> Question {
        let called = |id: &str| {
            let name = now.apps.get(id).map_or(id, |app| &app.name);
            let mut others = now.apps.iter().filter(|(other, _)| *other != id);
            // Two that are called the same. One of them may want to be taken for the other.
            match others.any(|(_, app)| app.name.trim() == name.trim()) {
                true => format!("{name} ({id})"),
                false => name.to_owned(),
            }
        };
        let who = |kind: &str| {
            let is_text = handler::is_text(kind);
            let text = || self.current("text/plain", now).filter(|_| is_text);
            self.current(kind, now).or_else(text)
        };
        let mut kinds: Vec<&str> = kinds.into_iter().collect();
        kinds.retain(|kind| self.current(kind, now).as_deref() != Some(id));
        // What matters most comes first: the web, mail, other links, and then files.
        kinds.sort_by_key(|kind| match *kind {
            handler::WEB => 0,
            "x-scheme-handler/http" => 1,
            handler::MAIL => 2,
            kind if is_link(kind) => 3,
            _ => 4,
        });
        let more = kinds.len().saturating_sub(MOST);
        kinds.truncate(MOST);
        Question {
            app: id.to_owned(),
            name: called(id),
            icon: now.apps[id].icon.clone(),
            kinds: kinds
                .into_iter()
                .map(|kind| (kind.to_owned(), who(kind).map(|app| called(&app))))
                .collect(),
            more,
        }
    }
}

#[cfg(test)]
mod tests;
