//! What the window says about 1Password in a few words. The whole sentences are in `doma_keys::one_password`, beside what they are about.

use crate::app::pieces;
use crate::when;
use doma_guard::clean;
use doma_keys::one_password::{AtApp, Many, Now, OnePassword, Preview, Stay, Trouble, Vault, Why};
use doma_keys::{Id, Row};
use jiff::ZonedDateTime;

// ---- The status bar ----

/// The panel at the bottom of the main window. `None` while 1Password has nothing to do with Doma Keys.
pub fn in_status_bar(state: &OnePassword, now: &ZonedDateTime) -> Option<(&'static str, String)> {
    let waits = |why: &str| match state.waits {
        0 => why.to_owned(),
        waits => format!("{} waiting for 1Password", pieces(waits, "change")),
    };
    Some(match &state.now {
        Now::Off | Now::Other => return None,
        // The first look since the last start isn't over yet.
        Now::Same if state.last.is_none() => ("refresh", "Looking in 1Password...".into()),
        // Everything looked at, and still the phone has another password for one of them.
        Now::Same if state.differ() > 0 => (
            "info",
            match state.differ() {
                1 => "1 differs from 1Password".into(),
                count => format!("{count} differ from 1Password"),
            },
        ),
        Now::Same => {
            let last = state.last.map(|last| when::last(last, now));
            let last = last.unwrap_or_default();
            // The day would take more room than there is, and it is hardly ever another one.
            let last = last.strip_prefix("Today ").unwrap_or(&last);
            ("ok", format!("Same as 1Password, {last}"))
        }
        Now::Looks | Now::Fetches { .. } | Now::Begins { .. } => {
            ("refresh", "Looking in 1Password...".into())
        }
        Now::Trouble(Trouble::NoNetwork) => match state.waits {
            0 => ("info", "1Password: no network".into()),
            waits => ("info", format!("{} for the network", waiting(waits))),
        },
        Now::Trouble(Trouble::TooMany) => ("info", waits("1Password wants a break")),
        Now::Trouble(Trouble::Stopped | Trouble::Faster) => {
            ("refresh", "Looking in 1Password...".into())
        }
        Now::Trouble(Trouble::App(at)) => (at_app_icon(at), waits(at_app(at))),
        _ => ("warning", "1Password needs you".into()),
    })
}

/// `1 entry`, `12 entries`
pub fn entries(count: usize) -> String {
    match count {
        1 => "1 entry".into(),
        count => format!("{count} entries"),
    }
}

fn waiting(count: usize) -> String {
    match count {
        1 => "1 change waits".into(),
        count => format!("{count} changes wait"),
    }
}

fn at_app_icon(at: &AtApp) -> &'static str {
    match at {
        AtApp::NotYet => "refresh",
        AtApp::NotOpen | AtApp::WaitsForClick | AtApp::RanOut | AtApp::SaidNo => "info",
        AtApp::NotInstalled | AtApp::HungUp => "info",
        _ => "warning",
    }
}

fn at_app(at: &AtApp) -> &'static str {
    match at {
        AtApp::NotYet => "Looking in 1Password...",
        AtApp::NotInstalled => "1Password isn't installed",
        AtApp::NotOpen => "1Password isn't open",
        AtApp::SwitchedOff => "1Password lets nobody in",
        AtApp::WaitsForClick => "1Password asks you",
        AtApp::SaidNo => "1Password: you said no",
        AtApp::RanOut => "1Password was locked",
        AtApp::Silent => "1Password doesn't answer",
        AtApp::HungUp => "1Password has hung up",
        AtApp::NotUnderstood => "1Password needs an update",
        AtApp::NoSuchAccount | AtApp::InARoom | AtApp::Stranger(_) => "1Password needs you",
    }
}

// ---- How things are ----

