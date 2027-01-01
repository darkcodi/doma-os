//! `firefox.toml` and what somebody has clicked in Firefox: everything but the bookmarks.
//!
//! 1. What the file says and nobody has agreed to yet, `W` against `A`. What opens something waits for a question.
//! 2. What somebody has clicked, `F` against `C`. It counts, and goes into the file. **A click always wins.**
//! 3. What Firefox doesn't have yet, `A` against `C`. It goes there once Firefox is closed.

use super::{
    Failed, FileNow, FirefoxNow, Memory, Plan, Seen, Sight, Visit, containers, is_same_order,
};
use crate::key::{Key, Part};
use crate::list;
use crate::opens::{much_is_gone, openings, opens};
use crate::value::{
    Changes, Extension, ExtensionKind, Known, Settings, Unknown, Value, apply, changes, is_like,
    tidy,
};
use crate::words::{Sentence, engine_name};
use std::collections::BTreeSet;

/// What comes of it.
#[derive(Default)]
pub(super) struct Settled {
    /// For the file.
    pub changes: Changes,
    pub commits_itself: bool,
    /// Everything in the new text counts.
    pub is_agreed: bool,
    pub question: Changes,
    pub plan: Plan,
    /// The file can be read, so all of Firefox was compared.
    pub is_compared: bool,
}

/// `back` is what somebody has just said no to.
pub(super) fn settle(
    memory: &mut Memory,
    seen: &mut Seen,
    now: Option<&FirefoxNow>,
    sight: &Sight,
    back: &Changes,
    says: &mut Vec<Sentence>,
) -> Settled {
    let nothing = Known::default();
    let (file, is_in_a_version, is_clear) = match &sight.settings {
        FileNow::Broken => return Settled::default(),
        FileNow::Silent => (&nothing, false, true),
        FileNow::Says {
            what,
            is_in_a_version,
            is_whole,
            ..
        } => {
            let is_clear = *is_whole && what.unknown == Unknown::default();
            (what, *is_in_a_version, is_clear)
        }
    };
    let returned = visits(memory, sight.is_visit);
    let found = now.map(|now| &now.known.settings);
    real_kinds(&mut memory.agreed, [found, seen.settings.as_ref(), None]);
    let mut pending = Changes::new();
    let mut is_all = true;
    if let FileNow::Says { checksum, .. } = &sight.settings {
        let mut wanted = changes(&memory.agreed, &file.settings);
        wanted.retain(|key, _| !file.unknown.has(key));
        let all = wanted.len();
        if sight.is_visit {
            let sync = now.map_or(seen.facts.sync, |now| now.facts.sync);
            wanted.retain(|key, _| !stays_on_a_visit(key, sync.extensions));
        }
        is_all = wanted.len() == all;
        if !memory.settings_texts.knows(checksum) {
            let asked = asks(&memory.agreed, &wanted);
            (pending, wanted) = wanted.into_iter().partition(|(key, _)| asked.contains(key));
        }
        let before = memory.agreed.clone();
        apply(&mut memory.agreed, &wanted);
        let kinds = [found, seen.settings.as_ref(), Some(&before)];
        real_kinds(&mut memory.agreed, kinds);
        tidy(&mut memory.agreed);
    }
    memory.last_container = containers::last(&memory.agreed).max(memory.last_container);
    let had_nothing = pending.is_empty();

    let clicks = match now {
        Some(now) => {
            let mut look = Clicks::default();
            look.find(memory, seen, now, sight, (file, &pending), returned);
            look
        }
        None => Clicks::default(),
    };
    if let Some(visit) = &mut memory.visit {
        let changed = changes(&visit.agreed, &memory.agreed);
        visit.changed.extend(changed.into_keys());
        visit.clicked.extend(clicks.waiting.iter().cloned());
    }

    // A click can have settled it.
    let left = changes(&memory.agreed, &file.settings);
    pending.retain(|key, wish| {
        let is_back = back
            .get(key)
            .is_some_and(|refused| is_like(refused.as_ref(), wish.as_ref()));
        left.contains_key(key) && !clicks.touched.contains(key) && !is_back
    });
    let refused = memory.refused.as_ref().map(|refused| &refused.settings);
    let is_refused = |(key, wish): &(&Key, &Option<Value>)| {
        let refused = refused.and_then(|refused| refused.get(key));
        refused.is_some_and(|refused| is_like(refused.as_ref(), wish.as_ref()))
    };
    let question = pending.iter().filter(|one| !is_refused(one));
    let question = question.map(|(key, wish)| (key.clone(), wish.clone()));
    let mut question: Changes = question.collect();
    // Without what was refused, the rest can be few enough to need no question of its own, and then it would have no line.
    let asked = asks(&memory.agreed, &question);
    question.retain(|key, _| asked.contains(key));

    let mut new = memory.agreed.clone();
    apply(&mut new, &pending);
    let mut for_file = changes(&file.settings, &new);
    for_file.retain(|key, _| !file.unknown.has(key) || clicks.touched.contains(key));
    // Only a container that the file has in a line that doesn't count is somewhere else.
    if !for_file.keys().any(|key| matches!(key, Key::Container(_)))
        && !clicks.touched.contains(&Key::ContainerOrder)
        && file
            .unknown
            .keys
            .iter()
            .any(|key| key.part() == Part::Containers)
    {
        for_file.remove(&Key::ContainerOrder);
    }
    let is_settled = pending.is_empty() && for_file.is_empty();
    if sight.is_visit {
        for_file.clear();
    }
    if let FileNow::Says { checksum, .. } = &sight.settings
        && is_clear
        && is_all
        && (had_nothing || is_settled)
        && !memory.settings_texts.knows(checksum)
    {
        memory.settings_texts.learn(checksum.clone());
    }
    let plan = now.map(|now| wishes(memory, seen, now, sight, &clicks.waiting, says));
    Settled {
        commits_itself: is_in_a_version
            && !for_file.is_empty()
            && !clicks.is_first
            && !clicks.is_much
            && back.is_empty(),
        is_agreed: pending.is_empty() && is_clear,
        changes: for_file,
        question,
        plan: plan.unwrap_or_default(),
        is_compared: true,
    }
}

