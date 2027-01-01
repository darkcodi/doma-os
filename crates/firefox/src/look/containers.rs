//! Which container of the profile is which one in this Firefox. **The cookies hang on the number in Firefox,** and each Firefox gives out its own
//! numbers. So a container never takes over the number of another one, and none is ever taken out of Firefox: only **Remove** there does that.

use super::{FirefoxNow, Seen};
use crate::key::Key;
use crate::value::{Container, Settings, USUAL_CONTAINERS, Value, containers_in_order};
use std::collections::{BTreeMap, BTreeSet};

/// The first number that Firefox gives to a new one, less one.
const LAST_USUAL: u32 = 5;

/// The four that each Firefox comes with. They have the same number everywhere.
fn is_usual(number: u32) -> bool {
    USUAL_CONTAINERS.iter().any(|(usual, ..)| *usual == number)
}

/// All that somebody has made.
fn made(settings: &Settings) -> impl Iterator<Item = (u32, &Value)> {
    settings.iter().filter_map(|(key, value)| match key {
        Key::Container(number) if !is_usual(*number) => Some((*number, value)),
        _ => None,
    })
}

/// The highest number in there.
pub(super) fn last(settings: &Settings) -> u32 {
    let all = made(settings).map(|(number, _)| number);
    all.max().unwrap_or(LAST_USUAL)
}

fn has(settings: &Settings, number: u32) -> bool {
    settings.contains_key(&Key::Container(number))
}

fn name(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::Container(Container::Here { name, .. })) => Some(name),
        _ => None,
    }
}

fn name_of(settings: &Settings, number: u32) -> Option<&str> {
    name(settings.get(&Key::Container(number)))
}

/// The number here of one in the profile, whether it is here yet or not.
fn here(seen: &Seen, number: u32) -> u32 {
    seen.numbers.get(&number).copied().unwrap_or(number)
}

/// The number in the profile of one that is here. `None`: it isn't in the profile.
pub(super) fn in_profile(seen: &Seen, here: u32) -> Option<u32> {
    if is_usual(here) {
        return Some(here);
    }
    if seen.own_containers.contains_key(&here) {
        return None;
    }
    let other = seen.numbers.iter().find(|(_, number)| **number == here);
    // The one with this number in the profile has another one here.
    let is_elsewhere = seen.numbers.contains_key(&here);
    other
        .map(|(number, _)| *number)
        .or((!is_elsewhere).then_some(here))
}

/// Whether one of the profile is in this Firefox, which has `now`.
fn is_here(seen: &Seen, now: &Settings, number: u32) -> bool {
    let here = here(seen, number);
    has(now, here) && in_profile(seen, here) == Some(number)
}

fn connect(seen: &mut Seen, number: u32, here: u32) {
    seen.own_containers.remove(&here);
    match number == here {
        true => _ = seen.numbers.remove(&number),
        false => _ = seen.numbers.insert(number, here),
    }
}

/// Finds out again which is which after the profile has changed. One that is gone from it stays here, and one that comes back is the one with the same
/// name.
pub(super) fn sort(seen: &mut Seen, agreed: &Settings, now: &Settings) {
    seen.own_containers.retain(|here, _| has(now, *here));
    for (here, _) in made(now) {
        let number = in_profile(seen, here);
        if number.is_none_or(|number| !has(agreed, number)) {
            let number = number.unwrap_or(here);
            seen.own_containers.entry(here).or_insert(number);
        }
    }
    seen.numbers
        .retain(|number, here| has(now, *here) && has(agreed, *number));
    for (number, value) in made(agreed) {
        if is_here(seen, now, number) {
            continue;
        }
        let is_same = |(here, _): &(&u32, &u32)| {
            name(Some(value)).is_some() && name_of(now, **here) == name(Some(value))
        };
        // Two can have the same name.
        let same = seen.own_containers.iter().filter(is_same);
        let same = same.min_by_key(|(_, old)| **old != number);
        if let Some((same, _)) = same.map(|(here, old)| (*here, *old)) {
            connect(seen, number, same);
        }
    }
}

