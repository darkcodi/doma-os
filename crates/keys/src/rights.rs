//! Who may ask for what. **A program of the owner never gets a value without a question,** and this is where that is written down.
//!
//! | Who | How the service knows | What they may do |
//! | --- | --- | --- |
//! | The window | It is Doma's own file, and the session has started it | Everything about entries and computers. A value only after **Show**, **Copy** or **Edit…**. What gives everything away at once is asked in the window of the guard |
//! | The desk | The same | Shows lists and says what was clicked. It never gets a value |
//! | Search | The same | The list, without values |
//! | The finder, for keys that lie around | The same | Puts entries in, and compares |
//! | The carrier, which is the profile service | It is Doma's own file, started by systemd, and the connection is its own | Sealed files |
//! | The lock screen | `doma-check-password`, started by the real lock screen | Opens Doma Keys with the password that PAM has just said yes to |
//! | The link, `doma-keys-link` | It is Doma's own file, and the session has started it | Hands over connections to the app of 1Password. It never gets a value |
//! | The portal, `doma-portal` | It is Doma's own file. systemd starts it | One key for each room, with which the app in there seals its own passwords |
//! | The part that talks to GitHub | A user of its own, on a socket of its own | A token, after a question about the `gh` behind it |
//! | `doma`, typed by the owner | The guard: only shells are between it and a terminal | As every other program, but it puts something new in without a question, and opens Doma Keys with the password |
//! | Every other program | Nobody of the above | The names of keys, tokens and projects. For everything else the owner is asked |
//!
//! `ssh`, the add-on, apps and the sign-in have sockets of their own, and no way to say any of this. **[`crate::door`] proves for each message that
//! it comes from the one who was looked at,** and not from another program that holds the same connection.

use crate::one_password::Wish;
use crate::{Kind, Request, Row, Use};
use doma_guard::{Answer, By, Launch, Question, Who};
use std::os::fd::OwnedFd;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    Window,
    Desk,
    Search,
    Finder,
    Carrier,
    /// `doma-keys-link`, which only makes connections to the app of 1Password. See [`crate::link`].
    Link,
    /// `doma-portal`, which answers apps in rooms.
    Portal,
    /// `doma-check-password`, which the real lock screen has started. PAM has said yes to the password that it brings.
    Lock,
    GitHub,
    Typed,
    Program,
}

pub const ROLES: [Role; 11] = [
    Role::Window,
    Role::Desk,
    Role::Search,
    Role::Finder,
    Role::Carrier,
    Role::Link,
    Role::Portal,
    Role::Lock,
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
                crate::link::PROGRAM => return Role::Link,
                _ => {}
            }
            // The lock screen starts nothing else that comes here.
            let mut programs = who.programs.iter();
            let is_checker = programs
                .next()
                .is_some_and(|one| one.name == "doma-check-password");
            if is_checker && programs.next().is_some_and(|one| one.part == "doma-lock") {
                return Role::Lock;
            }
        }
        // The message bus has systemd start this one. It shows nothing, and gets only what is sealed. That the connection is its own is
        // proven by [`crate::door::greet`].
        match who.service.as_str() {
            "doma-profile-service" => return Role::Carrier,
            // The same. It gets only what belongs to rooms.
            "doma-portal" => return Role::Portal,
            _ => {}
        }
        match who.typed_part.as_str() {
            "doma" => Role::Typed,
            _ if moves_for_the_owner(who) => Role::Typed,
            _ => Role::Program,
        }
    }

    /// An app has saved, changed or deleted something of its own. That isn't in the log: some do it every few minutes, and the log would soon have
    /// no room for anything else.
    pub fn is_own_app(self, row: &Row) -> bool {
        row.kind == Kind::App && !self.is_ours()
    }

    /// A part of Doma. For these, a place at the socket is always free.
    pub fn is_ours(self) -> bool {
        !matches!(self, Role::Typed | Role::Program)
    }
}

/// Something may happen without a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Free {
    /// What the log says.
    pub answer: Answer,
    /// Only for the first use of this process: its number and its start. A hook below a typed `git push` can turn into `ssh`, and nobody can
    /// tell the two apart. So what somebody has typed is worth one sign-in, and the next one asks.
    pub once_for: Option<(i32, u64)>,
}

/// The owner has typed `doma keys move gh`. `doma` starts this one for it, because only this one may open the file of `gh`, and it does nothing else.
fn moves_for_the_owner(who: &Who) -> bool {
    let [mover, doma, ..] = &who.programs[..] else {
        return false;
    };
    mover.name == "doma-key-move"
        && mover.of_system
        && doma.name == "doma"
        && doma.of_system
        && doma.typed
}

