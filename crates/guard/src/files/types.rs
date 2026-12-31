//! What travels between the guard and whoever shows or changes the list, as JSON. **Only add fields, with a default.**

use super::list::{Thing, USUAL};
use super::program::fits;
use super::rules::{in_words, is_folder, name_of};
use super::{Elsewhere, InStore, Program, Rules};
use crate::clean;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Everything that the window shows.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct State {
    /// The one switch.
    pub on: bool,
    /// Why nothing is protected although it is on, as a sentence. Empty if all is well.
    pub trouble: String,
    pub rows: Vec<Row>,
    /// What counts, for [`Rules::thing_of`]: Explorer has to know what is protected when it moves something to the Trash or puts it into the
    /// profile.
    pub rules: Rules,
    /// The usual things that were there already when this began on this computer, by their IDs. If there are any, `doma-notifications` says once
    /// that they are protected now: a backup that runs as the owner misses them from then on.
    pub began_with: Vec<String>,
    /// What is protected beside the places on the list, for [`super::Closed`]: where a link has led, and what is in the Trash.
    pub elsewhere: Vec<Elsewhere>,
}

impl State {
    /// Where only the programs on a list can open anything, as whole paths, also behind a link. For whoever goes through all files of the owner
    /// by itself: the kernel would refuse each one in there. Reads the disk.
    pub fn closed(&self, home: &Path) -> Vec<PathBuf> {
        if !self.on || !self.trouble.is_empty() {
            return Vec::new();
        }
        let mut closed = Vec::new();
        for thing in self.rules.protected() {
            let places: Vec<PathBuf> = match Thing::of(thing) {
                Some(usual) => usual.places().map(|place| home.join(place)).collect(),
                None => vec![match thing.strip_prefix("~/") {
                    Some(rest) => home.join(rest),
                    None => thing.into(),
                }],
            };
            for place in places {
                closed.extend(place.canonicalize().ok().filter(|real| *real != place));
                closed.push(place);
            }
        }
        closed
    }
}

/// One protected thing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Row {
    /// As in [`Rules::things`].
    pub id: String,
    /// `SSH keys`, `Documents`.
    pub name: String,
    /// In a sentence: `your SSH keys`, `~/Documents`.
    pub words: String,
    pub icon: String,
    /// `~/.ssh`
    pub place: String,
    /// A folder or a file that the owner has added. **Remove** takes it off the list. A usual thing stays there and says that it isn't protected.
    pub is_own: bool,
    /// It is a single file. Only the guard knows that, and an older one never says it.
    pub is_file: bool,
    pub is_protected: bool,
    /// There is something to protect. If not, it is protected as soon as it comes.
    pub is_there: bool,
    pub programs: Vec<Allowed>,
    /// In place of the names of the programs, if it isn't empty.
    pub only: String,
    /// Since when only its programs could open it, without a gap. `None` if every program can, or if nobody knows.
    pub since: Option<Timestamp>,
    /// What is wrong with this one, as a sentence. Such as a Firefox that was open before this began: its room stays open until it is closed.
    pub trouble: String,
}

impl Row {
    /// The third column: `ssh, restic`.
    pub fn who(&self) -> String {
        if !self.is_protected {
            return "every program".into();
        }
        if !self.only.is_empty() {
            return self.only.clone();
        }
        let names: Vec<&str> = self.programs.iter().map(|one| one.name.as_str()).collect();
        match names.is_empty() {
            true => "nobody".into(),
            false => names.join(", "),
        }
    }
}

/// Who may open a thing, by the name that people know. For `ssh` these are three programs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Allowed {
    pub name: String,
    /// The name of an icon, or a whole path to one. Empty for a plain one.
    pub icon: String,
    /// To take it away, each of them has to go.
    pub programs: Vec<Program>,
    /// It is on Doma's own list, and nobody has added it.
    pub is_usual: bool,
}

/// The rows for these rules, as far as they say it. The guard adds what is on this computer.
pub fn rows(rules: &Rules) -> Vec<Row> {
    let usual = USUAL.iter().map(|thing| {
        let programs = rules.programs(thing.id);
        let (known, added): (Vec<Program>, Vec<Program>) = programs
            .into_iter()
            .partition(|program| thing.usual_programs().any(|usual| usual == *program));
        let known = thing.programs.iter().filter_map(|(name, _)| {
            let of_name = known
                .iter()
                .filter(|program| name_of(thing.id, program) == *name);
            let programs: Vec<Program> = of_name.cloned().collect();
            (!programs.is_empty()).then(|| Allowed {
                name: (*name).into(),
                icon: thing.icon.into(),
                programs,
                is_usual: true,
            })
        });
        Row {
            id: thing.id.into(),
            name: thing.name.into(),
            words: thing.words.into(),
            icon: thing.icon.into(),
            place: thing.place.into(),
            is_protected: rules.protects(thing.id),
            is_there: true,
            programs: known.chain(added.into_iter().map(by_itself)).collect(),
            only: thing.only.into(),
            ..Row::default()
        }
    });
    let own = rules
        .things
        .keys()
        .filter(|thing| is_folder(thing))
        .map(|folder| Row {
            id: folder.clone(),
            name: clean(folder.rsplit('/').next().unwrap_or(folder), 60),
            words: in_words(folder),
            icon: "folder".into(),
            place: clean(folder, 200),
            is_own: true,
            is_protected: rules.protects(folder),
            is_there: true,
            programs: rules.programs(folder).into_iter().map(by_itself).collect(),
            ..Row::default()
        });
    usual.chain(own).collect()
}

