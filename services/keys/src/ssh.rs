//! The SSH agent on `/run/doma-keys/ssh`, for `ssh`, `git` and `ssh-keygen`: `doma_key_programs::agent` in front of [`doma_keys::Core`].
//!
//! **What is certain,** and what a question is about: which server it is, because that has signed the start of the connection. Whether `ssh` is to
//! push, because the kernel keeps its words. What a commit says, because its text has the checksum that gets signed. **Everything else comes
//! from `doma-key-look`,** which runs as the owner, and is only said.
//!
//! This language has no greeting, so a program can send something and turn into `ssh` before somebody looks (`doma_keys::door::Heard`). It gains
//! nothing by that: with the same words it could have started `ssh` itself.

use doma_guard::Launch;
use doma_key_programs::agent::{self, Asked, Store, Talk};
use doma_key_programs::git::{self, Told, Work};
use doma_key_programs::keys::{Key, checksum, public_of, tidy};
use doma_key_programs::look::{Look, Place};
use doma_key_programs::{hosts, look};
use doma_keys::door::{self, Heard, Peer};
use doma_keys::{Asker, Core, Event, Id, Kind, NewEntry, Row, Secret, Server, Use, field, host};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

/// So many programs at the same time. After that, the one that came first and wants nothing right now has to go.
const MOST: usize = 128;
/// So many lines about other computers come into the log for one `ssh -A`, and so many are remembered.
const MOST_LINES: usize = 8;
const MOST_REFUSED: usize = 256;
/// Somebody has just typed the password.
const OPENS: Duration = Duration::from_secs(5);
/// Where Git finds which key signs, for everybody to read.
pub const FOR_GIT: &str = "/run/doma-keys-git";

/// Answers on this socket until the service ends.
pub fn serve(listener: UnixListener, core: Arc<dyn Core>) -> io::Result<()> {
    // Here the program speaks first. Each connection has this from its listener, so the kernel says of its very first message who has sent it.
    rustix::net::sockopt::set_socket_passcred(&listener, true)?;
    let mut open: VecDeque<(Weak<UnixStream>, Arc<AtomicBool>)> = VecDeque::new();
    let refused = Arc::new(Refused::default());
    loop {
        let stream = Arc::new(door::next(&listener)?);
        open.retain(|(stream, _)| stream.strong_count() > 0);
        if open.len() >= MOST {
            let idle = open
                .iter()
                .position(|(_, busy)| !busy.load(Ordering::Relaxed));
            // The guard lets far fewer questions wait, so this is somebody who only wants to be in the way.
            let Some(idle) = idle.and_then(|at| open.remove(at)) else {
                continue;
            };
            if let Some(idle) = idle.0.upgrade() {
                let _ = idle.shutdown(std::net::Shutdown::Both);
            }
        }
        let is_busy = Arc::new(AtomicBool::new(false));
        open.push_back((Arc::downgrade(&stream), is_busy.clone()));
        let (core, refused) = (core.clone(), refused.clone());
        door::begin("ssh", move || {
            let Ok(peer) = Peer::of(&stream) else { return };
            // An older guard can't distinguish a managed peer from an
            // ordinary one. Only an explicit Outside means the latter.
            let Some(launch) = core.who(peer.process()).and_then(|by| by.who.launch) else {
                return;
            };
            let program = Program {
                core: &*core,
                peer: &peer,
                launch,
                refused: &refused,
                is_busy: &is_busy,
                said_no: RefCell::default(),
            };
            // Whoever hangs up has heard enough, and whoever sends nonsense gets no answer.
            let _ = Talk::default().run(Heard::new(&stream, &peer), &program);
        });
    }
}

/// Whoever is at the other end.
struct Program<'a> {
    core: &'a dyn Core,
    peer: &'a Peer,
    launch: Launch,
    refused: &'a Refused,
    is_busy: &'a AtomicBool,
    /// The servers at which this `ssh` has heard a no.
    said_no: RefCell<Vec<Option<Vec<u8>>>>,
}

/// What other computers wanted over `ssh -A`: the `ssh` here, and the line. They can ask as often as they want and in any number of ways, and
/// the log only has room for so much. Its older lines have to stay.
#[derive(Default)]
struct Refused(Mutex<VecDeque<((i32, u64), Use)>>);

