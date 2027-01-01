//! One look, and what an answer does. The service saves each step that comes back before it does the next one.

use super::{
    Answer, Decision, FileNow, FirefoxNow, Memory, Plan, Question, Refused, Seen, Sight, Switches,
    VERSION, Which, marks, settings, steps,
};
use crate::key::{Key, Part};
use crate::value::{Known, apply, is_like, tidy};
use crate::words::{Names, Sentence, bookmark_questions, turning_on};

/// Compares everything and says what has to happen. Without news, nothing has to.
///
/// For a Firefox that isn't there yet, give it one with nothing in it: the [`plan`](Decision::plan) is everything that a new one gets.
pub fn look(memory: &Memory, sight: &Sight) -> Decision {
    decide(memory, sight, &Refused::default())
}

/// The owner has answered, or nobody has. `sight` is from after the answer: the file can be another one than the one that the question was about.
pub fn answered(memory: &Memory, sight: &Sight, question: &Question, answer: Answer) -> Decision {
    let mut memory = memory.clone();
    let mut back = Refused::default();
    if answer == Answer::Yes {
        agree(&mut memory, sight, question);
        return decide(&memory, sight, &back);
    }
    let of_now = |refused: &Refused| refused.sign_in == sight.sign_in;
    let mut refused = memory.refused.take().filter(of_now).unwrap_or_default();
    refused.sign_in = sight.sign_in.clone();
    refused.settings.extend(question.settings.clone());
    if question.bookmarks.is_some() {
        refused.bookmarks = question.bookmarks.clone();
    }
    refused.turns_on.settings |= question.turns_on.settings;
    refused.turns_on.bookmarks |= question.turns_on.bookmarks;
    memory.refused = Some(refused);
    if answer == Answer::No {
        back.settings = question.settings.clone();
        back.bookmarks = question.bookmarks.clone();
    }
    decide(&memory, sight, &back)
}

/// Exactly what was shown, and only if the file still says it.
fn agree(memory: &mut Memory, sight: &Sight, question: &Question) {
    if let FileNow::Says { what, .. } = &sight.settings {
        let mut agreed = question.settings.clone();
        agreed.retain(|key, wish| {
            !what.unknown.has(key) && is_like(what.settings.get(key), wish.as_ref())
        });
        apply(&mut memory.agreed, &agreed);
        tidy(&mut memory.agreed);
    }
    if let FileNow::Says { what, .. } = &sight.bookmarks
        && let Some(shown) = &question.bookmarks
        && shown.is_like(what)
    {
        memory.agreed_bookmarks = Some(what.clone());
        // Another wish is another try.
        let imports = memory.seen.values_mut();
        for import in imports.filter_map(|seen| seen.import.as_mut()) {
            import.rounds = 0;
        }
    }
    memory.switches.settings |= question.turns_on.settings;
    memory.switches.bookmarks |= question.turns_on.bookmarks;
}

/// What is on now. One that somebody has just turned on waits for an answer.
fn switches(memory: &mut Memory, sight: &Sight) -> (Switches, Which) {
    let (wanted, had) = (sight.switches, memory.switches);
    let is_on = Switches {
        settings: wanted.settings && had.settings,
        bookmarks: wanted.bookmarks && had.bookmarks,
    };
    memory.switches = is_on;
    let refused = memory.refused.as_ref();
    let refused = refused.map_or(Which::default(), |refused| refused.turns_on);
    let asks = Which {
        settings: wanted.settings && !had.settings && !refused.settings,
        bookmarks: wanted.bookmarks && !had.bookmarks && !refused.bookmarks,
    };
    (is_on, asks)
}

fn decide(memory: &Memory, sight: &Sight, back: &Refused) -> Decision {
    if memory.version > VERSION {
        return Decision {
            first: memory.clone(),
            then: memory.clone(),
            ..Decision::default()
        };
    }
    let old = memory;
    let mut memory = memory.clone();
    memory.version = VERSION;
    memory.refused = memory
        .refused
        .filter(|refused| refused.sign_in == sight.sign_in);
    let (is_on, turns_on) = switches(&mut memory, sight);

    let before = sight.firefox.as_ref().map(|now| {
        let seen = memory.seen.get(&now.folder);
        seen.cloned().unwrap_or_default()
    });
    // Somebody has to end that step first. Until then, half of it looks like clicks.
    let is_whole = before.as_ref().is_none_or(|seen| seen.step.is_none());
    let now = sight.firefox.as_ref().filter(|_| is_whole);
    let mut seen = before.clone().unwrap_or_default();
    let without = now.and_then(|now| without_the_gone(&mut seen, now));
    let now = without.as_ref().or(now);
    let mut says = Vec::new();

    let marked = match is_on.bookmarks {
        true => {
            let back = back.bookmarks.as_ref();
            marks::settle(&mut memory, &mut seen, now, sight, back, &mut says)
        }
        false => marks::Marked {
            plan: now.map_or_else(Default::default, |now| {
                marks::leave(&mut seen, now, sight.is_visit, &mut says)
            }),
            ..Default::default()
        },
    };
    let settled = match is_on.settings {
        true => {
            let back = &back.settings;
            settings::settle(&mut memory, &mut seen, now, sight, back, &mut says)
        }
        false => settings::Settled::default(),
    };

    let mut plan = settled.plan;
    plan.bookmarks = marked.plan.bookmarks;
    plan.ends_import = marked.plan.ends_import;
    if let Some(now) = now {
        if seen.done == Some(steps::mark(&plan, now.start)) {
            plan = Plan::default();
        }
        if is_on.settings {
            let unknown = now.known.unknown.parts.iter();
            says.extend(unknown.map(|part| Sentence::Unreadable(*part)));
        }
        if settled.is_compared {
            remember(&mut seen, now);
        }
        seen.files.extend(now.files.clone());
        // Two lines of Doma's own that have to go are nobody's business.
        let has_wish = !plan.changes.is_empty() || plan.bookmarks.is_some();
        if now.is_running && has_wish {
            says.push(Sentence::Waits);
        }
    }
    let mut unique = Vec::new();
    for one in says {
        if !unique.contains(&one) {
            unique.push(one);
        }
    }

    let mut then = memory;
    if let Some(now) = now {
        then.seen.insert(now.folder.clone(), seen);
    }
    let first = Memory {
        version: then.version,
        settings_texts: then.settings_texts.clone(),
        bookmark_texts: then.bookmark_texts.clone(),
        refused: then.refused.clone(),
        switches: then.switches,
        ..old.clone()
    };
    let extensions = settled.question.keys().filter_map(|key| match key {
        Key::Extension(id) => Some(id.clone()),
        _ => None,
    });
    let question = Question {
        extensions: extensions.collect(),
        settings: settled.question,
        bookmarks: marked.question,
        turns_on,
    };
    Decision {
        first,
        settings: settled.changes,
        bookmarks: marked.tree,
        commits_itself: Which {
            settings: settled.commits_itself,
            bookmarks: marked.commits_itself,
        },
        is_agreed: Which {
            settings: settled.is_agreed,
            bookmarks: marked.is_agreed,
        },
        then,
        question: (question != Question::default()).then_some(question),
        plan: Some(plan).filter(|plan| !plan.is_empty()),
        says: unique,
    }
}

