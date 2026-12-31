//! What the owner has changed about the list. It travels with the profile, and the guard keeps the copy that counts.
//!
//! Everything that can be changed is a [`Step`]. So a click in a window, a question and a change in the profile go the same way, and all of
//! them know which steps open something ([`Rules::opens`]).

use super::Program;
use super::list::{Thing, USUAL};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// More would be a mistake, or somebody who wants to fill the memory of the kernel.
pub const MOST_FOLDERS: usize = 100;
pub const MOST_PROGRAMS: usize = 200;
/// The longest name of a folder on the list.
const LONGEST: usize = 1000;

/// Only what differs from [`USUAL`], so that a newer Doma can add to that list. In the profile, it is `protected-files.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Rules {
    /// The one switch for all of it.
    pub on: bool,
    /// By the ID of a thing, or by the folder of the owner that is protected: `~/Documents`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub things: BTreeMap<String, Change>,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            on: true,
            things: BTreeMap::new(),
        }
    }
}

/// What is different about one thing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Change {
    /// It isn't protected. Only for the usual things: a folder of the owner just leaves the list.
    #[serde(skip_serializing_if = "is_no")]
    pub open: bool,
    /// Who may open it beside the usual ones.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub allow: BTreeSet<Program>,
    /// Usual ones who may not.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub refuse: BTreeSet<Program>,
}

fn is_no(value: &bool) -> bool {
    !value
}

/// What the profile service brings to the guard.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct InProfile {
    /// `None`: the file isn't there or can't be read. That says nothing, and takes nothing away.
    pub rules: Option<Rules>,
    /// The profile service ran while it changed. So the owner has done it, with **Get changes** or by hand. What it only finds when it starts can
    /// come from a crash, or from an older Doma that went back in History.
    ///
    /// If nobody answered the last time, the guard still knows what the profile said, and takes the same list for seen.
    pub was_seen: bool,
}

/// What the profile wants to be different.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Wishes {
    /// Nobody can open more after these, so they count at once.
    pub now: Vec<Step>,
    /// These open something, so the owner is asked first.
    pub asks: Vec<Step>,
}

/// One change of the list. Things are named as in [`Rules::things`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "step")]
pub enum Step {
    TurnOn,
    TurnOff,
    /// Protects a folder of the owner, or a single file. Who may open it is only taken if it wasn't protected before.
    Add {
        folder: String,
        #[serde(default)]
        programs: BTreeSet<Program>,
    },
    /// Protects a usual thing again.
    Close {
        thing: String,
    },
    /// Protects something no longer.
    Open {
        thing: String,
    },
    Allow {
        thing: String,
        program: Program,
    },
    Refuse {
        thing: String,
        program: Program,
    },
    /// A folder of the owner has another name now, and with it all those in it.
    Move {
        from: String,
        to: String,
    },
    /// From a newer program. It does nothing.
    #[serde(other)]
    Other,
}

/// Whether this names a folder or a file of the owner, and not a usual thing.
pub fn is_folder(thing: &str) -> bool {
    thing.starts_with(['~', '/'])
}

impl Rules {
    /// Whether this one is protected, if all of it is on.
    pub fn protects(&self, thing: &str) -> bool {
        match self.things.get(thing) {
            Some(change) => !change.open && (is_folder(thing) || Thing::of(thing).is_some()),
            None => Thing::of(thing).is_some(),
        }
    }

    /// Everything that is protected, in the order of the window.
    pub fn protected(&self) -> Vec<&str> {
        let usual = USUAL.iter().map(|thing| thing.id);
        let own = self.things.keys().map(String::as_str);
        let all = usual.chain(own.filter(|thing| is_folder(thing)));
        all.filter(|thing| self.protects(thing)).collect()
    }

    /// What a file or folder of the owner belongs to: `~/.ssh/work` to `ssh-keys`, `~/Documents/a.txt` to `~/Documents`. The innermost one
    /// counts. `None` if every program may open it. For links, take what they lead to.
    pub fn thing_of(&self, file: &str) -> Option<&str> {
        if !self.on {
            return None;
        }
        for thing in USUAL.iter().filter(|thing| self.protects(thing.id)) {
            for place in thing.places() {
                let place = format!("~/{place}");
                if file == place {
                    return Some(thing.id);
                }
                if let Some(rest) = below(file, &place) {
                    let name = rest.split('/').next().unwrap_or(rest);
                    return (!thing.leaves_open(name)).then_some(thing.id);
                }
            }
        }
        match self.things.get_key_value(file) {
            Some((folder, _)) if is_folder(folder) => Some(folder),
            _ => self.around(file),
        }
    }

