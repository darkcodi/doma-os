//! Sounds and Multimedia, and Volume Control, as in Windows 2000.
//!
//! Both windows show the same: the loudspeaker and the microphone in use. Sounds and Multimedia also has the lists to choose
//! from and the devices, and Volume Control has a column for each app that plays. All of it comes from PipeWire, which also
//! remembers it, so nothing here is in the profile. The microphone is only on while somebody can see its level: not on another
//! tab, not in a minimized window, and not behind the lock screen.
//!
//! The first tab of Sounds and Multimedia is another matter: [`events`].

pub mod events;
pub mod parts;

pub use parts::Part;

use super::devices::system::System;
use crate::chooser::Listed;
use crate::desk::Desk;
use crate::folders::Folders;
use crate::page::{Cx, Page, Watch};
use crate::service::Fault;
use crate::view;
use doma_platform::sound::{Follow, Sound, SoundApp, SoundDevice, SoundState, Unreadable};
use doma_toolkit::{Event, View, ViewCx, WindowSpec};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

pub const SOUND: &str = "sound";
pub const VOLUME: &str = "volume";
pub const AUDIO_TAB: usize = 1;
pub const HARDWARE_TAB: usize = 2;

/// Something with a volume, by its ID.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Of {
    Output(String),
    Input(String),
    App(String),
}

/// A volume that was asked for. A slider moves faster than PipeWire answers, so only the last place of it counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    shown: u8,
    next: Option<u8>,
}

/// Somebody listens to this microphone.
struct Hears {
    id: String,
    _watch: Watch,
}

pub enum Msg {
    Ready(Result<Arc<dyn Sound>, Fault>),
    State(SoundState),
    Apps(Vec<SoundApp>),
    /// How loud it is at the microphone with this ID.
    Level(String, Option<u8>),
    /// PipeWire has changed a volume, or not.
    Changed(Of, doma_platform::Result<()>),
    Done(doma_platform::Result<()>),
    Tested(doma_platform::Result<()>),
    Parts(Vec<Part>),
    /// The sound files in the profile.
    Files(BTreeSet<String>),
    /// The slider of the tab Sounds has stood still since this round.
    Loud(u64),
    /// **Play** is over.
    Heard(Result<(), Fault>),
    Listed(Listed),
    /// Whether a chosen file can be played.
    Tried(PathBuf, Result<(), Unreadable>),
}

/// The page of one of the two windows.
pub struct Sounds {
    key: &'static str,
    folders: Folders,
    system: Arc<dyn System>,
    events: events::Events,
    sound: Option<Arc<dyn Sound>>,
    starting: bool,
    visible: bool,
    /// Nobody sees the window: it is minimized, or the lock screen is over it.
    resting: bool,
    /// The tab with the level shows.
    has_level: bool,
    follows: Vec<Watch>,
    /// `None` until PipeWire has answered.
    state: Option<SoundState>,
    plays: Option<Follow<Vec<SoundApp>>>,
    apps: Vec<SoundApp>,
    hears: Option<Hears>,
    level: Option<u8>,
    /// The Bluetooth microphone that somebody wants to try all the same.
    tries: Option<String>,
    /// The slider that somebody holds, and what it was about when they took it.
    held: Option<(String, Of)>,
    asked: BTreeMap<Of, Asked>,
    testing: bool,
    parts: Vec<Part>,
    /// The line in the list of devices, by its name.
    pub part: Option<String>,
}

impl Sounds {
    /// Sounds and Multimedia.
    pub fn new(folders: Folders, system: Arc<dyn System>) -> Sounds {
        Sounds::of(SOUND, folders, system)
    }

    pub fn volume_control(folders: Folders, system: Arc<dyn System>) -> Sounds {
        Sounds::of(VOLUME, folders, system)
    }

    fn of(key: &'static str, folders: Folders, system: Arc<dyn System>) -> Sounds {
        Sounds {
            key,
            folders,
            system,
            events: events::Events::default(),
            sound: None,
            starting: false,
            visible: false,
            resting: false,
            // Until the page hears which of its tabs shows.
            has_level: key == VOLUME,
            follows: Vec::new(),
            state: None,
            plays: None,
            apps: Vec::new(),
            hears: None,
            level: None,
            tries: None,
            held: None,
            asked: BTreeMap::new(),
            testing: false,
            parts: Vec::new(),
            part: None,
        }
    }