/// These start `ssh` for one server, which stands in what somebody has typed, and nothing else.
const COPY: [&str; 3] = ["scp", "sftp", "rsync"];

/// Which process the owner has typed for this, if the programs that use a key are exactly those that belong to it: `ssh`, also below one of
/// [`COPY`], or `ssh` below `git`. Every one of them has to be the system's own file, because a name can be anybody's. With anything else in
/// between or in their place, it isn't typed: a script, an agent, `npm`, a build script.
fn typed_for(who: &Who, what: &Use) -> Option<(i32, u64)> {
    let at = who.programs.iter().position(|program| program.typed)?;
    let (used, _) = who.programs.split_at(at + 1);
    let (own, above) = used.split_first()?;
    let is_git = |program: &doma_guard::Program| program.name == "git";
    // `git pull` starts `git fetch`.
    let is_below_git = !above.is_empty() && above.iter().all(is_git);
    let (first, is_right) = match what {
        Use::SignIn { .. } => {
            let copies = matches!(above, [one] if COPY.contains(&one.name.as_str()));
            ("ssh", above.is_empty() || copies)
        }
        Use::Push { .. } | Use::Fetch { .. } => ("ssh", is_below_git),
        Use::Sign { .. } => ("ssh-keygen", is_below_git),
        Use::GitHub { .. } => ("gh", above.is_empty()),
        _ => return None,
    };
    let fits = own.name == first && is_right && used.iter().all(|program| program.of_system);
    let typed = &who.programs[at];
    fits.then_some((typed.pid, typed.start))
}

/// The window tries a key that has just moved in, at a server that takes it. The owner has clicked on it there. What a `ProxyCommand` of
/// theirs starts is a child of that `ssh`, and not this one.
fn tried_by_the_window(who: &Who, what: &Use) -> Option<(i32, u64)> {
    let [ssh, window, ..] = &who.programs[..] else {
        return None;
    };
    let fits = matches!(what, Use::SignIn { .. })
        && ssh.name == "ssh"
        && ssh.of_system
        && window.part == "doma-keys";
    fits.then_some((ssh.pid, ssh.start))
}

/// Somebody who wants something, as the front ends of the service hand them on.
#[derive(Debug, Clone)]
pub struct Asker {
    pub role: Role,
    /// Everything that the guard has found out.
    pub who: Who,
    /// For the log and for the column **By**. What a window of Doma does is the owner.
    pub by: By,
    /// The program that gets a value itself: `cargo`.
    pub program: String,
    /// The process, for the guard. `None` only in tests.
    pub process: Option<Arc<OwnedFd>>,
}

impl Asker {
    pub fn of(who: Who, process: Option<Arc<OwnedFd>>) -> Asker {
        let first_other = |program: &&doma_guard::Program| {
            !program.name.starts_with("doma") && !program.name.contains("-credential-doma")
        };
        let role = Role::of(&who);
        let program = who.programs.iter().find(first_other);
        let is_owner = matches!(
            role,
            Role::Window | Role::Desk | Role::Search | Role::Finder | Role::Lock
        );
        Asker {
            role,
            by: By {
                is_owner: is_owner || who.by.is_owner,
                ..who.by.clone()
            },
            program: program.map(|one| one.name.clone()).unwrap_or_default(),
            process,
            who,
        }
    }

    /// The process behind a request of the part that talks to GitHub, which it has handed over as a file. It asks as that one, and may not
    /// more than the token for this request.
    pub fn for_github(self) -> Asker {
        Asker {
            role: Role::GitHub,
            ..self
        }
    }

    /// Whether this may happen without a question. **What leaves Doma Keys always needs a click.** What only uses a key doesn't if the
    /// owner has typed it, and if it goes where the words of the command lead.
    pub fn is_free(&self, what: &Use) -> Option<Free> {
        if matches!(self.who.launch, Some(Launch::Managed { .. })) {
            return None;
        }
        if let Some(tried) = tried_by_the_window(&self.who, what) {
            let Use::SignIn { server, .. } = what else {
                return None;
            };
            return (server.is_proven && server.is_meant).then_some(Free {
                answer: Answer::Click,
                once_for: Some(tried),
            });
        }
        let typed = typed_for(&self.who, what)?;
        let once_for = match what {
            Use::Push { server, .. } | Use::Fetch { server, .. } | Use::SignIn { server, .. } => {
                (server.is_proven && server.is_meant).then_some(Some(typed))?
            }
            // One `git rebase` signs many commits, and one `gh` makes up to four requests.
            Use::Sign { .. } => None,
            Use::GitHub { .. } if what.minutes() > 0 => None,
            _ => return None,
        };
        Some(Free {
            answer: Answer::Typed,
            once_for,
        })
    }

