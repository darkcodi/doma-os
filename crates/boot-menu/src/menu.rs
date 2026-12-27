//! What is in the menu, and what each key does.

use crate::entries::Entry;
use crate::names::{Commit, Notes, day, readable};
use crate::trust::State;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// What systemd-boot calls its system.
    pub id: String,
    /// The number of the commit. Without one, it is a system that no commit in the list has.
    pub commit: Option<u32>,
    /// As in History.
    pub words: String,
    pub made: String,
    pub state: &'static str,
}

/// What starts now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// What systemd-boot calls it.
    pub id: String,
    /// The commit that the computer goes to.
    pub commit: Option<u32>,
}

/// A sentence that begins with the name of a version, which may have to be shortened to fit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sentence {
    pub name: String,
    pub rest: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    List,
    Start,
    Others,
    Firmware,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Left,
    Right,
    Tab,
    Return,
    Escape,
    Letter(char),
    /// One that the menu has no use for.
    Other,
}

impl Key {
    /// Whether it opens the menu from the quiet picture, which names the first one.
    pub fn opens(self) -> bool {
        matches!(self, Key::Letter(' ') | Key::Up | Key::Down | Key::Escape)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Something looks different now.
    Draw,
    /// This version, because somebody has chosen it.
    Start(usize),
    /// Whatever systemd-boot takes by itself.
    GoOn,
    /// The menu of systemd-boot, which also has other systems.
    Others,
    /// The settings of the firmware.
    Firmware,
}

pub struct Menu {
    pub versions: Vec<Version>,
    /// The one that starts if nobody chooses.
    pub default: usize,
    /// What systemd-boot calls that. Another entry can lead to the same system.
    by_itself: String,
    pub chosen: usize,
    /// The first line that shows, and how many there is room for.
    pub top: usize,
    pub rows: usize,
    pub focus: Focus,
    /// What went wrong at the last start.
    pub trouble: Option<Sentence>,
    /// It goes on by itself after so many seconds.
    pub seconds: Option<u32>,
    /// Whether the firmware can be asked to show its settings.
    pub has_firmware: bool,
}

/// How long the menu waits after a start that failed. Whoever isn't there doesn't have to come.
const PATIENCE: u32 = 10;

/// What a line of the list leads to.
struct Line<'a> {
    entry: &'a Entry,
    commit: Option<&'a Commit>,
}

impl Line<'_> {
    fn number(&self) -> Option<u32> {
        Some(self.commit?.number)
    }
}

/// Each commit that can be started, and then each entry whose system none of them has.
fn lines<'a>(entries: &'a [Entry], notes: &'a Notes) -> Vec<Line<'a>> {
    // Parts of a version that can be started by themselves have its number, too, and a longer title.
    let entry_of = |commit: &Commit| {
        let same = entries
            .iter()
            .filter(|entry| entry.number() == Some(commit.words.number));
        same.min_by_key(|entry| entry.title.len())
    };
    let commits = notes.commits.iter().filter_map(|commit| {
        Some(Line {
            entry: entry_of(commit)?,
            commit: Some(commit),
        })
    });
    let mut lines: Vec<Line> = commits.collect();
    let all = lines.len();
    for entry in entries {
        if !lines[..all]
            .iter()
            .any(|line| line.entry.same_system(entry))
        {
            lines.push(Line {
                entry,
                commit: None,
            });
        }
    }
    lines
}

