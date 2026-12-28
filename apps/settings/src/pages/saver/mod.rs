//! The tab **Screen saver**: what shows when nobody is there, when it comes, and from when on the password is needed.
//!
//! One field for the time counts for both, plugged in and on battery. What the display and the computer do is set in Power
//! Options, and shows here only on the line of time.

pub mod photos;
pub mod times;

use super::appearance::{Gallery, Thumbnail};
use super::devices::system::System;
use super::scope::Scope;
use crate::chooser::{Chooser, Listed, Wanted};
use crate::desk::{Desk, Reach};
use crate::folders::Folders;
use crate::page::{Cx, Latest, Page, Watch};
use crate::service::Fault;
use crate::view;
use crate::view::saver::{PASSWORD, SHOWS, WAIT};
use doma_profile::{Change, Computers, Scene, Setup};
use doma_toolkit::{Event, View, ViewCx, WindowSpec};
use photos::Found;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use times::Times;

/// What can be different on one computer. Which photos show can't: they are the same on all of them.
const KEYS: &[&str] = &[
    "away.picture",
    "away.password",
    "away-on-battery.picture",
    "away-on-battery.password",
    "screen-saver.shows",
    "screen-saver.next-photo",
    "screen-saver.folders-below",
    "screen-saver.random",
];

/// For somebody who turns on again what was off when the window opened.
const FIRST_WAIT: u32 = 5;
const FIRST_PASSWORD: u32 = 10;

/// Nobody types any more. Most people don't leave a field when they are done with it, they wait for what happens.
const TYPED: Duration = Duration::from_secs(1);

/// Where most people have their photos.
const USUAL_PHOTOS: &str = "~/Pictures";

/// The times after which another photo comes, in seconds. Another one from the profile is in the list, too.
const EVERY: [u32; 5] = [10, 30, 60, 300, 3600];

pub enum Msg {
    /// Whether the computer has a battery.
    Battery(bool),
    /// A second has gone by since the number with this round was typed.
    Typed(u64),
    Found(u64, Found),
    Listed(Listed),
    /// The session manager has done what a button asks for, or not.
    Asked(Result<(), Fault>),
}

/// A number that is being typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Wait,
    Password,
}

/// The numbers in the fields while they aren't written yet.
#[derive(Debug, Clone, Copy, Default)]
struct Typed {
    wait: Option<u32>,
    password: Option<u32>,
    /// The wait from before the first number for the password. Whoever types 15 slowly has typed 1 first, and that takes the wait
    /// along only until the 5 is there.
    before: Option<u32>,
}

impl Typed {
    /// The password never comes before the picture: a longer wait moves it along, and an earlier password the wait.
    fn over(self, times: &mut Times) {
        if let Some(wait) = self.wait {
            times.picture = Some(wait);
            times.password = times.password.map(|password| password.max(wait));
        }
        if let Some(password) = self.password {
            times.password = self.password;
            let wait = |now: u32| now.max(self.before.unwrap_or(now)).min(password);
            times.picture = times.picture.map(wait);
        }
    }
}

/// What the small monitor shows.
#[derive(Debug)]
pub enum Glass<'a> {
    /// The desktop as it is, because nothing covers it.
    Desktop,
    Scene(Scene),
    Photo(&'a Thumbnail),
    /// The photos are being looked for.
    Nothing,
}

pub struct Saver {
    pub scope: Scope,
    folders: Folders,
    gallery: Arc<dyn Gallery>,
    system: Arc<dyn System>,
    /// `None` until the computer has said it.
    battery: Option<bool>,
    watch: Option<Watch>,
    typed: Typed,
    rounds: Latest,
    /// The time that comes back when the password is turned on again.
    password_before: Option<u32>,
    /// The window with the photos is open.
    in_photos: bool,
    /// The path in its field, while it isn't written yet, and why it can't be.
    typed_path: Option<String>,
    refused: Option<String>,
    chooser: Option<Chooser>,
    searches: Latest,
    /// What the photos were looked for with.
    searched: Option<(String, bool)>,
    found: Option<Found>,
}

