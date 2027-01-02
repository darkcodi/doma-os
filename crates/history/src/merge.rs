//! Putting two sides together: setting by setting in TOML files, and file by file for everything else. Where both changed
//! the same, the owner decides.

use crate::error::{Error, Result};
use crate::firefox;
use crate::layers::{self, KEYS, LOCK, Layers, home_path};
use crate::parts::{self, Address};
use crate::repository::Turn;
use crate::tree::{Entry, Kind, Name, Store, Tree, file_and_folder};
use crate::visit::{Direction, compare_locks};
use doma_bus::types::{Answer, Question};
use doma_profile::{
    SoundEvent, app_title, files_called, merge_firefox, merge_toml, take_theirs,
    take_theirs_in_firefox,
};
use serde_json::Value as Json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Which side of a secret to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Here,
    There,
    /// Both changed what is in it, or this computer can't look into it.
    Ask,
}

/// What only somebody with this computer's key can say about secrets. An encrypted file differs from its older self
/// whenever it was encrypted again, so comparing bytes isn't enough.
pub trait KeyHolder {
    /// Decides about an encrypted file that both sides have changed. `None` means that the file isn't there.
    fn merge_secret(&self, base: Option<&[u8]>, here: Option<&[u8]>, there: Option<&[u8]>) -> Side;

    /// Puts together who can read the secrets, the text of `secrets/keys.toml`. `None` if it can't be read.
    fn merge_keys(&self, base: &str, here: &str, there: &str) -> Option<String>;

    /// Whether a computer could go on with this text of `secrets/keys.toml`.
    fn is_usable(&self, _keys: &str) -> bool {
        true
    }

    /// What is in an encrypted file. `None` if this computer can't open it.
    fn open(&self, encrypted: &[u8]) -> Option<Vec<u8>>;
}

/// For a profile without secrets. Asks about every encrypted file that both sides have changed.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoKey;

impl KeyHolder for NoKey {
    fn merge_secret(&self, _: Option<&[u8]>, _: Option<&[u8]>, _: Option<&[u8]>) -> Side {
        Side::Ask
    }

    fn merge_keys(&self, _: &str, _: &str, _: &str) -> Option<String> {
        None
    }

    fn open(&self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }
}

/// What the owner decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    Here,
    There,
    /// Only for files from the home folder: the other one gets a name of its own.
    Both,
}

/// How to settle what both sides changed.
pub(crate) enum Judge<'a> {
    /// The owner's answers, by the IDs of the questions.
    Owner(&'a [Answer]),
    /// The same decisions again, for the version that belongs to a folder that has been put together already. What isn't
    /// among them wasn't a question, because the folder and the other side agreed.
    Again(&'a BTreeMap<String, Keep>, &'a Tree),
}

/// Two sides put together.
#[derive(Debug, Default)]
pub(crate) struct Merged {
    pub tree: Tree,
    /// Questions without an answer. As long as there is one, the tree is only a proposal.
    pub questions: Vec<Question>,
    /// What was decided, by place: a file, or a file and a key.
    pub decided: BTreeMap<String, Keep>,
    /// Something the owner should know.
    pub notes: Vec<String>,
}

pub(crate) struct Merge<'a> {
    pub turn: &'a Turn<'a>,
    pub store: &'a Store<'a>,
    pub base: &'a Tree,
    pub here: &'a Tree,
    pub there: &'a Tree,
    pub holder: &'a dyn KeyHolder,
    pub judge: Judge<'a>,
    /// The computer a file or setting comes from, for the questions.
    pub from: &'a dyn Fn(&Name) -> String,
}

