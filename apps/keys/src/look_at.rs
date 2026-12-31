//! **To look at**: what the service has found, in lines. A lost computer knew hundreds of passwords, so many of one sort are one line. What
//! each of them means and what to do is here, and nothing else in the window knows the sorts.

use crate::one_password::matters;
use crate::when;
use doma_guard::clean;
use doma_keys::{About, Hint, Id, Kind, Row, Why};
use jiff::ZonedDateTime;
use std::collections::BTreeSet;

/// More of one sort than this are one line.
const SINGLE: usize = 3;

/// Hints of one sort.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub hints: Vec<Hint>,
    around: Around,
}

/// What the words about the 24 words depend on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Around {
    /// 1Password has some of the entries, too, so not everything would be lost.
    pub is_at_1password: bool,
    /// Somebody has written down words already, for the recovery key of the profile. `None`: nobody knows yet.
    pub has_paper: Option<bool>,
}

/// What a button in the lower half does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    /// Goes to the entry, or lists those of a line with many.
    ShowEntry,
    Edit,
    EarlierValues,
    Words,
    Computers,
    /// A new password that Doma has made: the site has it now, or it hasn't.
    TookIt,
    DidNot,
    OldPassword,
    /// The computer was lost whose place this one has taken.
    WasLost,
    /// The window about 1Password.
    OnePassword,
    /// Control Panel, where the repository is chosen.
    Git,
    Ignore,
}

impl Does {
    /// The last part of the ID of its button.
    pub fn key(self) -> &'static str {
        match self {
            Does::ShowEntry => "show",
            Does::Edit => "edit",
            Does::EarlierValues => "earlier",
            Does::Words => "words",
            Does::Computers => "computers",
            Does::TookIt => "took-it",
            Does::DidNot => "did-not",
            Does::OldPassword => "old-password",
            Does::WasLost => "was-lost",
            Does::OnePassword => "one-password",
            Does::Git => "git",
            Does::Ignore => "ignore",
        }
    }

    pub const ALL: [Does; 12] = [
        Does::ShowEntry,
        Does::Edit,
        Does::EarlierValues,
        Does::Words,
        Does::Computers,
        Does::TookIt,
        Does::DidNot,
        Does::OldPassword,
        Does::WasLost,
        Does::OnePassword,
        Does::Git,
        Does::Ignore,
    ];
}

/// The urgent ones first. `None`: this Doma doesn't know what it is.
fn place(about: &About) -> Option<(u8, &str)> {
    Some(match about {
        About::Unreadable(_) => (0, ""),
        About::StillAtHost(name) => (1, name),
        About::TookAPlace(name) => (2, name),
        About::NoWords => (2, ""),
        About::TwoPapers { .. } => (2, "papers"),
        About::OnlyHere(_) => (3, ""),
        About::NoAddOn => (3, "add-on"),
        About::NotConfirmed => (4, ""),
        About::OldPasswords => (5, ""),
        About::Leaked(_) => (6, ""),
        About::KnownTo(name) => (7, name),
        About::Ends(_) => (8, ""),
        About::SameAs(_) => (9, ""),
        About::Twice(_) => (9, "twice"),
        About::Weak => (10, ""),
        About::WentBack => (11, ""),
        About::HadAnother => (12, ""),
        About::AnotherKey => (13, ""),
        About::Newer(_) => (14, ""),
        About::OnePassword(matter) => matters::place(matter)?,
        About::Other => return None,
    })
}

/// What the list shows. Each sort is a line if there are many of it, and a computer is always one.
pub fn lines(hints: &[Hint], around: Around) -> Vec<Line> {
    let known = hints.iter().filter(|hint| place(&hint.about).is_some());
    let mut known: Vec<&Hint> = known.collect();
    // The order in one sort is that of the service, which knows what is important. Tokens go by their day.
    known.sort_by_key(|hint| {
        let (place, name) = place(&hint.about).unwrap_or_default();
        let day = match hint.about {
            About::Ends(day) => Some(day),
            _ => None,
        };
        (place, name.to_owned(), day)
    });
    let sorts = known.chunk_by(|a, b| place(&a.about) == place(&b.about));
    sorts
        .flat_map(|sort| {
            let together = sort.len() > SINGLE
                || matches!(sort[0].about, About::KnownTo(_) | About::OnePassword(_));
            let size = if together { sort.len() } else { 1 };
            sort.chunks(size).map(move |hints| Line {
                hints: hints.iter().copied().cloned().collect(),
                around,
            })
        })
        .collect()
}

