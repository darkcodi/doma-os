//! The service and the program with the network talk over a real connection, with a 1Password in memory behind it.

#[allow(dead_code)]
mod world;

use doma_keys::Secret;
use doma_keys::field;
use doma_keys::one_password::{Fate, Got, Item, Key, List, Said, SignIn, Trouble, Write};
use doma_one_password::{Account, Helps, Line, SignedIn, There, look, serve};
use std::io;
use std::os::unix::net::UnixStream;
use world::{ACCOUNT, Pc, Phone};

/// `op` in front of the made-up 1Password. It forgets its session after so many jobs.
struct Op {
    phone: Phone,
    session: usize,
    wants_code: bool,
    sign_ins: usize,
}

impl Op {
    fn one_job<T>(
        &mut self,
        job: impl FnOnce(&mut Phone) -> Result<T, Trouble>,
    ) -> Result<T, Trouble> {
        self.session -= 1;
        job(&mut self.phone)
    }
}

impl There for Op {
    fn list(&mut self) -> Result<List, Trouble> {
        self.one_job(There::list)
    }

    fn get(&mut self, keys: &[Key]) -> Result<Vec<Got>, Trouble> {
        self.one_job(|phone| phone.get(keys))
    }

    fn check(&mut self, keys: &[Key]) -> Result<Vec<Fate>, Trouble> {
        self.one_job(|phone| phone.check(keys))
    }

    fn write(&mut self, write: &Write) -> Result<Item, Trouble> {
        self.one_job(|phone| phone.write(write))
    }
}

impl Account for Op {
    fn is_signed_in(&self) -> bool {
        self.session > 0
    }

    fn sign_in(&mut self, sign_in: SignIn, tell: &mut dyn FnMut(Said)) -> Result<Said, Trouble> {
        tell(Said::Fetches { done: 1, all: 2 });
        self.sign_ins += 1;
        if sign_in.password.reveal() != "amber" {
            return Err(Trouble::WrongSignIn);
        }
        if self.wants_code && sign_in.device.is_none() {
            return Ok(Said::WantsCode);
        }
        self.session = 3;
        Ok(Said::SignedIn {
            account: ACCOUNT.into(),
            device: Secret::new("device"),
        })
    }

    fn code(&mut self, code: Secret) -> Result<Said, Trouble> {
        if code.reveal() != "123456" {
            return Err(Trouble::WrongCode);
        }
        self.session = 3;
        Ok(Said::SignedIn {
            account: ACCOUNT.into(),
            device: Secret::new("device"),
        })
    }

    fn wait_for_network(&mut self, _: &UnixStream) -> io::Result<Said> {
        Ok(Said::Network)
    }
}

#[derive(Default)]
struct Service {
    password: Option<&'static str>,
    device: Option<Secret>,
    asked: usize,
    fetched: Vec<(u64, u64)>,
}

impl Helps for Service {
    fn sign_in(&mut self) -> Option<SignIn> {
        self.asked += 1;
        Some(SignIn {
            password: Secret::new(self.password?),
            device: self.device.clone(),
            ..SignIn::default()
        })
    }

    fn signed_in(&mut self, account: &str, device: Secret) {
        assert_eq!(account, ACCOUNT);
        self.device = Some(device);
    }

    fn fetches(&mut self, done: u64, all: u64) {
        self.fetched.push((done, all));
    }
}

/// Runs both ends, and gives the program back once the service has hung up.
fn talk(mut op: Op, service: &mut Service, talks: impl FnOnce(&mut Line)) -> Op {
    let (own, other) = UnixStream::pair().unwrap();
    std::thread::scope(|scope| {
        let program = scope.spawn(move || {
            serve(&other, &mut op).unwrap();
            op
        });
        talks(&mut Line::new(own, service));
        program.join().unwrap()
    })
}

fn op() -> Op {
    let mut phone = Phone::new();
    phone.login("Shop", "https://shop.example", "sam", "one");
    Op {
        phone,
        session: 0,
        wants_code: false,
        sign_ins: 0,
    }
}

#[test]
fn a_look_goes_over_the_line_and_signs_in_by_itself() {
    let mut service = Service {
        password: Some("amber"),
        ..Service::default()
    };
    let mut pc = Pc::new("pc");
    let op = talk(op(), &mut service, |line| {
        for _ in 0..4 {
            let (mut known, mut kept) =
                (std::mem::take(&mut pc.known), std::mem::take(&mut pc.kept));
            look(&mut pc, line, &mut known, &mut kept, world::time(100)).unwrap();
            (pc.known, pc.kept) = (known, kept);
        }
    });
    assert_eq!(pc.text(&pc.one("Shop"), field::PASSWORD), "one");
    // The session was over after three jobs, and nobody has noticed.
    assert_eq!((op.sign_ins, service.asked), (2, 2));
    assert_eq!(service.fetched, [(1, 2), (1, 2)]);
}

#[test]
fn a_new_computer_asks_for_the_second_factor_once() {
    let mut service = Service {
        password: Some("amber"),
        ..Service::default()
    };
    let mut op = Op {
        wants_code: true,
        ..op()
    };
    op = talk(op, &mut service, |line| {
        // A look that nobody has asked for can't ask for it.
        assert_eq!(line.list(), Err(Trouble::WrongCode));
        let typed = SignIn {
            password: Secret::new("amber"),
            ..SignIn::default()
        };
        assert_eq!(line.sign_in(typed), Ok(SignedIn::WantsCode));
        assert_eq!(line.code(Secret::new("0")), Err(Trouble::WrongCode));
        assert_eq!(line.code(Secret::new("123456")), Ok(SignedIn::Yes));
        assert_eq!(line.list().unwrap().lines.len(), 1);
    });
    op.session = 0;
    talk(op, &mut service, |line| assert!(line.list().is_ok()));
}

#[test]
fn without_a_kept_password_only_the_owner_goes_on() {
    let mut service = Service::default();
    let op = talk(op(), &mut service, |line| {
        assert_eq!(line.list(), Err(Trouble::WrongSignIn));
        let wrong = SignIn {
            password: Secret::new("beryl"),
            ..SignIn::default()
        };
        assert_eq!(line.sign_in(wrong), Err(Trouble::WrongSignIn));
        assert_eq!(line.waits_for_network(), Ok(()));
        assert_eq!(line.has_network(), Ok(()));
        // The next job ends the waiting, and what comes of that is no answer to it.
        assert_eq!(line.waits_for_network(), Ok(()));
        assert_eq!(line.list(), Err(Trouble::WrongSignIn));
    });
    assert_eq!(op.sign_ins, 1);
}

#[test]
fn a_connection_that_ends_stops_the_look() {
    let (own, other) = UnixStream::pair().unwrap();
    drop(other);
    let mut service = Service {
        password: Some("amber"),
        ..Service::default()
    };
    let mut pc = Pc::new("pc");
    let mut line = Line::new(own, &mut service);
    let (mut known, mut kept) = (std::mem::take(&mut pc.known), std::mem::take(&mut pc.kept));
    let stopped = look(&mut pc, &mut line, &mut known, &mut kept, world::time(0));
    assert_eq!(stopped, Err(Trouble::Stopped));
}