/// What an extension is, only Firefox knows: a file can call a blocker a theme, which goes without a question. The first of these that has it says it.
fn real_kinds(agreed: &mut Settings, from: [Option<&Settings>; 3]) {
    for (key, value) in agreed {
        let Value::Extension(one) = value else {
            continue;
        };
        let mut from = from.iter().flatten();
        if let Some(Value::Extension(real)) = from.find_map(|settings| settings.get(key)) {
            one.kind = real.kind;
        }
    }
}

/// Begins a visit or ends it. At the end comes back what counted before, and what counted during it.
fn visits(memory: &mut Memory, is_visit: bool) -> Option<(Visit, Settings)> {
    match (is_visit, &memory.visit) {
        (true, None) => {
            memory.visit = Some(Visit {
                agreed: memory.agreed.clone(),
                ..Visit::default()
            });
            None
        }
        (false, Some(_)) => {
            let visit = memory.visit.take()?;
            let shown = std::mem::replace(&mut memory.agreed, visit.agreed.clone());
            Some((visit, shown))
        }
        _ => None,
    }
}

/// Turning containers off deletes the cookies of all of them in an open Firefox, and what Firefox Sync takes along would change on other computers.
fn stays_on_a_visit(key: &Key, syncs_extensions: bool) -> bool {
    match key {
        Key::Preference(name) => name == list::USE_CONTAINERS,
        Key::Extension(_) | Key::Theme => syncs_extensions,
        _ => false,
    }
}