    // What there is to see.

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    /// Whether PipeWire has answered, and whether it is there.
    pub fn is_known(&self) -> bool {
        self.state.is_some()
    }

    pub fn is_there(&self) -> bool {
        self.state.as_ref().is_some_and(|state| state.available)
    }

    pub fn outputs(&self) -> &[SoundDevice] {
        self.state.as_ref().map_or(&[], |state| &state.outputs)
    }

    pub fn inputs(&self) -> &[SoundDevice] {
        self.state.as_ref().map_or(&[], |state| &state.inputs)
    }

    pub fn output(&self) -> Option<&SoundDevice> {
        self.state.as_ref()?.output()
    }

    pub fn input(&self) -> Option<&SoundDevice> {
        self.state.as_ref()?.input()
    }

    pub fn apps(&self) -> &[SoundApp] {
        &self.apps
    }

    /// The volume that the slider shows.
    pub fn percent(&self, of: &Of, now: u8) -> u8 {
        self.asked.get(of).map_or(now, |asked| asked.shown)
    }

    /// How loud it is at the microphone, or `None` if nobody listens to it.
    pub fn level(&self) -> Option<u8> {
        let muted = self.input().is_some_and(|input| input.muted);
        let level = self.level.filter(|_| !muted);
        self.hears.as_ref().map(|_| level.unwrap_or(0))
    }

    /// Whether somebody has to ask first, because listening may make the headset sound worse.
    pub fn can_try(&self) -> bool {
        self.hears.is_none() && self.input().is_some_and(|input| input.bluetooth)
    }

    pub fn is_testing(&self) -> bool {
        self.testing
    }

    /// The devices of the computer, and those without a cable.
    pub fn parts(&self) -> Vec<Part> {
        parts::with_bluetooth(&self.parts, self.outputs(), self.inputs())
    }

    // What a person does.

    /// Moving the slider is also the way out of silence, as in the tray. A microphone stays off until somebody turns it on.
    pub fn set_volume(&mut self, of: Of, percent: u8, cx: &mut Cx<Msg>) {
        match self.asked.get_mut(&of) {
            Some(asked) => {
                asked.shown = percent;
                asked.next = Some(percent);
            }
            None => self.ask_for(of, percent, cx),
        }
    }

    fn ask_for(&mut self, of: Of, percent: u8, cx: &mut Cx<Msg>) {
        let Some(sound) = self.sound.clone() else {
            return;
        };
        let is_silent = self.is_muted(&of);
        let asked = Asked {
            shown: percent,
            next: None,
        };
        self.asked.insert(of.clone(), asked);
        cx.ask(async move {
            let done = match &of {
                Of::Output(id) | Of::Input(id) => sound.set_volume(id, percent).await,
                Of::App(id) => sound.set_app_volume(id, percent).await,
            };
            let done = match (&of, done) {
                (Of::Output(id), Ok(())) if is_silent => sound.set_muted(id, false).await,
                (Of::App(id), Ok(())) if is_silent => sound.set_app_muted(id, false).await,
                (_, done) => done,
            };
            Msg::Changed(of, done)
        });
    }

    fn is_muted(&self, of: &Of) -> bool {
        let device = |id: &str| self.state.as_ref()?.device(id).map(|one| one.muted);
        let app = |id: &str| {
            self.apps
                .iter()
                .find(|app| app.id == id)
                .map(|app| app.muted)
        };
        match of {
            Of::Output(id) | Of::Input(id) => device(id),
            Of::App(id) => app(id),
        }
        .unwrap_or(false)
    }

    pub fn set_muted(&mut self, of: Of, muted: bool, cx: &mut Cx<Msg>) {
        self.do_it(cx, async move |sound| match &of {
            Of::Output(id) | Of::Input(id) => sound.set_muted(id, muted).await,
            Of::App(id) => sound.set_app_muted(id, muted).await,
        });
    }

    pub fn choose(&mut self, id: String, cx: &mut Cx<Msg>) {
        self.do_it(cx, async move |sound| sound.choose(&id).await);
    }

