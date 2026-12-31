//! 1Password in **To look at**: what each line says, what it means, and where it leads. The service has found it out
//! ([`doma_keys::one_password::hints`]), and nothing here knows how the two become the same.

use super::words;
use crate::look_at::Does;
use doma_guard::clean;
use doma_keys::one_password::{Matter, Stay, Trouble, Why};
use doma_keys::{About, Hint};

/// Where it stands among the other lines, see `look_at.rs`. The second one tells the sorts apart. Those that wait for a yes come first.
pub fn place(matter: &Matter) -> Option<(u8, &'static str)> {
    Some(match matter {
        Matter::Trouble(..) => (3, "1 trouble"),
        Matter::WantsCode => (3, "1 code"),
        Matter::WantsPassword => (3, "1 password"),
        Matter::First => (3, "1 first"),
        Matter::DeletedThere => (3, "2 deleted there"),
        Matter::PasswordThere => (3, "3 passwords there"),
        Matter::DeletedHere => (3, "4 deleted here"),
        Matter::PasswordHere => (3, "5 passwords here"),
        Matter::NewHere => (3, "6 new here"),
        Matter::Stays(stay) => match sort(&stay.why) {
            Sort::ByHand => (9, "by hand"),
            Sort::Closed => (9, "closed"),
            Sort::Known => (14, "1Password"),
        },
        Matter::Other => return None,
    })
}

/// What somebody can do about something that stays different.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    /// The same change once more in 1Password.
    ByHand,
    /// One of the two can't be read or kept.
    Closed,
    /// Nothing, and that is all right.
    Known,
}

fn sort(why: &Why) -> Sort {
    match why {
        why if why.is_by_hand() => Sort::ByHand,
        Why::Field(_) | Why::SshKey | Why::NotAllowed | Why::ChangeThere => Sort::ByHand,
        Why::Archived | Why::SameMoment => Sort::ByHand,
        Why::OnlyPasskey => Sort::Known,
        Why::Unreadable | Why::Refused(_) | Why::Locked => Sort::Closed,
        Why::NoPassword | Why::File(_) | Why::OnlyInArchive | Why::OnlyHere => Sort::Known,
        Why::NotThere | Why::NoVault | Why::Shared(_) | Why::Other => Sort::Known,
    }
}

fn of(hint: &Hint) -> Option<&Matter> {
    match &hint.about {
        About::OnePassword(matter) => Some(matter),
        _ => None,
    }
}

fn stay(hint: &Hint) -> Option<&Stay> {
    match of(hint)? {
        Matter::Stays(stay) => Some(stay),
        _ => None,
    }
}

/// The name of what this is about, if no entry has it.
pub fn title(hint: &Hint) -> Option<String> {
    stay(hint).map(|stay| clean(&stay.title, 60))
}

/// The first sentence, without its point.
fn first(text: &str) -> String {
    let first = text.split_once(". ").map_or(text, |(first, _)| first);
    first.trim_end_matches('.').into()
}

fn changes(count: usize) -> String {
    match count {
        1 => "A change from here waits".into(),
        count => format!("{count} changes from here wait"),
    }
}

/// The column **What**.
pub fn what(hints: &[Hint]) -> String {
    let count = hints.len();
    let Some(matter) = hints.first().and_then(of) else {
        return String::new();
    };
    let one = |one: &str, many: &str| match count {
        1 => one.to_owned(),
        count => format!("{count} {many}"),
    };
    match matter {
        Matter::Trouble(why, _) => first(&why.to_string()),
        Matter::WantsCode => "1Password wants its second factor".into(),
        Matter::WantsPassword => "1Password wants your password".into(),
        Matter::First => "Nothing is the same as in 1Password yet".into(),
        Matter::DeletedThere => one("Deleted in 1Password", "were deleted in 1Password"),
        Matter::PasswordThere => one(
            "Another password in 1Password",
            "have another password in 1Password",
        ),
        Matter::DeletedHere => one(
            "Deleted here, and not in 1Password",
            "were deleted here, and not in 1Password",
        ),
        Matter::PasswordHere => one("Another password here", "have another password here"),
        Matter::NewHere => one("New here, and not in 1Password", "logins are only here"),
        Matter::Stays(stay) => match (sort(&stay.why), count) {
            (_, 1) => first(&stay.why.words()),
            (Sort::ByHand, count) => format!("{count} were changed only here"),
            (Sort::Closed, count) => format!("{count} can’t be the same as in 1Password"),
            (Sort::Known, count) => format!("{count} are different in 1Password"),
        },
        Matter::Other => String::new(),
    }
}