/// Everything that has to be asked about, with what says nothing without it.
fn asks(agreed: &Settings, wanted: &Changes) -> BTreeSet<Key> {
    let openings = openings(agreed, wanted, &|_| None);
    let mut keys: BTreeSet<Key> = openings.into_iter().flat_map(|one| one.keys).collect();
    let goes_along = |key: &Key, wish: &Option<Value>| match (key, wish) {
        (Key::Preference(_), _) if group(key).is_some() => {
            keys.contains(&Key::preference(list::CATEGORY))
        }
        (Key::Preference(name), _) if name == list::DOWNLOAD_PLACE => {
            keys.contains(&Key::preference(list::DOWNLOAD_FOLDER))
        }
        (Key::Theme, Some(Value::Text(id))) => keys.contains(&Key::Extension(id.clone())),
        (Key::EngineOrder, Some(Value::List(order))) => order
            .iter()
            .any(|id| keys.contains(&Key::Engine(id.clone()))),
        (Key::ContainerOrder, _) => keys.iter().any(|key| key.part() == Part::Containers),
        _ => false,
    };
    let along = wanted.iter().filter(|(key, wish)| goes_along(key, wish));
    let along: Vec<Key> = along.map(|(key, _)| key.clone()).collect();
    keys.extend(along);
    keys
}

/// Keys that only mean something together, so a click on one of them is one on all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    /// A button that goes from one row to the other is in both, or in none, if somebody takes only one of the rows.
    Toolbar,
    /// The parts of tracking protection count only while it is set to Custom.
    Tracking,
}

fn group(key: &Key) -> Option<Group> {
    match key {
        Key::Preference(name) => {
            let is_one =
                name == list::CATEGORY || list::find(name).is_some_and(|one| one.is_part());
            is_one.then_some(Group::Tracking)
        }
        key => (key.part() == Part::Toolbar).then_some(Group::Toolbar),
    }
}

fn is_off(extension: &Extension) -> bool {
    !extension.enabled || extension.kind == ExtensionKind::Theme
}

pub(super) fn put(settings: &mut Settings, key: &Key, value: Option<&Value>) {
    match value {
        Some(value) => _ = settings.insert(key.clone(), value.clone()),
        None => _ = settings.remove(key),
    }
}

/// What has happened in Firefox since the last look.
#[derive(Default)]
struct Clicks {
    /// What gets into the file, as the profile calls it.
    touched: BTreeSet<Key>,
    /// As Firefox calls it. During a visit, nothing is written into the profile.
    waiting: BTreeSet<Key>,
    /// Something is from a first contact.
    is_first: bool,
    /// So much is gone at once that somebody should see it.
    is_much: bool,
}

impl Clicks {
    fn find(
        &mut self,
        memory: &mut Memory,
        seen: &mut Seen,
        now: &FirefoxNow,
        sight: &Sight,
        file: (&Known, &Changes),
        returned: Option<(Visit, Settings)>,
    ) {
        let found = &now.known;
        let mut was = seen.settings.take().unwrap_or_else(|| {
            seen.unseen.parts = Part::SETTINGS.into();
            Settings::new()
        });
        if now.facts.last_container.is_some()
            && now.facts.last_container < seen.facts.last_container
        {
            // An older Firefox has made the file anew. All of their cookies are gone, too.
            seen.unseen.parts.insert(Part::Containers);
            seen.own_containers.clear();
            seen.numbers.clear();
            was.retain(|key, _| key.part() != Part::Containers);
        }
        arrivals(seen, now, &mut was);
        containers::sort(seen, &memory.agreed, &was);

        let mut news = changes(&was, &found.settings);
        orders(&mut news, &was, &found.settings);
        news.retain(|key, _| !found.unknown.has(key) && !seen.unseen.has(key));
        if let Some(before) = &seen.forgotten {
            // At a first contact the profile wins, but not over somebody who has taken a right away since.
            let taken = changes(before, &found.settings).into_iter();
            let taken = taken.filter(|(key, new)| {
                let is_first = seen.unseen.has(key) && !found.unknown.has(key);
                is_first && opens(key, new.as_ref(), memory.agreed.get(key))
            });
            news.extend(taken);
            self.is_first |= !news.is_empty();
        }
        let mut news = by_itself(news, memory, seen, now);
        if let Some(returned) = returned {
            for key in &returned.0.clicked {
                // A number that is gone means nothing any more.
                if !found.unknown.has(key) && !matches!(key, Key::Container(_)) {
                    let value = found.settings.get(key).cloned();
                    news.entry(key.clone()).or_insert(value);
                }
            }
            keep_today(&mut news, seen, &was, &memory.agreed, returned);
        }
        if sight.is_visit {
            self.waiting = news.into_keys().collect();
            // Doma doesn't write over it either, also if it is what it was.
            let before = memory.visit.iter().flat_map(|visit| &visit.clicked);
            self.waiting.extend(before.cloned());
        } else {
            let mut parts = Part::SETTINGS.into_iter();
            self.is_much = parts.any(|part| much_is_gone(&was, &news, part).is_some());
            self.take(memory, seen, &file.0.settings, &was, found, &news);
            self.first(memory, seen, file, &was, found);
            tidy(&mut memory.agreed);
        }

        let is_new = |key: &Key| {
            let waits = self.waiting.contains(key) || sight.is_visit && seen.unseen.has(key);
            !found.unknown.has(key) && !waits
        };
        was.retain(|key, _| !is_new(key));
        let there = found.settings.iter().filter(|(key, _)| is_new(key));
        was.extend(there.map(|(key, value)| (key.clone(), value.clone())));
        if !sight.is_visit {
            let before = std::mem::take(&mut seen.unseen);
            let keys = found.unknown.keys.iter().filter(|key| before.has(key));
            seen.unseen = Unknown {
                keys: keys.cloned().collect(),
                parts: before
                    .parts
                    .intersection(&found.unknown.parts)
                    .copied()
                    .collect(),
            };
            let still = before.keys.into_iter().filter(|key| found.unknown.has(key));
            seen.unseen.keys.extend(still);
            if seen.unseen == Unknown::default() {
                seen.forgotten = None;
            }
        }
        containers::sort(seen, &memory.agreed, &was);
        parked(seen, &memory.agreed, &was);
        seen.settings = Some(was);
    }