fn title(id: &Id, rows: &[Row]) -> Option<String> {
    let row = rows.iter().find(|row| row.id == *id)?;
    Some(clean(&row.title, 60))
}

pub fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, two, rest @ ..] => format!("{one}, {two} and {} more", rest.len()),
    }
}

impl Line {
    fn about(&self) -> &About {
        &self.hints[0].about
    }

    pub fn ids(&self) -> BTreeSet<Id> {
        let own = self.hints.iter().filter_map(|hint| hint.id.clone());
        let twice = self.hints.iter().flat_map(|hint| match &hint.about {
            About::Twice(others) => others.clone(),
            _ => Vec::new(),
        });
        own.chain(twice).collect()
    }

    /// The entry that it is about, if it is only one.
    pub fn id(&self) -> Option<&Id> {
        match &self.hints[..] {
            // Nobody can say which of the two it is about.
            [hint] if matches!(hint.about, About::Twice(_)) => None,
            [hint] => hint.id.as_ref(),
            _ => None,
        }
    }

    /// The same one after the service has said everything again: it is about the same thing.
    pub fn is_like(&self, other: &Line) -> bool {
        place(self.about()) == place(other.about()) && self.id() == other.id()
    }

    /// The column **Entry**: `npm`, or `Library, npm and 10 more`.
    pub fn entries(&self, rows: &[Row]) -> String {
        let names = self.hints.iter().filter_map(|hint| match &hint.id {
            Some(id) => title(id, rows),
            None => matters::title(hint),
        });
        listed(&names.collect::<Vec<_>>())
    }

    /// In large letters above what it means.
    pub fn title(&self, rows: &[Row]) -> String {
        match (self.entries(rows), self.about()) {
            (names, About::OnePassword(_)) if names.is_empty() => "1Password".into(),
            (names, _) if names.is_empty() => "Doma Keys".into(),
            (names, _) => names,
        }
    }

    /// The column **What**.
    pub fn what(&self, rows: &[Row], now: &ZonedDateTime) -> String {
        let count = self.hints.len();
        let many = count > 1;
        match self.about() {
            About::Weak if many => format!("{count} passwords are easy to guess"),
            About::Weak => "This password is easy to guess".into(),
            About::SameAs(_) if many => {
                format!("{count} passwords are used for more than one thing")
            }
            About::SameAs(others) => {
                let names: Vec<String> = others.iter().filter_map(|id| title(id, rows)).collect();
                match names.is_empty() {
                    true => "Another entry has the same password".into(),
                    false => format!("The same password as in {}", listed(&names)),
                }
            }
            About::Leaked(_) if many => format!("{count} passwords were in leaks of others"),
            About::Leaked(1) => "This password was in a leak of others".into(),
            About::Leaked(times) => format!("This password was in leaks of others {times} times"),
            About::Ends(_) if many => format!("{count} tokens end soon or have ended"),
            About::Ends(day) => {
                let (name, when) = (when::date(*day, now), when::in_days(*day, now));
                match when::days_between(now.date(), *day) < 0 {
                    true => format!("Ended on {name}, {when}"),
                    false => format!("Ends on {name}, {when}"),
                }
            }
            About::KnownTo(name) => {
                let name = clean(name, 40);
                match many {
                    true => format!("{name} knew {count} of these"),
                    false => format!("{name} knew this one"),
                }
            }
            About::StillAtHost(name) => {
                format!("The key of {} is still at your Git host", clean(name, 40))
            }
            About::TookAPlace(name) => {
                format!("Your computers had another {} before", clean(name, 40))
            }
            About::NoWords if self.around.is_at_1password => "The 24 words aren't typed yet".into(),
            About::NoWords => "Your entries are only on this computer".into(),
            About::TwoPapers { .. } => "Your recovery key has other words than Doma Keys".into(),
            About::OnlyHere(why) => why_only_here(*why).into(),
            About::NoAddOn => "Doma Keys isn't in Firefox yet".into(),
            About::NotConfirmed if many => {
                format!("{count} new passwords that nobody has confirmed")
            }
            About::NotConfirmed => "A new password that nobody has confirmed".into(),
            About::HadAnother if many => {
                format!("Your computers had other values for {count} entries")
            }
            About::HadAnother => "Your computers had two values for this".into(),
            About::AnotherKey if many => format!("{count} apps had made another key"),
            About::AnotherKey => "This app had made another key".into(),
            About::OldPasswords => "Passwords of apps that another password opens".into(),
            About::WentBack => "Your repository had an older set".into(),
            About::Unreadable(1) => "One entry on this disk can't be read".into(),
            About::Unreadable(files) => format!("{files} entries on this disk can't be read"),
            About::Newer(1) => "One entry is from a newer Doma".into(),
            About::Newer(entries) => format!("{entries} entries are from a newer Doma"),
            About::Twice(others) if !many => {
                format!("There are {} logins for the same account", others.len() + 1)
            }
            About::Twice(_) => format!("{count} accounts have more than one login"),
            About::OnePassword(_) => matters::what(&self.hints),
            About::Other => String::new(),
        }
    }