fn by_itself(program: Program) -> Allowed {
    Allowed {
        name: clean(program.short(), 60),
        programs: vec![program],
        ..Allowed::default()
    }
}

/// What the guard knows about a program that somebody wants to allow.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Seen {
    pub name: String,
    pub icon: String,
    /// What gets onto the list. `None`: it can't be allowed for good.
    pub program: Option<Program>,
    /// Why not, as a sentence: [`Program::why_not`], or that other programs can change it.
    pub why_not: String,
    /// What the owner should know before they allow it: [`Program::careful`].
    pub careful: String,
}

/// What somebody wanted to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wanted {
    /// Its length, its rights, or its name.
    Change,
    Delete,
    /// A new file or folder in there.
    Make,
    /// To talk to the program that listens at a socket.
    Reach,
    /// Also whatever a newer guard says.
    #[default]
    #[serde(other)]
    Open,
}

/// Why a program was refused, if that isn't clear. The kernel says it, or the guard finds out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    /// It has a name from the list and runs in a user namespace of its own, where it could be anything: a dev container, or VS Code in a
    /// Linux of its own.
    InContainer,
    /// It is on the list and has loaded something from [`Refused::from`] that isn't known.
    ForeignCode,
    /// It has a name from the list, but Nix has built it on this computer. Everybody can have Nix build a program with this name.
    BuiltHere,
    /// It is on the list, but something like `strace` has started it or holds it.
    Watched,
    /// It is on the list, and Doma didn't know it yet because it had only just come. Now it does. There is no balloon for this.
    TooNew,
    /// It isn't on the list. Also whatever a newer guard says.
    #[default]
    #[serde(other)]
    NotListed,
}

/// Something that was refused. Many in a row of the same program for the same thing are one.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Refused {
    pub id: u64,
    pub first: Timestamp,
    pub last: Timestamp,
    pub times: u32,
    /// As in [`Rules::things`].
    pub thing: String,
    /// The first one that was refused: `~/.ssh/id_ed25519`. Cleaned.
    pub file: String,
    pub wanted: Wanted,
    /// `A build script of the project shop`, `LibreOffice`, `cat`. Cleaned, and a name is all that is known of a program that has ended.
    pub who: String,
    /// Who has started it, if that is somebody else: `Claude Code`.
    pub starter: String,
    /// What that one has started: `cargo`. Empty if it is the program itself.
    pub started: String,
    pub why: Why,
    /// For [`Why::ForeignCode`], where that is from: `~/miniconda3/lib`. Cleaned.
    pub from: String,
    /// When the owner should have heard of it the last time. `None` if it isn't worth a balloon, and then it is only in the list. **The guard
    /// alone decides that,** so whoever shows the balloons asks for nothing else.
    pub balloon: Option<Timestamp>,
    /// **Allow** has something to offer. Without that, whoever wanted it has ended, and is no program that can be allowed for good.
    pub can_allow: bool,
}

impl Refused {
    /// Of the balloon: `Refused: your SSH keys`.
    pub fn title(&self) -> String {
        format!("Refused: {}", in_words(&self.thing))
    }

    /// `A build script of the project shop wanted to open ~/.ssh/id_ed25519. Claude Code had started cargo there.` If the program is on the
    /// list, the second sentence says why it was refused all the same.
    pub fn sentence(&self) -> String {
        let who = match self.who.is_empty() {
            true => "A program",
            false => &self.who,
        };
        let wanted = match self.wanted {
            Wanted::Open => "open",
            Wanted::Change => "change",
            Wanted::Delete => "delete",
            Wanted::Make => "make",
            Wanted::Reach => "talk to",
        };
        let mut words = format!("{who} wanted to {wanted} {}.", self.file);
        let because = self.because();
        if !because.is_empty() {
            return format!("{words} {because}");
        }
        match (self.starter.as_str(), self.started.as_str()) {
            ("", _) => {}
            (starter, "") => words += &format!(" {starter} had started it."),
            (starter, started) => words += &format!(" {starter} had started {started} there."),
        }
        words
    }