    /// Puts clicks into what counts.
    fn take(
        &mut self,
        memory: &mut Memory,
        seen: &mut Seen,
        file: &Settings,
        was: &Settings,
        found: &Known,
        news: &Changes,
    ) {
        let Memory {
            agreed,
            last_container: last,
            ..
        } = memory;
        let groups: BTreeSet<Group> = news.keys().filter_map(group).collect();
        let all: BTreeSet<Key> = agreed
            .keys()
            .chain(found.settings.keys())
            .cloned()
            .collect();
        for key in all {
            let is_one = group(&key).is_some_and(|group| groups.contains(&group));
            if is_one && !found.unknown.has(&key) {
                put(agreed, &key, found.settings.get(&key));
                self.touched.insert(key);
            }
        }
        for (key, new) in news.iter().filter(|(key, _)| group(key).is_none()) {
            let mut key = key.clone();
            match (&key, new) {
                (Key::Container(here), Some(value)) => {
                    let number =
                        containers::number_for(seen, agreed, file, was, *here, value, *last);
                    *last = number.max(*last);
                    key = Key::Container(number);
                    put(agreed, &key, Some(value));
                }
                (Key::Container(here), None) => {
                    let Some(number) = containers::in_profile(seen, *here) else {
                        continue;
                    };
                    key = Key::Container(number);
                    agreed.remove(&key);
                }
                // Once all of them have a number.
                (Key::ContainerOrder, _) => continue,
                (Key::EngineOrder, Some(Value::List(order))) => {
                    let order = with_others(order, agreed, &found.settings, was);
                    put(agreed, &key, Some(&Value::List(order)));
                }
                (Key::Theme, Some(Value::Text(id))) => {
                    put(agreed, &key, new.as_ref());
                    // It is wanted again, or a new installation wouldn't have it.
                    let extension = Key::Extension(id.clone());
                    if seen.parked.remove(id) {
                        put(agreed, &extension, found.settings.get(&extension));
                        self.touched.insert(extension);
                    }
                }
                _ => {
                    if let Key::Extension(id) = &key {
                        seen.parked.remove(id);
                    }
                    put(agreed, &key, new.as_ref());
                }
            }
            self.touched.insert(key);
        }
        if news.contains_key(&Key::ContainerOrder) {
            self.order(agreed, seen, found);
        }
    }