    /// The innermost folder of the owner's own on the list that this one is in.
    fn around(&self, file: &str) -> Option<&str> {
        let own = self.things.keys().map(String::as_str);
        own.filter(|thing| is_folder(thing) && below(file, thing).is_some())
            .max_by_key(|thing| thing.len())
    }

    /// Whether anybody can open more after this step than before. Then it needs the owner's click, wherever it comes from.
    ///
    /// A folder in a protected one has a list of its own, and only that one counts there. So adding it can let somebody in.
    pub fn opens(&self, step: &Step) -> bool {
        match step {
            Step::TurnOff | Step::Open { .. } | Step::Allow { .. } | Step::Move { .. } => true,
            Step::Add { folder, programs } => self.around(folder).is_some_and(|around| {
                let may = self.programs(around);
                let mut new = programs.iter().filter(|one| !may.contains(one));
                new.any(|one| !one.does_what_others_say())
            }),
            Step::TurnOn | Step::Close { .. } | Step::Refuse { .. } | Step::Other => false,
        }
    }

    /// Who may open it, without the parts of Doma that help.
    pub fn programs(&self, thing: &str) -> BTreeSet<Program> {
        let mut programs: BTreeSet<Program> = Thing::of(thing)
            .into_iter()
            .flat_map(Thing::usual_programs)
            .collect();
        if let Some(change) = self.things.get(thing) {
            programs.retain(|program| !change.refuse.contains(program));
            programs.extend(change.allow.iter().cloned());
        }
        programs
    }

    /// The change of a thing. It is gone again afterwards if it says nothing.
    fn change(&mut self, thing: &str, with: impl FnOnce(&mut Change)) {
        let change = self.things.entry(thing.into()).or_default();
        with(change);
        if *change == Change::default() && !is_folder(thing) {
            self.things.remove(thing);
        }
    }

    /// `false` if it changes nothing, because it is so already or can't be.
    pub fn apply(&mut self, step: &Step) -> bool {
        let before = self.clone();
        match step {
            Step::TurnOn => self.on = true,
            Step::TurnOff => self.on = false,
            Step::Add { folder, programs } => {
                if can_be_protected(folder).is_ok()
                    && !self.things.contains_key(folder)
                    && self.things.keys().filter(|thing| is_folder(thing)).count() < MOST_FOLDERS
                {
                    let allow = programs.iter().filter(|one| !one.does_what_others_say());
                    let allow = allow.take(MOST_PROGRAMS).cloned().collect();
                    let change = Change {
                        allow,
                        ..Change::default()
                    };
                    self.things.insert(folder.clone(), change);
                }
            }
            Step::Close { thing } if Thing::of(thing).is_some() => {
                self.change(thing, |change| change.open = false);
            }
            Step::Open { thing } if is_folder(thing) => drop(self.things.remove(thing)),
            Step::Open { thing } if Thing::of(thing).is_some() => {
                self.change(thing, |change| change.open = true);
            }
            Step::Allow { thing, program } if self.is_known(thing) => {
                // `openssh:bin/ssh` is the usual `openssh*:bin/ssh`, and one line is enough for it.
                let usual = Thing::of(thing).into_iter().flat_map(Thing::usual_programs);
                let usual: Vec<Program> = usual.filter(|line| line.covers(program)).collect();
                self.change(thing, |change| {
                    change.refuse.retain(|line| !usual.contains(line));
                    if usual.is_empty()
                        && !program.does_what_others_say()
                        && change.allow.len() < MOST_PROGRAMS
                    {
                        change.allow.insert(program.clone());
                    }
                });
            }
            Step::Refuse { thing, program } if self.is_known(thing) => {
                let is_usual = is_usual(thing, program);
                self.change(thing, |change| {
                    change.allow.remove(program);
                    if is_usual {
                        change.refuse.insert(program.clone());
                    }
                });
            }
            // It can also be a folder that one of the list is in.
            Step::Move { from, to } if is_folder(from) && from != to => {
                let is_moved = |thing: &String| thing == from || below(thing, from).is_some();
                let moved: Vec<String> = self
                    .things
                    .keys()
                    .filter(|thing| is_moved(thing))
                    .cloned()
                    .collect();
                let new = |old: &String| format!("{to}{}", &old[from.len()..]);
                let is_possible = |old: &String| {
                    can_be_protected(&new(old)).is_ok() && !self.things.contains_key(&new(old))
                };
                if moved.iter().all(is_possible) {
                    for old in moved {
                        if let Some(change) = self.things.remove(&old) {
                            self.things.insert(new(&old), change);
                        }
                    }
                }
            }
            _ => {}
        }
        *self != before
    }

