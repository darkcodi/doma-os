//! The tab **Sounds**: what Doma plays when something happens. The profile has it, and the session manager plays it. Nothing in
//! here makes a sound by itself.

use super::{Msg, SOUND, Sounds};
use crate::chooser::{Chooser, Wanted};
use crate::desk::Desk;
use crate::page::{Cx, Latest};
use crate::pages::scope::Scope;
use crate::service::Fault;
use doma_platform::sound::{Clip, Unreadable};
use doma_profile::{Change, SoundChoice, SoundEvent};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The window to choose a file in.
pub const CHOOSER: &str = "sound.file";

const KEYS: &[&str] = &[
    "sounds.on",
    "sounds.volume",
    "sounds.question",
    "sounds.warning",
    "sounds.battery-low",
    "sounds.plugged",
    "sounds.unplugged",
    "sounds.notification",
    "sounds.locked",
    "sounds.unlocked",
    "sounds.start",
    "sounds.leave",
    "sounds.wrong",
    "sounds.trash",
];

/// Nobody moves the slider any more. Each change of the profile is a file that is written.
const MOVED: Duration = Duration::from_millis(400);

/// What this tab remembers while its window is open.
pub struct Events {
    pub event: SoundEvent,
    scope: Scope,
    /// The sound files in the profile, as it names them.
    files: BTreeSet<String>,
    chooser: Option<Chooser>,
    /// Something was chosen and is being looked at, for this event.
    trying: Option<(SoundEvent, PathBuf)>,
    hearing: bool,
    /// How loud, while the slider moves.
    loud: Option<u8>,
    rounds: Latest,
}

impl Default for Events {
    fn default() -> Self {
        Events {
            event: SoundEvent::ALL[0],
            scope: Scope::of_these(KEYS),
            files: BTreeSet::new(),
            chooser: None,
            trying: None,
            hearing: false,
            loud: None,
            rounds: Latest::default(),
        }
    }
}

fn set(key: &str, value: Value, scope: &Scope, desk: &Desk) -> Change {
    Change::Set {
        key: format!("sounds.{key}"),
        value,
        computers: scope.computers(desk),
    }
}

/// Everything that a file ending in `.wav` can be named after in this folder.
fn files_in(folder: &Path) -> BTreeSet<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| crate::chooser::is_sound(name))
        .map(|name| format!("assets/{name}"))
        .collect()
}

impl Sounds {
    pub fn events(&self) -> &Events {
        &self.events
    }

    /// What the profile has now.
    pub fn wishes(&self, desk: &Desk) -> doma_profile::Sounds {
        let mut sounds = desk.setup().map(|setup| setup.sounds.clone());
        if let (Some(sounds), Some(loud)) = (&mut sounds, self.events.loud) {
            sounds.volume = loud;
        }
        sounds.unwrap_or_default()
    }

    /// What there is to choose from: nothing, Doma's own, and the files in the profile.
    pub fn choices(&self, desk: &Desk) -> Vec<SoundChoice> {
        let wishes = self.wishes(desk);
        let named = SoundEvent::ALL
            .into_iter()
            .filter_map(|event| match wishes.of(event) {
                SoundChoice::File(file) => Some(file.clone()),
                _ => None,
            });
        let files: BTreeSet<String> = self.events.files.iter().cloned().chain(named).collect();
        let files = files.into_iter().map(SoundChoice::File);
        [SoundChoice::None, SoundChoice::Doma]
            .into_iter()
            .chain(files)
            .collect()
    }

    pub fn is_hearing(&self) -> bool {
        self.events.hearing
    }

    pub(super) fn look_for_files(&mut self, cx: &mut Cx<Msg>) {
        if self.key == SOUND {
            let folder = self.folders.profile.join("assets");
            cx.block(move || Msg::Files(files_in(&folder)));
        }
    }

    pub(super) fn found_files(&mut self, files: BTreeSet<String>) {
        self.events.files = files;
    }

    pub fn choose_event(&mut self, event: SoundEvent) {
        self.events.event = event;
    }