impl Menu {
    /// `takes` is the place of the entry that systemd-boot takes by itself, `state` is what the last start has written down, and
    /// `has` says which letters can be drawn.
    pub fn new(
        entries: &[Entry],
        takes: usize,
        state: &State,
        notes: &Notes,
        has: impl Fn(char) -> bool,
    ) -> Menu {
        let lines = lines(entries, notes);
        let first_with =
            |entry: &Entry| lines.iter().position(|line| line.entry.same_system(entry));
        let here = notes
            .here
            .and_then(|here| lines.iter().position(|line| line.number() == Some(here)));
        // Whatever has been written down: systemd-boot decides which system it is. If that isn't the one of `here`, because it
        // didn't start, the newest commit with that system stands for it.
        let takes = entries.get(takes);
        let default = takes.and_then(|takes| {
            let here = here.filter(|here| lines[*here].entry.same_system(takes));
            here.or_else(|| first_with(takes))
        });
        let default = default.unwrap_or(0);

        let last = state.last.as_deref();
        let last = last.and_then(|last| {
            entries
                .iter()
                .find(|entry| entry.id.eq_ignore_ascii_case(last))
        });
        let started = last.and_then(|last| {
            let same = |line: &Line| line.entry.same_system(last);
            let exactly = lines
                .iter()
                .position(|line| same(line) && line.number() == state.commit);
            // What wasn't committed yet may be a commit by now. And an earlier menu doesn't say which commit it was.
            let unknown = matches!(state.commit, None | Some(0));
            exactly.or_else(|| here.filter(|here| unknown && same(&lines[*here])))
        });
        let versions: Vec<Version> = lines
            .iter()
            .enumerate()
            .map(|(place, Line { entry, commit })| {
                let known = match commit {
                    Some(commit) => Some(&commit.words),
                    None => entry.number().and_then(|number| notes.of(number)),
                };
                let built = || day(entry.version.rsplit_once("built on ")?.1);
                let made = known.map(|known| known.made.clone()).or_else(built);
                let name = match (known, entry.number()) {
                    (Some(known), _) => readable(&known.words, &has),
                    (None, Some(_)) => None,
                    (None, None) => readable(&entry.title, &has),
                };
                let commit = commit.map(|commit| commit.number);
                let words = name.unwrap_or_else(|| match commit.or(entry.number()) {
                    Some(0) => "Not committed yet".into(),
                    Some(number) => format!("Version {number}"),
                    None => "Another system".into(),
                });
                let state = match entry.left {
                    Some(0) => "Didn’t start",
                    Some(_) if entry.done > 0 => "Didn’t start yet",
                    Some(_) => "New",
                    None if started == Some(place) => "Started last",
                    None => "",
                };
                Version {
                    id: entry.id.clone(),
                    commit,
                    words,
                    made: made.unwrap_or_default(),
                    state,
                }
            })
            .collect();
        // A version that was the last one to be started, and still hasn't proved itself.
        let stuck = last.filter(|last| last.done > 0);
        let stuck = stuck.and_then(|stuck| started.or_else(|| first_with(stuck)));
        let trouble = stuck.map(|stuck| {
            let rest = match stuck == default {
                true => " didn’t get as far as the sign-in.",
                false => " didn’t start.",
            };
            Sentence {
                name: versions[stuck].words.clone(),
                rest: rest.into(),
            }
        });
        Menu {
            default,
            by_itself: takes.map(|takes| takes.id.clone()).unwrap_or_default(),
            chosen: default,
            top: 0,
            rows: 1,
            focus: Focus::List,
            seconds: trouble.is_some().then_some(PATIENCE),
            trouble,
            versions,
            has_firmware: false,
        }
    }

    /// Whether it shows without a key.
    pub fn opens_by_itself(&self) -> bool {
        self.trouble.is_some()
    }

    /// What happens next, in words.
    pub fn countdown(&self) -> Option<Sentence> {
        let seconds = self.seconds?;
        let s = if seconds == 1 { "" } else { "s" };
        Some(Sentence {
            name: self.versions.get(self.default)?.words.clone(),
            rest: format!(" starts in {seconds} second{s}."),
        })
    }

    /// What starts with this, for systemd-boot and for the note about it. Nothing if that isn't known in here.
    pub fn start(&self, action: &Action) -> Option<Start> {
        let (line, by_itself) = match action {
            Action::Start(line) => (*line, None),
            Action::GoOn => (self.default, Some(&self.by_itself)),
            _ => return None,
        };
        let version = self.versions.get(line)?;
        Some(Start {
            id: by_itself.unwrap_or(&version.id).clone(),
            commit: version.commit,
        })
    }

    /// One second is over.
    pub fn tick(&mut self) -> Option<Action> {
        let seconds = self.seconds.as_mut()?;
        *seconds = seconds.saturating_sub(1);
        Some(if *seconds == 0 {
            Action::GoOn
        } else {
            Action::Draw
        })
    }

    /// Sets how many lines there is room for.
    pub fn room_for(&mut self, rows: usize) {
        self.rows = rows.max(1);
        self.choose(self.chosen);
    }