    fn is_known(&self, thing: &str) -> bool {
        Thing::of(thing).is_some() || (is_folder(thing) && self.things.contains_key(thing))
    }

    /// What the profile wants to be different here. `last` is what it said the last time, or `None` if that was never. Only what has changed
    /// in there since counts: a profile that hasn't heard yet of a click here mustn't take it back.
    pub fn wishes_of(&self, last: Option<&Rules>, profile: &InProfile) -> Wishes {
        let Some(wanted) = &profile.rules else {
            return Wishes::default();
        };
        let mut now = self.clone();
        let mut steps = last.unwrap_or(&Rules::default()).steps_to(wanted);
        steps.retain(|step| now.apply(step));
        let (mut asks, now) = steps.into_iter().partition(|step| self.opens(step));
        // An older Doma that went back in History, or a crash. Nobody has wanted that.
        if last.is_some() && !profile.was_seen {
            asks = Vec::new();
        }
        Wishes { now, asks }
    }

    /// The steps that make `wanted` of these, those that open nothing first.
    pub fn steps_to(&self, wanted: &Rules) -> Vec<Step> {
        let mut steps = Vec::new();
        if self.on != wanted.on {
            steps.push(if wanted.on {
                Step::TurnOn
            } else {
                Step::TurnOff
            });
        }
        let names: BTreeSet<&String> = self.things.keys().chain(wanted.things.keys()).collect();
        for name in names {
            let thing = name.clone();
            let is_new = is_folder(name) && !self.things.contains_key(name);
            if is_new {
                let programs = wanted.things[name].allow.clone();
                steps.push(Step::Add {
                    folder: thing,
                    programs,
                });
                continue;
            }
            if is_folder(name) && !wanted.things.contains_key(name) {
                steps.push(Step::Open { thing });
                continue;
            }
            match (self.protects(name), wanted.protects(name)) {
                (true, false) => steps.push(Step::Open {
                    thing: thing.clone(),
                }),
                (false, true) => steps.push(Step::Close {
                    thing: thing.clone(),
                }),
                _ => {}
            }
            let (now, then) = (self.programs(name), wanted.programs(name));
            let refused = now.difference(&then).cloned();
            steps.extend(refused.map(|program| Step::Refuse {
                thing: thing.clone(),
                program,
            }));
            let allowed = then.difference(&now).cloned();
            steps.extend(allowed.map(|program| Step::Allow {
                thing: thing.clone(),
                program,
            }));
        }
        let mut now = self.clone();
        steps.retain(|step| now.apply(step));
        steps.sort_by_key(|step| self.opens(step));
        steps
    }
}

fn is_usual(thing: &str, program: &Program) -> bool {
    Thing::of(thing).is_some_and(|thing| thing.usual_programs().any(|usual| usual == *program))
}

impl Step {
    /// After the name of whoever wants it: `let restic open ~/Documents`.
    pub fn words(&self) -> String {
        match self {
            Step::TurnOn => "protect your files again".into(),
            Step::TurnOff => "protect no files any more".into(),
            Step::Add { folder, .. } => format!("protect {folder}"),
            Step::Close { thing } => format!("protect {} again", in_words(thing)),
            Step::Open { thing } => format!("open {} to every program", in_words(thing)),
            Step::Allow { thing, program } => {
                format!("let {} open {}", name_of(thing, program), in_words(thing))
            }
            Step::Refuse { thing, program } => {
                format!(
                    "keep {} from opening {}",
                    name_of(thing, program),
                    in_words(thing)
                )
            }
            Step::Move { from, to } => format!("protect {to} in place of {from}"),
            Step::Other => "do something that this version of Doma doesn't know".into(),
        }
    }
}

/// `your SSH keys`, or `~/Documents`.
pub fn in_words(thing: &str) -> String {
    match Thing::of(thing) {
        Some(known) => known.words.into(),
        None => crate::clean(thing, 80),
    }
}

