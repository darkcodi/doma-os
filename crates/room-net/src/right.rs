//! Whether something may go out: the answers of the owner, and one question for each thing that has none.

use crate::names::Names;
use crate::netlink::Netlink;
use crate::places::{Place, place};
use doma_permissions::{Gate, Request, Verdict};
use std::cell::RefCell;
use std::collections::HashMap;
use std::net::IpAddr;
use std::rc::Rc;
use std::sync::Arc;
use tokio::sync::watch;

/// So many different questions of one app wait for the owner at once. What comes on top gets no answer and tries again by itself.
const QUESTIONS: usize = 64;

pub struct Right {
    gate: Arc<dyn Gate>,
    kernel: Netlink,
    pub names: RefCell<Names>,
    /// The questions that the owner sees or will see, by what they are about. Everyone who wants the same waits for the same answer.
    open: Rc<RefCell<HashMap<About, watch::Receiver<Option<bool>>>>>,
}

/// At home or not, and the name or else the number. The port makes no other question, because no answer names one.
type About = (bool, Option<String>, Option<IpAddr>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum May {
    /// With what the answers were about, to look again when they change.
    Yes(Vec<Request>),
    No,
    /// It isn't for anybody in particular, or too many questions are open. Nothing comes back.
    Silent,
}

impl Right {
    pub fn new(gate: Arc<dyn Gate>) -> std::io::Result<Right> {
        Ok(Right {
            gate,
            kernel: Netlink::open()?,
            names: RefCell::default(),
            open: Rc::default(),
        })
    }

    /// Asks for a connection to a number, and waits for the owner if nobody has decided.
    pub async fn reach(&self, ip: IpAddr, port: Option<u16>) -> May {
        loop {
            let place = place(&self.kernel, ip);
            let requests = match place {
                Place::Computer => return May::No,
                Place::Everybody => return May::Silent,
                Place::Home | Place::Internet => self.requests(place == Place::Home, ip, port),
            };
            match self.look(&requests) {
                Verdict::Yes => return May::Yes(requests),
                Verdict::Ask => {}
                _ => return May::No,
            }
            let answer = self.ask(&requests).await;
            // Meanwhile, the computer may have moved to another network, where the number leads somewhere else.
            if crate::places::place(&self.kernel, ip) != place {
                continue;
            }
            return match answer {
                Some(true) => May::Yes(requests),
                Some(false) => May::No,
                None => May::Silent,
            };
        }
    }

    pub fn kernel(&self) -> &Netlink {
        &self.kernel
    }

    /// Asks before a name is looked up. `None`: too many questions are open.
    pub async fn look_up(&self, name: &str, at_home: bool) -> Option<bool> {
        let mut requests = vec![request(at_home, Some(name), None, None)];
        for before in self.names.borrow().before(name) {
            requests.push(request(false, Some(before), None, None));
        }
        match self.look(&requests) {
            Verdict::Yes => Some(true),
            Verdict::Ask => self.ask(&requests).await,
            _ => Some(false),
        }
    }

    fn requests(&self, at_home: bool, ip: IpAddr, port: Option<u16>) -> Vec<Request> {
        let names = self.names.borrow();
        let number = Some(doma_permissions::canonical(ip));
        match names.of(ip) {
            [] => vec![request(at_home, None, number, port)],
            names => names
                .iter()
                .map(|name| request(at_home, Some(name), number, port))
                .collect(),
        }
    }

    /// One yes is enough: a number that several sites share can't be told apart.
    pub fn look(&self, requests: &[Request]) -> Verdict {
        let mut all = Verdict::No;
        for request in requests {
            match self.gate.look(request) {
                Verdict::Yes => return Verdict::Yes,
                Verdict::Ask => all = Verdict::Ask,
                _ => {}
            }
        }
        all
    }

    /// Asks about the first one that nobody has decided, which is the latest name.
    pub(crate) async fn ask(&self, requests: &[Request]) -> Option<bool> {
        let request = requests
            .iter()
            .find(|r| self.gate.look(r) == Verdict::Ask)?
            .clone();
        let about = match &request {
            Request::Home { name, ip, .. } => (true, name.clone(), ip.filter(|_| name.is_none())),
            Request::Internet { name, ip, .. } => {
                (false, name.clone(), ip.filter(|_| name.is_none()))
            }
            _ => return None,
        };
        let waiting = self.open.borrow().get(&about).cloned();
        let mut answer = match waiting {
            Some(answer) => answer,
            None => {
                if self.open.borrow().len() >= QUESTIONS {
                    return None;
                }
                let (tell, answer) = watch::channel(None);
                self.open.borrow_mut().insert(about.clone(), answer.clone());
                let (asking, open) = (self.gate.ask(request), self.open.clone());
                // On its own, because the question stays if the app stops waiting.
                tokio::task::spawn_local(async move {
                    let verdict = asking.await;
                    open.borrow_mut().remove(&about);
                    let _ = tell.send(Some(verdict == Verdict::Yes));
                });
                answer
            }
        };
        let answer = answer.wait_for(Option::is_some).await;
        answer.ok().and_then(|answer| *answer)
    }
}

pub(crate) fn request(
    at_home: bool,
    name: Option<&str>,
    ip: Option<IpAddr>,
    port: Option<u16>,
) -> Request {
    let name = name.map(String::from);
    if at_home {
        Request::Home { name, ip, port }
    } else {
        Request::Internet { name, ip, port }
    }
}
