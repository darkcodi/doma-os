//! A made-up Doma Keys for `gh`: an answer that is known before, and every question as a sentence. For SSH, it is `doma_keys::fake`.

use crate::caller;
use crate::github::{Request, Tokens, Way, pass_on};
use doma_who::{Chain, Reader};
use std::os::fd::AsFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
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
    pub token: String,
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
            token: "gho_kept_in_doma_keys".into(),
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