    pub fn choose_sound(&mut self, choice: SoundChoice, desk: &Desk, cx: &mut Cx<Msg>) {
        let event = self.events.event;
        if *self.wishes(desk).of(event) != choice {
            let change = set(event.name(), json!(choice), &self.events.scope, desk);
            cx.apply(vec![change]);
        }
    }

    pub fn turn(&mut self, on: bool, desk: &Desk, cx: &mut Cx<Msg>) {
        cx.apply(vec![set("on", json!(on), &self.events.scope, desk)]);
    }

    pub fn set_loud(&mut self, percent: u8, cx: &mut Cx<Msg>) {
        self.events.loud = Some(percent.clamp(1, 100));
        let round = self.events.rounds.next();
        cx.after(MOVED, Msg::Loud(round));
    }

    pub(super) fn has_moved(&mut self, round: u64, desk: &Desk, cx: &mut Cx<Msg>) {
        if self.events.rounds.is(round) {
            self.keep_loud(desk, cx);
        }
    }

    /// Writes how loud it should be, if that isn't in the profile yet.
    pub(super) fn keep_loud(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let now = desk.setup().map(|setup| setup.sounds.volume);
        if let Some(loud) = self.events.loud.take().filter(|loud| now != Some(*loud)) {
            cx.apply(vec![set("volume", json!(loud), &self.events.scope, desk)]);
        }
    }

    /// The button **Play**. A second click waits until it is over.
    pub fn play(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if !std::mem::replace(&mut self.events.hearing, true) {
            let event = self.events.event;
            let choice = self.wishes(desk).of(event).clone();
            let heard = desk.service().hear(event.name().into(), choice.into());
            cx.ask(async move { Msg::Heard(heard.await) });
        }
    }

    pub(super) fn heard(&mut self, heard: Result<(), Fault>, cx: &mut Cx<Msg>) {
        self.events.hearing = false;
        if let Err(fault) = heard {
            cx.report(fault);
        }
    }

    // A file of one's own.

    pub fn browse(&mut self, cx: &mut Cx<Msg>) {
        let music = self.folders.home.join("Music");
        self.events.chooser = Some(Chooser::new(Wanted::Sound, music, cx, Msg::Listed));
    }

    pub fn chooser(&self) -> Option<&Chooser> {
        self.events.chooser.as_ref()
    }

    pub fn chooser_mut(&mut self) -> Option<&mut Chooser> {
        self.events.chooser.as_mut()
    }

    pub fn close_chooser(&mut self) {
        self.events.chooser = None;
    }

    pub fn up(&mut self, cx: &mut Cx<Msg>) {
        if let Some(chooser) = &mut self.events.chooser {
            chooser.up(cx, Msg::Listed);
        }
    }

    /// Opens a folder of the chooser, or takes a file.
    pub fn pick(&mut self, path: &Path, cx: &mut Cx<Msg>) {
        let chooser = self.events.chooser.as_mut();
        let Some(file) = chooser.and_then(|chooser| chooser.choose(path, cx, Msg::Listed)) else {
            return;
        };
        self.events.chooser = None;
        self.events.trying = Some((self.events.event, file.clone()));
        // The profile service would take any file, and then something else would be heard.
        cx.block(move || {
            let reads = Clip::read(&file).map(drop);
            Msg::Tried(file, reads)
        });
    }

    pub(super) fn tried(
        &mut self,
        file: &Path,
        reads: Result<(), Unreadable>,
        desk: &Desk,
        cx: &mut Cx<Msg>,
    ) {
        // Another one was chosen in the meantime.
        let trying = self.events.trying.take_if(|(_, trying)| trying == file);
        let Some((event, _)) = trying else {
            return;
        };
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        match (reads, file.to_str()) {
            // The profile service copies it into the profile.
            (Ok(()), Some(path)) => {
                cx.apply(vec![set(
                    event.name(),
                    json!(path),
                    &self.events.scope,
                    desk,
                )]);
            }
            (Ok(()), None) => {
                let why = format!("The name of “{name}” can't be written into a profile.");
                cx.report(Fault::new(why));
            }
            (Err(why), _) => {
                cx.report(Fault::new(format!("“{name}” {why}. Choose another one.")));
            }
        }
    }
}