impl Refused {
    fn is_new(&self, by: &Asker, what: &Use) -> bool {
        let run = by.run().unwrap_or_default();
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let own = all.iter().filter(|(other, _)| *other == run);
        if own.clone().any(|(_, other)| other == what) || own.count() >= MOST_LINES {
            return false;
        }
        all.push_back((run, what.clone()));
        if all.len() > MOST_REFUSED {
            all.pop_front();
        }
        true
    }
}

/// The names under which [`Core::takes`] keeps where an entry was used. A server alone is its checksum.
fn used_at(user: &str, server: &str, id: &Id) -> String {
    format!("used {}@{server} {id}", doma_guard::clean(user, 60))
}

fn pushed_to(user: &str, server: &str, id: &Id) -> String {
    format!("pushed {}@{server} {id}", doma_guard::clean(user, 60))
}

/// What nobody but this `ssh` says about itself, put together once.
struct Seen {
    told: Option<Told>,
    look: Look,
}

impl Program<'_> {
    fn rows(&self) -> Vec<Row> {
        let mut rows = self.core.rows();
        rows.retain(|row| row.kind == Kind::SshKey && row.deleted.is_none());
        rows
    }

    /// The kernel holds the same process. It can still have changed its
    /// executable, its words or its group while waiting for the owner.
    fn caller(&self) -> Option<Asker> {
        let by = self.core.who(self.peer.process())?;
        if by.who.launch.as_ref() != Some(&self.launch) {
            return None;
        }
        if let Launch::Managed { user, group, .. } = &self.launch {
            let [ssh, git, ..] = &by.who.programs[..] else {
                return None;
            };
            if *user == 0
                || *user != self.peer.user()
                || *group == 0
                || ssh.name != "ssh"
                || !ssh.of_system
                || git.name != "git"
                || !git.of_system
                || git::called(&git.words)?.what != "push"
                || !matches!(git::ssh(&ssh.words)?.work, Work::Push(_))
            {
                return None;
            }
        }
        Some(by)
    }

    fn who(&self) -> Option<(Asker, Seen)> {
        let by = self.caller()?;
        let first = by.who.programs.first();
        let name = first.map(|first| first.name.as_str()).unwrap_or_default();
        let told = first
            .filter(|_| name == "ssh")
            .and_then(|first| git::ssh(&first.words));
        let look = match (&self.launch, name) {
            (Launch::Outside, "ssh" | "ssh-keygen") => self.core.look(&by),
            _ => None,
        };
        let look = look.map(|said| look::Look::read(&said));
        let look = look.unwrap_or_default();
        Some((by, Seen { told, look }))
    }

    /// Whether this server is the one of this place, by its key.
    fn is_at(place: &Place, server: &str) -> bool {
        hosts::is_at(&place.host, &place.keys, server)
    }

    /// The name of the server with this key.
    fn named(seen: &Seen, server: &str) -> Option<String> {
        if let Some(name) = hosts::named(server) {
            return Some(name.into());
        }
        let told = seen.look.told.as_ref();
        let told = told.filter(|place| !hosts::is_built_in(&place.host));
        let told = told.filter(|place| Self::is_at(place, server))?;
        Some(told.host.clone())
    }

    fn server(&self, by: &Asker, seen: &Seen, key: Option<&[u8]>, user: &str, row: &Row) -> Server {
        let said = match (&seen.look.told, &seen.told) {
            (Some(place), _) => place.host.as_str(),
            (None, Some(told)) => told.host.as_str(),
            (None, None) => "",
        };
        let Some(key) = key else {
            return Server::said(said);
        };
        let server = checksum(key);
        let is_below_git = by
            .who
            .programs
            .get(1)
            .is_some_and(|program| program.name == "git");
        let leads: Vec<&Place> = match is_below_git {
            true => seen.look.meant.iter().collect(),
            false => seen.look.told.iter().collect(),
        };
        let is_meant = leads.iter().any(|place| {
            Self::is_at(place, &server) && (place.user.is_empty() || place.user == user)
        });
        let name = Self::named(seen, &server);
        let is_new = self.core.takes(&used_at(user, &server, &row.id)).is_none();
        Server {
            is_proven: name.is_some(),
            is_another: name.is_none() && hosts::is_built_in(said),
            is_new,
            // A key that somebody else may have put there asks once at each server, also if the owner has typed it.
            is_meant: is_meant && !(is_new && !row.shared.is_empty()),
            name: name.unwrap_or_else(|| said.into()),
            key: server,
        }
    }

    fn sign_in(&self, by: &Asker, seen: &Seen, key: Option<&[u8]>, user: &str, row: &Row) -> Use {
        let server = self.server(by, seen, key, user, row);
        let user = user.to_owned();
        // Any program can be called `ssh` and have these words, and then do something else at a server. At GitHub there is nothing else.
        let is_sure = by.who.programs.first().is_some_and(|ssh| ssh.of_system)
            || server.is_proven && hosts::is_built_in(&server.name);
        let command = match seen.told.as_ref().map(|told| &told.work) {
            Some(Work::Push(repository)) if is_sure => {
                let push = seen.look.push.clone().unwrap_or_default();
                return Use::Push {
                    server,
                    user,
                    repository: repository.clone(),
                    to: push.to,
                    commits: push.commits,
                    is_forced: push.is_forced,
                };
            }
            Some(Work::Get(repository)) if is_sure => {
                return Use::Fetch {
                    server,
                    user,
                    repository: repository.clone(),
                };
            }
            Some(Work::Push(repository)) => format!("git-receive-pack {repository}"),
            Some(Work::Get(repository)) => format!("git-upload-pack {repository}"),
            Some(Work::Command(command)) => command.clone(),
            Some(Work::Shell) | None => String::new(),
        };
        Use::SignIn {
            server,
            user,
            command,
        }
    }

    fn signature(&self, seen: &Seen, purpose: &str, hash: &str, sum: &[u8], id: &Id) -> Use {
        if purpose != "git" {
            let purpose = purpose.into();
            return Use::SignOther { purpose };
        }
        let signed = git::signed(&seen.look.text(), hash, sum);
        // Where this key has pushed for this project. A permission to push there covers this.
        let server = seen.look.meant.iter().find_map(|place| {
            let keys = hosts::keys(&place.host, &place.keys);
            let has_pushed =
                |key: &&&str| self.core.takes(&pushed_to(&place.user, key, id)).is_some();
            let key = keys.iter().find(has_pushed)?;
            let name = hosts::named(key).unwrap_or(&place.host);
            Some((place.user.clone(), Server::proven(name, key)))
        });
        match signed {
            Some(signed) => Use::Sign {
                what: signed.what.into(),
                title: signed.title,
                author: signed.author,
                server,
            },
            None => Use::Sign {
                what: purpose.into(),
                title: String::new(),
                author: String::new(),
                server,
            },
        }
    }

    /// `ssh -A`. The owner has let that computer ask, and nobody can tell who asks there.
    fn refuse(&self, by: &Asker, seen: &Seen, asked: &Asked, id: &Id) {
        let name = |key: &[u8]| Self::named(seen, &checksum(key));
        let from = asked.through.last().and_then(|server| name(&server.key));
        let (server, user) = match asked.what {
            agent::Use::SignIn { user, server } => {
                let server = server.as_ref().and_then(|key| name(key));
                let server = server.unwrap_or_else(|| "another server".into());
                (server, user.clone())
            }
            agent::Use::Signature { .. } => (String::new(), String::new()),
        };
        let what = Use::Forwarded {
            server,
            user,
            from: from.unwrap_or_else(|| "another computer".into()),
        };
        if self.refused.is_new(by, &what) {
            self.core.refuse(by, id, &what);
        }
    }

    fn decide(&self, asked: &Asked) -> Option<Key> {
        let (by, seen) = self.who()?;
        if matches!(self.launch, Launch::Managed { .. })
            && !matches!(
                asked.what,
                agent::Use::SignIn {
                    server: Some(_),
                    ..
                }
            )
        {
            return None;
        }
        let mut rows = self.rows().into_iter();
        let is_it = |row: &Row| public_of(&row.public_key).as_deref() == Some(asked.key);
        let row = rows.find(is_it)?;
        if !asked.through.is_empty() {
            self.refuse(&by, &seen, asked, &row.id);
            return None;
        }
        let what = match asked.what {
            agent::Use::SignIn { user, server } => {
                if self.said_no.borrow().contains(server) {
                    return None;
                }
                self.sign_in(&by, &seen, server.as_deref(), user, &row)
            }
            agent::Use::Signature { purpose, hash, sum } => {
                self.signature(&seen, purpose, hash, sum, &row.id)
            }
        };
        let used = self.core.use_it(&by, &row.id, &what, &[field::PRIVATE_KEY]);
        // After a no, `ssh` goes on with the next key that fits there. That would be the same question once more.
        if let (Err(_), agent::Use::SignIn { server, .. }) = (&used, asked.what)
            && by.who.programs.first().is_some_and(|one| one.name == "ssh")
        {
            self.said_no.borrow_mut().push(server.clone());
        }
        let values = used.ok()?;
        let now = self.caller()?;
        if matches!(self.launch, Launch::Managed { .. })
            && by.who.programs[..2] != now.who.programs[..2]
        {
            return None;
        }
        let (_, private) = values.first()?;
        let key = Key::from_file(private.reveal()).filter(|key| key.public == asked.key);
        let Some(key) = key else {
            tracing::warn!("The SSH key {} can't be used: it is damaged.", row.id);
            return None;
        };
        if let Use::Push { server, user, .. }
        | Use::Fetch { server, user, .. }
        | Use::SignIn { server, user, .. } = &what
            && server.is_proven
        {
            // `ssh` only asks for this once the server has said that it takes the key.
            self.core.took(&server.key, &row.id);
            self.core
                .took(&used_at(user, &server.key, &row.id), &row.id);
            if let Use::Push { .. } = what {
                self.core
                    .took(&pushed_to(user, &server.key, &row.id), &row.id);
            }
        }
        Some(key)
    }

    fn put_in(&self, key: Key) -> bool {
        if self.launch != Launch::Outside {
            return false;
        }
        // Whoever has the key may also know that it is there.
        let is_here = |row: Row| public_of(&row.public_key).as_ref() == Some(&key.public);
        if self.rows().into_iter().any(is_here) {
            return true;
        }
        let Some((by, _)) = self.who() else {
            return false;
        };
        // With `AddKeysToAgent yes`, every `ssh` brings the key that it has just used. Nobody would know why a window asks then.
        let first = by.who.programs.first();
        if first.is_none_or(|first| first.name != "ssh-add") {
            return false;
        }
        let name = key.comment.rsplit('/').next().unwrap_or_default();
        let name = doma_guard::clean(name, 60);
        let title = if name.trim().is_empty() {
            "SSH key"
        } else {
            name.trim()
        };
        let Some(file) = key.file() else { return false };
        let mut entry = NewEntry::ssh_key(title, Secret::new(file.as_str()));
        if tidy(&mut entry).is_err() {
            return false;
        }
        let what = Use::Keep {
            fields: vec![field::PRIVATE_KEY.into()],
            changes: false,
        };
        let row = Row::of_new(&entry);
        self.core.keep(&by, entry, false, &what, Some(&row)).is_ok()
    }

    /// While this runs, nobody closes the connection to make room for others.
    fn busy<T>(&self, work: impl FnOnce() -> T) -> T {
        self.is_busy.store(true, Ordering::Relaxed);
        let done = work();
        self.is_busy.store(false, Ordering::Relaxed);
        done
    }
}