impl Saver {
    pub fn new(folders: Folders, gallery: Arc<dyn Gallery>, system: Arc<dyn System>) -> Saver {
        Saver {
            scope: Scope::of_these(KEYS),
            folders,
            gallery,
            system,
            battery: None,
            watch: None,
            typed: Typed::default(),
            rounds: Latest::default(),
            password_before: None,
            in_photos: false,
            typed_path: None,
            refused: None,
            chooser: None,
            searches: Latest::default(),
            searched: None,
            found: None,
        }
    }

    // The times.

    /// The times in the profile, by their section. A computer without a battery only has the first one. Until it is known
    /// whether there is one, both count: the second does no harm.
    fn stored(&self, setup: &Setup) -> Vec<(&'static str, Times)> {
        let plugged_in = ("away", Times::plugged_in(&setup.away));
        let on_battery = ("away-on-battery", Times::on_battery(&setup.away_on_battery));
        let on_battery = (self.battery != Some(false)).then_some(on_battery);
        [plugged_in].into_iter().chain(on_battery).collect()
    }

    /// The sections that a change is for. What counts for all computers also counts for a laptop that runs from its battery, even if
    /// this one has none.
    fn meant(&self, desk: &Desk) -> &'static [&'static str] {
        let for_others = desk.several() && self.scope.reach(desk) == Reach::All;
        match self.battery != Some(false) || for_others {
            true => &["away", "away-on-battery"],
            false => &["away"],
        }
    }

    /// What happens when, with what is being typed: plugged in, and on battery if there is one.
    pub fn times(&self, desk: &Desk) -> Vec<Times> {
        let Some(setup) = desk.setup() else {
            return Vec::new();
        };
        let none = self.shows(desk) == Scene::None;
        let rows = match self.battery {
            Some(true) => 2,
            _ => 1,
        };
        let stored = self.stored(setup).into_iter().take(rows);
        stored
            .map(|(_, mut times)| {
                self.typed.over(&mut times);
                times.picture = times.picture.filter(|_| !none);
                times
            })
            .collect()
    }

    /// What is chosen in the list. If the picture never comes, that is none, whatever the profile has chosen.
    pub fn shows(&self, desk: &Desk) -> Scene {
        let Some(setup) = desk.setup() else {
            return Scene::default();
        };
        let mut stored = self.stored(setup).into_iter();
        match stored.any(|(_, times)| times.picture.is_some()) {
            true => setup.screen_saver.shows,
            false => Scene::None,
        }
    }

    /// The first number that one of the sections has. The two only differ if somebody has written that into the profile.
    fn first(&self, desk: &Desk, of: impl Fn(&Times) -> Option<u32>) -> Option<u32> {
        let stored = self.stored(desk.setup()?);
        stored.into_iter().find_map(|(_, mut times)| {
            self.typed.over(&mut times);
            of(&times)
        })
    }

    /// The number in the field **Wait**.
    pub fn wait(&self, desk: &Desk) -> u32 {
        self.first(desk, |times| times.picture)
            .unwrap_or(FIRST_WAIT)
    }

    /// The number in the field **Password after**. `None` if no password is ever needed.
    pub fn password(&self, desk: &Desk) -> Option<u32> {
        self.first(desk, |times| times.password)
    }

    /// The number that stands in that field while it is off.
    pub fn password_again(&self, desk: &Desk) -> u32 {
        let before = self.password_before.unwrap_or(FIRST_PASSWORD);
        match self.shows(desk) {
            Scene::None => before,
            _ => before.max(self.wait(desk)),
        }
    }

    /// A number was typed. It shows on the line of time at once, and counts as soon as nobody types any more.
    pub fn type_number(&mut self, field: Field, minutes: u32, cx: &mut Cx<Msg>) {
        match field {
            Field::Wait => self.typed.wait = Some(minutes),
            Field::Password => self.typed.password = Some(minutes),
        }
        cx.after(TYPED, Msg::Typed(self.rounds.next()));
    }

    /// `Esc` takes back what was typed.
    pub fn undo(&mut self, field: Field) {
        match field {
            Field::Wait => self.typed.wait = None,
            Field::Password => (self.typed.password, self.typed.before) = (None, None),
        }
    }

    pub fn is_typed(&self, field: Field) -> bool {
        match field {
            Field::Wait => self.typed.wait.is_some(),
            Field::Password => self.typed.password.is_some(),
        }
    }

    /// Writes what was typed. The keyboard may still be in the field, and the number go on.
    fn commit(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let typed = std::mem::take(&mut self.typed);
        let before = typed.before.unwrap_or_else(|| self.wait(desk));
        self.typed.before = typed.password.map(|_| before);
        self.write(desk, cx, Vec::new(), |times| typed.over(times));
    }

    /// The same, and the number is complete.
    pub fn finish(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.commit(desk, cx);
        self.typed.before = None;
    }

    /// Changes the times, for plugged in and on battery together, and whatever goes along with them.
    fn write(
        &self,
        desk: &Desk,
        cx: &mut Cx<Msg>,
        mut changes: Vec<Change>,
        change: impl Fn(&mut Times),
    ) {
        let Some(setup) = desk.setup() else { return };
        for section in self.meant(desk) {
            let before = match *section {
                "away" => Times::plugged_in(&setup.away),
                _ => Times::on_battery(&setup.away_on_battery),
            };
            let mut after = before;
            change(&mut after);
            let values = [
                ("picture", before.picture, after.picture),
                ("password", before.password, after.password),
            ];
            for (name, before, after) in values {
                if before != after {
                    let value = after.map_or("never".into(), Value::from);
                    changes.push(self.set(format!("{section}.{name}"), value, desk));
                }
            }
        }
        cx.apply(changes);
    }

    fn set(&self, key: impl Into<String>, value: impl Into<Value>, desk: &Desk) -> Change {
        Change::Set {
            key: key.into(),
            value: value.into(),
            computers: self.scope.computers(desk),
        }
    }

    /// Turns the password on or off.
    pub fn need_password(&mut self, on: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        self.finish(desk, cx);
        let now = self.password(desk);
        if on == now.is_some() {
            return;
        }
        let next = on.then(|| self.password_again(desk));
        self.password_before = now.or(self.password_before);
        self.write(desk, cx, Vec::new(), |times| times.password = next);
    }

    /// Chooses what shows.
    pub fn choose(&mut self, scene: Scene, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(setup) = desk.setup() else { return };
        if scene == self.shows(desk) {
            return;
        }
        let mut changes = Vec::new();
        if scene != setup.screen_saver.shows {
            let name = serde_json::to_value(scene).unwrap_or_default();
            changes.push(self.set("screen-saver.shows", name, desk));
        }
        if scene == Scene::Photos && setup.screen_saver.photos.is_none() {
            changes.push(all("screen-saver.photos", USUAL_PHOTOS.into()));
        }
        let from_none = self.shows(desk) == Scene::None;
        let never = from_none && setup.screen_saver.shows != Scene::None;
        self.write(desk, cx, changes, |times| {
            if !from_none {
                return;
            }
            if never {
                times.picture = Some(FIRST_WAIT);
            }
            // While nothing showed, the password could come earlier. It never gets later by itself.
            if let (Some(picture), Some(password)) = (&mut times.picture, times.password) {
                *picture = password.min(*picture);
            }
        });
    }

    /// The photos that the profile names.
    pub fn photos<'a>(&self, desk: &'a Desk) -> Option<&'a str> {
        desk.setup()?.screen_saver.photos.as_deref()
    }

    pub fn glass(&self, desk: &Desk) -> Glass<'_> {
        match self.shows(desk) {
            _ if desk.setup().is_none() => Glass::Nothing,
            Scene::None => Glass::Desktop,
            Scene::Photos => match &self.found {
                Some(Found::Photo { picture, .. }) => Glass::Photo(picture),
                None if self.photos(desk).is_some() => Glass::Nothing,
                // As on the lock screen.
                _ => Glass::Scene(Scene::Blue),
            },
            scene => Glass::Scene(scene),
        }
    }

    /// Why something else shows than the photos.
    pub fn missing(&self, desk: &Desk) -> Option<String> {
        if self.shows(desk) != Scene::Photos {
            return None;
        }
        let Some(photos) = self.photos(desk).map(photos::name) else {
            return Some("No photos are chosen, so plain blue shows.".into());
        };
        let why = match self.found.as_ref()? {
            Found::Photo { .. } => return None,
            Found::Gone => "isn't there",
            Found::Empty => "has no photos",
            Found::Broken => "can't be read",
        };
        Some(format!("“{photos}” {why}, so plain blue shows."))
    }

    /// Looks for the photos, if they are others than the last time.
    fn search(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let wanted = desk.setup().map(|setup| &setup.screen_saver);
        let wanted = wanted.filter(|saver| self.in_photos || saver.shows == Scene::Photos);
        let Some(wanted) = wanted else { return };
        let Some(photos) = wanted.photos.clone() else {
            self.searched = None;
            self.found = None;
            return self.searches.forget();
        };
        let now = Some((photos.clone(), wanted.folders_below));
        if self.searched == now {
            return;
        }
        self.searched = now;
        self.found = None;
        let (asked, below) = (self.searches.next(), wanted.folders_below);
        let (folders, gallery) = (self.folders.clone(), self.gallery.clone());
        cx.block(move || Msg::Found(asked, photos::find(&photos, below, &folders, &*gallery)));
    }

    // The window with the photos.

    /// **Settings…**
    pub fn open_photos(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.in_photos = true;
        self.search(desk, cx);
    }

    pub fn in_photos(&self) -> bool {
        self.in_photos
    }

    /// What stands in the field.
    pub fn path(&self, desk: &Desk) -> String {
        let now = || photos::short(self.photos(desk).unwrap_or_default()).to_owned();
        self.typed_path.clone().unwrap_or_else(now)
    }

    pub fn type_path(&mut self, path: &str) {
        self.typed_path = Some(path.to_owned());
        self.refused = None;
    }

    /// Writes the path that was typed. Returns whether nothing is left to correct.
    pub fn commit_path(&mut self, desk: &Desk, cx: &mut Cx<Msg>) -> bool {
        let Some(typed) = self.typed_path.clone() else {
            return true;
        };
        if typed.trim().is_empty() {
            self.typed_path = None;
            if self.photos(desk).is_some() {
                cx.apply(vec![Change::Unset {
                    key: "screen-saver.photos".into(),
                    computers: Computers::All,
                }]);
            }
            return true;
        }
        match photos::path(&typed, &self.folders) {
            Ok(path) => {
                self.typed_path = None;
                self.take(path, desk, cx);
                true
            }
            Err(why) => {
                self.refused = Some(why);
                false
            }
        }
    }

    fn take(&mut self, path: String, desk: &Desk, cx: &mut Cx<Msg>) {
        self.refused = None;
        if self.photos(desk) != Some(&path) {
            cx.apply(vec![all("screen-saver.photos", path.into())]);
        }
    }

    /// What is wrong with the path, or with what is there.
    pub fn trouble_with_photos(&self, desk: &Desk) -> Option<String> {
        self.refused.clone().or_else(|| self.missing(desk))
    }

    /// Whether the profile names a single picture, which nothing comes after.
    pub fn is_one_photo(&self, desk: &Desk) -> bool {
        matches!(self.found, Some(Found::Photo { alone: true, .. }))
            || self.photos(desk).is_some_and(photos::is_one)
    }

    /// The times in the list, and the one that is chosen.
    pub fn every(&self, desk: &Desk) -> (Vec<u32>, usize) {
        let now = desk.setup().map(|setup| setup.screen_saver.next_photo);
        let mut all = EVERY.to_vec();
        all.extend(now.filter(|now| !EVERY.contains(now)));
        all.sort_unstable();
        let at = all.iter().position(|every| Some(*every) == now);
        (all, at.unwrap_or_default())
    }

    pub fn set_every(&mut self, at: usize, desk: &Desk, cx: &mut Cx<Msg>) {
        let (all, now) = self.every(desk);
        if let Some(every) = all.get(at).filter(|_| at != now) {
            cx.apply(vec![self.set("screen-saver.next-photo", *every, desk)]);
        }
    }

    pub fn set_switch(&mut self, key: &str, on: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(vec![self.set(key, on, desk)]);
    }

    /// **Close** below the photos. It stays open while the path can't be used.
    pub fn close_photos(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if self.commit_path(desk, cx) {
            self.leave_photos();
        }
    }

    /// The box in its corner, and `Esc`.
    pub fn leave_photos(&mut self) {
        self.in_photos = false;
        self.typed_path = None;
        self.refused = None;
        self.chooser = None;
    }

    /// **Browse…**
    pub fn browse(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let now = self.photos(desk).map(|photos| {
            let place = self.folders.home.join(photos::short(photos));
            match photos::is_one(photos) {
                true => place.parent().map(Path::to_owned).unwrap_or(place),
                false => place,
            }
        });
        let usual = || self.folders.home.join(photos::short(USUAL_PHOTOS));
        let start = now.filter(|place| place.is_dir()).unwrap_or_else(usual);
        self.chooser = Some(Chooser::new(Wanted::Picture, start, cx, Msg::Listed));
    }

    pub fn chooser(&self) -> Option<&Chooser> {
        self.chooser.as_ref()
    }

    pub fn chooser_mut(&mut self) -> Option<&mut Chooser> {
        self.chooser.as_mut()
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    pub fn close_chooser(&mut self) {
        self.chooser = None;
    }

    pub fn up(&mut self, cx: &mut Cx<Msg>) {
        if let Some(chooser) = &mut self.chooser {
            chooser.up(cx, Msg::Listed);
        }
    }

    /// Opens a folder of the chooser, or takes a picture.
    pub fn pick(&mut self, path: &Path, desk: &Desk, cx: &mut Cx<Msg>) {
        let chosen = self.chooser.as_mut();
        if let Some(file) = chosen.and_then(|chooser| chooser.choose(path, cx, Msg::Listed)) {
            self.pick_this(&file, desk, cx);
        }
    }

    /// **Use this folder**.
    pub fn pick_folder(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if let Some(folder) = self.chooser.as_ref().map(|c| c.folder().to_owned()) {
            self.pick_this(&folder, desk, cx);
        }
    }

    fn pick_this(&mut self, path: &Path, desk: &Desk, cx: &mut Cx<Msg>) {
        self.chooser = None;
        self.typed_path = None;
        match photos::path(&path.to_string_lossy(), &self.folders) {
            Ok(path) => self.take(path, desk, cx),
            Err(why) => self.refused = Some(why),
        }
    }

    // The buttons.

    /// **Preview**: the picture on the whole screen, until somebody touches the computer.
    pub fn preview(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let answer = desk.service().preview_screen_saver();
        cx.ask(async move { Msg::Asked(answer.await) });
    }

    pub fn lock(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let answer = desk.service().lock();
        cx.ask(async move { Msg::Asked(answer.await) });
    }

    /// **Changes here count**.
    pub fn choose_reach(&mut self, reach: Reach, desk: &Desk, cx: &mut Cx<Msg>) {
        if reach == self.scope.reach(desk) {
            return;
        }
        match reach {
            Reach::Here => self.scope.only_here(),
            Reach::All => {
                let setup = desk.setup().map(serde_json::to_value);
                let setup = setup.and_then(Result::ok).unwrap_or_default();
                let now = |section: &str, name: &str| setup.get(section)?.get(name).cloned();
                // Without a battery, this computer has nothing of its own for one, and the others need it.
                let is_missing = |name: &&str| {
                    self.battery == Some(false) && desk.is_own(&format!("away.{name}"))
                };
                let on_battery = ["picture", "password"].into_iter().filter(is_missing);
                let on_battery = on_battery.filter_map(|name| {
                    Some(all(&format!("away-on-battery.{name}"), now("away", name)?))
                });
                let on_battery: Vec<Change> = on_battery.collect();
                self.scope.for_all(desk, cx, |key| {
                    let (section, name) = key.split_once('.')?;
                    Some(all(key, now(section, name)?))
                });
                cx.apply(on_battery);
            }
        }
    }
}