/// What people call a program: from the list, or else its file.
pub fn name_of(thing: &str, program: &Program) -> String {
    let known = Thing::of(thing).and_then(|thing| {
        let text = program.to_string();
        let mut names = thing.programs.iter();
        names.find(|(_, programs)| programs.contains(&text.as_str()))
    });
    match known {
        Some((name, _)) => (*name).into(),
        None => crate::clean(program.short(), 60),
    }
}

/// What is below a folder: `work/a` for `~/.ssh/work/a` in `~/.ssh`.
fn below<'a>(file: &'a str, folder: &str) -> Option<&'a str> {
    file.strip_prefix(folder)?.strip_prefix('/')
}

/// Turns a folder or a file that somebody has picked into its name on the list, or says why it can't be protected. `home` and `folder` are whole
/// paths without links in them.
pub fn folder_id(home: &Path, folder: &Path) -> Result<String, String> {
    let text = |path: &Path| path.to_str().map(str::to_owned).ok_or(ODD.to_owned());
    let id = match folder.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", text(rest)?),
        Err(_) => text(folder)?,
    };
    can_be_protected(&id)?;
    Ok(id)
}

const ODD: &str = "The name of this folder has letters that Doma can't read.";

/// Whether a folder or a file can be on the list, by its name there, and why not. [`Rules::apply`] looks at this, too, because a profile can say
/// anything. **The guard looks once more when it has the folder,** at where it really is: a link can lead to one that can't.
pub fn can_be_protected(id: &str) -> Result<(), String> {
    // Every program has something in these. Without them, nothing starts any more.
    const NEEDED: [&str; 9] = [
        ".config/doma",
        ".local/share/doma",
        ".local/state/doma",
        ".cache",
        ".local/share/applications",
        ".config/systemd",
        ".nix-profile",
        ".local/state/nix",
        ".config/autostart",
    ];
    /// Single files that a key can lie in, and that programs of all kinds read. Most of those can't be on a list at all, such as `bash`.
    const READ_BY_ALL: [&str; 13] = [
        ".profile",
        ".bashrc",
        ".bash_profile",
        ".bash_login",
        ".bash_logout",
        ".inputrc",
        ".zshrc",
        ".zshenv",
        ".zprofile",
        ".zlogin",
        ".config/fish/config.fish",
        ".gitconfig",
        ".config/git/config",
    ];
    if id == "~" {
        return Err("Your whole home folder can't be protected, because every program needs something in it. Choose a folder in it.".into());
    }
    let mut parts = id.split('/').skip(1);
    let is_odd = parts.any(|part| matches!(part, "" | "." | ".."));
    if is_odd || id.len() > LONGEST || id.chars().any(char::is_control) {
        return Err(ODD.into());
    }
    let Some(rest) = id.strip_prefix("~/").map(Path::new) else {
        let is_drive = id.starts_with("/run/media/") && id.split('/').count() > 4;
        return match is_drive {
            true => Ok(()),
            false => Err("Only your own folders can be protected.".into()),
        };
    };
    if NEEDED
        .iter()
        .any(|needed| Path::new(needed).starts_with(rest))
    {
        let name = rest.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!(
            "{name} can't be protected, because every program needs something in it. Choose a folder in it."
        ));
    }
    // The homes of apps in rooms are below one of these, and belong to their apps.
    if READ_BY_ALL.iter().any(|file| rest == Path::new(file)) {
        let name = rest.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!(
            "{name} can't be protected, because every shell or every Git reads it. Take the key out of it instead."
        ));
    }
    let usual = USUAL
        .iter()
        .find(|thing| thing.places().any(|place| rest.starts_with(place)));
    if let Some(thing) = usual {
        return Err(format!(
            "This folder is on the list already, as a part of {}.",
            thing.words
        ));
    }
    if NEEDED.iter().any(|needed| rest.starts_with(needed)) {
        return Err("Doma and your apps need this folder, so it can't be protected.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn allow(thing: &str, program: &str) -> Step {
        Step::Allow {
            thing: thing.into(),
            program: program.into(),
        }
    }

    fn refuse(thing: &str, program: &str) -> Step {
        Step::Refuse {
            thing: thing.into(),
            program: program.into(),
        }
    }

    fn add(folder: &str, programs: &[&str]) -> Step {
        Step::Add {
            folder: folder.into(),
            programs: programs
                .iter()
                .map(|program| Program::from(*program))
                .collect(),
        }
    }

    #[test]
    fn only_what_differs_is_kept() {
        let mut rules = Rules::default();
        assert_eq!(rules.protected().len(), USUAL.len());
        let ssh = |rules: &Rules| rules.programs("ssh-keys");
        let usual = ssh(&rules);
        assert!(rules.apply(&allow("ssh-keys", "restic:bin/restic")));
        assert!(
            !rules.apply(&allow("ssh-keys", "restic:bin/restic")),
            "it is there already"
        );
        assert!(
            !rules.apply(&allow("ssh-keys", "openssh*:bin/ssh")),
            "this is a usual one"
        );
        assert_eq!(ssh(&rules).len(), usual.len() + 1);
        assert!(rules.apply(&refuse("ssh-keys", "openssh*:bin/ssh-add")));
        assert_eq!(ssh(&rules).len(), usual.len());
        for back in [
            refuse("ssh-keys", "restic:bin/restic"),
            allow("ssh-keys", "openssh*:bin/ssh-add"),
        ] {
            assert!(rules.apply(&back));
        }
        // As **Allow a program…** writes it: the same as a usual one, so the window says it once.
        assert!(!rules.apply(&allow("ssh-keys", "openssh:bin/ssh")));
        assert!(rules.apply(&refuse("ssh-keys", "openssh*:bin/ssh")));
        assert!(rules.apply(&allow("ssh-keys", "openssh:bin/ssh")));
        assert_eq!(rules, Rules::default());
        // Nobody is on a list for good who does what others say.
        assert!(!rules.apply(&allow("ssh-keys", "bash:bin/bash")));
        assert!(!rules.apply(&allow("nothing", "restic:bin/restic")));
        assert!(!rules.apply(&Step::Other));
    }

    #[test]
    fn a_folder_of_the_owner() {
        let mut rules = Rules::default();
        assert!(
            !rules.apply(&allow("~/Documents", "restic:bin/restic")),
            "it isn't protected"
        );
        assert!(rules.apply(&add("~/Documents", &["libreoffice:*", "bash:bin/bash"])));
        assert_eq!(
            rules.programs("~/Documents"),
            BTreeSet::from(["libreoffice:*".into()])
        );
        assert!(
            !rules.apply(&add("~/Documents", &["restic:bin/restic"])),
            "adding it again lets nobody in"
        );
        assert!(rules.apply(&refuse("~/Documents", "libreoffice:*")));
        assert!(
            rules.protects("~/Documents"),
            "it is protected from everybody now"
        );
        let moved = Step::Move {
            from: "~/Documents".into(),
            to: "~/Papers".into(),
        };
        assert!(rules.apply(&moved) && !rules.protects("~/Documents"));
        assert_eq!(rules.protected().last(), Some(&"~/Papers"));
        let gone = Step::Open {
            thing: "~/Papers".into(),
        };
        assert!(rules.apply(&gone));
        assert_eq!(rules, Rules::default());
        let open = Step::Open {
            thing: "telegram".into(),
        };
        assert!(rules.apply(&open) && !rules.protects("telegram"));
        assert!(rules.apply(&Step::Close {
            thing: "telegram".into()
        }));
        assert_eq!(rules, Rules::default());
    }

    #[test]
    fn steps_lead_from_one_list_to_another() {
        let mut here = Rules::default();
        for step in [
            allow("ssh-keys", "restic:bin/restic"),
            add("~/Documents", &["libreoffice:*"]),
            add("~/Old", &[]),
        ] {
            assert!(here.apply(&step));
        }
        let mut there = Rules::default();
        for step in [
            Step::TurnOff,
            refuse("ssh-keys", "openssh*:bin/ssh-add"),
            add("~/Documents", &["gimp:*"]),
            add("~/Taxes", &["libreoffice:*"]),
            Step::Open {
                thing: "telegram".into(),
            },
        ] {
            assert!(there.apply(&step));
        }
        let steps = here.steps_to(&there);
        let mut now = here.clone();
        for step in &steps {
            assert!(now.apply(step), "{step:?}");
        }
        assert_eq!(now, there);
        let opens: Vec<String> = steps
            .iter()
            .filter(|step| here.opens(step))
            .map(Step::words)
            .collect();
        assert_eq!(
            opens,
            [
                "protect no files any more",
                "open your Telegram to every program",
                "let gimp open ~/Documents",
                "open ~/Old to every program"
            ]
        );
        // Without them, nobody can open more than before.
        let mut careful = here.clone();
        for step in steps.iter().filter(|step| !here.opens(step)) {
            careful.apply(step);
        }
        assert!(careful.on && careful.protects("~/Old") && careful.protects("telegram"));
        assert!(careful.programs("~/Documents").is_empty());
        assert!(here.steps_to(&here).is_empty());
    }

    fn seen(rules: &Rules) -> InProfile {
        InProfile {
            rules: Some(rules.clone()),
            was_seen: true,
        }
    }

    #[test]
    fn a_profile_that_is_behind_takes_nothing_back() {
        let nothing = Rules::default();
        let restic = allow("ssh-keys", "restic:bin/restic");
        let mut here = Rules::default();
        assert!(here.apply(&restic) && here.apply(&add("~/Documents", &["gimp:*"])));
        // It has never heard of these clicks, and says so.
        assert_eq!(here.wishes_of(None, &seen(&nothing)), Wishes::default());
        // It has written them down.
        assert_eq!(
            here.wishes_of(Some(&nothing), &seen(&here)),
            Wishes::default()
        );
        // Somebody has edited it meanwhile. What was clicked here since stays.
        let mut profile = here.clone();
        let gone = Step::Open {
            thing: "~/Documents".into(),
        };
        assert!(profile.apply(&gone));
        let last = here.clone();
        assert!(here.apply(&add("~/Taxes", &[])));
        assert_eq!(here.wishes_of(Some(&last), &seen(&profile)).asks, [gone]);
        // The file is gone.
        assert_eq!(
            here.wishes_of(Some(&last), &InProfile::default()),
            Wishes::default()
        );
    }

    #[test]
    fn a_new_installation_asks_once_and_a_crash_never() {
        let nothing = Rules::default();
        let restic = allow("ssh-keys", "restic:bin/restic");
        let documents = add("~/Documents", &["gimp:*"]);
        let mut there = Rules::default();
        assert!(there.apply(&restic) && there.apply(&documents));
        let found = InProfile {
            was_seen: false,
            ..seen(&there)
        };
        let wishes = Wishes {
            now: vec![documents],
            asks: vec![restic],
        };
        assert_eq!(nothing.wishes_of(None, &found), wishes);
        // This computer and the profile have agreed before, and then an older Doma was here. Only what is stricter counts.
        let wishes = Wishes {
            asks: vec![],
            ..wishes
        };
        assert_eq!(nothing.wishes_of(Some(&nothing), &found), wishes);
    }

    #[test]
    fn a_line_in_the_profile_opens_nothing_in_silence() {
        let mut here = Rules::default();
        assert!(here.apply(&add("~/Documents", &["gimp:*"])));
        // What the profile says goes through JSON or TOML, and not through a step.
        let profile = |folder: &str, program: &str| {
            let mut rules = here.clone();
            let allow = BTreeSet::from([program.into()]);
            let change = Change {
                allow,
                ..Change::default()
            };
            rules.things.insert(folder.into(), change);
            here.wishes_of(Some(&here), &seen(&rules))
        };
        for never in [
            "~/.ssh",
            "~/.ssh/work",
            "~/.config",
            "~",
            "~/",
            "~/x/../.ssh",
            "~/.",
            "/etc",
            "~//.ssh",
            "~sam/x",
        ] {
            assert_eq!(
                profile(never, "restic:bin/restic"),
                Wishes::default(),
                "{never}"
            );
        }
        // The innermost list counts, so this lets restic in.
        assert_eq!(
            profile("~/Documents/Taxes", "restic:bin/restic").asks.len(),
            1
        );
        for stricter in [
            ("~/Documents/Taxes", "gimp:*"),
            ("~/Documents/Taxes", "bash:bin/bash"),
            ("~/Documents2", "restic:bin/restic"),
        ] {
            let wishes = profile(stricter.0, stricter.1);
            assert!(
                wishes.now.len() == 1 && wishes.asks.is_empty(),
                "{stricter:?}"
            );
        }
    }

    #[test]
    fn what_a_file_belongs_to() {
        let mut rules = Rules::default();
        for folder in [
            "~/Documents",
            "~/Documents/Taxes",
            "~/.local/share/TelegramDesktop",
        ] {
            assert!(rules.apply(&add(folder, &[])));
        }
        for (file, thing) in [
            ("~/.ssh", Some("ssh-keys")),
            ("~/.ssh/id_ed25519", Some("ssh-keys")),
            ("~/.ssh/config", None),
            ("~/.sshx", None),
            ("~/Documents", Some("~/Documents")),
            ("~/Documents/a.txt", Some("~/Documents")),
            ("~/Documents/Taxes/2026/a.pdf", Some("~/Documents/Taxes")),
            ("~/.local/share/TelegramDesktop/tdata/x", Some("telegram")),
            (
                "~/.local/share/TelegramDesktop/log.txt",
                Some("~/.local/share/TelegramDesktop"),
            ),
            ("~/.local/share/doma/rooms/firefox/home/x", Some("firefox")),
            ("~/Projects/shop", None),
        ] {
            assert_eq!(rules.thing_of(file), thing, "{file}");
        }
        let moved = Step::Move {
            from: "~/Documents".into(),
            to: "~/Papers".into(),
        };
        assert!(rules.apply(&moved));
        assert_eq!(rules.thing_of("~/Papers/Taxes/x"), Some("~/Papers/Taxes"));
        // The folder that it is in has another name now.
        let above = |from: &str, to: &str| Step::Move {
            from: from.into(),
            to: to.into(),
        };
        assert!(rules.apply(&add("~/Work/Plans/2027", &[])));
        assert!(rules.apply(&above("~/Work", "~/Old work")));
        assert_eq!(
            rules.thing_of("~/Old work/Plans/2027/x"),
            Some("~/Old work/Plans/2027")
        );
        for (from, to) in [
            ("~/Old work", "~/.ssh"),
            ("~/none", "~/other"),
            ("~/Papers", "~/Papers"),
        ] {
            assert!(!rules.apply(&above(from, to)), "{from} {to}");
        }
        assert!(rules.apply(&Step::TurnOff) && rules.thing_of("~/.ssh/id_ed25519").is_none());
    }

    #[test]
    fn it_reads_what_a_newer_one_writes() {
        let text =
            r#"{"on":true,"new":1,"things":{"~/x":{"allow":["vm:7","a:b"],"new":2},"camera":{}}}"#;
        let rules: Rules = serde_json::from_str(text).unwrap();
        assert!(rules.protects("~/x") && !rules.protects("camera"));
        let again = serde_json::to_string(&rules).unwrap();
        assert!(
            again.contains("vm:7") && again.contains("camera"),
            "{again}"
        );
        assert_eq!(
            serde_json::from_str::<Step>(r#"{"step":"sing"}"#).unwrap(),
            Step::Other
        );
        assert_eq!(
            serde_json::from_str::<Rules>("{}").unwrap(),
            Rules::default()
        );
    }

    #[test]
    fn folders_that_can_be_protected() {
        let id = |folder: &str| folder_id(Path::new("/home/sam"), Path::new(folder));
        assert_eq!(id("/home/sam/Documents").unwrap(), "~/Documents");
        assert_eq!(
            id("/home/sam/.config/google-chrome").unwrap(),
            "~/.config/google-chrome"
        );
        assert_eq!(
            id("/run/media/sam/USB/Taxes").unwrap(),
            "/run/media/sam/USB/Taxes"
        );
        for folder in [
            "/home/sam",
            "/home/sam/.config",
            "/home/sam/.local",
            "/home/sam/.local/share/doma/rooms",
            "/etc",
            "/home/samuel/x",
            "/home/sam/.ssh",
            "/home/sam/.config/gh/x",
            "/run/media/sam",
            "/home/sam/.cache",
            "/home/sam/a\nb",
        ] {
            assert!(id(folder).is_err(), "{folder}");
        }
        // A single file, but none that every new shell reads.
        assert_eq!(id("/home/sam/.netrc").unwrap(), "~/.netrc");
        for file in [".bashrc", ".config/git/config"] {
            let why = id(&format!("/home/sam/{file}")).unwrap_err();
            assert!(why.ends_with("Take the key out of it instead."), "{why}");
        }
        assert!(id("/home/sam/.config/git/credentials").is_ok());
        let words = id("/home/sam/.ssh").unwrap_err();
        assert_eq!(
            words,
            "This folder is on the list already, as a part of your SSH keys."
        );
    }
}
