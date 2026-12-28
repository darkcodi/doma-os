//! What several displays can show, in words. The list behind `Super+P` and Display Properties say the same, so it is here.
//!
//! **No word assumes a laptop.** Only a computer with a panel of its own has a "laptop" in it, and only while its lid is open.
//! Everywhere else, the displays have numbers.

use crate::Screen;
use doma_profile::Projection;

/// How long something new shows on the displays without a yes, if it can be that nobody sees it.
pub const SECONDS: u32 = 15;

/// The displays that are plugged in, in the order of their numbers. The first one has the taskbar, as long as it is on. The panel
/// of a laptop isn't among them while its lid is closed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Several {
    displays: Vec<Known>,
    show: Option<Projection>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Known {
    name: String,
    title: String,
    built_in: bool,
}

impl Several {
    /// From what [`ToProgram::Displays`](crate::ToProgram::Displays) says.
    pub fn of(screens: &[Screen], show: Option<Projection>) -> Several {
        let open = screens.iter().filter(|screen| !screen.closed);
        let displays: Vec<Known> = open
            .map(|screen| Known {
                name: screen.name.clone(),
                title: match (screen.built_in, plain(&screen.title)) {
                    (true, _) => "Laptop".into(),
                    (false, title) if title.is_empty() => plain(&screen.name),
                    (false, title) => title,
                },
                built_in: screen.built_in,
            })
            .collect();
        Several {
            show: show.filter(|_| displays.len() > 1),
            displays,
        }
    }

    /// There is nothing to choose with a single display.
    pub fn is_alone(&self) -> bool {
        self.show.is_none()
    }

    /// What shows now.
    pub fn show(&self) -> Projection {
        self.show.unwrap_or(Projection::OnlyFirst)
    }

    /// As the profile and the compositor call them.
    pub fn names(&self) -> Vec<String> {
        let names = self.displays.iter().map(|display| display.name.clone());
        names.collect()
    }

    /// The number of a display, from 1.
    pub fn number(&self, name: &str) -> Option<usize> {
        let at = self
            .displays
            .iter()
            .position(|display| display.name == name)?;
        Some(at + 1)
    }

    /// Whether the first one is the panel of a laptop.
    pub fn is_laptop(&self) -> bool {
        self.displays.first().is_some_and(|first| first.built_in)
    }

    /// Whether a display goes dark by this, so that somebody has to say that all is well.
    pub fn goes_dark(&self, show: Projection) -> bool {
        show != self.show() && matches!(show, Projection::OnlyFirst | Projection::OnlySecond)
    }

    /// `Laptop only`, `Screen 2 only`.
    pub fn name(&self, show: Projection) -> &'static str {
        match (show, self.is_laptop(), self.displays.len() > 2) {
            (Projection::Duplicate, ..) => "Duplicate",
            (Projection::Extend, ..) => "Extend",
            (Projection::OnlyFirst, true, _) => "Laptop only",
            (Projection::OnlyFirst, false, _) => "Screen 1 only",
            (Projection::OnlySecond, true, false) => "Second screen only",
            (Projection::OnlySecond, false, false) => "Screen 2 only",
            (Projection::OnlySecond, true, true) => "All but the laptop",
            (Projection::OnlySecond, false, true) => "All but screen 1",
        }
    }

    /// The same in a line of its own, where nothing stands below it.
    pub fn entry(&self, show: Projection) -> String {
        let name = self.name(show);
        match show {
            Projection::Duplicate => format!("{name}: the same picture"),
            Projection::Extend => format!("{name}: one large desktop"),
            _ => name.into(),
        }
    }

    /// What it means for the displays that are here: `Only LG 40WP95C. Dell U2720Q goes dark`.
    pub fn says(&self, show: Projection) -> String {
        let [first, second, others @ ..] = &*self.displays else {
            return match show {
                Projection::OnlyFirst => "It is the only screen".into(),
                _ => "Plug in a second screen first".into(),
            };
        };
        let (screens, more) = match others.is_empty() {
            true => ("both screens", false),
            false => ("all screens", true),
        };
        // Two of the same kind can only be told apart by the numbers on them.
        let (one, two) = match first.title == second.title {
            true => ("screen 1", "screen 2"),
            false => (&*first.title, &*second.title),
        };
        // It is dark already.
        let (goes, go) = match self.show == Some(show) {
            true => ("stays", "stay"),
            false => ("goes", "go"),
        };
        match (show, first.built_in) {
            (Projection::Duplicate, _) => format!("The same picture on {screens}"),
            (Projection::Extend, _) => format!("One large desktop across {screens}"),
            (Projection::OnlyFirst, true) if more => format!("All others {go} dark"),
            (Projection::OnlyFirst, true) => large(format!("{two} {goes} dark")),
            (Projection::OnlyFirst, false) if more => format!("Only {one}. All others {go} dark"),
            (Projection::OnlyFirst, false) => {
                format!("Only {one}. {}", large(format!("{two} {goes} dark")))
            }
            (Projection::OnlySecond, true) if more => format!("The laptop {goes} dark"),
            (Projection::OnlySecond, true) => format!("Only {two}. The laptop {goes} dark"),
            (Projection::OnlySecond, false) if more => large(format!("{one} {goes} dark")),
            (Projection::OnlySecond, false) => {
                format!("Only {two}. {}", large(format!("{one} {goes} dark")))
            }
        }
    }
}