/// The number in the profile of one that somebody has made or changed in this Firefox. `was` is what Firefox had before, and `file` can have
/// numbers that nobody has agreed to yet.
pub(super) fn number_for(
    seen: &mut Seen,
    agreed: &Settings,
    file: &Settings,
    was: &Settings,
    here: u32,
    value: &Value,
    last: u32,
) -> u32 {
    let known = in_profile(seen, here).filter(|number| {
        // One that every Firefox has, one that was here before, or the same one that both sides have made. Nobody writes down the first kind as long
        // as it is as it comes.
        is_usual(here)
            || has(was, here)
            || *number != here
            || name_of(agreed, here) == name(Some(value))
    });
    if let Some(number) = known {
        return number;
    }
    let same = made(agreed).find(|(number, one)| {
        !is_here(seen, was, *number)
            && name(Some(one)).is_some()
            && name(Some(one)) == name(Some(value))
    });
    let is_taken = |number: u32| {
        has(agreed, number) || has(file, number) || seen.numbers.contains_key(&number)
    };
    // One that was in the profile gets its number back. A new one never gets one that the profile had for another one, or an earlier version would
    // take the two for the same.
    let old = seen.own_containers.get(&here).copied();
    let old = old.or(Some(here).filter(|here| *here > last));
    let number = match (same, old) {
        (Some((number, _)), _) => number,
        (None, Some(old)) if !is_taken(old) => old,
        _ => {
            let taken = made(agreed).chain(made(file)).map(|(number, _)| number);
            let others = seen.numbers.keys().copied().chain([last]);
            next(taken.chain(others))
        }
    };
    connect(seen, number, here);
    number
}

fn next(taken: impl Iterator<Item = u32>) -> u32 {
    taken.chain([LAST_USUAL]).max().unwrap_or_default() + 1
}

/// The order in Firefox, in the numbers of the profile and without those that aren't in it.
pub(super) fn order_for_profile(seen: &Seen, now: &Settings) -> Vec<u32> {
    let order = containers_in_order(now);
    order
        .into_iter()
        .filter_map(|here| in_profile(seen, here))
        .collect()
}

/// What this Firefox has to have, and the numbers that new ones get.
pub(super) fn target(
    seen: &Seen,
    agreed: &Settings,
    now: &Settings,
    firefox: &FirefoxNow,
    waiting: &BTreeSet<Key>,
) -> (Settings, BTreeMap<u32, u32>) {
    let mut target = Settings::new();
    let mut numbers = BTreeMap::new();
    for (key, value) in now {
        // Those that only this Firefox has.
        if let Key::Container(here) = key
            && !is_usual(*here)
            && seen.own_containers.contains_key(here)
        {
            target.insert(key.clone(), value.clone());
        }
    }
    for (number, ..) in USUAL_CONTAINERS {
        let key = Key::Container(number);
        let wanted = agreed.get(&key);
        let is_gone = |value: Option<&Value>| value == Some(&Value::Container(Container::Gone));
        // Its cookies are there.
        let stays = is_gone(wanted) && !is_gone(now.get(&key)) && firefox.start.is_some();
        if let Some(value) = if stays { now.get(&key) } else { wanted } {
            target.insert(key, value.clone());
        }
    }
    // Also one that somebody has made during a visit.
    let there = &firefox.known.settings;
    let mut used: BTreeSet<u32> = made(now).chain(made(there)).map(|(here, _)| here).collect();
    used.extend(waiting.iter().filter_map(|key| match key {
        Key::Container(here) => Some(*here),
        _ => None,
    }));
    let mut order = BTreeMap::new();
    for (number, value) in made(agreed) {
        let place = match is_here(seen, now, number) {
            true => here(seen, number),
            false => {
                let is_free = !used.contains(&number);
                let place = match is_free {
                    true => number,
                    false => {
                        // Another one that is still to come keeps its number.
                        let others = made(agreed).map(|(number, _)| number);
                        let others = others.filter(|number| !is_here(seen, now, *number));
                        let last = firefox.facts.last_container;
                        next(used.iter().copied().chain(last).chain(others))
                    }
                };
                if place != number {
                    numbers.insert(number, place);
                }
                used.insert(place);
                place
            }
        };
        order.insert(number, place);
        target.insert(Key::Container(place), value.clone());
    }

    // Somebody has removed it during a visit, and that waits.
    let is_there = |here: &u32| is_usual(*here) || !has(now, *here) || has(there, *here);
    let mut have = containers_in_order(now);
    have.retain(is_there);
    let wanted = containers_in_order(agreed).into_iter();
    let wanted = wanted.map(|number| order.get(&number).copied().unwrap_or(number));
    let wanted: Vec<u32> = wanted.filter(is_there).collect();
    let old = now.get(&Key::ContainerOrder);
    let mut new: Vec<u32> = wanted.clone();
    new.retain(|here| !have.contains(here));
    new.sort_unstable();
    // As it is if nobody says anything about the order.
    let mut all: Vec<u32> = have.iter().copied().chain(new).collect();
    if old.is_none() {
        all.sort_unstable();
    }
    let (theirs, own): (Vec<u32>, Vec<u32>) = all.iter().partition(|here| wanted.contains(here));
    if theirs == wanted {
        target.extend(old.map(|order| (Key::ContainerOrder, order.clone())));
    } else {
        let whole = wanted.into_iter().chain(own).collect();
        target.insert(Key::ContainerOrder, Value::Numbers(whole));
        crate::tidy(&mut target);
    }
    (target, numbers)
}
