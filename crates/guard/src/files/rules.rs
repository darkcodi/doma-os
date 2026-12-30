//! What the owner has changed about the list. It travels with the profile, and the guard keeps the copy that counts.
//!
//! Everything that can be changed is a [`Step`]. So a click in a window, a question and a change in the profile go the same way, and all of
//! them know which steps open something ([`Step::opens`]).

use super::Program;
use super::list::{Thing, USUAL};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// More would be a mistake, or somebody who wants to fill the memory of the kernel.
pub const MOST_FOLDERS: usize = 100;
pub const MOST_PROGRAMS: usize = 200;

/// Only what differs from [`USUAL`], so that a newer Doma can add to that list.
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

/// One change of the list. Things are named as in [`Rules::things`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "step")]
pub enum Step {
    TurnOn,
    TurnOff,
    /// Protects a folder of the owner. Who may open it is only taken if it wasn't protected before.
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
    /// A folder of the owner has another name now.
    Move {
        from: String,
        to: String,
    },
    /// From a newer program. It does nothing.
    #[serde(other)]
    Other,
}

/// Whether this names a folder of the owner, and not a usual thing.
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
                if is_folder(folder)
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
                let is_usual = is_usual(thing, program);
                self.change(thing, |change| {
                    change.refuse.remove(program);
                    if !is_usual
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
            Step::Move { from, to } if is_folder(from) && is_folder(to) => {
                if !self.things.contains_key(to)
                    && let Some(change) = self.things.remove(from)
                {
                    self.things.insert(to.clone(), change);
                }
            }
            _ => {}
        }
        *self != before
    }

    fn is_known(&self, thing: &str) -> bool {
        Thing::of(thing).is_some() || (is_folder(thing) && self.things.contains_key(thing))
    }

    /// What the profile wants to be different here, those that open nothing first. `last` is what it said the last time, or
    /// [`Rules::default`] if that was never. Only what has changed in there since counts: a profile that hasn't heard yet of a click here
    /// mustn't take it back.
    pub fn wishes_of(&self, last: &Rules, profile: &Rules) -> Vec<Step> {
        let mut now = self.clone();
        let mut steps = last.steps_to(profile);
        steps.retain(|step| now.apply(step));
        steps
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
        steps.sort_by_key(Step::opens);
        steps
    }
}

fn is_usual(thing: &str, program: &Program) -> bool {
    Thing::of(thing).is_some_and(|thing| thing.usual_programs().any(|usual| usual == *program))
}

impl Step {
    /// Whether anybody can open more after it than before. Then it needs the owner's click, wherever it comes from.
    pub fn opens(&self) -> bool {
        match self {
            Step::TurnOff | Step::Open { .. } | Step::Allow { .. } | Step::Move { .. } => true,
            Step::TurnOn
            | Step::Add { .. }
            | Step::Close { .. }
            | Step::Refuse { .. }
            | Step::Other => false,
        }
    }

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

/// Turns a folder that somebody has picked into its name on the list, or says why it can't be protected. `home` and `folder` are whole paths
/// without links in them.
pub fn folder_id(home: &std::path::Path, folder: &std::path::Path) -> Result<String, String> {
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
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let is_drive = folder.starts_with("/run/media") && folder.components().count() > 4;
    let Ok(rest) = folder.strip_prefix(home) else {
        if is_drive {
            return Ok(folder.display().to_string());
        }
        return Err("Only your own folders can be protected.".into());
    };
    if rest.as_os_str().is_empty() {
        return Err("Your whole home folder can't be protected, because every program needs something in it. Choose a folder in it.".into());
    }
    let needed = NEEDED.iter().map(std::path::Path::new);
    if needed.clone().any(|needed| needed.starts_with(rest)) {
        return Err(format!(
            "{name} can't be protected, because every program needs something in it. Choose a folder in it."
        ));
    }
    if needed.into_iter().any(|needed| rest.starts_with(needed)) {
        return Err("Doma and your apps need this folder, so it can't be protected.".into());
    }
    if rest
        .to_str()
        .is_none_or(|text| text.chars().any(char::is_control))
    {
        return Err("The name of this folder has letters that Doma can't read.".into());
    }
    for thing in &USUAL {
        for place in thing.places() {
            if rest.starts_with(&place) {
                return Err(format!(
                    "This folder is protected already, with {}.",
                    thing.words
                ));
            }
        }
    }
    Ok(format!("~/{}", rest.display()))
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
            .filter(|step| step.opens())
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
        for step in steps.iter().filter(|step| !step.opens()) {
            careful.apply(step);
        }
        assert!(careful.on && careful.protects("~/Old") && careful.protects("telegram"));
        assert!(careful.programs("~/Documents").is_empty());
        assert!(here.steps_to(&here).is_empty());
    }

    #[test]
    fn a_profile_that_is_behind_takes_nothing_back() {
        let nothing = Rules::default();
        let restic = allow("ssh-keys", "restic:bin/restic");
        let mut here = Rules::default();
        assert!(here.apply(&restic) && here.apply(&add("~/Documents", &["gimp:*"])));
        // It has never heard of these clicks, and says so.
        assert!(here.wishes_of(&nothing, &nothing).is_empty());
        // It has written them down.
        assert!(here.wishes_of(&nothing, &here).is_empty());
        // On another computer, with the same profile. Only the first needs nobody.
        let wishes = nothing.wishes_of(&nothing, &here);
        let opens: Vec<bool> = wishes.iter().map(Step::opens).collect();
        assert_eq!(opens, [false, true]);
        assert_eq!(wishes[1], restic);
        // Somebody has edited it meanwhile. What was clicked here since stays.
        let mut profile = here.clone();
        let gone = Step::Open {
            thing: "~/Documents".into(),
        };
        assert!(profile.apply(&gone));
        let last = here.clone();
        assert!(here.apply(&add("~/Taxes", &[])));
        assert_eq!(here.wishes_of(&last, &profile), [gone]);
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
        let words = id("/home/sam/.ssh").unwrap_err();
        assert_eq!(
            words,
            "This folder is protected already, with your SSH keys."
        );
    }
}