    fn order(&mut self, agreed: &mut Settings, seen: &Seen, found: &Known) {
        let order = containers::order_for_profile(seen, &found.settings);
        agreed.insert(Key::ContainerOrder, Value::Numbers(order));
        self.touched.insert(Key::ContainerOrder);
    }

    /// The first contact with a part of Firefox: the profile wins for whatever both have, and Firefox adds what only it has.
    fn first(
        &mut self,
        memory: &mut Memory,
        seen: &mut Seen,
        (file, pending): (&Known, &Changes),
        was: &Settings,
        found: &Known,
    ) {
        let Memory {
            agreed,
            last_container: last,
            ..
        } = memory;
        let groups: BTreeSet<Group> = agreed.keys().filter_map(group).collect();
        let had_order = agreed.contains_key(&Key::ContainerOrder);
        let unseen = seen.unseen.clone();
        for (key, value) in found.settings.iter().filter(|(key, _)| unseen.has(key)) {
            let mut key = key.clone();
            match &key {
                Key::Container(here) => {
                    let file = &file.settings;
                    let number =
                        containers::number_for(seen, agreed, file, was, *here, value, *last);
                    *last = number.max(*last);
                    key = Key::Container(number);
                }
                Key::ContainerOrder => continue,
                Key::Extension(id) if seen.parked.contains(id) => continue,
                _ => {}
            }
            let is_whole = group(&key).is_some_and(|group| groups.contains(&group));
            if is_whole {
                continue;
            }
            if agreed.contains_key(&key) {
                // The file has let it go, and that waits for an answer. But nothing goes out of a Firefox that nobody has seen.
                if pending.get(&key) == Some(&None) {
                    self.is_first = true;
                    self.touched.insert(key);
                }
                continue;
            }
            agreed.insert(key.clone(), value.clone());
            self.is_first = true;
            // The file has something else, and that waits for an answer.
            if !pending.contains_key(&key) && !file.unknown.has(&key) {
                self.touched.insert(key);
            }
        }
        let order = &Key::ContainerOrder;
        if !had_order && unseen.has(order) && found.settings.contains_key(order) {
            self.order(agreed, seen, found);
            self.is_first = true;
        }
    }
}

/// Extensions that Doma has put there. One that has arrived is as if Firefox had had it before, and one that has gone before that didn't work: its
/// file was damaged, or Firefox doesn't take it.
fn arrivals(seen: &mut Seen, now: &FirefoxNow, was: &mut Settings) {
    for (id, wish) in std::mem::take(&mut seen.arriving) {
        let key = Key::Extension(id.clone());
        let is_there = now.known.settings.contains_key(&key);
        if now.known.unknown.has(&key) || !is_there && now.facts.arriving.contains(&id) {
            seen.arriving.insert(id, wish);
            continue;
        }
        let wish = Value::Extension(wish);
        if is_there {
            was.insert(key, wish);
        } else {
            let failed = Failed {
                wish: Some(wish),
                start: now.start,
            };
            seen.failed.insert(key, failed);
        }
    }
}

/// A new engine at the end of its list isn't another order, a new container is none anywhere, and neither is one that is gone.
fn orders(news: &mut Changes, was: &Settings, found: &Settings) {
    let engines = |settings: &Settings| match settings.get(&Key::EngineOrder) {
        Some(Value::List(order)) => Some(order.clone()),
        _ => None,
    };
    if let (Some(old), Some(new)) = (engines(was), engines(found))
        && is_same_order(&old, &new)
    {
        news.remove(&Key::EngineOrder);
    }
    if news.keys().any(|key| key.part() == Part::Containers) {
        let [old, mut new] = [was, found].map(crate::containers_in_order);
        // During a visit, a new one isn't in the old list for a while, and others come behind it.
        new.retain(|here| old.contains(here));
        match is_same_order(&old, &new) {
            true => _ = news.remove(&Key::ContainerOrder),
            false => {
                let new = found.get(&Key::ContainerOrder).cloned();
                news.insert(Key::ContainerOrder, new);
            }
        }
    }
}