    /// A permission for a tool or a program above it is not a permission
    /// for the verified app. Its push gets the existing single-use question.
    pub fn use_question(&self, row: &Row, what: &Use) -> Question {
        let mut question = what.question(Some(row), &self.program);
        if matches!(what, Use::Push { .. })
            && matches!(self.who.launch, Some(Launch::Managed { .. }))
        {
            question.launch = self.who.launch.clone();
            question.minutes = 0;
            question.always = false;
            question.covers.clear();
            question.may.clear();
        }
        question
    }

    /// Why this isn't free, if it only isn't because the shell has read something that root doesn't know. The owner has typed `git push` and wonders
    /// why somebody asks. **Not below a typed `claude`:** there it asks in any case, and this would take away the 4 hours.
    pub fn why_not_free(&self, what: &Use) -> Option<&str> {
        if self.who.changed.is_empty() {
            return None;
        }
        let mut without = self.clone();
        for program in &mut without.who.programs {
            program.typed = program.looked_typed;
        }
        without.is_free(what).map(|_| self.who.changed.as_str())
    }

    /// The process that asks, by its number and its start. No other one ever has both.
    pub fn run(&self) -> Option<(i32, u64)> {
        let first = self.who.programs.first()?;
        Some((first.pid, first.start))
    }
}