/// A change for all computers.
fn all(key: &str, value: Value) -> Change {
    Change::Set {
        key: key.into(),
        value,
        computers: Computers::All,
    }
}

impl Page for Saver {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "screen-saver"
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let power = self.system.power();
        // It only matters whether there is one. How full it is changes all the time.
        self.watch = Some(cx.watch(|tell| async move {
            let Ok(power) = power.await else {
                return tell.send(Msg::Battery(false));
            };
            let mut state = power.state();
            let mut told = None;
            loop {
                let has_one = state.borrow_and_update().battery.is_some();
                if told.replace(has_one) != Some(has_one) {
                    tell.send(Msg::Battery(has_one));
                }
                if state.changed().await.is_err() {
                    return;
                }
            }
        }));
        // There may be other photos than the last time.
        self.searched = None;
        self.search(desk, cx);
    }

    fn leave(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.finish(desk, cx);
        self.commit_path(desk, cx);
    }

    fn hide(&mut self) {
        self.watch = None;
        self.typed = Typed::default();
        self.password_before = None;
        self.leave_photos();
    }

    fn desk_changed(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.search(desk, cx);
    }

    fn message(&mut self, message: Msg, desk: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Battery(has_one) => self.battery = Some(has_one),
            Msg::Typed(round) if self.rounds.is(round) => self.commit(desk, cx),
            Msg::Found(asked, found) if self.searches.is(asked) => self.found = Some(found),
            Msg::Typed(_) | Msg::Found(..) | Msg::Asked(Ok(())) => {}
            Msg::Listed(listed) => {
                if let Some(chooser) = &mut self.chooser {
                    chooser.listed(listed);
                }
            }
            Msg::Asked(Err(fault)) => cx.report(fault),
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        match place {
            "screen-saver" => Some(SHOWS.into()),
            "wait" => Some(WAIT.into()),
            "password" => Some(PASSWORD.into()),
            _ => None,
        }
    }

    fn save(&self) -> Value {
        json!({ "only-here": self.scope.save(), "battery": self.battery })
    }

    fn restore(&mut self, saved: &Value) {
        self.scope.restore(saved["only-here"] == true);
        self.battery = saved["battery"].as_bool();
    }

    fn takes_back(&self, id: &str, _: &Desk) -> bool {
        view::saver::field(id).is_some_and(|field| self.is_typed(field))
    }

    /// Alone, it has no desktop to show.
    fn view(&self, desk: &Desk, cx: &ViewCx) -> View {
        view::saver::view(self, |_| Vec::new(), desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::saver::event(self, event, desk, cx);
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::saver::windows(self)
    }

    fn window_view(&self, window: &str, desk: &Desk, cx: &ViewCx) -> View {
        view::saver::window_view(self, window, desk, cx)
    }
}

#[cfg(test)]
mod tests;