impl Merge<'_> {
    pub(crate) fn run(&self) -> Result<Merged> {
        let mut merged = Merged::default();
        // Another computer took this one out of the profile, or gave it another name. It is still here, with its disks
        // and displays.
        let own = self.turn.computer().map(|name| format!("hosts/{name}"));
        let has = |tree: &Tree| {
            own.as_ref()
                .is_some_and(|own| tree.keys().any(|name| name.is_in(own)))
        };
        let taken_out = has(self.here) && !has(self.there);

        let names: BTreeSet<&Name> = [self.base, self.here, self.there]
            .iter()
            .flat_map(|tree| tree.keys())
            .collect();
        // Settings files that are only called like one of Firefox.
        let mut settings = BTreeSet::new();
        if names.iter().any(|name| layers::is_firefox(name)) {
            for tree in [self.base, self.here, self.there] {
                settings.extend(Layers::of(self.store, tree)?.own);
            }
        }
        let mut lock = false;
        for name in names {
            let (base, here, there) = (
                self.base.get(name),
                self.here.get(name),
                self.there.get(name),
            );
            let stays = taken_out && own.as_ref().is_some_and(|own| name.is_in(own));
            let is_damaged = name.as_str() == Some(KEYS)
                && here != there
                && there != base
                && self.only_theirs_is_damaged(here, there)?;
            if is_damaged {
                merged.notes.push(
                    "The list of who can read your secrets is damaged in your repository. This computer keeps its \
                     own. Commit and push to put that one there again."
                        .into(),
                );
            }
            let entry = if here == there || there == base || stays || is_damaged {
                here.cloned()
            } else if here == base {
                there.cloned()
            } else if name.as_str() == Some(LOCK) && here.is_some() && there.is_some() {
                lock = true;
                here.cloned()
            } else if self.went_elsewhere(name, base, here, there) {
                None
            } else {
                let is_firefox = layers::is_firefox(name) && !settings.contains(name);
                self.both_changed(&mut merged, name, is_firefox, [base, here, there])?
            };
            if let Some(entry) = entry {
                merged.tree.insert(name.clone(), entry);
            }
        }
        if lock {
            self.newer_lock(&mut merged)?;
        }
        self.files_and_folders(&mut merged)?;
        self.one_place(&mut merged)?;
        self.turn
            .keep_named(self.store, &mut merged.tree, &[self.here, self.there])?;
        Ok(merged)
    }

    /// Whether the other side has a list of who can read the secrets that nobody could use, in place of a good one. With it, this computer would open
    /// no secret any more.
    fn only_theirs_is_damaged(&self, here: Option<&Entry>, there: Option<&Entry>) -> Result<bool> {
        let (Some(here), Some(there)) = (here, there) else {
            return Ok(false);
        };
        let texts = self.store.read(&[&here.id, &there.id])?;
        let is_usable = |at: usize| {
            let text = texts.get(at).map(|text| String::from_utf8_lossy(text));
            text.is_some_and(|text| self.holder.is_usable(&text))
        };
        Ok(is_usable(0) && !is_usable(1))
    }

    /// One side changed a file from the home folder, and the other one encrypted or opened it, or gave this computer one
    /// of its own. So it isn't gone, only in another place, and [`HomeFiles`](crate::home::HomeFiles) puts the contents
    /// together.
    fn went_elsewhere(
        &self,
        name: &Name,
        base: Option<&Entry>,
        here: Option<&Entry>,
        there: Option<&Entry>,
    ) -> bool {
        let side = match (base, here, there) {
            (Some(_), None, Some(_)) => self.here,
            (Some(_), Some(_), None) => self.there,
            _ => return false,
        };
        layers::other_places(name, self.turn.computer())
            .iter()
            .any(|other| side.contains_key(other) && !self.base.contains_key(other))
    }

    /// Both added the same file, one of them encrypted. The entry under `[files]` says which one it is now.
    fn one_place(&self, merged: &mut Merged) -> Result<()> {
        let twice: Vec<(Name, Vec<Name>)> = merged
            .tree
            .keys()
            .filter(|name| layers::is_file_of_owner(name))
            .filter_map(|name| {
                let mut others = layers::other_places(name, None);
                others.retain(|other| {
                    merged.tree.contains_key(other)
                        && !(self.base.contains_key(name) && self.base.contains_key(other))
                });
                (!others.is_empty()).then(|| (name.clone(), others))
            })
            .collect();
        if twice.is_empty() {
            return Ok(());
        }
        let Ok(loaded) = self.turn.load(self.store, &merged.tree)? else {
            return Ok(());
        };
        for (plain, encrypted) in twice {
            let rule = loaded
                .files
                .get(&layers::computer_of(&plain))
                .and_then(|rules| rules.rule(&home_path(&plain)?));
            match rule {
                Some(rule) if rule.include && rule.encrypted => {
                    merged.tree.remove(&plain);
                }
                Some(rule) if rule.include => {
                    merged.tree.retain(|name, _| !encrypted.contains(name));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn both_changed(
        &self,
        merged: &mut Merged,
        name: &Name,
        is_firefox: bool,
        [base, here, there]: [Option<&Entry>; 3],
    ) -> Result<Option<Entry>> {
        let bytes = |entry: Option<&Entry>| -> Result<Option<Vec<u8>>> {
            match entry {
                Some(entry) => Ok(self.store.read(&[&entry.id])?.pop()),
                None => Ok(None),
            }
        };
        if name.as_str() == Some(KEYS) {
            let text = |entry| -> Result<String> {
                let bytes = bytes(entry)?.unwrap_or_default();
                Ok(String::from_utf8_lossy(&bytes).into_owned())
            };
            let text = self
                .holder
                .merge_keys(&text(base)?, &text(here)?, &text(there)?);
            if let Some(text) = text {
                return Ok(Some(Entry {
                    kind: Kind::File,
                    id: self.store.write(text.as_bytes())?,
                }));
            }
        } else if layers::is_secret(name) {
            let (base, ours, theirs) = (bytes(base)?, bytes(here)?, bytes(there)?);
            let side =
                self.holder
                    .merge_secret(base.as_deref(), ours.as_deref(), theirs.as_deref());
            match side {
                Side::Here => return Ok(here.cloned()),
                Side::There => return Ok(there.cloned()),
                Side::Ask => {}
            }
        } else if name.bytes().ends_with(b".toml")
            && !layers::is_file_of_owner(name)
            && let (Some(here), Some(there)) = (here, there)
            && here.kind != Kind::Link
            && there.kind != Kind::Link
        {
            let text = |entry: Option<&Entry>| match entry {
                Some(entry) if entry.kind != Kind::Link => self.store.text(name, entry),
                _ => Ok(String::new()),
            };
            let texts = [text(base)?, text(Some(here))?, text(Some(there))?];
            let [base, ours, theirs] = &texts;
            let text = match () {
                () if is_firefox && layers::is_bookmarks(name) => {
                    firefox::merge_bookmarks(base, ours, theirs)
                }
                () if is_firefox => match firefox::only_one_says(base, ours, theirs) {
                    Some(text) => Some(text),
                    None => self.settings(merged, name, true, [base, ours, theirs])?,
                },
                () => self.settings(merged, name, false, [base, ours, theirs])?,
            };
            if let Some(text) = text {
                return Ok(Some(Entry {
                    kind: here.kind,
                    id: self.store.write(text.as_bytes())?,
                }));
            }
        }

        // Nothing smaller than the whole file can be told apart.
        let id = |entry: Option<&Entry>| entry.map_or("", |e| e.id.as_str()).to_owned();
        let owners = home_path(name).is_some();
        let from = (self.from)(name);
        let said = |entry: Option<&Entry>, there: bool| match (entry, there) {
            (None, _) => "Removed".to_owned(),
            (_, false) => "The one on this computer".into(),
            (_, true) => format!("The one from {from}"),
        };
        let question = Question {
            id: question_id(&[&name.escaped(), "", &id(here), &id(there)]),
            about: home_path(name).unwrap_or_else(|| name.to_string()),
            here: said(here, false),
            there: said(there, true),
            from: from.clone(),
        };
        // Two files need two files.
        let both = owners && here.is_some() && there.is_some();
        Ok(match self.decide(merged, name.escaped(), question, both) {
            Some(Keep::Here | Keep::Both) => here.cloned(),
            Some(Keep::There) => there.cloned(),
            None => match &self.judge {
                Judge::Again(_, done) => done.get(name).cloned(),
                Judge::Owner(_) => here.cloned(),
            },
        })
    }

    /// Merges a settings file. `None` if one side can't be read as settings.
    fn settings(
        &self,
        merged: &mut Merged,
        name: &Name,
        is_firefox: bool,
        [base, here, there]: [&str; 3],
    ) -> Result<Option<String>> {
        let (Some(ours), Some(theirs)) = (parts::parts(here), parts::parts(there)) else {
            return Ok(None);
        };
        let base = if parts::parts(base).is_some() {
            base
        } else {
            ""
        };
        let shown = name.to_string();
        let together = match is_firefox {
            true => merge_firefox(&shown, base, here, there),
            false => merge_toml(&shown, base, here, there),
        };
        let Ok((mut text, conflicts)) = together else {
            return Ok(None);
        };
        let in_firefox = is_firefox && !conflicts.is_empty();
        let in_firefox = in_firefox.then(|| firefox::Sides::of(here, there));
        for mut conflict in conflicts {
            // Nobody has to choose between two spellings of the same. The other version has the one of the folder.
            if matches!(self.judge, Judge::Owner(_))
                && in_firefox
                    .as_ref()
                    .is_some_and(|sides| sides.agree(&conflict.key))
            {
                continue;
            }
            // The setting as a part of the file, whichever side has it.
            let address = ours
                .keys()
                .chain(theirs.keys())
                .find(|a| a.to_string() == conflict.key);
            let address = address.cloned().unwrap_or_else(|| Address {
                path: vec![conflict.key.clone()],
                item: None,
            });
            let from = (self.from)(name);
            let sides = in_firefox.as_ref().map(|sides| sides.say(&conflict.key));
            let [here_says, there_says] = sides.unwrap_or_default();
            let said = |value: &Json, says: Option<String>, whole: String| match (says, value) {
                (Some(says), _) => says,
                // A toolbar has too much in it for a line.
                (None, Json::Object(_)) if is_firefox => whole,
                (None, value) => words(&address, value),
            };
            let question = Question {
                id: question_id(&[
                    &name.escaped(),
                    &conflict.key,
                    &conflict.ours.to_string(),
                    &conflict.theirs.to_string(),
                ]),
                about: match () {
                    () if layers::is_answers(name) => crate::answers::label(&conflict.key),
                    () if layers::is_protected(name) => {
                        Some(crate::protected::label(&conflict.key))
                    }
                    () => in_firefox.as_ref().map(|sides| sides.label(&conflict.key)),
                }
                .unwrap_or_else(|| label(&address)),
                here: said(&conflict.ours, here_says, "The one on this computer".into()),
                there: said(&conflict.theirs, there_says, format!("The one from {from}")),
                from,
            };
            let place = format!("{}#{}", name.escaped(), conflict.key);
            match self.decide(merged, place, question, false) {
                Some(Keep::There) => {}
                Some(_) => continue,
                None => match &self.judge {
                    Judge::Owner(_) => continue,
                    Judge::Again(_, done) => {
                        let text = match done.get(name) {
                            Some(entry) => self.store.text(name, entry)?,
                            None => String::new(),
                        };
                        let settled = parts::parts(&text).unwrap_or_default();
                        let settled = settled.into_iter().find(|(a, _)| *a == address);
                        let settled = settled.map(|(_, value)| value);
                        // A name in quotes, or a whole table.
                        let settled = settled.or_else(|| parts::value_at(&text, &conflict.key));
                        conflict.theirs = settled.unwrap_or_default();
                    }
                },
            }
            let taken = match is_firefox {
                true => take_theirs_in_firefox(&text, &conflict),
                false => take_theirs(&text, &conflict),
            };
            text = taken.map_err(|problem| Error::Broken(problem.into()))?;
        }
        // Only Doma writes this file. If the folder says the same in another way, nobody would know what is still different about it.
        if let Judge::Again(_, done) = &self.judge
            && is_firefox
            && let Some(entry) = done.get(name)
        {
            let there = self.store.text(name, entry)?;
            if parts::parts(&there) == parts::parts(&text) {
                text = there;
            }
        }
        Ok(Some(text))
    }

    /// Looks for the decision. Without one, the question is open.
    fn decide(
        &self,
        merged: &mut Merged,
        place: String,
        question: Question,
        both: bool,
    ) -> Option<Keep> {
        let keep = match &self.judge {
            Judge::Again(decided, _) => decided.get(&place).copied(),
            Judge::Owner(answers) => {
                let answer = answers.iter().rev().find(|a| a.question == question.id);
                let keep = answer.and_then(|answer| match answer.keep.as_str() {
                    "here" => Some(Keep::Here),
                    "there" => Some(Keep::There),
                    "both" if both => Some(Keep::Both),
                    _ => None,
                });
                if keep.is_none() {
                    merged.questions.push(question);
                }
                keep
            }
        };
        if let Some(keep) = keep {
            merged.decided.insert(place, keep);
        }
        keep
    }

    /// Both updated the locked versions: the newer ones win. The build that the profile names belongs to its lock, so
    /// if the owner chose one, the lock comes from the same side.
    fn newer_lock(&self, merged: &mut Merged) -> Result<()> {
        let name = Name::from(LOCK);
        let (Some(here), Some(there)) = (self.here.get(&name), self.there.get(&name)) else {
            return Ok(());
        };
        let chosen = merged.decided.get(&format!("{}#build", layers::ENTRY));
        let take_theirs = match chosen {
            Some(Keep::There) => true,
            Some(_) => false,
            None => {
                let text = |entry: &Entry| -> Result<String> {
                    let bytes = self.store.read(&[&entry.id])?.pop().unwrap_or_default();
                    Ok(String::from_utf8_lossy(&bytes).into_owned())
                };
                compare_locks(&text(here)?, &text(there)?) == Direction::Newer
            }
        };
        if take_theirs {
            merged.tree.insert(name, there.clone());
        }
        Ok(())
    }

    /// One side has a file where the other has a folder.
    fn files_and_folders(&self, merged: &mut Merged) -> Result<()> {
        while let Some(name) = file_and_folder(&merged.tree) {
            let from = (self.from)(&name);
            let question = Question {
                id: question_id(&[&name.escaped(), "file or folder"]),
                about: home_path(&name).unwrap_or_else(|| name.to_string()),
                here: "The one on this computer".into(),
                there: format!("The one from {from}"),
                from,
            };
            let place = format!("{}/", name.escaped());
            let side = match self.decide(merged, place, question, false) {
                Some(Keep::There) => self.there,
                _ => self.here,
            };
            let folder = name.escaped();
            merged.tree.retain(|other, _| {
                let concerned = *other == name || other.above().any(|above| above == name);
                !concerned || side.contains_key(other)
            });
            if file_and_folder(&merged.tree) == Some(name) {
                return Err(Error::NotAlone(folder));
            }
        }
        Ok(())
    }
}

/// Another question, or another answer to choose from, has another ID. Nobody's answer is used for something else.
pub(crate) fn question_id(parts: &[&str]) -> String {
    let hash = Sha256::digest(parts.join("\0"));
    hash.iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn sound_event(key: &str) -> Option<SoundEvent> {
    SoundEvent::named(key.strip_prefix("sounds.")?)
}

/// A setting as Control Panel calls it.
pub(crate) fn label(address: &Address) -> String {
    let key = address.key();
    let known = match key.as_str() {
        "appearance.wallpaper" => "Wallpaper",
        "build" => "Doma build",
        "name" => "Name of the profile",
        "night-light.on" => "Night light",
        "night-light.warmth" => "Warmth of the night light",
        "night-light.from" => "Beginning of the night light",
        "night-light.to" => "End of the night light",
        "system.kernel" => "Kernel",
        "system.language" => "Language",
        "system.formats" => "Numbers, times and dates",
        "system.keyboard" => "Keyboard layout",
        "keyboard.repeat-after" => "Until a held key repeats",
        "keyboard.repeats-per-second" => "How fast held keys repeat",
        "keyboard.num-lock" => "Num Lock after the start",
        "keyboard.caps-lock" => "What Caps Lock does",
        "keyboard.next-layout" => "Keys for the next keyboard layout",
        "keyboard.show-layout" => "Keyboard layout in the taskbar",
        "system.time-zone" => "Time zone",
        "system.automatic-time" => "Time from the internet",
        "network.dns" => "DNS servers",
        "taskbar" => "Apps pinned to the taskbar",
        "network.proxy" => "Proxy",
        "account.name" => "Account name",
        "account.full-name" => "Your name",
        "storage.versions-days" => "How long earlier versions stay",
        "storage.cleared-days" => "How long cleared files stay",
        "git.private" => "Private repository",
        "changes.automatic" => "Get changes without a click",
        "changes.auto-commit" => "Commit changes automatically",
        "changes.auto-push" => "Push commits automatically",
        "security.known-holes" => "Look for known holes in packages",
        "security.keys-in-files" => "Look for keys in your files",
        "security.nothing-by-itself" => "Put away what starts by itself",
        "security.ask-for-root" => "Ask before a program becomes root",
        "security.keys-in-pushes" => "Ask before a push with a key in it",
        "security.new-projects" => "Ask before a new project starts something",
        "security.default-apps" => "Ask before an app takes over links or files",
        "security.doma-keys" => "Use Doma Keys in Firefox, SSH, Git and gh",
        "keys.firefox" => "Fill in passwords in Firefox from Doma Keys",
        "keys.close-with-screen" => "Close Doma Keys when the screen locks",
        "away.picture" => "When the screen saver comes",
        "away-on-battery.picture" => "When the screen saver comes on battery",
        "away.password" => "When the password is needed",
        "away-on-battery.password" => "When the password is needed on battery",
        "away.displays-off" => "When the displays switch off",
        "away-on-battery.displays-off" => "When the displays switch off on battery",
        "away.sleep" => "When the computer sleeps",
        "away-on-battery.sleep" => "When the computer sleeps on battery",
        "screen-saver.shows" => "Screen saver",
        "screen-saver.photos" => "Photos of the screen saver",
        "screen-saver.next-photo" => "Time for each photo",
        "screen-saver.folders-below" => "Photos in the folders below",
        "screen-saver.random" => "Photos in random order",
        "sounds.on" => "Sounds of Doma",
        "sounds.volume" => "Volume of Doma's sounds",
        "power.lid" => "Lid closed",
        "power-on-battery.lid" => "Lid closed on battery",
        "power.mode" => "Power mode",
        "power-on-battery.mode" => "Power mode on battery",
        "power.low-battery" => "Warning about a low battery",
        "power.when-low" => "Battery low",
        "power.nearly-empty" => "Warning about a battery that is nearly empty",
        "power.when-nearly-empty" => "Battery nearly empty",
        "power.stop-charging-at-80" => "Stop charging at 80%",
        "power-on-battery.darker" => "Darker display on battery",
        "mouse.left-handed" => "Buttons of the mouse",
        "mouse.one-click" => "What opens files and folders",
        "mouse.double-click" => "Speed of a double-click",
        "mouse.speed" => "Speed of the mouse",
        "mouse.acceleration" => "Acceleration of the mouse",
        "mouse.reverse-wheel" => "Direction of the wheel",
        "mouse.pointer-size" => "Size of the pointer",
        "mouse.ctrl-shows-pointer" => "Ctrl twice shows the pointer",
        "touchpad.on" => "Touchpad",
        "touchpad.off-with-mouse" => "Touchpad while a mouse is plugged in",
        "touchpad.ignore-while-typing" => "Touchpad while somebody types",
        "touchpad.speed" => "Speed of the touchpad",
        "touchpad.tap" => "A tap on the touchpad",
        "touchpad.right-button" => "Right button of the touchpad",
        "touchpad.page-follows-fingers" => "Two fingers on the touchpad",
        "trackpoint.on" => "TrackPoint",
        "trackpoint.speed" => "Speed of the TrackPoint",
        "trackpoint.middle-button" => "Middle button of the TrackPoint",
        "packages.minimum-days" => "Minimum age of new packages",
        _ => "",
    };
    let item = address.item.as_deref();
    match (key.as_str(), item) {
        ("shortcut", Some(keys)) => keys.split('+').collect::<Vec<_>>().join(" + "),
        ("files" | "keep.folders" | "keep.files", Some(path)) => path.into(),
        ("software.apps", Some(app)) => app_title(app),
        ("wifi", Some(name)) => format!("Wi-Fi {name}"),

        ("start-menu", Some(app)) => format!("{app} in the Start menu"),
        ("open-with", Some(kind)) => format!("{} open with", files_called(kind)),
        ("service-start", Some(unit)) => format!("How {unit} starts"),
        ("packages.exceptions", Some(package)) => format!("{package} may be new"),
        ("display", Some(name)) => format!("Display {name}"),
        ("nix.caches", Some(url)) => format!("Package cache {url}"),
        (_, None) if !known.is_empty() => known.into(),
        (key, None) if let Some(event) = sound_event(key) => {
            format!("Sound for “{}”", event.title())
        }
        _ => {
            let name = address
                .path
                .last()
                .map_or("", String::as_str)
                .replace('-', " ");
            let mut letters = name.chars();
            let name: String = letters
                .next()
                .into_iter()
                .flat_map(char::to_uppercase)
                .chain(letters)
                .collect();
            item.map_or(name.clone(), |item| format!("{name}: {item}"))
        }
    }
}

/// A value as a person would say it.
fn words(address: &Address, value: &Json) -> String {
    let key = address.key();
    let text = |value: &Json| match value {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    };
    match value {
        Json::Null => "Not set".into(),
        Json::Bool(true) => "On".into(),
        Json::Bool(false) => "Off".into(),
        Json::String(app) if key == "open-with" => app_title(app),
        Json::String(way) if key == "service-start" => way.replace('-', " "),
        Json::Number(kelvin) if key == "night-light.warmth" => format!("{kelvin} K"),
        Json::Number(days) if key.starts_with("storage.") || key == "packages.minimum-days" => {
            format!("{days} days")
        }
        Json::Array(values) => values.iter().map(text).collect::<Vec<_>>().join(", "),
        Json::Object(fields) => {
            let field = |name: &str| fields.get(name).and_then(Json::as_str);
            match key.as_str() {
                "appearance.wallpaper" => {
                    let file = field("file").unwrap_or_default();
                    let name = file.rsplit('/').next().unwrap_or(file);
                    match field("fit") {
                        Some(fit) => format!("{name} ({fit})"),
                        None => name.into(),
                    }
                }
                "shortcut" => match (field("open"), field("run"), field("do")) {
                    (Some(app), _, _) => format!("Opens {}", app_title(app)),
                    (_, Some(command), _) => format!("Runs {command}"),
                    (_, _, Some(action)) => action.replace('-', " "),
                    _ => "Does nothing".into(),
                },
                "files" => {
                    let on = |name: &str| fields.get(name) == Some(&Json::Bool(true));
                    match (on("include"), on("encrypted")) {
                        (true, true) => "In your repository, encrypted",
                        (true, false) => "In your repository",
                        _ => "Not in your repository",
                    }
                    .into()
                }
                "wifi" if field("password").is_some() => "With a stored password".into(),
                "wifi" => "Without a stored password".into(),
                _ => {
                    let fields = fields.iter().map(|(name, v)| format!("{name} {}", text(v)));
                    fields.collect::<Vec<_>>().join(", ")
                }
            }
        }
        other => text(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn questions_are_in_plain_words() {
        let setting = |key: &str, item: Option<&str>| Address {
            path: key.split('.').map(str::to_owned).collect(),
            item: item.map(str::to_owned),
        };
        for (address, value, about, said) in [
            (
                setting("appearance.wallpaper", None),
                json!({"file": "assets/harbor.jpg", "fit": "fill"}),
                "Wallpaper",
                "harbor.jpg (fill)",
            ),
            (
                setting("shortcut", Some("Super+B")),
                json!({"keys": "Super+B", "open": "blender"}),
                "Super + B",
                "Opens Blender",
            ),
            (
                setting("services.printing", None),
                json!(true),
                "Printing",
                "On",
            ),
            (
                setting("night-light.warmth", None),
                json!(3000),
                "Warmth of the night light",
                "3000 K",
            ),
            (
                setting("system.kernel", None),
                Json::Null,
                "Kernel",
                "Not set",
            ),
        ] {
            assert_eq!(label(&address), about);
            assert_eq!(words(&address, &value), said);
        }
    }
}