/// Takes out what nobody has clicked.
fn by_itself(news: Changes, memory: &Memory, seen: &mut Seen, now: &FirefoxNow) -> Changes {
    let was_updated = seen.facts.migration.is_some()
        && now.facts.migration.is_some()
        && now.facts.migration != seen.facts.migration;
    let mut clicks = Changes::new();
    for (key, new) in news {
        let is_rewritten = match &key {
            Key::Preference(name) => list::REWRITTEN_BY_UPDATES.contains(&name.as_str()),
            key => key.part() == Part::Toolbar,
        };
        let wish = memory.agreed.get(&key);
        if was_updated && is_rewritten {
            // Whatever it has made of it still means the same in this version. Writing the old one again could break that.
            if !is_like(wish, new.as_ref()) {
                seen.not_here.insert(key, wish.cloned());
            }
            continue;
        }
        if let Key::Extension(id) = &key
            && seen.parked.contains(id)
        {
            match &new {
                Some(Value::Extension(one)) if is_off(one) => continue,
                None => continue,
                _ => {}
            }
        }
        if key == Key::DefaultEngine
            && new.is_none()
            && seen.facts.controlled.contains_key(&key)
            && matches!(wish, Some(Value::Text(id)) if !now.facts.engines.contains(id))
        {
            // An extension had it and is off now. Only a click in Firefox can bring back an engine of the owner's own.
            continue;
        }
        if new.is_none() && seen.unstarted.contains_key(&key) {
            seen.unstarted.remove(&key);
            if wish.is_some() {
                seen.not_here.insert(key, wish.cloned());
            }
            continue;
        }
        clicks.insert(key, new);
    }
    let saved = |key: &Key| {
        // Firefox reads the value first and throws it away later.
        let file = match key.part() {
            Part::Search => "search.json.mozlz4",
            _ => "prefs.js",
        };
        let stamp = now.files.get(file);
        stamp.is_none() || stamp != seen.files.get(file)
    };
    let unknown = &now.known.unknown;
    seen.unstarted.retain(|key, start| {
        let is_through = *start != now.start && saved(key) && !unknown.has(key);
        !is_through && !clicks.contains_key(key)
    });
    clicks
}

/// The end of a visit. Whatever the visit has changed is as before, whatever Firefox has made of it in the meantime. If the owner has kept that
/// version, it is still the same and clicks count.
fn keep_today(
    news: &mut Changes,
    seen: &Seen,
    was: &Settings,
    agreed: &Settings,
    (visit, shown): (Visit, Settings),
) {
    let is_back = |key: &&Key| {
        let today = agreed.get(key);
        is_like(today, visit.agreed.get(key)) || !is_like(today, shown.get(key))
    };
    let back: BTreeSet<&Key> = visit.changed.iter().filter(is_back).collect();
    let groups: BTreeSet<Group> = back.iter().filter_map(|key| group(key)).collect();
    news.retain(|key, _| {
        let name = match key {
            // A new one is none of the profile, whatever its number is.
            Key::Container(here) if was.contains_key(key) => {
                containers::in_profile(seen, *here).map(Key::Container)
            }
            Key::Container(_) => None,
            key => Some(key.clone()),
        };
        let is_one = group(key).is_some_and(|group| groups.contains(&group));
        !is_one && name.is_none_or(|key| !back.contains(&key))
    });
}

/// Extensions that the profile doesn't have and that are off. **They are never taken out of Firefox,** because their data would go, too.
fn parked(seen: &mut Seen, agreed: &Settings, now: &Settings) {
    seen.parked.retain(|id| {
        let key = Key::Extension(id.clone());
        now.contains_key(&key) && !agreed.contains_key(&key)
    });
    for (key, value) in now {
        if let (Key::Extension(id), Value::Extension(one)) = (key, value)
            && is_off(one)
            && !agreed.contains_key(key)
        {
            seen.parked.insert(id.clone());
        }
    }
}