    pub fn icon(&self) -> &'static str {
        match self.about() {
            About::OnePassword(_) => matters::icon(&self.hints),
            About::Unreadable(_) => "error",
            About::WentBack | About::HadAnother | About::AnotherKey | About::Newer(_) => "info",
            About::NoAddOn => "info",
            _ => "warning",
        }
    }

    /// What it means, and what helps.
    pub fn advice(&self) -> String {
        let words = match self.about() {
            About::OnePassword(_) => return matters::advice(&self.hints),
            About::Weak => {
                "Whoever tries common passwords finds it. Change it at the site, and Firefox offers to save the new one."
            }
            About::SameAs(_) => {
                "If one of the sites loses it, the other is open, too. Change one of them at its site."
            }
            About::Leaked(_) => {
                "Others have lost it, and it is in lists that people try. Change it at the site, also if yours wasn't the one that was lost."
            }
            About::Ends(_) => {
                "After that day, programs hear an error with it. Make a new one there, and put it in here with Edit."
            }
            About::KnownTo(_) => {
                "Whoever has that computer could know them, so change them, the important ones first. If its disk was encrypted and it was off, nobody can read them. Then choose Ignore."
            }
            About::StillAtHost(_) => {
                "That computer can still read and change your repository. Take its SSH key away in the settings of your account there, and then choose Ignore."
            }
            About::TookAPlace(_) => {
                "This computer took its place, and the one from before gets nothing new. If it was lost or stolen, say so, and Doma names the passwords to change. If it is this computer, installed again, choose Ignore."
            }
            About::NoWords => {
                let lost = match self.around.is_at_1password {
                    true => {
                        "SSH keys, tokens, notes and passkeys from here aren't at 1Password. If this computer is lost, or its password forgotten, they are gone."
                    }
                    false => "If this computer is lost, or its password forgotten, they are gone.",
                };
                let helps = match self.around.has_paper {
                    Some(false) => {
                        "24 words on paper bring everything back. Doma makes them, and you write them down."
                    }
                    _ => {
                        "Type the 24 words of your recovery key once, and they bring everything back."
                    }
                };
                return format!("{lost} {helps}");
            }
            About::TwoPapers { profile, keys } => {
                return format!(
                    "The paper with the mark {} opens your profile, and the one with {} opens Doma Keys. Type the words of the one that you keep, and it opens both.",
                    crate::words::mark(profile),
                    crate::words::mark(keys)
                );
            }
            About::NoAddOn => {
                "It comes when Firefox starts the next time. If it doesn't, an update of Doma has to bring it. Until then, Firefox doesn't fill in these logins. If another password manager has an add-on there, keep that one."
            }
            About::OnlyHere(Why::NotPrivate) => {
                "Doma sends nothing to a repository that strangers can read. Make it private at your Git host. Doma looks again by itself."
            }
            About::OnlyHere(Why::NobodyKnows) => {
                "Doma can't ask this server who can read the repository. If it is only you, say so under Computers."
            }
            About::OnlyHere(Why::Removed) => {
                "Another computer has taken this one off the list. It keeps what it has. If that was a mistake, let it in again under Computers."
            }
            About::OnlyHere(Why::MayNotSend) => {
                "This computer can read your repository and can't write to it. Add its key at your Git host."
            }
            About::OnlyHere(Why::NoRepository) => {
                "Nothing leaves this computer. If it is lost, the 24 words can't bring anything back, and other computers don't get your entries. Choose a repository in Control Panel, under Git."
            }
            About::OnlyHere(Why::Other) => "Look under Computers.",
            About::NotConfirmed => {
                "Doma made it for this site and filled it in. If you can sign in with it, use it. If the site never took it, throw it away."
            }
            About::HadAnother => {
                "Each of them had changed it before it knew of the other. The newer value counts, and the other one is under Earlier values."
            }
            About::AnotherKey => {
                "It did so in an older Doma. What was here first still counts, and the other key is under Earlier values."
            }
            About::OldPasswords => {
                "They are from before Doma Keys, and your password was another one then. Type that one once, and the apps find them again."
            }
            About::WentBack => {
                "It was older than before, or not whole. Nothing is lost here, and Doma has repaired it. If it happens again, somebody else can write to your repository."
            }
            About::Unreadable(_) => {
                "They stay as they are. Your other computer brings them back by itself, and so does an encrypted copy, under Import."
            }
            About::Newer(_) => {
                "Your other computer has made them, and this Doma can't read them. They stay as they are. Update this computer to see them."
            }
            About::Twice(_) => {
                "Each of them has another password. Find out which one the site takes, and delete the other one."
            }
            About::Other => "",
        };
        words.into()
    }

    /// The buttons, the most useful one first.
    pub fn does(&self) -> Vec<Does> {
        let many = self.hints.len() > 1;
        let first = match self.about() {
            About::OnePassword(_) => return matters::does(&self.hints),
            About::Ends(_) if !many => vec![Does::Edit, Does::ShowEntry],
            About::NotConfirmed if !many => {
                return vec![Does::TookIt, Does::DidNot, Does::ShowEntry];
            }
            About::HadAnother | About::AnotherKey if !many => vec![Does::EarlierValues],
            About::NoWords => vec![Does::Words],
            // It is there for as long as there are two.
            About::TwoPapers { .. } => return vec![Does::Words],
            About::OnlyHere(Why::NoRepository) => vec![Does::Git],
            About::StillAtHost(_) | About::OnlyHere(_) => vec![Does::Computers],
            About::OldPasswords => vec![Does::OldPassword],
            About::TookAPlace(_) => vec![Does::WasLost],
            _ if self.hints.iter().any(|hint| hint.id.is_some()) => vec![Does::ShowEntry],
            _ => Vec::new(),
        };
        first.into_iter().chain([Does::Ignore]).collect()
    }

    /// The words on a button.
    pub fn words(&self, does: Does, rows: &[Row]) -> &'static str {
        let row = self
            .id()
            .and_then(|id| rows.iter().find(|row| row.id == *id));
        match does {
            Does::ShowEntry if self.hints.len() > 1 || self.ids().len() > 1 => "Show them",
            Does::ShowEntry => match row.map(|row| &row.kind) {
                Some(Kind::Token) => "Show token",
                Some(Kind::Login) => "Show login",
                _ => "Show entry",
            },
            Does::Edit => "Edit...",
            Does::EarlierValues => "Earlier values",
            Does::Words if self.around.has_paper == Some(false) => "Make the words...",
            Does::Words => "Type the words...",
            Does::Computers => "Computers...",
            Does::TookIt => "Use it",
            Does::DidNot => "Throw it away",
            Does::OldPassword => "Type it...",
            Does::WasLost => "It was lost",
            Does::OnePassword => "1Password...",
            Does::Git => "Choose one...",
            Does::Ignore => "Ignore",
        }
    }
}

