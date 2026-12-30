//! A made-up Doma Keys: a few keys in memory, an answer that is known before, and every question as a sentence.

use crate::agent::{Asked, Server, Store, Talk, Use};
use crate::git::{self, Work};
use crate::github::{Request, Tokens, Way, pass_on};
use crate::keys::Key;
use crate::{caller, hosts};
use doma_who::{Chain, Kind, Reader};
use std::os::fd::AsFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    No,
    Once,
    /// Everything it starts, for 4 hours.
    ForAWhile,
}

type Asks = dyn Fn(&str) -> Answer + Send + Sync;

pub struct Desk {
    pub keys: Mutex<Vec<Key>>,
    /// Which key a server has taken before.
    pub fits: Mutex<Vec<(Vec<u8>, Vec<u8>)>>,
    pub known_hosts: Mutex<String>,
    pub token: String,
    /// How long the owner takes, in a test of what a server does meanwhile.
    pub wait: Mutex<Duration>,
    /// Every question that the owner would have seen.
    pub asked: Mutex<Vec<String>>,
    /// Everything that was used, also without a question.
    pub log: Mutex<Vec<String>>,
    allowed: Mutex<Vec<((i32, u64), String)>>,
    answer: Box<Asks>,
}

impl Desk {
    pub fn new(answer: impl Fn(&str) -> Answer + Send + Sync + 'static) -> Arc<Desk> {
        Arc::new(Desk {
            keys: Mutex::default(),
            fits: Mutex::default(),
            known_hosts: Mutex::default(),
            token: "gho_kept_in_doma_keys".into(),
            wait: Mutex::default(),
            asked: Mutex::default(),
            log: Mutex::default(),
            allowed: Mutex::default(),
            answer: Box::new(answer),
        })
    }

    /// Starts to listen, one thread for each program that calls.
    pub fn serve(
        self: &Arc<Desk>,
        socket: &Path,
        with: impl Fn(UnixStream, Caller) + Send + Sync + 'static,
    ) {
        let listener = UnixListener::bind(socket).unwrap();
        let (desk, with) = (self.clone(), Arc::new(with));
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (desk, with) = (desk.clone(), with.clone());
                thread::spawn(move || {
                    let held = caller(&stream).unwrap();
                    let Some(chain) = Reader::default().of_pidfd(held.as_fd()) else {
                        return;
                    };
                    with(stream, Caller { desk, chain });
                });
            }
        });
    }

    pub fn agent(self: &Arc<Desk>, socket: &Path) {
        self.serve(socket, |stream, caller| {
            if let Err(error) = Talk::default().run(stream, &caller) {
                caller.note(&format!("hung up: {error}"));
            }
        });
    }

    pub fn github(self: &Arc<Desk>, socket: &Path, way: Way) {
        self.serve(socket, move |stream, caller| {
            if let Err(error) = pass_on(stream, &way, &caller) {
                caller.note(&format!("broke off: {error}"));
            }
        });
    }
}

pub struct Caller {
    desk: Arc<Desk>,
    pub chain: Chain,
}

impl Caller {
    fn note(&self, text: &str) {
        self.desk.log.lock().unwrap().push(text.into());
    }

    /// `kind` is what a yes for a while is about, such as one key.
    pub fn may(&self, sentence: &str, kind: &str, once: Option<(i32, u64)>) -> bool {
        let mut allowed = self.desk.allowed.lock().unwrap();
        let has = |who: (i32, u64)| {
            allowed
                .iter()
                .any(|(whom, what)| *whom == who && what == kind)
        };
        let is_allowed = self.chain.programs.iter().any(|program| has(program.key()));
        self.note(sentence);
        if is_allowed {
            return true;
        }
        self.desk.asked.lock().unwrap().push(sentence.into());
        let answer = (self.desk.answer)(sentence);
        let whom = match answer {
            Answer::No => return false,
            Answer::Once => once,
            Answer::ForAWhile => Some(self.chain.asker().key()),
        };
        allowed.extend(whom.map(|whom| (whom, kind.to_owned())));
        true
    }

    /// The commit or tag that Git wants signed, if its text has the right checksum.
    fn signature(&self, hash: &str, sum: &[u8]) -> Option<git::Signed> {
        let keygen = self.chain.first();
        git::signed(&keygen.words, keygen.folder.as_deref()?, hash, sum)
    }