impl Store for Program<'_> {
    fn keys(
        &self,
        server: Option<&agent::Server>,
        through: &[agent::Server],
    ) -> Vec<(Vec<u8>, String)> {
        let is_open = self.core.wait_open(false, OPENS);
        if self.caller().is_none()
            || self.launch != Launch::Outside && (server.is_none() || !through.is_empty())
        {
            return Vec::new();
        }
        let mut rows = self.rows();
        let server = server.map(|server| checksum(&server.key));
        let took = server.as_ref().and_then(|server| self.core.takes(server));
        let name = server.as_ref().and_then(|server| hosts::named(server));
        rows.sort_by_key(|row| {
            let is_for_it = name.is_some_and(|name| row.websites.iter().any(|at| host(at) == name));
            match (Some(&row.id) == took.as_ref(), is_for_it) {
                (true, _) => 0,
                // Somebody else could have put it there, for a server where the owner has a key of their own.
                _ if !row.shared.is_empty() => 3,
                (_, true) => 1,
                _ => 2,
            }
        });
        let mut keys: Vec<(Vec<u8>, String)> = Vec::new();
        for row in rows {
            let Some(public) = public_of(&row.public_key) else {
                continue;
            };
            if keys.iter().any(|(own, _)| *own == public) {
                continue;
            }
            let title = doma_guard::clean(&row.title, 60);
            let name = match (through.is_empty(), is_open) {
                _ if self.launch != Launch::Outside => String::new(),
                // Another computer has no reason to hear its name.
                (false, _) => "a key in Doma Keys, which other computers can't use".into(),
                (true, true) => format!("{title}, in Doma Keys"),
                (true, false) => format!("{title}, in Doma Keys, which is locked"),
            };
            keys.push((public, name));
        }
        keys
    }

    fn allow(&self, asked: &Asked) -> Option<Key> {
        self.busy(|| self.decide(asked))
    }

    /// `ssh-add FILE`. The file stays where it is, because only the window can know that the key works from here.
    fn keep(&self, key: Key) -> bool {
        self.busy(|| self.put_in(key))
    }
}