/// A picture, what it is in large letters, and more about it.
pub fn state(state: &OnePassword) -> (&'static str, String, String) {
    match &state.now {
        Now::Same if state.last.is_some() && state.differ() > 0 => (
            "info",
            match state.differ() {
                1 => "1 entry is different".into(),
                count => format!("{count} entries are different"),
            },
            "You changed it here, and your phone has what was before. Differences says what helps."
                .into(),
        ),
        Now::Same if state.last.is_some() => (
            "ok",
            "Both are the same".into(),
            match state.may_change() {
                true => "What changes on one side is on the other shortly after.",
                false => "What you change on your phone comes here, and new logins go there.",
            }
            .into(),
        ),
        Now::Same | Now::Looks | Now::Fetches { .. } | Now::Begins { .. } => (
            "refresh",
            "Looking in 1Password…".into(),
            match state.last {
                Some(_) => "That takes a few seconds.".into(),
                None => {
                    "The first time takes a little longer. It goes on without this window.".into()
                }
            },
        ),
        Now::Asks(many) => (
            "question",
            "Something waits for you".into(),
            format!(
                "{} changed in one day. Is that right?",
                entries(many.all().count())
            ),
        ),
        Now::WantsPassword => (
            "question",
            "1Password wants your password".into(),
            "Until then, a password that you make on your phone isn’t here.".into(),
        ),
        Now::Trouble(why) => {
            let picture = match why {
                Trouble::NoNetwork | Trouble::TooMany | Trouble::Stopped | Trouble::Faster => {
                    "info"
                }
                Trouble::App(at) => at_app_icon(at),
                _ => "warning",
            };
            let words = why.to_string();
            let (first, rest) = words.split_once(". ").unwrap_or((&words, more(why)));
            let picture = if picture == "refresh" {
                "info"
            } else {
                picture
            };
            (picture, first.trim_end_matches('.').into(), rest.into())
        }
        _ => ("info", "1Password".into(), String::new()),
    }
}

/// What it means that this is in the way.
pub fn more(why: &Trouble) -> &'static str {
    match why {
        Trouble::NoNetwork | Trouble::TooMany => {
            "It goes on by itself. Until then, a password that you make on your phone isn’t here."
        }
        Trouble::ChangedMore => {
            "What comes from there still gets here. Look at that login in 1Password before you go on."
        }
        Trouble::Empty => "Nothing comes or goes until it has something again.",
        Trouble::AnotherAccount => {
            "Nothing comes or goes until you say how it goes on. With this one, Doma first shows you what will happen."
        }
        Trouble::App(AtApp::NotOpen | AtApp::HungUp) => {
            "Doma goes on by itself once it is open and unlocked."
        }
        Trouble::App(AtApp::NotInstalled) => "Doma goes on by itself once it is here.",
        Trouble::App(AtApp::RanOut) => {
            "Doma asks again when you want it to, or when you come back."
        }
        Trouble::App(AtApp::NoSuchAccount) => "It may have another name now.",
        _ => "Until it goes on, a password that you make on your phone isn’t here.",
    }
}

/// `Sam, through the app of 1Password`
pub fn account(state: &OnePassword) -> String {
    let name = clean(state.account(), 60);
    match (&state.app, state.address.is_empty()) {
        (Some(_), _) => format!("{name}, through the app of 1Password"),
        (None, true) => name,
        (None, false) => format!("{name} at {}", clean(&state.address, 60)),
    }
}

// ---- The first time ----

/// The numbers before anything happens, each with what it is. `may_change`: passwords here may take the place of those at 1Password.
pub fn first(first: &Preview, may_change: bool) -> Vec<(usize, &'static str)> {
    let newer = match may_change {
        true => [
            "is newer here, and 1Password gets that",
            "are newer here, and 1Password gets that",
        ],
        false => [
            "is newer here, and 1Password keeps what it has for now",
            "are newer here, and 1Password keeps what it has for now",
        ],
    };
    // The first three stand there without any, too.
    let all = [
        (first.come, ["comes from 1Password", "come from 1Password"]),
        (
            first.go,
            [
                "login goes to 1Password, because it is only here",
                "logins go to 1Password, because they are only here",
            ],
        ),
        (
            first.same,
            [
                "is the same on both sides already",
                "are the same on both sides already",
            ],
        ),
        (
            first.different,
            [
                "gets what 1Password has. What was here goes into Earlier values",
                "get what 1Password has. What was here goes into Earlier values",
            ],
        ),
        (first.newer, newer),
        (
            first.put_away,
            [
                "goes into the archive of 1Password, because you deleted it here",
                "go into the archive of 1Password, because you deleted them here",
            ],
        ),
        (
            first.only_here,
            [
                "stays only here, because it was deleted in 1Password",
                "stay only here, because they were deleted in 1Password",
            ],
        ),
    ];
    let numbered = all.into_iter().enumerate();
    let there = numbered.filter(|(at, (count, _))| *at < 3 || *count > 0);
    let words = there.map(|(_, (count, [one, many]))| (count, if count == 1 { one } else { many }));
    words.collect()
}