/// What the question says while the time runs out.
pub fn returns_in(seconds: u32) -> String {
    match seconds {
        0 => "The previous one returns now.".into(),
        1 => "The previous one returns in 1 second.".into(),
        left => format!("The previous one returns in {left} seconds."),
    }
}

/// `screen 1` at the beginning of a sentence. The name of a monitor stays as its maker writes it.
fn large(text: String) -> String {
    match text.strip_prefix("screen ") {
        Some(rest) => format!("Screen {rest}"),
        None => text,
    }
}

/// A monitor says itself what it is called, and can say anything.
fn plain(title: &str) -> String {
    const MOST: usize = 32;
    let turns = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let words = title.split(|c: char| c.is_whitespace() || c.is_control());
    let words: Vec<String> = words
        .map(|word| word.chars().filter(|c| !turns(*c)).collect())
        .filter(|word: &String| !word.is_empty())
        .collect();
    let title = words.join(" ");
    match title.chars().count() > MOST {
        true => title.chars().take(MOST - 1).chain(['…']).collect(),
        false => title,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Projection::{Duplicate, Extend, OnlyFirst};

    fn screen(name: &str, title: &str) -> Screen {
        Screen {
            name: name.into(),
            title: title.into(),
            built_in: name.starts_with("eDP"),
            ..Screen::default()
        }
    }

    fn words(screens: &[Screen], show: Option<Projection>) -> Vec<(String, String)> {
        let several = Several::of(screens, show);
        let words = |show| (several.name(show).to_owned(), several.says(show));
        Projection::ALL.map(words).to_vec()
    }

    fn is(screens: &[Screen], show: Option<Projection>, wanted: [(&str, &str); 4]) {
        let wanted = wanted.map(|(name, says)| (name.to_owned(), says.to_owned()));
        assert_eq!(words(screens, show), wanted);
    }

    #[test]
    fn only_a_laptop_has_a_laptop_in_its_words() {
        let (panel, dell) = (screen("eDP-1", "B140HAN"), screen("Dell 1", "Dell U2720Q"));
        let lg = screen("LG 1", "LG 40WP95C");
        let laptop = [panel.clone(), dell.clone()];
        let both = ("Duplicate", "The same picture on both screens");
        let across = ("Extend", "One large desktop across both screens");
        is(
            &laptop,
            Some(Extend),
            [
                ("Laptop only", "Dell U2720Q goes dark"),
                both,
                across,
                (
                    "Second screen only",
                    "Only Dell U2720Q. The laptop goes dark",
                ),
            ],
        );
        let desk = [
            ("Screen 1 only", "Only LG 40WP95C. Dell U2720Q goes dark"),
            both,
            across,
            ("Screen 2 only", "Only Dell U2720Q. LG 40WP95C goes dark"),
        ];
        is(&[lg.clone(), dell.clone()], Some(Duplicate), desk);
        // With its lid closed, a laptop is like any other computer.
        let closed = Screen {
            closed: true,
            ..panel
        };
        is(&[closed.clone(), lg, dell.clone()], Some(Extend), desk);
        let several = Several::of(&[closed, dell], None);
        assert_eq!(
            (several.is_alone(), several.name(OnlyFirst)),
            (true, "Screen 1 only")
        );
    }

    #[test]
    fn what_it_says_is_true_with_three_and_with_two_of_the_same_kind() {
        let (panel, one) = (screen("eDP-1", ""), screen("Dell 1", "Dell U2720Q"));
        let two = screen("Dell 2", "Dell U2720Q");
        is(
            &[one.clone(), two.clone()],
            Some(OnlyFirst),
            [
                ("Screen 1 only", "Only screen 1. Screen 2 stays dark"),
                ("Duplicate", "The same picture on both screens"),
                ("Extend", "One large desktop across both screens"),
                ("Screen 2 only", "Only screen 2. Screen 1 goes dark"),
            ],
        );
        let all = ("Duplicate", "The same picture on all screens");
        let across = ("Extend", "One large desktop across all screens");
        is(
            &[panel, one.clone(), two.clone()],
            Some(Extend),
            [
                ("Laptop only", "All others go dark"),
                all,
                across,
                ("All but the laptop", "The laptop goes dark"),
            ],
        );
        is(
            &[screen("LG 1", "LG 40WP95C"), one, two],
            Some(Extend),
            [
                ("Screen 1 only", "Only LG 40WP95C. All others go dark"),
                all,
                across,
                ("All but screen 1", "LG 40WP95C goes dark"),
            ],
        );
    }

    #[test]
    fn a_single_one_has_nothing_to_choose() {
        let alone = [screen("eDP-1", "")];
        let first = "Plug in a second screen first";
        is(
            &alone,
            None,
            [
                ("Laptop only", "It is the only screen"),
                ("Duplicate", first),
                ("Extend", first),
                ("Second screen only", first),
            ],
        );
        assert!(!Several::of(&alone, None).goes_dark(OnlyFirst));
    }

    #[test]
    fn a_monitor_cant_say_what_it_likes() {
        let odd = screen(
            "Odd 1",
            "\u{202e}Beam\n\n of   a very long name that goes on and on",
        );
        let several = Several::of(&[screen("A", ""), odd], Some(Extend));
        assert_eq!(
            several.says(OnlyFirst),
            "Only A. Beam of a very long name that g… goes dark"
        );
    }
}