pub fn icon(hints: &[Hint]) -> &'static str {
    match hints.first().and_then(of) {
        Some(Matter::Trouble(Trouble::NoNetwork | Trouble::TooMany, _)) => "info",
        Some(Matter::Stays(stay)) if sort(&stay.why) == Sort::Known => "info",
        Some(Matter::First) => "info",
        _ => "warning",
    }
}

/// What it means, and what helps.
pub fn advice(hints: &[Hint]) -> String {
    const WAITS: &str =
        "That is more than usual in one day, so Doma waits for you. Everything else goes on.";
    let Some(matter) = hints.first().and_then(of) else {
        return String::new();
    };
    match matter {
        Matter::Trouble(why, waits) => {
            let waits = match waits {
                0 => String::new(),
                waits => format!(" {} for that.", changes(*waits)),
            };
            let more = words::more(why);
            let why = why.to_string();
            // Its first sentence stands above already.
            let rest = why.split_once(". ").map_or("", |(_, rest)| rest);
            format!("{rest} {more}{waits}").trim().to_owned()
        }
        Matter::WantsCode => {
            "This computer is new for your account. Without the code, nothing comes or goes.".into()
        }
        Matter::WantsPassword => {
            "Doma doesn’t keep it, or it was changed. Until you type it, nothing comes or goes.".into()
        }
        Matter::First => {
            "Doma has looked what there is, and has changed nothing. It begins when you click Start.".into()
        }
        Matter::DeletedThere => format!("{WAITS} If you say yes, they go into Deleted here, for 30 days."),
        Matter::PasswordThere => {
            format!("{WAITS} If you say yes, those count, and the ones from here go into Earlier values.")
        }
        Matter::DeletedHere => format!("{WAITS} If you say yes, they go into the archive of 1Password."),
        Matter::PasswordHere => format!("{WAITS} If you say yes, 1Password gets those from here."),
        Matter::NewHere => format!("{WAITS} If you say yes, 1Password gets them, and so does your phone."),
        Matter::Stays(stay) => match (sort(&stay.why), hints.len()) {
            (_, 1) => stay.why.words(),
            (Sort::ByHand, _) => {
                "Doma can’t change these in 1Password. Do it there, too, or your phone keeps what was before.".into()
            }
            (Sort::Closed, _) => {
                "One of the two sides can’t be read or kept. Doma tries again every hour. Under 1Password stands why.".into()
            }
            (Sort::Known, _) => {
                "Logins without a password, attached files and such stay where they are. Under 1Password stands what each of them is."
                    .into()
            }
        },
        Matter::Other => String::new(),
    }
}

/// The buttons. What waits for a yes can't be ignored.
pub fn does(hints: &[Hint]) -> Vec<Does> {
    let has_entry = hints.iter().any(|hint| hint.id.is_some());
    let entry = has_entry.then_some(Does::ShowEntry);
    match hints.first().and_then(of) {
        Some(Matter::Stays(_)) if hints.len() == 1 && has_entry => {
            vec![Does::ShowEntry, Does::OnePassword, Does::Ignore]
        }
        Some(Matter::Stays(_)) => [Does::OnePassword]
            .into_iter()
            .chain(entry)
            .chain([Does::Ignore])
            .collect(),
        _ => [Does::OnePassword].into_iter().chain(entry).collect(),
    }
}