    fn do_it<F>(&mut self, cx: &mut Cx<Msg>, run: impl FnOnce(Arc<dyn Sound>) -> F)
    where
        F: Future<Output = doma_platform::Result<()>> + Send + 'static,
    {
        if let Some(sound) = self.sound.clone() {
            let done = run(sound);
            cx.ask(async move { Msg::Done(done.await) });
        }
    }

    /// Plays a sound on the loudspeaker in use. A second click waits until it is over.
    pub fn test(&mut self, cx: &mut Cx<Msg>) {
        let id = self.output().map(|output| output.id.clone());
        if let (Some(sound), Some(id), false) = (self.sound.clone(), id, self.testing) {
            self.testing = true;
            cx.ask(async move { Msg::Tested(sound.test(&id).await) });
        }
    }

    /// Somebody moves this slider. If a device goes while its slider is held, the next one takes its place in the window. It
    /// must not get the volume that was meant for the other one.
    pub fn pull(&mut self, slider: &str, of: Of, percent: u8, cx: &mut Cx<Msg>) {
        let held = self
            .held
            .get_or_insert_with(|| (slider.to_owned(), of.clone()));
        if held.0 != slider {
            *held = (slider.to_owned(), of.clone());
        }
        if held.1 == of {
            self.set_volume(of, percent, cx);
        }
    }

    pub fn let_go(&mut self) {
        self.held = None;
    }

    /// Nobody sees the window any more, or somebody does again.
    pub fn rest(&mut self, resting: bool, cx: &mut Cx<Msg>) {
        self.resting = resting;
        self.listen(cx);
    }

    pub fn try_microphone(&mut self, cx: &mut Cx<Msg>) {
        self.tries = self.input().map(|input| input.id.clone());
        self.listen(cx);
    }

    /// Listens to the microphone in use, and to no other one, while somebody can see how loud it is.
    fn listen(&mut self, cx: &mut Cx<Msg>) {
        let input = self.input().filter(|_| self.has_level && !self.resting);
        let wanted =
            input.filter(|input| !input.bluetooth || self.tries.as_ref() == Some(&input.id));
        let wanted = wanted.map(|input| input.id.clone());
        if self.hears.as_ref().map(|hears| &hears.id) == wanted.as_ref() {
            return;
        }
        (self.hears, self.level) = (None, None);
        if let (Some(id), Some(sound)) = (wanted, &self.sound) {
            let mut level = sound.level(&id);
            let own = id.clone();
            let watch = cx.watch(|tell| async move {
                tell.send(Msg::Level(own.clone(), level.now()));
                while let Some(now) = level.next().await {
                    tell.send(Msg::Level(own.clone(), now));
                }
            });
            self.hears = Some(Hears { id, _watch: watch });
        }
    }

    fn follow(&mut self, cx: &mut Cx<Msg>) {
        let Some(sound) = self.sound.clone() else {
            if !std::mem::replace(&mut self.starting, true) {
                let sound = self.system.sound();
                cx.ask(async move { Msg::Ready(sound.await) });
            }
            return;
        };
        let mut state = sound.state();
        let first = state.borrow_and_update().clone();
        self.follows = vec![cx.watch(|tell| async move {
            while state.changed().await.is_ok() {
                let now = state.borrow_and_update().clone();
                tell.send(Msg::State(now));
            }
        })];
        if self.key == VOLUME {
            let mut plays = sound.apps();
            self.apps = plays.now();
            self.plays = Some(plays.clone());
            self.follows.push(cx.watch(|tell| async move {
                while let Some(now) = plays.next().await {
                    tell.send(Msg::Apps(now));
                }
            }));
        }
        self.take(first, cx);
    }

    fn take(&mut self, state: SoundState, cx: &mut Cx<Msg>) {
        let ids = |state: &SoundState| {
            let all = state.outputs.iter().chain(&state.inputs);
            all.map(|device| device.id.clone()).collect::<Vec<_>>()
        };
        // Something was plugged in or pulled out.
        let others = self.state.as_ref().map(ids) != Some(ids(&state));
        self.state = Some(state);
        if others && self.key == SOUND {
            let parts = self.system.sound_parts();
            cx.ask(async move { Msg::Parts(parts.await.unwrap_or_default()) });
        }
        self.listen(cx);
    }