/// Every request is here, so that a new one doesn't compile without an answer to this.
pub fn may(role: Role, request: &Request) -> May {
    use May::{Ask, No, Yes};
    use Role::{Carrier, Desk, Finder, GitHub, Link, Lock, Portal, Program, Search, Typed, Window};
    let only = |roles: &[Role]| if roles.contains(&role) { Yes } else { No };
    match request {
        // Everybody may make things stricter.
        Request::Status | Request::Lock | Request::Watch => Yes,
        // A program has no reason to know the password, and could only try others.
        Request::Unlock { .. } => only(&[Window, Typed, Lock]),
        Request::Names => Yes,
        // Also if the owner has typed it: `./program`, typed in a terminal, can turn into `doma` and read what comes out.
        Request::Give { .. } => match role {
            Typed | Program => Ask,
            _ => No,
        },
        // `answer` asks a typed `doma`, too, if there is something already.
        Request::Keep { replaces, .. } => match role {
            Window | Finder => Yes,
            Typed if !replaces => Yes,
            Typed | Program => Ask,
            _ => No,
        },
        // For everybody else it would be a way to try passwords.
        Request::Compare { .. } => only(&[Window, Finder]),
        // A bad package could otherwise say that a key was gone before it came.
        Request::LeftFile { .. } => only(&[Window, Finder, Typed]),
        // Not for the passwords of apps.
        Request::Rows { apps: false } => only(&[Window, Search]),
        // The window runs as the owner. So what gives away everything, or lets somebody in for good, is asked where no program can reach.
        // It is asked there and nowhere else, so nobody is asked twice.
        Request::Export { .. } | Request::LetIn { .. } | Request::StartAnew => match role {
            Window => Ask,
            _ => No,
        },
        // From then on, every login goes to that account.
        Request::OnePassword(Wish::Begin) => match role {
            Window => Ask,
            _ => No,
        },
        // The first time, `answer` asks: whoever chooses these words can open everything from then on.
        Request::Words { .. } => only(&[Window]),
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
        | Request::BringCopy { .. }
        | Request::OldPassword { .. }
        | Request::OldFiles
        | Request::LeakQuestions
        | Request::Leaked { .. }
        | Request::FoundLeaks
        | Request::KeepDraft { .. }
        | Request::Draft
        | Request::Computers
        | Request::AskToEnter
        | Request::SameCode { .. }
        | Request::SendAway { .. }
        | Request::RemoveComputer { .. }
        | Request::GitKey
        | Request::OnlyIReadIt { .. }
        | Request::OnePassword(_)
        | Request::LookInside { .. }
        | Request::WasLost { .. }
        | Request::AtHost
        | Request::IsAtHost { .. }
        | Request::Look => only(&[Window]),
        // Whoever chooses the words can open everything from then on.
        Request::NewWords { .. } => match role {
            Window => Ask,
            _ => No,
        },
        Request::Exchange { .. }
        | Request::Sent { .. }
        | Request::Stays { .. }
        | Request::OwnKey { .. } => only(&[Carrier]),
        // It has found out which room asks. Nobody else can say that for an app.
        Request::RoomKey { .. } => only(&[Portal]),
        Request::Desk | Request::Chosen { .. } => only(&[Desk]),
        // It hears no secret, and could only say that 1Password isn't there.
        Request::Link => only(&[Link]),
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

    fn service(name: &str) -> Who {
        Who {
            service: name.into(),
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
        // The bus has systemd start it.
        assert_eq!(Role::of(&service("doma-profile-service")), Role::Carrier);
        assert_eq!(
            Role::of(&who("doma-profile-service", false, "")),
            Role::Program
        );
        assert_eq!(Role::of(&service("doma-keys")), Role::Program);
    }

    #[test]
    fn a_changed_shell_says_why_only_where_nobody_would_have_asked() {
        let good = Server {
            is_meant: true,
            ..Server::proven("github.com", "SHA256:github")
        };
        let push = push(good);
        let asker = |typed: usize, names: &[&str]| {
            let programs = names.iter().enumerate().map(|(at, name)| Program {
                name: (*name).into(),
                of_system: true,
                typed: at == typed,
                ..Program::default()
            });
            let mut who = Who {
                programs: programs.collect(),
                ..Who::default()
            };
            let is_free = Asker::of(who.clone(), None).is_free(&push).is_some();
            who.has_changed("~/.bashrc has changed since you signed in.".into());
            let asker = Asker::of(who, None);
            assert!(asker.is_free(&push).is_none());
            (is_free, asker.why_not_free(&push).is_some())
        };
        assert_eq!(asker(1, &["ssh", "git", "bash"]), (true, true));
        assert_eq!(
            asker(3, &["ssh", "git", "bash", "claude", "bash"]),
            (false, false)
        );
    }

    #[test]
    fn doma_keys_move_gh_is_typed_if_doma_was() {
        let chain = |all: [(&str, bool, bool); 2]| Who {
            programs: all
                .map(|(name, of_system, typed)| Program {
                    name: name.into(),
                    of_system,
                    typed,
                    ..Program::default()
                })
                .into(),
            ..Who::default()
        };
        let mover = ("doma-key-move", true, false);
        assert_eq!(Role::of(&chain([mover, ("doma", true, true)])), Role::Typed);
        for all in [
            // An agent has started `doma`, or this one by itself.
            [mover, ("doma", true, false)],
            [mover, ("bash", true, true)],
            // Any program can have these names.
            [("doma-key-move", false, false), ("doma", true, true)],
            [mover, ("doma", false, true)],
        ] {
            assert_eq!(Role::of(&chain(all)), Role::Program);
        }
    }

    #[test]
    fn only_the_real_lock_screen_brings_a_password_that_pam_has_seen() {
        let below = |name: &str, above: &str, from_session| {
            let program = |name: &str, part: &str| Program {
                name: name.into(),
                part: part.into(),
                ..Program::default()
            };
            Role::of(&Who {
                from_session,
                programs: vec![program(name, ""), program("doma-lock", above)],
                ..Who::default()
            })
        };
        let checker = "doma-check-password";
        assert_eq!(below(checker, "doma-lock", true), Role::Lock);
        // Every program can start it, and call itself like the lock screen.
        assert_eq!(below(checker, "", true), Role::Program);
        assert_eq!(below(checker, "doma-explorer", true), Role::Program);
        assert_eq!(below(checker, "doma-lock", false), Role::Program);
        assert_eq!(below("sh", "doma-lock", true), Role::Program);
        assert_eq!(may(Role::Lock, &Request::Rows { apps: false }), May::No);
    }

    /// Name, typed, and whether it is the system's own file.
    fn chain(names: &[(&str, bool, bool)]) -> Asker {
        let programs = names
            .iter()
            .enumerate()
            .map(|(at, (name, typed, of_system))| Program {
                pid: 10 + at as i32,
                name: (*name).into(),
                typed: *typed,
                of_system: *of_system,
                ..Program::default()
            });
        let who = Who {
            programs: programs.collect(),
            ..Who::default()
        };
        Asker::of(who, None)
    }

    fn server(is_proven: bool, is_meant: bool) -> Server {
        Server {
            is_proven,
            is_meant,
            key: "SHA256:x".into(),
            ..Server::said("github.com")
        }
    }

    fn push(server: Server) -> Use {
        Use::Fetch {
            server,
            user: "git".into(),
            repository: "sam/shop".into(),
        }
    }

    fn sign_in(server: Server) -> Use {
        Use::SignIn {
            server,
            user: "sam".into(),
            command: String::new(),
        }
    }

    #[test]
    fn a_managed_push_cannot_use_the_terminal_or_a_tools_permission() {
        let typed = chain(&[("ssh", false, true), ("git", true, true)]);
        let push = Use::Push {
            server: server(true, true),
            user: "git".into(),
            repository: "sam/shop".into(),
            to: Vec::new(),
            commits: None,
            is_forced: false,
        };
        let row = Row::of_new(&NewEntry::ssh_key("PC", Secret::new("")));
        assert!(typed.is_free(&push).is_some());
        assert!(typed.use_question(&row, &push).minutes > 0);
        let launch = Launch::Managed {
            user: 1000,
            group: 42,
            app: "example.shop".into(),
        };
        let mut who = typed.who;
        who.launched(launch.clone());
        let tool = Asker::of(who, None);
        assert!(tool.is_free(&push).is_none());
        assert!(!tool.by.is_owner);
        assert_eq!(tool.role, Role::Program);
        let question = tool.use_question(&row, &push);
        assert_eq!(question.launch, Some(launch));
        assert_eq!(question.minutes, 0);
        assert!(!question.always);
    }

    #[test]
    fn typed_is_one_command_of_the_system_and_nothing_else() {
        let good = server(true, true);
        let git = [
            ("ssh", false, true),
            ("git", true, true),
            ("bash", false, true),
        ];
        let free = chain(&git).is_free(&push(good.clone())).unwrap();
        // One sign-in for this `git`.
        assert_eq!((free.answer, free.once_for), (Answer::Typed, Some((11, 0))));
        let pull = [
            ("ssh", false, true),
            ("git", false, true),
            ("git", true, true),
        ];
        assert!(chain(&pull).is_free(&push(good.clone())).is_some());
        assert!(
            chain(&[("ssh", true, true)])
                .is_free(&sign_in(good.clone()))
                .is_some()
        );
        // A file goes to a server. For Git and for the signature of a commit, that is somebody else.
        let copy = |name: &str| chain(&[("ssh", false, true), (name, true, true)]);
        for name in COPY {
            assert!(copy(name).is_free(&sign_in(good.clone())).is_some());
            assert_eq!(copy(name).is_free(&push(good.clone())), None);
        }
        let below = chain(&[
            ("ssh", false, true),
            ("scp", false, true),
            ("git", true, true),
        ]);
        assert_eq!(below.is_free(&sign_in(good.clone())), None);
        // A hook that turns into `ssh` and goes somewhere else.
        assert_eq!(chain(&git).is_free(&sign_in(good.clone())), None);
        for bad in [
            server(false, true),
            server(true, false),
            Server::said("github.com"),
        ] {
            assert_eq!(chain(&git).is_free(&push(bad)), None);
        }
        for not_typed in [
            &[][..],
            &[("ssh", false, true)],
            // `bash -c 'git push'` leaves no `bash`.
            &[
                ("ssh", false, true),
                ("git", false, true),
                ("codex", true, true),
            ],
            &[
                ("ssh", false, true),
                ("git", false, true),
                ("bash", false, true),
                ("claude", true, true),
            ],
            // A build script that has turned into `ssh`.
            &[("ssh", false, true), ("cargo", true, true)],
            // A file that is only called like that.
            &[
                ("ssh", false, true),
                ("git", false, false),
                ("npm", true, true),
            ],
            &[("ssh", false, false), ("git", true, true)],
            &[("ssh", false, true), ("git", true, false)],
            // A hook of the project, below a push that somebody has typed.
            &[
                ("ssh", false, true),
                ("sh", false, true),
                ("git", true, true),
            ],
            &[("ssh", false, true), ("make", true, true)],
        ] {
            assert_eq!(
                chain(not_typed).is_free(&push(good.clone())),
                None,
                "{not_typed:?}"
            );
            assert_eq!(
                chain(not_typed).is_free(&sign_in(good.clone())),
                None,
                "{not_typed:?}"
            );
        }
    }

    #[test]
    fn the_window_may_try_a_key_and_nobody_else_below_it() {
        let below = |first: &str, part: &str| {
            let mut asker = chain(&[(first, false, true), ("doma-keys", false, true)]);
            asker.who.programs[1].part = part.into();
            asker
        };
        let good = sign_in(server(true, true));
        let free = below("ssh", "doma-keys").is_free(&good).unwrap();
        assert_eq!((free.answer, free.once_for), (Answer::Click, Some((10, 0))));
        // A program with the same name, another part, and another program below the window.
        for (first, part) in [("ssh", ""), ("ssh", "doma-search"), ("curl", "doma-keys")] {
            assert_eq!(below(first, part).is_free(&good), None);
        }
        let window = below("ssh", "doma-keys");
        assert_eq!(window.is_free(&sign_in(server(false, true))), None);
        assert_eq!(window.is_free(&sign_in(server(true, false))), None);
        assert_eq!(window.is_free(&push(server(true, true))), None);
        // `ProxyCommand` of the owner's settings.
        let mut proxy = chain(&[
            ("ssh", false, true),
            ("ssh", false, true),
            ("doma-keys", false, true),
        ]);
        proxy.who.programs[2].part = "doma-keys".into();
        assert_eq!(proxy.is_free(&good), None);
    }

    #[test]
    fn typed_gh_is_free_for_what_a_permission_would_cover() {
        let gh = |does| Use::GitHub {
            command: "gh x".into(),
            does,
        };
        let typed = chain(&[("gh", true, true), ("bash", false, true)]);
        assert!(typed.is_free(&gh(github::Does::Works)).is_some());
        assert_eq!(
            typed.is_free(&gh(github::Does::Changes("add a key".into()))),
            None
        );
        let below = chain(&[("gh", false, true), ("npm", true, true)]);
        assert_eq!(below.is_free(&gh(github::Does::Reads)), None);
        // A script that asks `gh` for the token and turns into another program.
        let curl = chain(&[("curl", true, true)]);
        assert_eq!(curl.is_free(&gh(github::Does::Reads)), None);
    }

    #[test]
    fn what_a_program_gets_itself_is_never_free() {
        let start = Use::Start {
            command: "cargo run".into(),
            values: Vec::new(),
        };
        for what in [
            start,
            Use::Print,
            Use::Read {
                server: "ghcr.io".into(),
            },
        ] {
            let typed = chain(&[("doma", true, true), ("bash", false, true)]);
            assert_eq!(typed.is_free(&what), None);
        }
        let cargo = chain(&[
            ("cargo-credential-doma", false, false),
            ("cargo", true, true),
        ]);
        assert_eq!(cargo.program, "cargo");
    }

    #[test]
    fn what_a_window_does_is_the_owner() {
        let mut window = who("doma-keys", true, "");
        window.by.name = "doma-keys".into();
        assert_eq!(Asker::of(window, None).by.words(), "You");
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
            since: None,
            why: Reason::Copy,
        };
        let digits = Request::Digits { id, copied: false };
        let export = Request::Export { how: How::Table };
        let token = Request::GitHubToken {
            command: "gh api /user".into(),
            method: "GET".into(),
            path: "/user".into(),
            query: None,
        };
        for (request, roles) in [
            (&give, &[][..]),
            (&show, &[Role::Window]),
            (&digits, &[Role::Window]),
            (&Request::Draft, &[Role::Window]),
            (&export, &[]),
            (&token, &[]),
            (&Request::RoomKey { app: "x".into() }, &[Role::Portal]),
        ] {
            for role in ROLES {
                let expected = roles.contains(&role);
                assert_eq!(
                    may(role, request) == May::Yes,
                    expected,
                    "{role:?} {request:?}"
                );
            }
            assert_eq!(may(Role::Desk, request), May::No);
            assert_eq!(may(Role::Search, request), May::No);
            assert_eq!(may(Role::Carrier, request), May::No);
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
        let unlock = Request::Unlock {
            password: "x".into(),
        };
        assert_eq!(may(Role::Program, &unlock), May::No);
    }

    #[test]
    fn what_gives_everything_away_is_asked_outside_of_the_window() {
        let let_in = Request::LetIn {
            name: "x".into(),
            code: "1".into(),
        };
        for request in [
            Request::Export { how: How::Sealed },
            let_in,
            Request::StartAnew,
            Request::OnePassword(Wish::Begin),
        ] {
            assert_eq!(may(Role::Window, &request), May::Ask);
            assert_eq!(may(Role::Program, &request), May::No);
        }
        // Not even whether there is an account is anybody else's business.
        for role in ROLES {
            let may = may(role, &Request::OnePassword(Wish::State));
            assert_eq!(may == May::Yes, role == Role::Window, "{role:?}");
        }
    }
}