    /// Why a program was refused that seems to be on the list, as a sentence. Empty if it isn't. The question has it, too, and doesn't offer
    /// **From now on** then, because that is so already and doesn't help.
    pub fn because(&self) -> String {
        match self.why {
            Why::NotListed => String::new(),
            Why::InContainer => {
                "It runs in a container of its own, so Doma can't tell whether it is the real one."
                    .into()
            }
            Why::ForeignCode if self.from.is_empty() => {
                "It is on the list, but runs with code that Doma doesn't know.".into()
            }
            Why::ForeignCode => {
                format!("It is on the list, but runs with code from {}.", self.from)
            }
            Why::BuiltHere => {
                "It is called like one on the list, but was built on this computer.".into()
            }
            Why::Watched => "It is on the list, but another program looks into it.".into(),
            Why::TooNew => "It is on the list, but had only just come. Now it works.".into(),
        }
    }
}

/// What `services/room` says when it starts an app, or another program in a room that is open.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct InRoom {
    /// The ID of the app: `firefox`, `flathub.org.telegram.desktop`.
    pub app: String,
    /// For people: `Firefox`.
    pub name: String,
    pub icon: String,
    /// The program that starts, and the package that the app is from, both with all links followed.
    pub program: PathBuf,
    pub package: Option<PathBuf>,
    /// Folders of the owner's that show in the room as if they were the system's or the app's: for Flathub and downloads.
    pub trees: Vec<PathBuf>,
}

impl InRoom {
    /// How a list names this app. In a room, Doma knows which app it is, also if its program is one that many share: Obsidian runs in
    /// `electron`, and is `obsidian:*` here.
    pub fn listed(&self) -> Program {
        match self.of_package() {
            Some(found) => Program::Package {
                package: found.package,
                file: "*".into(),
            },
            None => Program::App(self.app.clone()),
        }
    }

    /// Whether this app is meant by a line of a list. All of its room counts as one, so only the package has to fit. **Prove the package first.**
    pub fn is(&self, listed: &Program) -> bool {
        match (listed, self.of_package()) {
            (Program::Package { package, .. }, Some(found)) => {
                // Outside of a room, `chromium` is only a script that starts `chromium-unwrapped`, so that is what stands on a list.
                let bare = package.strip_suffix("-unwrapped").unwrap_or(package);
                (fits(package, &found.package) || fits(bare, &found.package))
                    && !self.listed().does_what_others_say()
            }
            (Program::App(id), None) => *id == self.app,
            _ => false,
        }
    }

    /// What comes from elsewhere belongs to the owner, whatever it says about a package.
    fn of_package(&self) -> Option<InStore> {
        let mut foreign = ["flathub.", "download."].iter();
        if foreign.any(|start| self.app.starts_with(start)) {
            return None;
        }
        InStore::of(
            &self
                .package
                .as_ref()
                .map_or(self.program.clone(), |package| package.join("*")),
        )
    }
}

/// What the guard says about it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct RoomSaid {
    /// The program may not go into this room, because something of the app is protected and this isn't the app. A sentence for the owner.
    pub no: String,
    /// What is in this room may open something protected. So everything around it has to be the system's own.
    pub is_careful: bool,
}

