//! Who may ask for what. **A program of the owner never gets a value without a question,** and this is where that is written down.
//!
//! | Who | How the service knows | What they may do |
//! | --- | --- | --- |
//! | The window | It is Doma's own file, and the session has started it | Everything about entries and computers. A value only after **Show**, **Copy** or **Edit…** |
//! | The desk | The same | Shows lists and says what was clicked. It never gets a value |
//! | Search | The same | The list, without values |
//! | The finder, for keys that lie around | The same | Puts entries in, and compares |
//! | The carrier, which is the profile service | The same | Sealed files |
//! | The part that talks to GitHub | A user of its own, on a socket of its own | A token, after a question about the `gh` behind it |
//! | `doma`, typed by the owner | The guard: only shells are between it and a terminal | As every other program, but it puts something new in without a question |
//! | Every other program | Nobody of the above | The names of keys, tokens and projects. For everything else the owner is asked |
//!
//! `ssh`, the add-on, apps and PAM have sockets of their own, and no way to say any of this.

use crate::Request;
use doma_guard::{By, Who};
use std::os::fd::OwnedFd;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    Window,
    Desk,
    Search,
    Finder,
    Carrier,
    GitHub,
    Typed,
    Program,
}

pub const ROLES: [Role; 8] = [
    Role::Window,
    Role::Desk,
    Role::Search,
    Role::Finder,
    Role::Carrier,
    Role::GitHub,
    Role::Typed,
    Role::Program,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum May {
    Yes,
    /// Only if the owner says so in the window of the guard.
    Ask,
    No,
}

/// Programs that others start to get their key. Whoever has started them is the one who asks.
const HELPERS: [&str; 9] = [
    "ssh",
    "ssh-keygen",
    "git",
    "git-remote-https",
    "git-credential-doma",
    "docker-credential-doma",
    "cargo-credential-doma",
    "doma-aws-key",
    "gh",
];

impl Role {
    /// The role of whoever is at the socket of the owner. [`Role::GitHub`] has a socket of its own.
    pub fn of(who: &Who) -> Role {
        // systemd starts a program in whatever surroundings anybody asks for, such as a desktop that clicks by itself. The session doesn't.
        if who.from_session {
            match who.part.as_str() {
                "doma-keys" => return Role::Window,
                "doma-keys-desk" => return Role::Desk,
                "doma-search" => return Role::Search,
                "doma-loose-keys" => return Role::Finder,
                "doma-profile-service" => return Role::Carrier,
                _ => {}
            }
        }
        match who.typed_part.as_str() {
            "doma" => Role::Typed,
            _ => Role::Program,
        }
    }
}

/// Whether the owner has typed the command that wants a key: `git push`, which starts `ssh`, or `cargo publish`, which starts its helper.
/// A hook of Git, a script or an agent in between, and it isn't typed.
pub fn is_typed(who: &Who) -> bool {
    for program in &who.programs {
        if program.typed {
            return true;
        }
        if !HELPERS.contains(&program.name.as_str()) {
            return false;
        }
    }
    false
}

/// Somebody who wants something, as the front ends of the service hand them on.
#[derive(Debug, Clone)]
pub struct Asker {
    pub role: Role,
    /// For the log and for the column **By**.
    pub by: By,
    /// See [`is_typed`]. Then nobody is asked, and the log says so.
    pub is_typed: bool,
    /// The program that gets a value itself: `cargo`.
    pub program: String,
    /// The process, for the guard. `None` only in tests.
    pub process: Option<Arc<OwnedFd>>,
}

impl Asker {
    pub fn of(who: &Who, process: Option<Arc<OwnedFd>>) -> Asker {
        let first_other = |program: &&doma_guard::Program| {
            !program.name.starts_with("doma") && !program.name.contains("-credential-doma")
        };
        let program = who.programs.iter().find(first_other);
        Asker {
            role: Role::of(who),
            by: who.by.clone(),
            is_typed: is_typed(who),
            program: program.map(|one| one.name.clone()).unwrap_or_default(),
            process,
        }
    }
}

impl Asker {
    /// Whether this may happen without a question, and what the log says then. **What leaves Doma Keys always needs a click.** What only
    /// uses a key, such as `git push`, doesn't if the owner has typed it.
    pub fn is_free(&self, what: &crate::Use) -> Option<doma_guard::Answer> {
        (self.is_typed && !what.is_seen() && !matches!(what, crate::Use::Keep { .. }))
            .then_some(doma_guard::Answer::Typed)
    }
}

/// Every request is here, so that a new one doesn't compile without an answer to this.
pub fn may(role: Role, request: &Request) -> May {
    use May::{Ask, No, Yes};
    use Role::{Carrier, Desk, Finder, GitHub, Program, Search, Typed, Window};
    let only = |roles: &[Role]| if roles.contains(&role) { Yes } else { No };
    match request {
        // Whoever knows the password may open it, and everybody may make things stricter.
        Request::Status | Request::Unlock { .. } | Request::Lock | Request::Watch => Yes,
        Request::Names => Yes,
        // Also if the owner has typed it: `./program`, typed in a terminal, can turn into `doma` and read what comes out.
        Request::Give { .. } => match role {
            Typed | Program => Ask,
            _ => No,
        },
        Request::Keep { replaces, .. } => match role {
            Window | Finder => Yes,
            Typed if !replaces => Yes,
            Typed | Program => Ask,
            _ => No,
        },
        // For everybody else it would be a way to try passwords.
        Request::Compare { .. } => only(&[Window, Finder]),
        // Not for the passwords of apps.
        Request::Rows { apps: false } => only(&[Window, Search]),
        Request::Rows { apps: true }
        | Request::Details { .. }
        | Request::Show { .. }
        | Request::Digits { .. }
        | Request::Change { .. }
        | Request::MakeSshKey { .. }
        | Request::Delete { .. }
        | Request::BringBack { .. }
        | Request::Erase { .. }
        | Request::ForgetEarlier { .. }
        | Request::ToLookAt
        | Request::Ignore { .. }
        | Request::Import { .. }
        | Request::Export { .. }
        | Request::OldPassword { .. }
        | Request::Computers
        | Request::Words { .. }
        | Request::AskToEnter
        | Request::LetIn { .. }
        | Request::SendAway { .. }
        | Request::RemoveComputer { .. }
        | Request::GitKey
        | Request::OnlyIReadIt { .. } => only(&[Window]),
        Request::Exchange { .. } | Request::Sent { .. } | Request::Stays { .. } => only(&[Carrier]),
        Request::Desk | Request::Chosen { .. } => only(&[Desk]),
        Request::GitHubToken { .. } => match role {
            GitHub => Ask,
            _ => No,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;
    use doma_guard::Program;

    fn who(part: &str, from_session: bool, typed_part: &str) -> Who {
        Who {
            part: part.into(),
            from_session,
            typed_part: typed_part.into(),
            ..Who::default()
        }
    }

    #[test]
    fn only_the_session_makes_a_window() {
        assert_eq!(Role::of(&who("doma-keys", true, "")), Role::Window);
        // `systemd-run --user --unit doma-keys`, in a desktop of its own.
        assert_eq!(Role::of(&who("doma-keys", false, "")), Role::Program);
        assert_eq!(Role::of(&who("doma-settings", true, "")), Role::Program);
        assert_eq!(Role::of(&who("", false, "doma")), Role::Typed);
        assert_eq!(Role::of(&who("", true, "claude")), Role::Program);
        assert_eq!(Role::of(&Who::default()), Role::Program);
    }

    fn programs(names: &[(&str, bool)]) -> Who {
        let program = |(name, typed): &(&str, bool)| Program {
            name: (*name).into(),
            typed: *typed,
            ..Program::default()
        };
        Who {
            programs: names.iter().map(program).collect(),
            ..Who::default()
        }
    }

    #[test]
    fn typed_goes_through_helpers_and_nothing_else() {
        for typed in [
            &[("ssh", true)][..],
            &[("ssh", false), ("git", true), ("bash", false)],
            &[("cargo-credential-doma", false), ("cargo", true)],
        ] {
            assert!(is_typed(&programs(typed)), "{typed:?}");
        }
        for not_typed in [
            &[][..],
            &[
                ("ssh", false),
                ("git", false),
                ("bash", false),
                ("claude", true),
            ],
            // A hook of the project, below a push that somebody has typed.
            &[("ssh", false), ("sh", false), ("git", true)],
            &[("doma", false), ("make", true)],
        ] {
            assert!(!is_typed(&programs(not_typed)), "{not_typed:?}");
        }
        let cargo = programs(&[("cargo-credential-doma", false), ("cargo", true)]);
        assert_eq!(Asker::of(&cargo, None).program, "cargo");
    }

    /// Everything that an answer with a value comes from.
    #[test]
    fn a_program_never_gets_a_value_without_a_question() {
        let id = Id::parse(&"0".repeat(32)).unwrap();
        let give = Request::Give {
            find: Find::Title("shop".into()),
            fields: Vec::new(),
            wants: Wants::Print,
        };
        let show = Request::Show {
            id: id.clone(),
            field: "password".into(),
            earlier: 0,
            why: Reason::Copy,
        };
        let digits = Request::Digits { id, copied: false };
        let export = Request::Export { how: How::Table };
        let token = Request::GitHubToken {
            command: "gh api /user".into(),
            method: "GET".into(),
            path: "/user".into(),
            change: None,
            only_reads: true,
        };
        for (request, roles) in [
            (&give, &[][..]),
            (&show, &[Role::Window]),
            (&digits, &[Role::Window]),
            (&export, &[Role::Window]),
            (&token, &[]),
        ] {
            for role in ROLES {
                let expected = roles.contains(&role);
                assert_eq!(
                    may(role, request) == May::Yes,
                    expected,
                    "{role:?} {request:?}"
                );
            }
            assert_ne!(may(Role::Program, request), May::Yes);
            assert_ne!(may(Role::Typed, request), May::Yes);
            assert_eq!(may(Role::Desk, request), May::No);
            assert_eq!(may(Role::Search, request), May::No);
        }
        let new = NewEntry::new(Kind::Token, "x");
        let compare = Request::Compare { entry: new.clone() };
        assert_eq!(may(Role::Program, &compare), May::No);
        let keep = Request::Keep {
            entry: new,
            replaces: true,
        };
        assert_eq!(may(Role::Program, &keep), May::Ask);
        assert_eq!(may(Role::Typed, &keep), May::Ask);
    }
}
