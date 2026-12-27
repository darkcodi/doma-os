//! What is in the menu, and what each key does.

use crate::entries::Entry;
use crate::names::{Notes, day, readable};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// What systemd-boot calls it.
    pub id: String,
    /// As in History.
    pub words: String,
    pub made: String,
    pub state: &'static str,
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

impl Menu {
    /// `has` says which letters can be drawn.
    pub fn new(
        entries: &[Entry],
        default: usize,
        last: Option<&str>,
        notes: &Notes,
        has: impl Fn(char) -> bool,
    ) -> Menu {
        let is_last = |entry: &Entry| last.is_some_and(|last| last.eq_ignore_ascii_case(&entry.id));
        let versions: Vec<Version> = entries
            .iter()
            .map(|entry| {
                let known = entry.number().and_then(|number| notes.of(number));
                let built = || day(entry.version.rsplit_once("built on ")?.1);
                let made = known.map(|known| known.made.clone()).or_else(built);
                let name = match (known, entry.number()) {
                    (Some(known), _) => readable(&known.words, &has),
                    (None, Some(_)) => None,
                    (None, None) => readable(&entry.title, &has),
                };
                let words = name.unwrap_or_else(|| match entry.number() {
                    Some(number) => format!("Version {number}"),
                    None => "Another system".into(),
                });
                let state = match entry.left {
                    Some(0) => "Didn’t start",
                    Some(_) if entry.done > 0 => "Didn’t start yet",
                    Some(_) => "New",
                    None if is_last(entry) => "Started last",
                    None => "",
                };
                Version {
                    id: entry.id.clone(),
                    words,
                    made: made.unwrap_or_default(),
                    state,
                }
            })
            .collect();
        // A version that was the last one to be started, and still hasn't proved itself.
        let stuck = entries
            .iter()
            .position(|entry| is_last(entry) && entry.done > 0);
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
        Menu::new(&entries, default, last, &notes, |_| true)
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