pub fn who_can_change(vault: &Vault) -> &'static str {
    match vault.is_own {
        true => "Only you",
        false => "You and others",
    }
}

// ---- Many at once ----

/// The lists of [`Many`] that have something in them: what has happened, what **Go on** does, and the entries.
pub fn questions(many: &Many) -> Vec<(&'static str, &'static str, &[Id])> {
    let all: [(&str, &str, &[Id]); 5] = [
        (
            "Deleted in 1Password",
            "They go into Deleted here, for 30 days.",
            &many.deleted_there,
        ),
        (
            "Another password in 1Password",
            "It counts here, too. The ones from before go into Earlier values.",
            &many.passwords_there,
        ),
        (
            "Deleted here",
            "They go into the archive of 1Password.",
            &many.deleted_here,
        ),
        (
            "Another password here",
            "It goes to 1Password, and so to your phone.",
            &many.passwords_here,
        ),
        (
            "New here",
            "They go to 1Password, and so to your phone.",
            &many.new_here,
        ),
    ];
    all.into_iter()
        .filter(|(.., ids)| !ids.is_empty())
        .collect()
}

// ---- What stays different ----

/// The heading above all of one sort, and its place among them. First those where somebody can do something.
fn heading(why: &Why) -> (u8, &'static str) {
    match why {
        Why::ChangeThere | Why::Field(_) | Why::SshKey | Why::NotAllowed => {
            (0, "Changed only here")
        }
        Why::SameMoment => (1, "Changed on both sides at once"),
        Why::Archived => (2, "Here again, and still in the archive there"),
        Why::Refused(_) => (3, "Too much for Doma Keys"),
        Why::Unreadable => (4, "Can’t be read in 1Password"),
        Why::Locked => (5, "Can’t be read here"),
        Why::NoPassword => (6, "No password in 1Password"),
        Why::OnlyPasskey => (6, "Only a passkey, and that stays here"),
        Why::File(_) => (7, "Its file stays in 1Password"),
        Why::Shared(_) => (8, "Something stays here, because others see the vault"),
        Why::OnlyInArchive => (9, "Only in the archive of 1Password"),
        Why::OnlyHere => (10, "Deleted there, and still here"),
        Why::NotThere => (11, "Not in 1Password any more"),
        Why::NoVault => (12, "Its vault is away"),
        Why::Other => (13, "Different for another reason"),
    }
}

/// Everything that isn't the same, sort by sort.
pub fn differences(state: &OnePassword) -> Vec<&Stay> {
    let mut all: Vec<&Stay> = state.stays.iter().collect();
    // Those of one sort stay in the order of the service.
    all.sort_by_key(|stay| heading(&stay.why).0);
    all
}

/// The headings over [`differences`], with how many each one has.
pub fn headings(state: &OnePassword) -> Vec<(&'static str, usize)> {
    let all = differences(state);
    let sorts = all.chunk_by(|a, b| heading(&a.why).0 == heading(&b.why).0);
    sorts
        .map(|sort| (heading(&sort[0].why).1, sort.len()))
        .collect()
}

// ---- At an entry ----

/// Behind the day on which it has changed, if everything is as usual.
pub fn is_there_too(row: &Row) -> bool {
    !row.vault.is_empty() && !row.is_put_away()
}

/// What is unusual about its item at 1Password.
pub fn of_entry(row: &Row) -> Option<String> {
    if row.is_put_away() {
        return Some("In its archive, so Firefox doesn't offer it".into());
    }
    (!row.shared.is_empty()).then(|| {
        format!(
            "In the vault {}, which others can change, too",
            clean(&row.shared, 60)
        )
    })
}

/// What somebody can do about one that stays different. Often the box on the first page is easier than doing it once more.
pub fn why(state: &OnePassword, stay: &Stay) -> String {
    let words = stay.why.words();
    match stay.why == Why::ChangeThere && !state.may_change() {
        true => {
            format!("{words} Or tick Change passwords in 1Password, too, on the page General.")
        }
        false => words,
    }
}

/// Why this entry isn't the same there. Each is a sentence.
pub fn stays<'a>(state: &'a OnePassword, id: &'a Id) -> impl Iterator<Item = String> + 'a {
    let of_it = state
        .stays
        .iter()
        .filter(|stay| stay.id.as_ref() == Some(id));
    of_it.map(|stay| stay.why.words())
}