    fn choose(&mut self, line: usize) {
        self.chosen = line.min(self.versions.len().saturating_sub(1));
        self.top = self
            .top
            .min(self.chosen)
            .max((self.chosen + 1).saturating_sub(self.rows));
    }

    pub fn press(&mut self, key: Key) -> Action {
        // Somebody is there.
        self.seconds = None;
        let chosen = self.chosen;
        match key {
            Key::Up => self.choose(chosen.saturating_sub(1)),
            Key::Down => self.choose(chosen + 1),
            Key::PageUp => self.choose(chosen.saturating_sub(self.rows)),
            Key::PageDown => self.choose(chosen + self.rows),
            Key::Home => self.choose(0),
            Key::End => self.choose(self.versions.len()),
            Key::Tab | Key::Right => self.focus = self.next(),
            Key::Left => {
                // The list is before the first button, and two steps are one back.
                let all = if self.has_firmware { 4 } else { 3 };
                (1..all).for_each(|_| self.focus = self.next());
            }
            Key::Escape => return Action::GoOn,
            Key::Letter('s' | 'S') => return Action::Start(chosen),
            Key::Letter('o' | 'O') => return Action::Others,
            Key::Letter('f' | 'F') if self.has_firmware => return Action::Firmware,
            Key::Return | Key::Letter(' ') => match self.focus {
                Focus::Others => return Action::Others,
                Focus::Firmware => return Action::Firmware,
                Focus::Start => return Action::Start(chosen),
                // The space bar has opened the menu, and may still be held down.
                Focus::List if key == Key::Return => return Action::Start(chosen),
                Focus::List => {}
            },
            _ => {}
        }
        if matches!(
            key,
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Home | Key::End
        ) {
            self.focus = Focus::List;
        }
        Action::Draw
    }

