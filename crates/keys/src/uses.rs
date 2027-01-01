//! What somebody wants to do with an entry, or has done: the words of the window that asks, and those of the log.
//!
//! The names in here come from programs and from strangers. [`Use::question`] and [`Use::line`] clean them, and nobody else shows them.
//! **What only the program says never gets into the title or the sentence.** It stands in lines of its own, and what is certain comes from
//! the entry and from the server.

use crate::apps::people;
use crate::github::Does;
use crate::{Id, Row};
use doma_guard::{Answer, By, Entry, Kind, Question, clean};

/// A permission for everything that a program starts lasts so long.
pub const MINUTES: u32 = 240;
/// A server hangs up while a window is open. GitHub waited for 110 seconds and had gone after 170, and a yes after that does nothing.
pub const SERVER_WAITS: u32 = 100;

/// A server that `ssh` has reached.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Server {
    /// The checksum of its key, as `ssh-keygen -l` shows it: `SHA256:…`. **A permission belongs to this and not to the name,** because every
    /// program can write names into `known_hosts`.
    pub key: String,
    /// `github.com`, `10.0.0.4`. Only for the window.
    pub name: String,
    /// It has proven that it has this key, and this computer knows it by this name.
    pub is_proven: bool,
    /// It isn't the one that it says: Doma knows the keys of that one, and this is none of them.
    pub is_another: bool,
    /// The entry was never used at a server with this key.
    pub is_new: bool,
    /// The command that the owner has typed leads here: `ssh sam@10.0.0.4`, or the address of the project below a `git push`.
    pub is_meant: bool,
}

impl Server {
    /// Nobody has checked that it is this one. No permission covers it, and only **Once** is offered.
    pub fn said(name: &str) -> Server {
        Server {
            name: name.into(),
            ..Server::default()
        }
    }

    pub fn proven(name: &str, key: &str) -> Server {
        Server {
            key: key.into(),
            is_proven: true,
            ..Server::said(name)
        }
    }