/// Tells Git which key signs, if the box of one is on: `config`, which `/etc/gitconfig` includes, and `signers`. **The owner's own settings go
/// first,** and nothing of theirs is touched. Runs until the service ends.
pub fn settings(core: Arc<dyn Core>, folder: &Path) {
    let feed = core.watch();
    let mut last = None;
    loop {
        // The names and the public halves stay while it is locked. Before the first sign-in, nobody knows anything, and what is there from
        // before a replaced service stays.
        let rows = core.rows();
        if core.status().is_open() || !rows.is_empty() {
            let new = for_git(&rows, folder);
            if last.as_ref() != Some(&new) {
                match write(folder, &new) {
                    Ok(()) => last = Some(new),
                    Err(error) => {
                        tracing::warn!("Git can't be told which key signs: {error}");
                    }
                }
            }
        }
        loop {
            match feed.next() {
                None => return,
                Some(Event::Status(_) | Event::Changed) => break,
                Some(_) => {}
            }
        }
    }
}

/// `config` and `signers`. Git can sign with one key. If the box of several is on, it is the one that has changed last.
fn for_git(rows: &[Row], folder: &Path) -> Option<(String, String)> {
    let mut signing: Vec<&Row> = rows
        .iter()
        .filter(|row| row.kind == Kind::SshKey && row.deleted.is_none() && row.signs)
        // It goes into a file of settings.
        .filter(|row| public_of(&row.public_key).is_some())
        .collect();
    signing.sort_by_key(|row| (row.changed, row.id.clone()));
    let line = |row: &Row| {
        let mut words = row.public_key.split_whitespace();
        let (kind, key) = (words.next()?, words.next()?);
        Some(format!("{kind} {key}"))
    };
    let own = line(signing.last()?)?;
    let config = format!(
        "# From Doma Keys: one of your SSH keys signs commits.\n\
         [gpg]\n\tformat = ssh\n[gpg \"ssh\"]\n\tallowedSignersFile = {}\n[user]\n\tsigningKey = \"key::{own}\"\n\
         [commit]\n\tgpgSign = true\n[tag]\n\tgpgSign = true\n",
        folder.join("signers").display()
    );
    let signers = signing.iter().filter_map(|row| line(row));
    let signers = signers.map(|key| format!("* namespaces=\"git\" {key}\n"));
    Some((config, signers.collect()))
}

fn write(folder: &Path, new: &Option<(String, String)>) -> io::Result<()> {
    let Some((config, signers)) = new else {
        for name in ["config", "signers"] {
            match fs::remove_file(folder.join(name)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        return Ok(());
    };
    for (name, text) in [("signers", signers), ("config", config)] {
        let draft = folder.join(format!("{name}.new"));
        fs::write(&draft, text)?;
        fs::set_permissions(&draft, fs::Permissions::from_mode(0o644))?;
        fs::rename(&draft, folder.join(name))?;
    }
    Ok(())
}