    fn next(&self) -> Focus {
        match self.focus {
            Focus::List => Focus::Start,
            Focus::Start => Focus::Others,
            Focus::Others if self.has_firmware => Focus::Firmware,
            Focus::Others | Focus::Firmware => Focus::List,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started(last: Option<&str>, commit: Option<u32>) -> State {
        State {
            last: last.map(String::from),
            commit,
            ..State::default()
        }
    }

    fn menu(names: &[&str], last: Option<&str>) -> Menu {
        let entries: Vec<Entry> = names
            .iter()
            .enumerate()
            .map(|(place, name)| {
                let number = names.len() - place;
                let content = format!(
                    "version Generation {number} x, built on 2026-12-0{number}\nlinux /k\n"
                );
                Entry::read(name, &content).unwrap()
            })
            .collect();
        let notes =
            Notes::read("version 1 2026-12-01 09:30 Harbor\nversion 2 2026-12-02 10:00 Terminal\n");
        let default = entries
            .iter()
            .position(|entry| !entry.failed())
            .unwrap_or(0);
        Menu::new(&entries, default, &started(last, None), &notes, |_| true)
    }

    fn said(sentence: Option<Sentence>) -> String {
        let Sentence { name, rest } = sentence.unwrap();
        format!("“{name}”{rest}")
    }

    fn states(menu: &Menu) -> Vec<(&str, &str, &str)> {
        menu.versions
            .iter()
            .map(|version| (&*version.words, &*version.made, version.state))
            .collect()
    }

    #[test]
    fn versions_have_the_names_of_history() {
        let menu = menu(&["c+3.conf", "b.conf", "a+0-3.conf"], Some("b.conf"));
        assert_eq!(
            states(&menu),
            [
                // Nobody has written down its words.
                ("Version 3", "3 Dec", "New"),
                ("Terminal", "2 Dec, 10:00", "Started last"),
                ("Harbor", "1 Dec, 09:30", "Didn’t start"),
            ]
        );
        assert!(!menu.opens_by_itself());
    }

    #[test]
    fn after_a_start_that_failed_it_shows_by_itself_and_goes_on_by_itself() {
        let mut again = menu(&["b+2-1.conf", "a.conf"], Some("b.conf"));
        assert!(again.opens_by_itself());
        assert_eq!(said(again.countdown()), "“Terminal” starts in 10 seconds.");
        for _ in 0..9 {
            assert_eq!(again.tick(), Some(Action::Draw));
        }
        assert_eq!(again.tick(), Some(Action::GoOn));

        let mut back = menu(&["b+0-3.conf", "a.conf"], Some("b.conf"));
        assert_eq!(said(back.trouble.clone()), "“Terminal” didn’t start.");
        assert_eq!(said(back.countdown()), "“Harbor” starts in 10 seconds.");
        // Whoever presses a key has all the time in the world.
        back.press(Key::Down);
        assert_eq!((back.tick(), back.countdown()), (None, None));
        // The next time, the earlier one was the last one, and nothing has to be said.
        assert!(!menu(&["b+0-3.conf", "a.conf"], Some("a.conf")).opens_by_itself());
    }

    /// Versions of the system, each with its number, the letter of its system, and its tries.
    fn systems(all: &[(u32, char, &str)]) -> Vec<Entry> {
        let entry = |(number, system, tries): &(u32, char, &str)| {
            let content = format!(
                "title Doma OS\nversion Generation {number} x, built on 2026-12-0{number}\nlinux /k\n\
                 options init=/nix/store/{system}/init quiet\n"
            );
            Entry::read(&format!("nixos-{number}{tries}.conf"), &content).unwrap()
        };
        all.iter().map(entry).collect()
    }

    /// The numbers of the commits in the list, and `None` for each line that is only a system.
    fn numbers(menu: &Menu) -> Vec<Option<u32>> {
        menu.versions.iter().map(|version| version.commit).collect()
    }

    /// 57 and 56 have the system of version 4, and so has version 2. 55 has that of version 3.
    const COMMITS: &str = "version 4 2026-12-04 09:00 Blender\nversion 1 2026-12-01 09:30 Harbor\nhere 57\n\
        commit 57 4 2026-12-06 12:00 Add Blender\ncommit 56 4 2026-12-05 12:00 Warmer night light\n\
        commit 55 3 2026-12-03 12:00 System update\ncommit 54 9 2026-12-02 12:00 Not on the disk any more\n";
    const SYSTEMS: [(u32, char, &str); 4] =
        [(4, 'b', ""), (3, 'c', ""), (2, 'b', ""), (1, 'a', "")];

    #[test]
    fn each_commit_is_a_line_and_no_system_is_lost() {
        let notes = Notes::read(COMMITS);
        let entries = systems(&SYSTEMS);
        let last = started(Some("nixos-4.conf"), Some(56));
        let menu = Menu::new(&entries, 0, &last, &notes, |_| true);
        assert_eq!(
            states(&menu),
            [
                ("Add Blender", "6 Dec, 12:00", ""),
                // Only this one, although the one above has the same system.
                ("Warmer night light", "5 Dec, 12:00", "Started last"),
                ("System update", "3 Dec, 12:00", ""),
                // From before there were commits in here. Version 2 is the same system as 57 and 56.
                ("Harbor", "1 Dec, 09:30", ""),
            ]
        );
        assert_eq!(numbers(&menu), [Some(57), Some(56), Some(55), None]);
        let start = |action| menu.start(&action).map(|start| (start.id, start.commit));
        assert_eq!(
            start(Action::Start(1)),
            Some(("nixos-4.conf".into(), Some(56)))
        );
        assert_eq!(start(Action::Start(3)), Some(("nixos-1.conf".into(), None)));
        assert_eq!(start(Action::GoOn), Some(("nixos-4.conf".into(), Some(57))));
        for action in [Action::Others, Action::Firmware, Action::Start(4)] {
            assert_eq!(start(action), None);
        }

        // Without any commits, it is the list of the systems, all of them.
        let before = Notes::read("version 4 2026-12-04 09:00 Blender\nhere 57\n");
        let menu = Menu::new(&entries, 0, &last, &before, |_| true);
        assert_eq!(numbers(&menu), [None; 4]);
        assert_eq!(menu.versions[0].words, "Blender");
        // The other way round, nothing is known about the systems, and there are still all of them.
        let unknown: Vec<Entry> = SYSTEMS
            .iter()
            .map(|(number, ..)| {
                Entry::read(
                    &format!("{number}.conf"),
                    &format!("version Generation {number} x\nlinux /k"),
                )
                .unwrap()
            })
            .collect();
        let menu = Menu::new(&unknown, 0, &last, &notes, |_| true);
        assert_eq!(numbers(&menu), [Some(57), Some(56), Some(55), None, None]);
    }

    #[test]
    fn the_first_one_is_where_the_computer_was_left() {
        let on = |notes: &str, takes: usize, systems: &[Entry]| {
            let menu = Menu::new(
                systems,
                takes,
                &State::default(),
                &Notes::read(notes),
                |_| true,
            );
            assert_eq!(menu.chosen, menu.default);
            let start = menu.start(&Action::GoOn).unwrap();
            (menu.default, start.id, start.commit)
        };
        let entries = systems(&SYSTEMS);
        assert_eq!(
            on(COMMITS, 0, &entries),
            (0, "nixos-4.conf".into(), Some(57))
        );
        // On a visit, or after going back, it can be further down.
        let visit = COMMITS.replace("here 57", "here 55");
        assert_eq!(
            on(&visit, 1, &entries),
            (2, "nixos-3.conf".into(), Some(55))
        );
        // systemd-boot takes another version of the same system.
        assert_eq!(
            on(COMMITS, 2, &entries),
            (0, "nixos-2.conf".into(), Some(57))
        );
        // It takes another system than that of `here`: one that waits for this start, or an earlier one.
        assert_eq!(
            on(COMMITS, 1, &entries),
            (2, "nixos-3.conf".into(), Some(55))
        );
        assert_eq!(on(COMMITS, 3, &entries), (3, "nixos-1.conf".into(), None));
        // `here` isn't in the list, or nowhere at all.
        for odd in ["here 54", "here 99", "here x", ""] {
            let odd = COMMITS.replace("here 57", odd);
            assert_eq!(on(&odd, 0, &entries), (0, "nixos-4.conf".into(), Some(57)));
        }
    }

    #[test]
    fn started_last_is_only_one() {
        let of = |notes: &str, last: &str, commit: Option<u32>| {
            let entries = systems(&SYSTEMS);
            let menu = Menu::new(
                &entries,
                0,
                &started(Some(last), commit),
                &Notes::read(notes),
                |_| true,
            );
            let all = menu.versions.iter().enumerate();
            let last: Vec<usize> = all
                .filter(|(_, one)| one.state == "Started last")
                .map(|(place, _)| place)
                .collect();
            assert!(last.len() <= 1, "{last:?}");
            last.first().copied()
        };
        assert_eq!(of(COMMITS, "nixos-3.conf", Some(55)), Some(2));
        assert_eq!(of(COMMITS, "NIXOS-1.conf", None), Some(3));
        // The other entry of the same system.
        assert_eq!(of(COMMITS, "nixos-2.conf", Some(56)), Some(1));
        // An earlier menu has started it, or it has been committed since.
        assert_eq!(of(COMMITS, "nixos-4.conf", None), Some(0));
        assert_eq!(of(COMMITS, "nixos-4.conf", Some(0)), Some(0));
        let left = COMMITS.replace("commit 57", "commit 0 4 2026-12-07 12:00\ncommit 57");
        assert_eq!(of(&left, "nixos-4.conf", Some(0)), Some(0));
        assert_eq!(of(&left, "nixos-4.conf", Some(57)), Some(1));
        // Nobody knows: that commit isn't in the list any more, or its number belongs to another system.
        assert_eq!(of(COMMITS, "nixos-4.conf", Some(40)), None);
        assert_eq!(of(COMMITS, "nixos-3.conf", Some(57)), None);
        assert_eq!(of(COMMITS, "nixos-3.conf", None), None);
        assert_eq!(of(COMMITS, "nixos-9.conf", Some(57)), None);
    }

    #[test]
    fn after_a_start_that_failed_it_says_which_commit_that_was() {
        let of = |tries: &str, takes: usize, commit: Option<u32>| {
            let mut all = SYSTEMS;
            all[0].2 = tries;
            // Nothing else has that system.
            all[2].1 = 'd';
            let last = started(Some("nixos-4.conf"), commit);
            let menu = Menu::new(&systems(&all), takes, &last, &Notes::read(COMMITS), |_| {
                true
            });
            (said(menu.trouble.clone()), said(menu.countdown()), menu)
        };
        let (trouble, next, menu) = of("+0-3", 1, Some(57));
        assert_eq!(trouble, "“Add Blender” didn’t start.");
        assert_eq!(next, "“System update” starts in 10 seconds.");
        // The state is that of the system.
        let of_system: Vec<_> = menu.versions.iter().map(|one| one.state).collect();
        assert_eq!(of_system, ["Didn’t start", "Didn’t start", "", "", ""]);

        let (trouble, next, _) = of("+2-1", 0, Some(57));
        assert_eq!(trouble, "“Add Blender” didn’t get as far as the sign-in.");
        assert_eq!(next, "“Add Blender” starts in 10 seconds.");
        // Somebody had chosen another commit with the same system.
        let (trouble, next, _) = of("+2-1", 0, Some(56));
        assert_eq!(trouble, "“Warmer night light” didn’t start.");
        assert_eq!(next, "“Add Blender” starts in 10 seconds.");
        // It isn't known which one it was. It is said all the same.
        for commit in [None, Some(0), Some(40)] {
            assert_eq!(of("+0-3", 1, commit).0, "“Add Blender” didn’t start.");
        }
    }

    #[test]
    fn a_commit_without_a_name_that_can_be_read() {
        let notes = Notes::read(
            "commit 0 4 2026-12-07 12:00\ncommit 57 4 2026-12-06 12:00\ncommit 55 3 2026-12-05 12:00 ブレンダーを追加\n",
        );
        let menu = Menu::new(&systems(&SYSTEMS), 0, &State::default(), &notes, |letter| {
            letter.is_ascii()
        });
        let words: Vec<&str> = menu.versions.iter().map(|one| &*one.words).collect();
        assert_eq!(
            words,
            ["Not committed yet", "Version 57", "Version 55", "Version 1"]
        );
    }

    #[test]
    fn a_part_of_a_version_isnt_taken_for_it() {
        let part = |title: &str, id: &str| {
            let text = format!(
                "title {title}\nversion Generation 4 x\nlinux /k\noptions init=/nix/store/{id}/init\n"
            );
            Entry::read(&format!("nixos-{id}.conf"), &text).unwrap()
        };
        let entries = [
            part("Doma OS (games)", "a"),
            part("Doma OS", "b"),
            part("Doma OS [test]", "c"),
        ];
        let menu = Menu::new(
            &entries,
            1,
            &State::default(),
            &Notes::read(COMMITS),
            |_| true,
        );
        let ids: Vec<&str> = menu.versions.iter().map(|one| &*one.id).collect();
        assert_eq!(
            ids,
            [
                "nixos-b.conf",
                "nixos-b.conf",
                "nixos-a.conf",
                "nixos-c.conf"
            ]
        );
    }

    #[test]
    fn the_keyboard_reaches_everything() {
        let names: Vec<String> = (0..9).map(|number| format!("{number}.conf")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut menu = menu(&names, None);
        menu.room_for(4);
        assert_eq!(menu.press(Key::Letter(' ')), Action::Draw);
        assert_eq!(menu.press(Key::Up), Action::Draw);
        assert_eq!(menu.chosen, 0);
        menu.press(Key::PageDown);
        assert_eq!((menu.chosen, menu.top), (4, 1));
        menu.press(Key::End);
        assert_eq!((menu.chosen, menu.top), (8, 5));
        menu.press(Key::Down);
        assert_eq!(menu.press(Key::Return), Action::Start(8));
        menu.press(Key::Home);
        assert_eq!((menu.chosen, menu.top), (0, 0));

        // The firmware can't show its settings, so nobody can choose them.
        menu.press(Key::Left);
        assert_eq!(menu.focus, Focus::Others);
        assert_eq!(menu.press(Key::Letter('f')), Action::Draw);
        menu.has_firmware = true;
        menu.press(Key::Tab);
        assert_eq!(menu.press(Key::Return), Action::Firmware);
        menu.press(Key::Tab);
        assert_eq!(menu.focus, Focus::List);
        assert_eq!(menu.press(Key::Letter('O')), Action::Others);
        assert_eq!(menu.press(Key::Escape), Action::GoOn);
    }
}