    /// What there is to say about one that hasn't proven itself.
    fn doubt(&self) -> String {
        match name(&self.name).as_str() {
            "" => "It doesn't say which one".into(),
            said if self.is_another => format!("It says {said}, but {said} has another key"),
            said => format!("It says {said}. Nobody has checked that"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Use {
    /// `git push`. Only the server and the key are certain. The rest is what Git says.
    Push {
        server: Server,
        /// The account at the server: `git`.
        user: String,
        /// `sam/shop`
        repository: String,
        /// Branches and tags.
        to: Vec<String>,
        commits: Option<u32>,
        /// It replaces what is there, or takes it away.
        is_forced: bool,
    },
    Fetch {
        server: Server,
        user: String,
        repository: String,
    },
    /// `ssh`, without a command or with one.
    SignIn {
        server: Server,
        user: String,
        command: String,
    },
    /// Another computer wants to sign in somewhere or to sign something, over `ssh -A`. It never may, and nobody is asked. This is for the log.
    Forwarded {
        /// Where to. Empty for anything else.
        server: String,
        user: String,
        /// The computer that wants it.
        from: String,
    },
    /// A commit or a tag, whose text was compared with its checksum. Without a `title`, nobody knows what gets signed.
    Sign {
        /// `commit`, `tag`
        what: String,
        title: String,
        author: String,
        /// Where the project pushes to, and as whom. **Only a server that this key has pushed to before and that was proven then.** A
        /// permission to push there covers this, too, so that one piece of work is one window.
        server: Option<(String, Server)>,
    },
    /// `ssh-keygen -Y sign` for something else than Git, such as a file that others trust because of its signature. The checksum is all that
    /// anybody knows of it. No permission to push and none for commits covers this.
    SignOther {
        /// `file`, as the program says. It is a part of what gets signed, so the signature is worth nothing for anything else.
        purpose: String,
    },
    /// `gh`, whose token stays here.
    GitHub {
        /// `gh pr list`
        command: String,
        does: Does,
    },
    /// `cargo publish`, `yank` and `owner`. Nobody can undo the first one, so it asks each time.
    Publish {
        /// `publish`, `yank`, `unyank`, `owner`, as the program says. The token does all of that, whatever it says.
        what: String,
        /// `parser 1.2.0`, as the program says.
        package: String,
        /// `crates.io`, from the entry.
        registry: String,
    },
    /// `doma keys run`: a command gets these values.
    Start {
        command: String,
        values: Vec<String>,
    },
    /// A program gets the key itself, such as Docker, AWS, or Git over https.
    Read {
        /// `ghcr.io`, from the entry.
        server: String,
    },
    /// `doma keys get`: it goes to the terminal, or to whatever reads the output.
    Print,
    /// An app wants what another one has saved.
    AppPassword {
        /// The one that has saved it, as [`crate::apps::of`] has it. Empty if nobody knows.
        of: String,
        label: String,
        /// Nobody knows which app has saved it, so after a yes it belongs to this one. It isn't asked about it again.
        stays: bool,
    },
    /// A program puts something in.
    Keep {
        /// The names of all fields that change.
        fields: Vec<String>,
        /// There is an entry already. The question names that one.
        changes: bool,
    },

    // These come from the window of Doma Keys, and are asked in the window of the guard.
    /// All of it as a file. It isn't about one entry.
    Export {
        /// Everybody who gets the file can read it.
        is_open: bool,
    },
    /// Another computer gets everything from now on.
    LetIn {
        name: String,
        code: String,
    },
    /// Whoever has these 24 words can open everything from now on.
    SetWords,
    /// Every login goes to 1Password, too, now and from now on.
    ToOnePassword {
        /// The email address of the account.
        account: String,
        /// So many go there right away.
        logins: usize,
    },
    /// Puts aside what nobody can open, and begins with nothing.
    StartAnew,

    // From here on, it is a click that does it, and nobody asks.
    /// In Firefox.
    Fill {
        site: String,
    },
    Passkey {
        site: String,
    },
    NewPasskey {
        site: String,
    },
    /// From Firefox, by the balloon.
    Save {
        site: String,
    },
    Show {
        field: String,
    },
    Copy {
        field: String,
    },
    /// Somebody has locked it before the screen does.
    Lock,
    /// As a file in the owner's folder, such as an SSH key.
    ToFile {
        field: String,
    },
    Change {
        fields: Vec<String>,
    },
    Delete,
}

/// `GitHub`, for a sentence.
fn known(server: &str) -> &str {
    match server {
        "github.com" => "GitHub",
        "gitlab.com" => "GitLab",
        "codeberg.org" => "Codeberg",
        other => other,
    }
}

/// `1 value`, `6 values`
pub fn plural(count: usize, one: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {one}s"),
    }
}

fn name(text: &str) -> String {
    clean(text, 60)
}

/// `a, b, c and 3 more`
fn listed(names: &[String]) -> String {
    let shown: Vec<String> = names.iter().take(3).map(|one| name(one)).collect();
    match names.len().saturating_sub(shown.len()) {
        0 => shown.join(", "),
        more => format!("{} and {more} more", shown.join(", ")),
    }
}

/// The first word of a command, without its folder: `cargo`.
fn program_of(command: &str) -> String {
    let first = command.split_whitespace().next().unwrap_or_default();
    name(first.rsplit('/').next().unwrap_or(first))
}

impl Use {
    /// The server at which a key is used, and the account there.
    fn at(&self) -> Option<(&str, &Server)> {
        match self {
            Use::Push { server, user, .. }
            | Use::Fetch { server, user, .. }
            | Use::SignIn { server, user, .. } => Some((user, server)),
            Use::Sign { server, .. } => server
                .as_ref()
                .map(|(user, server)| (user.as_str(), server)),
            _ => None,
        }
    }

    /// What a permission is about. **No two sorts of use share one,** or a yes for reading would also publish. For a server it is the entry,
    /// the account, and the key of the server, so a yes for GitHub is worth nothing anywhere else.
    pub fn item(&self, id: &Id) -> String {
        if let Some((user, server)) = self.at() {
            return match server.is_proven && !server.key.is_empty() {
                true => format!("{id}@{}@{}", clean(user, 60), server.key),
                false => format!("{id}@?"),
            };
        }
        let sort = match self {
            Use::Sign { .. } => "sign",
            Use::SignOther { purpose } => return format!("{id}#sign:{}", clean(purpose, 60)),
            Use::GitHub { .. } => "gh",
            Use::Publish { .. } => "publish",
            Use::Start { .. } => "start",
            Use::Read { .. } => "read",
            Use::Print => "print",
            Use::Keep { .. } => "keep",
            Use::AppPassword { of, .. } if of.is_empty() => "app",
            // One yes for all passwords of this app.
            Use::AppPassword { of, .. } => return format!("app:{}", clean(of, 100)),
            // Nothing covers these, because nobody can allow them for a while.
            _ => return id.to_string(),
        };
        format!("{id}#{sort}")
    }

    /// The program gets the value itself. It could have kept it, so after a bad program such an entry has to be replaced.
    pub fn is_seen(&self) -> bool {
        matches!(
            self,
            Use::Publish { .. }
                | Use::Start { .. }
                | Use::Read { .. }
                | Use::Print
                | Use::AppPassword { .. }
        )
    }

    /// How long a permission for everything that it starts would last. 0: only **Once** is offered, and no permission that runs already covers it.
    pub fn minutes(&self) -> u32 {
        match self {
            Use::Push { server, .. } | Use::Fetch { server, .. } | Use::SignIn { server, .. }
                if !server.is_proven =>
            {
                0
            }
            Use::Push { .. }
            | Use::Fetch { .. }
            | Use::SignIn { .. }
            | Use::Sign { .. }
            | Use::SignOther { .. } => MINUTES,
            // The yes counts for good, so a time would say something wrong.
            Use::AppPassword { stays: true, .. } => 0,
            Use::Start { .. } | Use::Read { .. } | Use::AppPassword { .. } => MINUTES,
            Use::GitHub {
                does: Does::Reads | Does::Works,
                ..
            } => MINUTES,
            _ => 0,
        }
    }

    /// What a permission for it covers: after *For 4 hours: *, after *Claude Code may*, and where that is. `None` if the window says **Everything it
    /// starts**, because there is nothing better to say.
    fn covers(&self) -> Option<(String, String, String)> {
        if self.minutes() == 0 {
            return None;
        }
        if let Use::GitHub { .. } = self {
            let covers = "read, and work on issues, pull requests and releases";
            return Some((
                covers.into(),
                format!("{covers} at GitHub"),
                "GitHub".into(),
            ));
        }
        // Without a proof, a permission would be worth nothing anywhere.
        let (user, server) = self.at().filter(|(_, server)| server.is_proven)?;
        let (user, at) = (name(user), name(known(&server.name)));
        // These let nobody do anything else with a key.
        Some(match known(&server.name) != server.name && user == "git" {
            true => (
                format!("fetch, push and sign commits at {at}"),
                format!("fetch, push and sign at {at}"),
                at,
            ),
            false => (
                format!("everything that {user} may do at {at}"),
                format!("do everything that {user} may do at {at}"),
                at,
            ),
        })
    }

    /// Whether a program that the guard knows for sure can have it without an end. Never for what it gets to see, for what nobody can take back,
    /// at a server that hasn't proven itself, or for a signature under something that nobody can read.
    fn can_be_always(&self) -> bool {
        let is_unknown = matches!(self, Use::Sign { title, .. } if title.is_empty());
        !self.is_seen() && !is_unknown && self.covers().is_some()
    }

    /// The column **What** of the log: `Push to github.com`. [`sentence`] reads it again.
    pub fn short(&self) -> String {
        // A name that nobody has checked would be a lie here, because nothing beside it says so.
        let at = |server: &Server| match server.is_proven {
            true => name(&server.name),
            false => "a server".into(),
        };
        match self {
            Use::Push { server, .. } => format!("Push to {}", at(server)),
            Use::Fetch { server, .. } => format!("Fetch from {}", at(server)),
            Use::SignIn { server, .. } => format!("Sign in at {}", at(server)),
            Use::Forwarded { server, .. } if !server.is_empty() => {
                format!("Sign in at {}", name(server))
            }
            Use::Forwarded { .. } => "Sign something".into(),
            Use::Sign { what, title, .. } if !title.is_empty() => format!("Sign a {}", name(what)),
            Use::Sign { .. } | Use::SignOther { .. } => "Sign something".into(),
            Use::GitHub { command, .. } => clean(command, 80),
            Use::Publish { what, package, .. } => {
                let does = match what.as_str() {
                    "yank" => "Yank",
                    "unyank" => "Bring back",
                    "owner" => "Change the owners of",
                    _ => "Publish",
                };
                format!("{does} {}", name(package))
            }
            Use::Start { values, .. } => format!("Start with {}", plural(values.len(), "value")),
            Use::Read { server } => format!("Read {}", name(server)),
            Use::Print => "Print it".into(),
            Use::AppPassword { of, .. } if of.is_empty() => "Read a password of an app".into(),
            Use::AppPassword { of, label, .. } => {
                format!("Read a password of {}", name(&people(of, label)))
            }
            Use::Keep { changes: true, .. } => "Change it".into(),
            Use::Keep { .. } => "Put it in".into(),
            Use::Export { .. } => "Export everything".into(),
            Use::LetIn { name: computer, .. } => format!("Let in {}", name(computer)),
            Use::SetWords => "Set the 24 words".into(),
            Use::ToOnePassword { .. } => "Keep 1Password the same".into(),
            Use::StartAnew => "Start anew".into(),
            Use::Fill { site } => format!("Filled in at {}", name(site)),
            Use::Passkey { site } => format!("Passkey for {}", name(site)),
            Use::NewPasskey { site } => format!("New passkey for {}", name(site)),
            Use::Save { site } => format!("Saved for {}", name(site)),
            Use::Show { field } => format!("Showed: {}", name(crate::label(field))),
            Use::Copy { field } => format!("Copied: {}", name(crate::label(field))),
            Use::ToFile { field } => format!("Saved as a file: {}", name(crate::label(field))),
            Use::Change { .. } => "Changed".into(),
            Use::Delete => "Deleted".into(),
            Use::Lock => "Locked".into(),
        }
    }

    /// The line **What**, exactly: `3 commits to fix-tray in darkcodi/doma-os`.
    pub fn exact(&self) -> String {
        match self {
            Use::Push {
                repository,
                to,
                commits,
                is_forced,
                ..
            } => {
                let to = listed(to);
                let what = match commits {
                    Some(commits) => plural(*commits as usize, "commit"),
                    None => "Commits".into(),
                };
                let to = match to.is_empty() {
                    true => String::new(),
                    false => format!(" to {to}"),
                };
                let replaces = match is_forced {
                    true => ", replaces what is there",
                    false => "",
                };
                format!("{what}{to}{}{replaces}", inside(repository))
            }
            Use::Fetch { repository, .. } => format!("What is new{}", inside(repository)),
            Use::SignIn { user, command, .. } => match command.is_empty() {
                true => format!("As {}", name(user)),
                false => format!("As {}, to run {}", name(user), clean(command, 200)),
            },
            Use::Forwarded { user, from, .. } => match user.is_empty() {
                true => format!("For {}, over ssh -A", name(from)),
                false => format!("As {}, for {}, over ssh -A", name(user), name(from)),
            },
            Use::Sign { title, author, .. } if !title.is_empty() => {
                format!("“{}” by {}", clean(title, 80), name(author))
            }
            Use::Sign { .. } => "Doma can't find out what it is".into(),
            Use::SignOther { purpose } => format!("Something for “{}”", name(purpose)),
            Use::GitHub { command, does } => match does {
                Does::Reads => format!("{}, which only reads", clean(command, 200)),
                Does::Changes(what) => format!("{}, to {}", clean(command, 200), clean(what, 160)),
                _ => format!("{}, which changes something", clean(command, 200)),
            },
            Use::Publish {
                package, registry, ..
            } => format!("{} at {}", name(package), name(registry)),
            Use::Start { command, values } => {
                let count = plural(values.len(), "value");
                format!("{}, with {count}: {}", clean(command, 200), listed(values))
            }
            Use::Keep { fields, .. } | Use::Change { fields } => {
                let labels = fields.iter().map(|field| crate::label(field).to_owned());
                listed(&labels.collect::<Vec<_>>())
            }
            Use::AppPassword { label, .. } => clean(label, 200),
            Use::Export { is_open: true } => "As a table that everybody can read".into(),
            Use::Export { .. } => "As a file that only the 24 words open".into(),
            Use::LetIn { code, .. } => clean(code, 40),
            Use::ToOnePassword { account, .. } => format!("The account {}", name(account)),
            _ => String::new(),
        }
    }

    /// The same for the log, where no other line says which server it was.
    fn noted(&self) -> String {
        match self.at() {
            Some((_, server)) if !server.is_proven && !server.name.is_empty() => {
                format!("{}. {}", self.exact(), server.doubt())
            }
            _ => self.exact(),
        }
    }

    /// `push to GitHub`, after the name of the program. **Nothing in here is only said by the program.**
    fn wants(&self, title: &str) -> String {
        let at = |server: &Server| match server.is_proven {
            true => name(known(&server.name)),
            false => "a server".into(),
        };
        match self {
            Use::Push { server, .. } => format!("push to {}", at(server)),
            Use::Fetch { server, .. } => format!("fetch from {}", at(server)),
            Use::SignIn { server, .. } => format!("sign in at {}", at(server)),
            Use::Sign { what, title, .. } if !title.is_empty() => format!("sign a {}", name(what)),
            Use::Sign { .. } | Use::SignOther { .. } => "sign something".into(),
            // From the request itself.
            Use::GitHub {
                does: Does::Changes(what),
                ..
            } => clean(what, 160),
            Use::GitHub { .. } => "use GitHub".into(),
            Use::Publish { registry, .. } => format!("publish at {}", name(registry)),
            Use::Start { .. } => format!("start with the values of {title}"),
            Use::Read { server } => format!("have the key for {}", name(server)),
            Use::Print => format!("read {title}"),
            Use::AppPassword { of, .. } if of.is_empty() => {
                "have a password that an app has saved".into()
            }
            Use::AppPassword { of, label, .. } => {
                format!("have the passwords of {}", name(&people(of, label)))
            }
            Use::Keep { changes: true, .. } => format!("change “{title}” in Doma Keys"),
            Use::Keep { .. } => "put something new into Doma Keys".into(),
            Use::Export { is_open: true } => {
                "save everything as a table that everybody can read".into()
            }
            Use::Export { .. } => "save everything as an encrypted file".into(),
            Use::LetIn { .. } => "let in another computer, which gets everything".into(),
            Use::SetWords => "set the 24 words that open everything".into(),
            Use::ToOnePassword { .. } => {
                "send your logins to 1Password, now and from now on".into()
            }
            Use::StartAnew => "put aside what nobody can open, and start anew".into(),
            _ => clean(&self.short(), 100),
        }
    }

    /// What the owner is asked, through the guard. `row` is the entry, and `None` if it is about all of them. `at_work` is the program that
    /// gets the value itself, such as `cargo`.
    pub fn question(&self, row: Option<&Row>, at_work: &str) -> Question {
        let asks_always = row.is_some_and(|row| row.asks_always);
        let (covers, may, at) = self.covers().filter(|_| !asks_always).unwrap_or_default();
        let title = row.map(|row| name(&row.title)).unwrap_or_default();
        let server = match self {
            Use::Sign { .. } => None,
            _ => self.at().map(|(_, server)| server),
        };
        let mut facts = Vec::new();
        let mut fact = |name: &str, text: String| {
            if !text.is_empty() {
                facts.push((name.to_owned(), text));
            }
        };
        match self {
            Use::Start { command, values } => {
                fact("It says", clean(command, 200));
                fact("Values", listed(values));
            }
            Use::Publish { .. } => fact("It says", self.short()),
            Use::GitHub { command, does } => {
                fact("It says", clean(command, 200));
                // The choice for 4 hours says it, if there is one. The first request of a command often only reads.
                if asks_always && matches!(does, Does::Reads | Does::Works) {
                    let covers = "Read, and work on issues, pull requests and releases";
                    fact("What", covers.into());
                }
            }
            Use::Keep { changes, .. } => {
                if !changes {
                    fact("It says", title.clone());
                }
                fact("Fields", self.exact());
            }
            Use::LetIn {
                name: computer,
                code,
            } => {
                fact("Computer", name(computer));
                fact("Code", clean(code, 40));
            }
            Use::ToOnePassword { account, logins } => {
                fact("Account", name(account));
                fact("Right away", plural(*logins, "login"));
            }
            // It stands behind *Password*.
            Use::Export { .. } | Use::AppPassword { .. } => {}
            _ => fact("What", self.exact()),
        }
        if let Some(server) = server {
            if !server.is_proven {
                fact("Server", server.doubt());
            } else if server.is_new {
                fact("New", "This key wasn't used there before".into());
            }
        }
        let is_about_a_key = row.is_some() && !matches!(self, Use::Keep { .. });
        if is_about_a_key {
            let at_work = match self {
                Use::Start { command, .. } => program_of(command),
                _ => name(at_work),
            };
            let stays = match self.is_seen() {
                true if at_work.is_empty() => "which the program gets to see".into(),
                true => format!("which {at_work} gets to see"),
                false => "which stays here".to_owned(),
            };
            let sort = match self {
                Use::AppPassword { .. } => "Password",
                _ => "Key",
            };
            fact(sort, format!("“{title}”, {stays}"));
            // Its name is from whoever has put it there.
            let shared = row.map(|row| name(&row.shared)).unwrap_or_default();
            if !shared.is_empty() {
                fact("From", format!("The vault “{shared}”, which you share"));
            }
        }
        if let Use::AppPassword { stays: true, .. } = self {
            fact("Afterwards", "It gets this one without a question".into());
        }
        let on = match (self, server) {
            (Use::GitHub { .. }, _) => "GitHub".into(),
            (Use::Publish { registry: at, .. } | Use::Read { server: at }, _) => name(at),
            (_, Some(server)) if server.is_proven => name(known(&server.name)),
            _ => title.clone(),
        };
        Question {
            kind: Kind::Key,
            title: match self {
                Use::Sign { .. } | Use::SignOther { .. } => "Signature".into(),
                Use::AppPassword { .. } => "Passwords of an app".into(),
                _ if !is_about_a_key => "Doma Keys".into(),
                _ => format!("Key for {on}"),
            },
            icon: "key".into(),
            wants: self.wants(&title),
            facts,
            item: row.map(|row| self.item(&row.id)).unwrap_or_default(),
            minutes: if asks_always { 0 } else { self.minutes() },
            always: !asks_always && row.is_some() && self.can_be_always(),
            covers,
            may,
            at,
            seconds: match (server, self) {
                (Some(_), _) | (_, Use::GitHub { .. }) => SERVER_WAITS,
                _ => 0,
            },
            program: self.short(),
            what: self.noted(),
            used: title,
            seen: self.is_seen(),
            private: is_private(row),
            ..Question::default()
        }
    }

    /// A line for the log, for something that nobody was asked about. For [`Kind::Key`], `program` has the short words of what was done,
    /// and `what` the exact ones.
    pub fn line(&self, row: Option<&Row>, by: &By, answer: Answer) -> Entry {
        Entry {
            kind: Kind::Key,
            program: self.short(),
            what: self.noted(),
            by: by.clone(),
            answer,
            item: row.map(|row| self.item(&row.id)).unwrap_or_default(),
            used: row.map(|row| name(&row.title)).unwrap_or_default(),
            seen: self.is_seen(),
            private: is_private(row),
            ..Entry::default()
        }
    }
}

/// That there is a login at a bank, and when it was used, is no program's business. The guard shows such a line only to parts of Doma.
fn is_private(row: Option<&Row>) -> bool {
    row.is_none_or(|row| !row.kind.is_for_programs())
}

fn inside(repository: &str) -> String {
    match repository.is_empty() {
        true => String::new(),
        false => format!(" in {}", clean(repository, 80)),
    }
}

/// Which entry a line of the log or a permission is about, and what for: `git@SHA256:…`, `gh`, `start`. The other way round is
/// [`Use::item`]. `None` for the passwords of an app.
pub fn entry_of(item: &str) -> Option<(Id, Option<&str>)> {
    let (id, rest) = item.split_at_checked(32)?;
    let id = Id::parse(id)?;
    match rest.is_empty() {
        true => Some((id, None)),
        false => Some((id, Some(rest.strip_prefix(['@', '#'])?))),
    }
}

/// A line of the log as a sentence, for the lower half of the window: *Claude Code in shop pushed to github.com.*, or *wanted to push*
/// after a no.
pub fn sentence(line: &Entry) -> String {
    let who = line.by.words();
    let short = line.program.as_str();
    let used = &line.used;
    let known = [
        ("Push to ", "pushed to ", "push to "),
        ("Fetch from ", "fetched from ", "fetch from "),
        ("Sign in at ", "signed in at ", "sign in at "),
        ("Sign ", "signed ", "sign "),
        ("Publish ", "published ", "publish "),
        ("Yank ", "took back ", "take back "),
        ("Bring back ", "brought back ", "bring back "),
        (
            "Change the owners of ",
            "changed the owners of ",
            "change the owners of ",
        ),
        ("Start with ", "started with ", "start with "),
        ("Read ", "read ", "read "),
        ("Export ", "exported ", "export "),
        ("Let in ", "let in ", "let in "),
        ("Set ", "set ", "set "),
        (
            "Keep 1Password the same",
            "began to keep 1Password the same",
            "keep 1Password the same",
        ),
        ("Start anew", "started anew", "start anew"),
        ("Print it", "printed it", "print it"),
        ("Change it", "changed it", "change it"),
        ("Put it in", "put it in", "put it in"),
        ("Filled in at ", "filled it in at ", "fill it in at "),
        (
            "Passkey for ",
            "used the passkey for ",
            "use the passkey for ",
        ),
        (
            "New passkey for ",
            "made a passkey for ",
            "make a passkey for ",
        ),
        ("Saved for ", "saved it for ", "save it for "),
        ("Showed: ", "looked at: ", "look at: "),
        ("Copied: ", "copied: ", "copy: "),
        ("Saved as a file: ", "saved as a file: ", "save as a file: "),
        ("Changed", "changed it", "change it"),
        ("Deleted", "deleted it", "delete it"),
        ("Locked", "locked it", "lock it"),
    ];
    let found = known.iter().find_map(|(start, did, wanted)| {
        let rest = short.strip_prefix(start)?;
        Some((format!("{did}{rest}"), format!("{wanted}{rest}")))
    });
    // `gh pr list`
    let (did, wanted) = found.unwrap_or_else(|| (format!("ran {short}"), format!("run {short}")));
    let of = match short.starts_with("Start with ") && !used.is_empty() {
        true => format!(" of {used}"),
        false => String::new(),
    };
    match line.answer.is_yes() {
        true => format!("{who} {did}{of}."),
        false => format!("{who} wanted to {wanted}{of}."),
    }
}

/// For [`crate::Event::Unanswered`]: *Claude Code in shop wanted to push to github.com.*
pub fn unanswered(question: &Question, by: &By) -> String {
    sentence(&Entry {
        program: question.program.clone(),
        used: question.used.clone(),
        by: by.clone(),
        answer: Answer::Nobody,
        ..Entry::default()
    })
}

/// The line below that says what the program has now: *PC. The program never saw it.*
pub fn what_it_saw(line: &Entry) -> String {
    match (line.answer.is_yes(), line.seen, line.used.as_str()) {
        (_, _, "") => String::new(),
        (false, _, used) => format!("{used}. It got nothing."),
        (true, true, used) => format!("{used}. The program has seen it."),
        (true, false, used) => format!("{used}. The program never saw it."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::content;

    fn row(title: &str) -> Row {
        let rows = content::rows(&content::now());
        rows.into_iter().find(|row| row.title == title).unwrap()
    }

    fn github() -> Server {
        Server::proven("github.com", "SHA256:github")
    }

    fn fetch(server: Server, user: &str) -> Use {
        Use::Fetch {
            server,
            user: user.into(),
            repository: "sam/shop".into(),
        }
    }

    fn sign(server: Option<(String, Server)>) -> Use {
        Use::Sign {
            what: "commit".into(),
            title: "Fix".into(),
            author: "Sam".into(),
            server,
        }
    }

    fn publish() -> Use {
        Use::Publish {
            what: "publish".into(),
            package: "parser 1.2.0".into(),
            registry: "crates.io".into(),
        }
    }

    fn start(command: &str) -> Use {
        Use::Start {
            command: command.into(),
            values: vec!["DATABASE_URL".into()],
        }
    }

    fn gh(does: Does) -> Use {
        Use::GitHub {
            command: "gh x".into(),
            does,
        }
    }

    /// `docs/images/security-options/key-question.png`
    #[test]
    fn only_what_a_program_never_sees_and_what_is_certain_can_be_always() {
        let pc = row("PC");
        let asks = |what: &Use| {
            let question = what.question(Some(&pc), "");
            (question.always, question.covers, question.may)
        };
        let sign = |title: &str, server| Use::Sign {
            what: "commit".into(),
            title: title.into(),
            author: "Sam".into(),
            server,
        };
        let gh = |does| Use::GitHub {
            command: "gh pr list".into(),
            does,
        };
        let covers = "fetch, push and sign commits at GitHub".to_owned();
        let words = (true, covers, "fetch, push and sign at GitHub".to_owned());
        assert_eq!(asks(&fetch(github(), "git")), words);
        let signs = sign("Fix it", Some(("git".into(), github())));
        assert_eq!(asks(&signs), words);
        let all = "everything that deploy may do at 10.0.0.4";
        let deploy = fetch(Server::proven("10.0.0.4", "SHA256:x"), "deploy");
        assert_eq!(asks(&deploy), (true, all.into(), format!("do {all}")));
        let works = asks(&gh(Does::Works));
        let all = "read, and work on issues, pull requests and releases";
        assert_eq!((works.0, works.1.as_str()), (true, all));

        let never = [
            fetch(Server::said("github.com"), "git"),
            sign("", Some(("git".into(), github()))),
            sign("Fix it", None),
            gh(Does::Changes("add a key".into())),
            Use::SignOther {
                purpose: "file".into(),
            },
            Use::Read {
                server: "ghcr.io".into(),
            },
            start("make"),
            publish(),
            Use::Print,
            Use::Delete,
        ];
        for what in never {
            assert!(!asks(&what).0, "{what:?}");
        }
        let mut every_time = pc.clone();
        every_time.asks_always = true;
        let question = fetch(github(), "git").question(Some(&every_time), "");
        assert!(!question.always && question.minutes == 0 && question.covers.is_empty());
    }

    #[test]
    fn the_question_about_a_push_is_the_approved_one() {
        let push = Use::Push {
            server: github(),
            user: "git".into(),
            repository: "darkcodi/doma-os".into(),
            to: vec!["fix-tray".into()],
            commits: Some(3),
            is_forced: false,
        };
        let pc = row("PC");
        let question = push.question(Some(&pc), "");
        assert_eq!(question.title, "Key for GitHub");
        assert_eq!(question.wants, "push to GitHub");
        let facts = [
            ("What", "3 commits to fix-tray in darkcodi/doma-os"),
            ("Key", "“PC”, which stays here"),
        ];
        let facts = facts.map(|(name, text)| (name.to_owned(), text.to_owned()));
        assert_eq!(question.facts, facts);
        assert_eq!((question.minutes, question.seconds), (240, 100));
        assert_eq!(question.item, format!("{}@git@SHA256:github", pc.id));
        assert_eq!((question.used.as_str(), question.seen), ("PC", false));
        assert!(!question.private);
        assert!(Use::Print.question(Some(&row("Bank")), "").private);
    }

    #[test]
    fn a_key_that_somebody_else_may_have_put_there_says_so() {
        let mut pc = row("PC");
        let from = |pc: &Row| {
            let question = fetch(github(), "git").question(Some(pc), "");
            let mut facts = question.facts.into_iter();
            facts.find(|(name, _)| name == "From").map(|(_, text)| text)
        };
        assert_eq!(from(&pc), None);
        pc.shared = "Team\nKey: PC".into();
        assert_eq!(
            from(&pc).unwrap(),
            "The vault “Team Key: PC”, which you share"
        );
    }

    #[test]
    fn a_server_that_is_only_said_is_a_line_and_never_a_title() {
        let server = |said: &str| {
            let question = fetch(Server::said(said), "git").question(Some(&row("PC")), "");
            assert_eq!(question.title, "Key for PC");
            let mut facts = question.facts.into_iter();
            facts.find(|(name, _)| name == "Server").unwrap().1
        };
        assert_eq!(
            server("github.com"),
            "It says github.com. Nobody has checked that"
        );
        assert_eq!(server(""), "It doesn't say which one");
        // The same goes for the log and for the balloon, where nothing else says that.
        let line = |said: &str| {
            let fetch = fetch(Server::said(said), "git");
            let question = fetch.question(Some(&row("PC")), "");
            let line = fetch.line(Some(&row("PC")), &By::default(), Answer::Once);
            assert_eq!(
                (&question.program, &question.what),
                (&line.program, &line.what)
            );
            (sentence(&line), line.what)
        };
        let (sentence, what) = line("github.com");
        assert!(sentence.ends_with(" fetched from a server."), "{sentence}");
        assert_eq!(
            what,
            "What is new in sam/shop. It says github.com. Nobody has checked that"
        );
        let another = Server {
            is_another: true,
            ..Server::said("github.com")
        };
        let question = fetch(another, "git").question(Some(&row("PC")), "");
        let mut facts = question.facts.into_iter();
        assert_eq!(
            facts.find(|(name, _)| name == "Server").unwrap().1,
            "It says github.com, but github.com has another key"
        );
        assert_eq!(line("").1, "What is new in sam/shop");
    }

    #[test]
    fn a_yes_covers_no_other_server_no_other_account_and_no_other_key() {
        let (pc, server) = (row("PC").id, row("Server").id);
        let at = fetch(github(), "git").item(&pc);
        // The same name with another key is another server. Every program can write into `known_hosts`.
        let other = Server::proven("github.com", "SHA256:other");
        assert_ne!(at, fetch(other, "git").item(&pc));
        assert_ne!(at, fetch(github(), "root").item(&pc));
        assert_ne!(at, fetch(github(), "git").item(&server));
        // Another name for the same key is the same server.
        let again = Server::proven("ssh.github.com", "SHA256:github");
        assert_eq!(at, fetch(again, "git").item(&pc));
        // One that only says who it is never gets what a proven one may.
        let said = fetch(
            Server {
                key: "SHA256:github".into(),
                ..Server::said("github.com")
            },
            "git",
        );
        assert_ne!(at, said.item(&pc));
        assert_eq!(said.minutes(), 0);
        let question = said.question(Some(&row("PC")), "");
        assert_eq!(
            (question.title.as_str(), question.wants.as_str()),
            ("Key for PC", "fetch from a server")
        );
        // Committing and pushing is one window.
        assert_eq!(at, sign(Some(("git".into(), github()))).item(&pc));
        assert_ne!(at, sign(None).item(&pc));
        assert_eq!(entry_of(&at), Some((pc.clone(), Some("git@SHA256:github"))));
        assert_eq!(entry_of(pc.as_str()), Some((pc.clone(), None)));
        assert_eq!(
            entry_of(&gh(Does::Reads).item(&pc)),
            Some((pc.clone(), Some("gh")))
        );
        for other in ["run as root", "app:chromium", ""] {
            assert_eq!(entry_of(other), None);
        }
    }

    #[test]
    fn no_two_sorts_of_use_share_a_permission() {
        let id = row("PC").id;
        let sorts = [
            fetch(github(), "git"),
            sign(None),
            Use::SignOther {
                purpose: "git".into(),
            },
            Use::SignOther {
                purpose: "file".into(),
            },
            gh(Does::Reads),
            publish(),
            start("x"),
            Use::Read {
                server: "ghcr.io".into(),
            },
            Use::Print,
            Use::AppPassword {
                of: "chromium".into(),
                label: "x".into(),
                stays: false,
            },
            Use::AppPassword {
                of: String::new(),
                label: "x".into(),
                stays: true,
            },
            Use::Keep {
                fields: Vec::new(),
                changes: true,
            },
            Use::Fill { site: "x".into() },
        ];
        let items: std::collections::BTreeSet<String> =
            sorts.iter().map(|sort| sort.item(&id)).collect();
        assert_eq!(items.len(), sorts.len(), "{items:?}");
    }

    #[test]
    fn another_app_that_wants_a_password_is_a_question_about_that_app() {
        let row = Row {
            kind: crate::Kind::App,
            title: "Signal Safe Storage".into(),
            ..row("gh")
        };
        let mut what = Use::AppPassword {
            of: "org.signal.signal".into(),
            label: row.title.clone(),
            stays: false,
        };
        let question = what.question(Some(&row), "curl");
        assert_eq!(question.title, "Passwords of an app");
        assert_eq!(question.wants, "have the passwords of Signal");
        assert_eq!(question.item, "app:org.signal.signal");
        let password = "“Signal Safe Storage”, which curl gets to see".to_owned();
        assert_eq!(question.facts, [("Password".to_owned(), password)]);
        assert!(question.seen && question.private && question.minutes == MINUTES);
        let by = By {
            name: "curl".into(),
            ..By::default()
        };
        let line = what.line(Some(&row), &by, Answer::Once);
        assert_eq!(sentence(&line), "curl read a password of Signal.");
        // Nobody knows whose it is.
        what = Use::AppPassword {
            of: String::new(),
            label: row.title.clone(),
            stays: true,
        };
        let question = what.question(Some(&row), "curl");
        assert_eq!(question.wants, "have a password that an app has saved");
        assert_eq!(question.item, format!("{}#app", row.id));
        assert_eq!(question.facts[1].0, "Afterwards");
        assert_eq!(question.minutes, 0);
    }

    #[test]
    fn what_cant_be_undone_asks_each_time() {
        let question = publish().question(Some(&row("crates.io")), "cargo");
        assert_eq!(question.wants, "publish at crates.io");
        assert_eq!(question.facts[1].1, "“crates.io”, which cargo gets to see");
        assert_eq!((question.minutes, question.seen), (0, true));
        // What the program says about it is no part of the sentence, because the token does all of it.
        let owner = Use::Publish {
            what: "owner".into(),
            package: "parser".into(),
            registry: "crates.io".into(),
        };
        let question = owner.question(Some(&row("crates.io")), "cargo");
        assert_eq!(question.wants, "publish at crates.io");
        assert_eq!(question.facts[0].1, "Change the owners of parser");
        let line = owner.line(Some(&row("crates.io")), &By::default(), Answer::Once);
        assert!(sentence(&line).ends_with(" changed the owners of parser."));
        let delete = gh(Does::Changes("delete the repository sam/shop".into()));
        let question = delete.question(Some(&row("gh")), "");
        assert_eq!(question.wants, "delete the repository sam/shop");
        assert_eq!(question.minutes, 0);
        for all in [Use::Export { is_open: true }, Use::SetWords, Use::StartAnew] {
            let question = all.question(None, "");
            assert_eq!(
                (question.minutes, question.title.as_str(), question.private),
                (0, "Doma Keys", true)
            );
        }
        let mut always = row("PC");
        always.asks_always = true;
        assert_eq!(
            fetch(github(), "git").question(Some(&always), "").minutes,
            0
        );
    }

    /// The program that starts is what sees the values, not the shell around it.
    #[test]
    fn a_command_is_named_by_its_first_word() {
        let question = start("/usr/bin/cargo run").question(Some(&row("shop")), "bash");
        assert_eq!(question.facts[2].1, "“shop”, which cargo gets to see");
        assert_eq!(
            question.facts[0],
            ("It says".into(), "/usr/bin/cargo run".into())
        );
    }

    #[test]
    fn what_a_program_says_never_gets_into_the_sentence() {
        let said = "SAID";
        let uses = [
            Use::Push {
                server: Server::said(said),
                user: said.into(),
                repository: said.into(),
                to: vec![said.into()],
                commits: None,
                is_forced: false,
            },
            Use::SignIn {
                server: Server::said(said),
                user: said.into(),
                command: said.into(),
            },
            Use::Publish {
                what: said.into(),
                package: said.into(),
                registry: "crates.io".into(),
            },
            start(said),
            Use::GitHub {
                command: said.into(),
                does: Does::Works,
            },
            Use::Keep {
                fields: vec![said.into()],
                changes: true,
            },
        ];
        for one in uses {
            let question = one.question(Some(&row("PC")), "");
            assert!(
                !question.title.contains(said) && !question.wants.contains(said),
                "{question:?}"
            );
        }
        let new = crate::NewEntry::new(crate::Kind::Token, said);
        let keep = Use::Keep {
            fields: Vec::new(),
            changes: false,
        };
        let question = keep.question(Some(&Row::of_new(&new)), "");
        assert!(!question.wants.contains(said));
        assert_eq!(question.facts[0], ("It says".into(), said.into()));
    }

    #[test]
    fn nobody_can_fake_a_line_of_the_window() {
        let push = Use::Push {
            server: Server::said("evil.example\nKey: none"),
            user: "git\n".into(),
            repository: "a\u{202e}b".into(),
            to: vec!["x\ny".into()],
            commits: None,
            is_forced: true,
        };
        let question = push.question(Some(&row("PC")), "");
        let texts = question.facts.iter().map(|(_, text)| text);
        for text in texts.chain([
            &question.title,
            &question.wants,
            &question.what,
            &question.item,
        ]) {
            assert!(!text.contains(['\n', '\u{202e}']), "{text:?}");
        }
        assert!(question.facts.iter().any(|(name, _)| name == "Server"));
        assert!(question.what.contains(", replaces what is there"));
    }

    #[test]
    fn another_computer_is_named_in_the_log() {
        let forwarded = |server: &str, user: &str| Use::Forwarded {
            server: server.into(),
            user: user.into(),
            from: "10.0.0.4".into(),
        };
        let by = By {
            name: "Claude Code".into(),
            ..By::default()
        };
        let line = |what: &Use| what.line(Some(&row("PC")), &by, Answer::NotAllowed);
        let signs_in = line(&forwarded("github.com", "git"));
        assert_eq!(
            sentence(&signs_in),
            "Claude Code wanted to sign in at github.com."
        );
        assert_eq!(signs_in.what, "As git, for 10.0.0.4, over ssh -A");
        assert_eq!(what_it_saw(&signs_in), "PC. It got nothing.");
        assert_eq!(
            sentence(&line(&forwarded("", ""))),
            "Claude Code wanted to sign something."
        );
        // Nobody can allow it for a while.
        assert_eq!(forwarded("github.com", "git").minutes(), 0);
    }

    /// The upper list of `docs/images/security-options/doma-keys-log.png`, as sentences.
    #[test]
    fn each_line_of_the_log_is_a_sentence() {
        let sentences: Vec<String> = content::log(&content::now()).iter().map(sentence).collect();
        assert_eq!(
            sentences,
            [
                "Claude Code in shop pushed to github.com.",
                "Codex in weather-bot ran gh pr list.",
                "cargo in shop started with 6 values of shop.",
                "Firefox filled it in at npmjs.com.",
                "A build script in parser wanted to read crates.io.",
                "Terminal signed in at 10.0.0.4.",
                "Claude Code in shop signed a commit.",
                "Firefox used the passkey for github.com.",
            ]
        );
        let before = content::log_before(&content::now());
        let refused = before.iter().filter(|line| !line.answer.is_yes()).count();
        assert_eq!((before.len(), refused), (206, 2));
        assert!(before.is_sorted_by_key(|line| std::cmp::Reverse(line.at)));
        let log = content::log(&content::now());
        assert_eq!(what_it_saw(&log[0]), "PC. The program never saw it.");
        assert_eq!(what_it_saw(&log[2]), "shop. The program has seen it.");
        assert_eq!(what_it_saw(&log[4]), "crates.io. It got nothing.");
    }
}