    /// What is true now, for a request that has just been answered: the news about it can still be on their way.
    fn look_again(&mut self, cx: &mut Cx<Msg>) {
        let state = self
            .sound
            .as_ref()
            .map(|sound| sound.state().borrow().clone());
        if let Some(state) = state {
            self.take(state, cx);
        }
        if let Some(plays) = &self.plays {
            self.apps = plays.now();
        }
    }

    /// Says what didn't work. What is gone by now needs no words: it isn't in the window any more either.
    fn tell(&mut self, done: doma_platform::Result<()>, cx: &mut Cx<Msg>) {
        match done {
            Ok(()) | Err(doma_platform::Error::NotFound(_)) => {}
            Err(error) => cx.report(Fault::new(error.to_string())),
        }
    }
}

impl Page for Sounds {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        self.key
    }

    fn show(&mut self, _: &Desk, cx: &mut Cx<Msg>) {
        self.visible = true;
        self.follow(cx);
        self.look_for_files(cx);
    }

    fn desk_changed(&mut self, _: &Desk, cx: &mut Cx<Msg>) {
        self.look_for_files(cx);
    }

    fn leave(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.keep_loud(desk, cx);
    }

    fn turned(&mut self, tab: usize, _: &Desk, cx: &mut Cx<Msg>) {
        self.has_level = self.key == VOLUME || tab == AUDIO_TAB;
        self.listen(cx);
    }

    fn hide(&mut self) {
        // Out of sight, nobody listens, and nobody follows what plays.
        *self = Sounds {
            starting: self.starting,
            ..Sounds::of(self.key, self.folders.clone(), self.system.clone())
        };
    }

    fn message(&mut self, message: Msg, desk: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Ready(ready) => {
                self.starting = false;
                match ready {
                    Ok(sound) if self.visible => {
                        self.sound = Some(sound);
                        self.follow(cx);
                    }
                    Ok(_) => {}
                    Err(fault) => cx.report(fault),
                }
            }
            // The window has closed, and this was on its way.
            _ if !self.visible => {}
            Msg::State(state) => self.take(state, cx),
            Msg::Apps(apps) => self.apps = apps,
            Msg::Level(id, level) => {
                if self.hears.as_ref().is_some_and(|hears| hears.id == id) {
                    self.level = level;
                }
            }
            Msg::Changed(of, done) => {
                let next = self.asked.remove(&of).and_then(|asked| asked.next);
                self.look_again(cx);
                match (next, &done) {
                    (Some(percent), Ok(())) => self.ask_for(of, percent, cx),
                    _ => self.tell(done, cx),
                }
            }
            Msg::Done(done) => {
                self.look_again(cx);
                self.tell(done, cx);
            }
            Msg::Tested(done) => {
                self.testing = false;
                self.tell(done, cx);
            }
            Msg::Parts(parts) => self.parts = parts,
            Msg::Files(files) => self.found_files(files),
            Msg::Loud(round) => self.has_moved(round, desk, cx),
            Msg::Heard(heard) => self.heard(heard, cx),
            Msg::Listed(listed) => {
                if let Some(chooser) = self.chooser_mut() {
                    chooser.listed(listed);
                }
            }
            Msg::Tried(file, reads) => self.tried(&file, reads, desk, cx),
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        let place = match place {
            "sounds" | "on" | "output" | "input" | "test" | "devices" if self.key == SOUND => place,
            _ => return None,
        };
        Some(format!("settings.{}.{place}", self.key))
    }

    /// Volume Control is a window without tabs.
    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        match self.key {
            VOLUME => &[],
            _ => &["Sounds", "Audio", "Hardware"],
        }
    }

    fn stands_alone(&self) -> bool {
        self.key == VOLUME
    }

    fn tab_of(&self, place: &str, _: &Desk) -> usize {
        match place {
            "output" | "input" | "test" => AUDIO_TAB,
            "devices" | "device-manager" => HARDWARE_TAB,
            _ => 0,
        }
    }

    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        view::sound::view(self, tab, desk, cx)
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::sound_events::windows(self)
    }

    fn window_view(&self, window: &str, _: &Desk, cx: &ViewCx) -> View {
        view::sound_events::window_view(self, window, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        if !view::sound_events::event(self, event, desk, cx) {
            view::sound::event(self, event, cx)
        }
    }
}