/// A file that was there at a look before and isn't any more: nobody has clicked everything away that was in it, so nobody can say what Firefox has
/// there. Once it is there again, Firefox can have made it anew, so that is a first contact. `None`: all of them are there.
fn without_the_gone(seen: &mut Seen, now: &FirefoxNow) -> Option<FirefoxNow> {
    use Part::{Containers, Extensions, Kinds, MenuBar, Search, Sites, Theme, Zoom};
    const FILES: [(&str, &[Part]); 10] = [
        ("prefs.js", &Part::SETTINGS),
        ("extensions.json", &[Extensions, Theme]),
        ("extension-preferences.json", &[Extensions]),
        ("extension-settings.json", &[Extensions]),
        ("search.json.mozlz4", &[Search]),
        ("containers.json", &[Containers]),
        ("handlers.json", &[Kinds]),
        ("xulstore.json", &[MenuBar]),
        ("permissions.sqlite", &[Sites]),
        ("content-prefs.sqlite", &[Zoom]),
    ];
    let is_gone = |file: &str| seen.files.contains_key(file) && !now.files.contains_key(file);
    let gone: Vec<_> = FILES.iter().filter(|(file, _)| is_gone(file)).collect();
    if gone.is_empty() {
        return None;
    }
    let mut now = now.clone();
    for (file, parts) in gone {
        now.known.unknown.parts.extend(*parts);
        seen.unseen.parts.extend(*parts);
        if *file == "prefs.js" {
            // It also says what Firefox Sync takes along, and whether an import waits.
            now.facts = seen.facts.clone();
            now.bookmarks = None;
        } else if file.starts_with("extension") {
            let controlled = seen.facts.controlled.clone();
            now.known.unknown.keys.extend(controlled.keys().cloned());
            now.facts.controlled = controlled;
        }
    }
    let Known { settings, unknown } = &mut now.known;
    settings.retain(|key, _| !unknown.has(key));
    Some(now)
}

fn remember(seen: &mut Seen, now: &FirefoxNow) {
    let mut facts = now.facts.clone();
    // If a file can't be read, the last one still counts.
    facts.migration = facts.migration.or(seen.facts.migration);
    facts.last_container = facts.last_container.or(seen.facts.last_container);
    seen.facts = facts;
}

impl Decision {
    /// Call this with the checksum of the new `firefox.toml` before anything is saved.
    pub fn wrote_settings(&mut self, checksum: &str) {
        if self.is_agreed.settings {
            self.first.settings_texts.learn(checksum.into());
            self.then.settings_texts.learn(checksum.into());
        }
    }

    /// The same for `firefox-bookmarks.toml`.
    pub fn wrote_bookmarks(&mut self, checksum: &str) {
        if self.is_agreed.bookmarks {
            self.first.bookmark_texts.learn(checksum.into());
            self.then.bookmark_texts.learn(checksum.into());
        }
    }
}

impl Question {
    /// What stands in it, one line for each thing. `memory` is [`Decision::then`], and `names` knows what addons.mozilla.org calls the
    /// [extensions](Question::extensions).
    pub fn lines(&self, memory: &Memory, names: Names<'_>) -> Vec<String> {
        let mut lines = turning_on(self.turns_on);
        for one in crate::openings(&memory.agreed, &self.settings, names) {
            lines.extend(one.lines);
        }
        if let Some(tree) = &self.bookmarks {
            let nothing = crate::Tree::default();
            let agreed = memory.agreed_bookmarks.as_ref().unwrap_or(&nothing);
            let mut steps = crate::steps(agreed, tree);
            // Nobody reads the bookmarks of an open Firefox, so the owner can have many that nobody has seen yet.
            let is_of_now = |folder: &String| {
                let chosen = memory.firefox.as_ref();
                chosen.is_none_or(|chosen| chosen.folder == *folder)
            };
            let mut seen = memory.seen.iter().filter(|(folder, _)| is_of_now(folder));
            steps.is_first &= seen.all(|(_, seen)| seen.bookmarks.is_some());
            lines.extend(bookmark_questions(&steps));
        }
        lines
    }
}