/// The order that somebody has made in Firefox, with the engines of the profile that this Firefox doesn't have, each behind the one before it.
fn with_others(order: &[String], agreed: &Settings, now: &Settings, was: &Settings) -> Vec<String> {
    let mut all = order.to_vec();
    let Some(Value::List(old)) = agreed.get(&Key::EngineOrder) else {
        return all;
    };
    let was_here = match was.get(&Key::EngineOrder) {
        Some(Value::List(order)) => order.as_slice(),
        _ => &[],
    };
    for (at, id) in old.iter().enumerate() {
        let key = Key::Engine(id.clone());
        // Somebody has removed it here.
        let is_gone = was_here.contains(id) || crate::is_uuid(id) && !agreed.contains_key(&key);
        if all.contains(id) || is_gone && !now.contains_key(&key) {
            continue;
        }
        let before = at.checked_sub(1).map(|before| &old[before]);
        let place = before.and_then(|before| all.iter().position(|one| one == before));
        all.insert(place.map_or(0, |place| place + 1), id.clone());
    }
    all
}

/// Everything that this Firefox doesn't have yet, `A` against `C`.
fn wishes(
    memory: &Memory,
    seen: &mut Seen,
    now: &FirefoxNow,
    sight: &Sight,
    waiting: &BTreeSet<Key>,
    says: &mut Vec<Sentence>,
) -> Plan {
    let agreed = &memory.agreed;
    let have = seen.settings.clone().unwrap_or_default();
    let (mut whole, mut numbers) = containers::target(seen, agreed, &have, now, waiting);
    let others = agreed
        .iter()
        .filter(|(key, _)| key.part() != Part::Containers);
    whole.extend(others.map(|(key, value)| (key.clone(), value.clone())));
    let keep = |whole: &mut Settings, key: &Key| put(whole, key, have.get(key));

    engines(&mut whole, agreed, &have, now, says);
    seen.failed.retain(|_, failed| failed.start == now.start);
    if let Some(Value::Text(id)) = whole.get(&Key::Theme)
        && have.get(&Key::Theme) != whole.get(&Key::Theme)
    {
        let extension = Key::Extension(id.clone());
        let is_wanted = agreed.contains_key(&extension);
        let comes_now =
            is_wanted && !seen.arriving.contains_key(id) && !seen.failed.contains_key(&extension);
        // Firefox has some of its own.
        if !id.ends_with("@mozilla.org") && !have.contains_key(&extension) && !comes_now {
            if !is_wanted {
                says.push(Sentence::NotHere(Key::Theme));
            }
            keep(&mut whole, &Key::Theme);
        }
    }

    let mut park = BTreeSet::new();
    for (key, value) in &have {
        if let (Key::Extension(id), Value::Extension(one)) = (key, value)
            && !agreed.contains_key(key)
        {
            let mut off = one.clone();
            off.enabled = one.kind == ExtensionKind::Theme;
            whole.insert(key.clone(), Value::Extension(off));
            if !is_off(one) {
                park.insert(id.clone());
            }
        }
    }
    seen.not_here
        .retain(|key, wish| is_like(agreed.get(key), wish.as_ref()));
    for (key, wish) in &seen.not_here {
        keep(&mut whole, key);
        if wish.is_some() && !have.contains_key(key) {
            says.push(Sentence::NotHere(key.clone()));
        }
    }
    let all: BTreeSet<Key> = have.keys().chain(whole.keys()).cloned().collect();
    for key in all {
        let stays = now.known.unknown.has(&key) || waiting.contains(&key);
        if stays || sight.is_visit && seen.unseen.has(&key) {
            keep(&mut whole, &key);
            if let Key::Extension(id) = &key {
                park.remove(id);
            }
        }
    }

    let mut changes = changes(&have, &whole);
    changes.extend(park.iter().map(|id| (Key::Extension(id.clone()), None)));
    changes.retain(|key, wish| match (key, wish) {
        (Key::Extension(id), Some(wish)) => seen
            .arriving
            .get(id)
            .is_none_or(|put| !Value::Extension(put.clone()).is_like(wish)),
        _ => true,
    });
    for id in seen.arriving.keys() {
        let key = Key::Extension(id.clone());
        if !agreed.contains_key(&key) && !now.known.unknown.has(&key) {
            changes.insert(key, None);
        }
    }
    // The same wish without another start would never end.
    seen.failed.retain(|key, failed| {
        let wish = changes.get(key);
        wish.is_some_and(|wish| is_like(wish.as_ref(), failed.wish.as_ref()))
    });
    for (key, failed) in &seen.failed {
        changes.remove(key);
        keep(&mut whole, key);
        if let Key::Extension(id) = key {
            park.remove(id);
            if let Some(Value::Extension(one)) = &failed.wish
                && !have.contains_key(key)
            {
                let name = if one.name.is_empty() { id } else { &one.name };
                says.push(Sentence::NoExtension(name.clone()));
            }
        }
    }
    if !changes.keys().any(|key| matches!(key, Key::Toolbar(_))) {
        changes.retain(|key, _| !key.is_aside());
    }
    numbers.retain(|_, here| changes.contains_key(&Key::Container(*here)));
    let is_missing = |id: &&String| {
        let key = Key::Extension((*id).clone());
        !now.known.settings.contains_key(&key) && !now.facts.arriving.contains(*id)
    };
    let coming = changes.iter().filter_map(|(key, wish)| match (key, wish) {
        (Key::Extension(id), Some(_)) => Some(id),
        _ => None,
    });
    Plan {
        get: coming.filter(is_missing).cloned().collect(),
        changes,
        whole,
        park,
        numbers,
        ..Plan::default()
    }
}