/// In the editor of a login that is new here. `None` if 1Password doesn't get it.
pub fn where_new_goes(state: &OnePassword) -> Option<String> {
    let is_on = state.has_begun && !matches!(state.now, Now::Off | Now::Other);
    is_on.then(|| match state.vault_for_new() {
        Some(vault) => format!(
            "1Password gets it, too, in the vault {}.",
            clean(&vault.name, 60)
        ),
        None => "1Password gets it, too.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::fake::{Fake, content};
    use doma_keys::one_password::{Changes, Wish};
    use doma_keys::{Reply, Request, Role, door};

    fn is(word: &str) -> OnePassword {
        let keys = Fake::with_content();
        keys.wish(&format!("1password {word}")).unwrap();
        let state = Request::OnePassword(Wish::State);
        let asker = doma_keys::fake::asker(Role::Window);
        match door::answer(&keys, &asker, state) {
            Ok(Reply::OnePassword(state)) => *state,
            other => panic!("{other:?}"),
        }
    }

    fn now() -> ZonedDateTime {
        content::now().to_zoned_datetime(jiff::tz::TimeZone::UTC)
    }

    #[test]
    fn the_status_bar_is_short_and_says_nothing_if_it_is_off() {
        let says = |word: &str| in_status_bar(&is(word), &now()).map(|(_, words)| words);
        assert_eq!(says("off"), None);
        assert_eq!(says("newer"), None);
        for (word, expected) in [
            ("same", "Same as 1Password, 14:05"),
            ("same-by-app", "1 differs from 1Password"),
            ("looks", "Looking in 1Password..."),
            ("no-network", "1 change waits for the network"),
            ("changed-more", "1Password needs you"),
            ("asks", "1Password needs you"),
            ("first", "1Password needs you"),
            ("app not-open", "1Password isn't open"),
            ("app stranger", "1Password needs you"),
        ] {
            assert_eq!(says(word).as_deref(), Some(expected), "{word}");
        }
    }

    #[test]
    fn nothing_is_the_same_before_the_first_look_is_over() {
        let same = OnePassword {
            last: None,
            ..is("same")
        };
        let words = in_status_bar(&same, &now()).map(|(_, words)| words);
        assert_eq!(words.as_deref(), Some("Looking in 1Password..."));
        assert_eq!(state(&same).1, "Looking in 1Password…");
    }

    #[test]
    fn it_promises_only_what_it_may_do() {
        let mut state = is("same-by-app");
        let promise = |state: &OnePassword| super::state(state).2;
        assert!(promise(&state).starts_with("You changed it here"));
        state.stays.clear();
        state.app.as_mut().unwrap().changes = Changes::Trial;
        assert_eq!(
            promise(&state),
            "What you change on your phone comes here, and new logins go there."
        );
        state.app.as_mut().unwrap().changes = Changes::All;
        let both = "What changes on one side is on the other shortly after.";
        assert_eq!(promise(&state), both);
        assert_eq!(promise(&is("same")), both);
    }

    #[test]
    fn everything_that_stays_different_has_a_heading_with_its_number() {
        let state = is("same-by-app");
        let headings = headings(&state);
        let all: usize = headings.iter().map(|(_, count)| count).sum();
        assert_eq!(all, differences(&state).len());
        assert_eq!(headings[0], ("Changed only here", 2));
        assert_eq!(differences(&state)[0].title, "PC");
    }

    #[test]
    fn a_new_login_knows_its_vault() {
        let words = where_new_goes(&is("same")).unwrap();
        assert_eq!(words, "1Password gets it, too, in the vault Personal.");
        assert_eq!(where_new_goes(&is("off")), None);
        assert_eq!(where_new_goes(&is("first")), None);
    }

    #[test]
    fn the_first_time_leaves_out_what_there_is_none_of() {
        let numbers = Preview {
            come: 296,
            only_here: 2,
            ..Preview::default()
        };
        let numbers: Vec<usize> = first(&numbers, true)
            .into_iter()
            .map(|(count, _)| count)
            .collect();
        assert_eq!(numbers, [296, 0, 0, 2]);
    }

    #[test]
    fn what_is_newer_here_isnt_the_same_already() {
        let newer = Preview {
            newer: 1,
            ..Preview::default()
        };
        let words = |may_change| first(&newer, may_change).pop().unwrap();
        assert_eq!(words(true), (1, "is newer here, and 1Password gets that"));
        // With the app, before the trial with a login that nobody needs.
        let waits = "is newer here, and 1Password keeps what it has for now";
        assert_eq!(words(false), (1, waits));
    }
}