    fn sentence(&self, asked: &Asked) -> String {
        let who = self.chain.asker().people();
        let first = self.chain.first();
        let ssh = (first.name == "ssh")
            .then(|| git::ssh(&first.words))
            .flatten();
        match asked.what {
            Use::Signature { purpose, hash, sum } => match self.signature(hash, sum) {
                Some(it) => format!(
                    "{who} wants to sign the {} \"{}\" by {}",
                    it.what, it.title, it.author
                ),
                None => format!("{who} wants to sign something for {purpose}"),
            },
            Use::SignIn { user, server } => {
                let known_hosts = self.desk.known_hosts.lock().unwrap();
                let guess = ssh.as_ref().map(|(host, _)| host.as_str());
                let names = server
                    .as_ref()
                    .map(|key| hosts::names(key, &known_hosts, guess));
                let place = match names.as_deref() {
                    None => "a server that it doesn't name".into(),
                    Some([]) => "a server that Doma doesn't know".into(),
                    Some([first, ..]) => first.clone(),
                };
                let git = self
                    .chain
                    .programs
                    .get(1)
                    .filter(|program| program.name == "git");
                let git = git.and_then(|git| Some((git.words.as_slice(), git.folder.as_deref()?)));
                let work = ssh.map(|(_, command)| git::work(&command, git));
                match work {
                    Some(Work::Push(push)) => format!(
                        "{who} wants to push {} to {} of {} at {place}{}",
                        push.commits
                            .map_or("something".into(), |count| format!("{count} commits")),
                        push.to.join(", "),
                        push.repository,
                        if push.is_forced {
                            ", and replace what is there"
                        } else {
                            ""
                        }
                    ),
                    Some(Work::Get { repository }) => {
                        format!("{who} wants to get {repository} from {place}")
                    }
                    Some(Work::Command(command)) => {
                        format!("{who} wants to run {command} as {user} at {place}")
                    }
                    Some(Work::Shell) => format!("{who} wants to work as {user} at {place}"),
                    None => format!("{who} wants to sign in as {user} at {place}"),
                }
            }
        }
    }
}

impl Store for Caller {
    fn keys(&self, server: Option<&Server>) -> Vec<(Vec<u8>, String)> {
        let wait = *self.desk.wait.lock().unwrap();
        thread::sleep(wait);
        let keys = self.desk.keys.lock().unwrap();
        let fits = self.desk.fits.lock().unwrap();
        let fitting = server.and_then(|server| fits.iter().find(|(known, _)| *known == server.key));
        let all = keys
            .iter()
            .filter(|key| fitting.is_none_or(|(_, only)| *only == key.public));
        all.map(|key| (key.public.clone(), key.comment.clone()))
            .collect()
    }

    fn allow(&self, asked: &Asked) -> Option<Key> {
        let key = self
            .desk
            .keys
            .lock()
            .unwrap()
            .iter()
            .find(|key| key.public == asked.key)?
            .clone();
        let sentence = self.sentence(asked);
        if !asked.through.is_empty() {
            self.note(&format!(
                "refused, because it came from another computer: {sentence}"
            ));
            return None;
        }
        if !self.may(&sentence, &key.comment, None) {
            return None;
        }
        if let Use::SignIn {
            server: Some(server),
            ..
        } = asked.what
        {
            self.desk
                .fits
                .lock()
                .unwrap()
                .push((server.clone(), key.public.clone()));
        }
        Some(key)
    }

    fn keep(&self, key: Key) -> bool {
        self.note(&format!("keeps the key {}", key.comment));
        self.desk.keys.lock().unwrap().push(key);
        true
    }
}

impl Tokens for Caller {
    fn token(&self, request: &Request) -> Option<Zeroizing<String>> {
        let who = self.chain.asker().people();
        let words = &self.chain.first().words;
        let command: Vec<&str> = words
            .iter()
            .skip(1)
            .map(String::as_str)
            .take_while(|word| !word.starts_with('-'))
            .collect();
        let what = match (&request.change, request.only_reads()) {
            (_, true) => format!("only reads: {}", request.path),
            (Some(change), _) => format!("changes something: {change}"),
            (None, _) => format!("changes something: {} {}", request.method, request.path),
        };
        self.note(&what);
        let sentence = format!("{who} wants to run gh {} at GitHub", command.join(" "));
        // One command of `gh` asks GitHub several times, and that is one question.
        self.may(&sentence, "gh", Some(self.chain.first().key()))
            .then(|| Zeroizing::new(self.desk.token.clone()))
    }
}

/// Whether the owner has typed what this process belongs to.
pub fn is_typed(chain: &Chain) -> bool {
    let at = chain
        .programs
        .iter()
        .position(|program| matches!(program.kind, Kind::Shell { .. }));
    chain.typed_at(at.unwrap_or(0).saturating_sub(1))
}