/// Which engines this Firefox can have, and their order.
fn engines(
    whole: &mut Settings,
    agreed: &Settings,
    have: &Settings,
    now: &FirefoxNow,
    says: &mut Vec<Sentence>,
) {
    let own = |settings: &Settings, id: &str| match settings.get(&Key::Engine(id.into())) {
        Some(Value::Engine(engine)) => engine.own.is_some(),
        _ => false,
    };
    let brings = |id: &str| now.facts.engines.contains(id);
    let is_known = !now.known.unknown.has(&Key::DefaultEngine);
    if let Some(Value::Text(id)) = agreed.get(&Key::DefaultEngine)
        && have.get(&Key::DefaultEngine) != agreed.get(&Key::DefaultEngine)
        && !brings(id)
    {
        // One that was never open doesn't say yet which ones it brings.
        let says_which = own(agreed, id) || !now.facts.engines.is_empty();
        if is_known && says_which {
            let engine = match agreed.get(&Key::Engine(id.clone())) {
                Some(Value::Engine(engine)) => Some(engine),
                _ => None,
            };
            says.push(match own(agreed, id) {
                true => Sentence::ChooseEngine(engine_name(id, engine)),
                false => Sentence::NotHere(Key::DefaultEngine),
            });
        }
        put(whole, &Key::DefaultEngine, have.get(&Key::DefaultEngine));
    }
    for (key, value) in agreed {
        if let (Key::Engine(id), Value::Engine(engine)) = (key, value)
            && engine.own.is_none()
            && !brings(id)
        {
            put(whole, key, have.get(key));
        }
    }
    let Some(Value::List(order)) = agreed.get(&Key::EngineOrder) else {
        return;
    };
    let there = |id: &&String| brings(id) || own(agreed, id) || own(have, id);
    let mut order: Vec<String> = order.iter().filter(there).cloned().collect();
    let has = match have.get(&Key::EngineOrder) {
        Some(Value::List(has)) => has.as_slice(),
        _ => &[],
    };
    // A new Firefox gives a place only to what somebody has put there, and everything without one comes behind it.
    let is_whole = order.iter().all(|id| has.contains(id));
    if order.is_empty() || is_whole && is_same_order(&order, has) {
        put(whole, &Key::EngineOrder, have.get(&Key::EngineOrder));
        return;
    }
    let more = has.iter().filter(|id| !order.contains(id));
    let more: Vec<String> = more.cloned().collect();
    order.extend(more);
    whole.insert(Key::EngineOrder, Value::List(order));
}