fn why_only_here(why: Why) -> &'static str {
    match why {
        Why::NoRepository => "Your profile has no repository",
        Why::NotPrivate => "Everybody can read your repository",
        Why::NobodyKnows => "Nobody can tell who reads your repository",
        Why::Removed => "Another computer has removed this one",
        Why::MayNotSend => "This computer can't write to your repository",
        Why::Other => "Nothing leaves this computer",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::fake::content;

    fn now() -> ZonedDateTime {
        content::now().to_zoned_datetime(jiff::tz::TimeZone::UTC)
    }

    fn id(at: usize) -> Id {
        Id::parse(&format!("{at:032x}")).unwrap()
    }

    fn hint(at: usize, about: About) -> Hint {
        Hint {
            id: Some(id(at)),
            about,
        }
    }

    #[test]
    fn a_lost_computer_is_one_line_and_not_four_hundred() {
        let known = (0..400).map(|at| hint(at, About::KnownTo("laptop".into())));
        let host = Hint {
            id: None,
            about: About::StillAtHost("laptop".into()),
        };
        let hints: Vec<Hint> = known.chain([host, hint(3, About::Weak)]).collect();
        let lines = lines(&hints, Around::default());
        let what: Vec<String> = lines.iter().map(|line| line.what(&[], &now())).collect();
        assert_eq!(
            what,
            [
                "The key of laptop is still at your Git host",
                "laptop knew 400 of these",
                "This password is easy to guess",
            ]
        );
        assert_eq!(lines[1].ids().len(), 400);
        assert_eq!(lines[1].does(), [Does::ShowEntry, Does::Ignore]);
        assert_eq!(lines[1].words(Does::ShowEntry, &[]), "Show them");
    }

    #[test]
    fn what_a_newer_doma_says_is_left_out() {
        let hints = [hint(1, About::Other), hint(2, About::Weak)];
        assert_eq!(lines(&hints, Around::default()).len(), 1);
        assert!(lines(&hints[..1], Around::default()).is_empty());
    }

    #[test]
    fn every_sort_has_words_and_a_way_out() {
        let rows = content::rows(&content::now());
        let row = rows[0].id.clone();
        for about in [
            About::Weak,
            About::SameAs(vec![row.clone()]),
            About::Leaked(3),
            About::Ends(jiff::civil::date(2027, 1, 11)),
            About::KnownTo("laptop".into()),
            About::StillAtHost("laptop".into()),
            About::TookAPlace("pc".into()),
            About::NoWords,
            About::NoAddOn,
            About::TwoPapers {
                profile: "3C37ED1B59F2".into(),
                keys: "55009E82A46D".into(),
            },
            About::OnlyHere(Why::NoRepository),
            About::OnlyHere(Why::NotPrivate),
            About::OnlyHere(Why::Other),
            About::NotConfirmed,
            About::HadAnother,
            About::AnotherKey,
            About::OldPasswords,
            About::WentBack,
            About::Unreadable(2),
            About::Twice(vec![row.clone()]),
        ] {
            for count in [1, 9] {
                let hint = Hint {
                    id: Some(row.clone()),
                    about: about.clone(),
                };
                let line = &lines(&vec![hint; count], Around::default())[0];
                assert!(!line.what(&rows, &now()).is_empty(), "{about:?}");
                assert!(line.advice().ends_with('.'), "{about:?}");
                assert!(!line.does().is_empty(), "{about:?}");
            }
        }
        let ends = hint(0, About::Ends(jiff::civil::date(2027, 1, 11)));
        let line = &lines(&[ends], Around::default())[0];
        assert_eq!(
            line.what(&rows, &now()),
            "Ends on 11 January 2027, in 12 days"
        );
    }

    /// Somebody who comes from 1Password has never heard of the words, and still has their logins on the phone.
    #[test]
    fn the_words_are_asked_for_in_words_that_are_true() {
        let hint = Hint {
            id: None,
            about: About::NoWords,
        };
        let line = |is_at_1password, has_paper| {
            let around = Around {
                is_at_1password,
                has_paper,
            };
            lines(std::slice::from_ref(&hint), around).remove(0)
        };
        let all = line(false, Some(true));
        assert_eq!(
            all.what(&[], &now()),
            "Your entries are only on this computer"
        );
        assert!(all.advice().contains("of your recovery key"));
        assert_eq!(all.words(Does::Words, &[]), "Type the words...");
        let some = line(true, Some(false));
        assert_eq!(some.what(&[], &now()), "The 24 words aren't typed yet");
        assert!(some.advice().starts_with("SSH keys, tokens, notes"));
        assert!(some.advice().ends_with("you write them down."));
        assert_eq!(some.words(Does::Words, &[]), "Make the words...");
    }
}