/// What has become of the list in the profile.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Settled {
    /// What counts now. The profile should say the same.
    pub rules: Rules,
    /// The profile opens something, and nobody has answered yet whether it may. Leave it as it is, and ask again after `files_changed`.
    pub waits: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Step;

    #[test]
    fn a_balloon_says_what_was_refused() {
        let mut refused = Refused {
            thing: "ssh-keys".into(),
            file: "~/.ssh/id_ed25519".into(),
            who: "A build script of the project shop".into(),
            starter: "Claude Code".into(),
            started: "cargo".into(),
            ..Refused::default()
        };
        assert_eq!(refused.title(), "Refused: your SSH keys");
        assert_eq!(
            refused.sentence(),
            "A build script of the project shop wanted to open ~/.ssh/id_ed25519. Claude Code had started cargo there."
        );
        refused = Refused {
            thing: "~/Documents".into(),
            file: "~/Documents/a.txt".into(),
            wanted: Wanted::Delete,
            ..Refused::default()
        };
        assert_eq!(refused.title(), "Refused: ~/Documents");
        assert_eq!(
            refused.sentence(),
            "A program wanted to delete ~/Documents/a.txt."
        );
        refused = Refused {
            who: "ssh".into(),
            file: "~/.ssh/id_ed25519".into(),
            starter: "Terminal".into(),
            why: Why::ForeignCode,
            from: "~/miniconda3/lib".into(),
            ..Refused::default()
        };
        assert_eq!(
            refused.sentence(),
            "ssh wanted to open ~/.ssh/id_ed25519. It is on the list, but runs with code from ~/miniconda3/lib."
        );
        let newer: Refused = serde_json::from_str(r#"{"why":"asleep"}"#).unwrap();
        assert_eq!(newer.why, Why::NotListed);
    }

    #[test]
    fn whoever_goes_through_all_files_knows_where_not_to() {
        let folder = tempfile::tempdir().unwrap();
        let home = folder.path().canonicalize().unwrap();
        std::fs::create_dir_all(home.join("dotfiles/ssh")).unwrap();
        std::os::unix::fs::symlink("dotfiles/ssh", home.join(".ssh")).unwrap();
        let mut state = State {
            on: true,
            ..State::default()
        };
        for step in [
            Step::Add {
                folder: "~/.netrc".into(),
                programs: Default::default(),
            },
            Step::Open {
                thing: "telegram".into(),
            },
        ] {
            assert!(state.rules.apply(&step));
        }
        let closed = state.closed(&home);
        for place in [".ssh", "dotfiles/ssh", ".config/gh", ".netrc"] {
            assert!(closed.contains(&home.join(place)), "{place}");
        }
        assert!(!closed.contains(&home.join(".local/share/TelegramDesktop/tdata")));
        // Every program can open all of it.
        state.trouble = "This version of Linux can't protect files.".into();
        assert!(state.closed(&home).is_empty());
    }

    #[test]
    fn an_app_in_its_room_is_known_by_its_package() {
        let store = |rest: &str| {
            PathBuf::from("/nix/store/fhydhyv46w7dz1m0jm3bnvbxyim32xh0-".to_owned() + rest)
        };
        let room = |app: &str, package: Option<&str>, program: &str| InRoom {
            app: app.into(),
            package: package.map(store),
            program: store(program),
            ..InRoom::default()
        };
        let is = |room: &InRoom, listed: &str| room.is(&listed.into());
        let obsidian = room(
            "obsidian",
            Some("obsidian-1.10.3"),
            "obsidian-1.10.3/bin/obsidian",
        );
        assert_eq!(obsidian.listed().to_string(), "obsidian:*");
        assert!(is(&obsidian, "obsidian:*") && !is(&obsidian, "app:obsidian"));
        // The program that starts is a script, and becomes the one on the list.
        let firefox = room("firefox", None, "firefox-162.0.2/bin/firefox");
        assert!(is(&firefox, "firefox*:lib/firefox*/firefox*") && !is(&firefox, "obsidian:*"));
        // Its files belong to the owner, whatever is around them.
        let id = "flathub.org.mozilla.firefox";
        let flathub = room(id, Some("firefox-162.0.2"), "firefox-162.0.2/bin/firefox");
        assert!(is(&flathub, &format!("app:{id}")) && !is(&flathub, "firefox*:*"));
        // Outside of its room, only the program that its script starts can be known.
        let chromium = room(
            "chromium",
            Some("chromium-150.0"),
            "chromium-150.0/bin/chromium",
        );
        assert!(is(&chromium, "chromium-unwrapped:*") && is(&chromium, "chromium:*"));
        assert!(!is(&chromium, "chrome-unwrapped:*") && !is(&obsidian, "chromium-unwrapped:*"));
        let shell = room("bash", None, "bash-5.3/bin/bash");
        assert!(shell.listed().does_what_others_say() && !is(&shell, "bash*:*"));
    }

    #[test]
    fn the_window_shows_the_list() {
        let mut rules = Rules::default();
        let rows_now = rows(&rules);
        let who: Vec<String> = rows_now.iter().map(Row::who).collect();
        assert_eq!(
            who,
            [
                "ssh",
                "gh",
                "Firefox",
                "1Password",
                "Telegram",
                "the app that saved it"
            ]
        );
        for step in [
            Step::Allow {
                thing: "ssh-keys".into(),
                program: "restic:bin/restic".into(),
            },
            Step::Open {
                thing: "telegram".into(),
            },
            Step::Add {
                folder: "~/Documents/Taxes".into(),
                programs: Default::default(),
            },
        ] {
            assert!(rules.apply(&step));
        }
        let rows = rows(&rules);
        assert_eq!(rows[0].who(), "ssh, restic");
        assert_eq!(rows[0].programs[0].programs.len(), 3);
        assert_eq!(rows[4].who(), "every program");
        assert_eq!(
            (rows[6].name.as_str(), rows[6].who().as_str()),
            ("Taxes", "nobody")
        );
        assert!(rows[6].is_own && rows[6].place == "~/Documents/Taxes");
    }
}
