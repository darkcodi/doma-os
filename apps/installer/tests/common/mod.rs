//! A window without a window: hands the model's requests to the test, which answers when it likes.

use doma_installer_app::engine::*;
use doma_installer_app::fake;
use doma_installer_app::model::*;

pub struct Bench {
    pub model: Model,
    /// Requests without an answer, the oldest first.
    pub open: Vec<(Ticket, Ask)>,
    /// Requests that nobody needs an answer to any more.
    pub stopped: Vec<(Ticket, Ask)>,
    pub copied: Vec<String>,
    /// The keyboard layouts that the live desktop was told to type with, in order.
    pub typed_with: Vec<String>,
    /// Going on from the first page also passes the one with the keyboard, unless a test wants to see it.
    pub sees_keyboard: bool,
    pub closed: bool,
    /// Every request to write, in order.
    pub orders: Vec<Order>,
}

#[allow(dead_code)]
impl Bench {
    pub fn new() -> Bench {
        Bench::saved(None)
    }

    pub fn saved(saved: Option<&serde_json::Value>) -> Bench {
        let (model, work) = Model::start(saved);
        let mut bench = Bench {
            model,
            open: vec![],
            stopped: vec![],
            copied: vec![],
            typed_with: vec![],
            sees_keyboard: false,
            closed: false,
            orders: vec![],
        };
        bench.take(work);
        bench
    }

    fn take(&mut self, work: Vec<Do>) {
        for work in work {
            match work {
                Do::Ask(ticket, ask) => {
                    if let Ask::Install(order) = &ask {
                        self.orders.push((**order).clone());
                    }
                    self.open.push((ticket, ask));
                }
                Do::Stop(ticket) => {
                    let at = self.open.iter().position(|(open, _)| *open == ticket);
                    let at = at.expect("only an open request can be stopped");
                    self.stopped.push(self.open.remove(at));
                }
                Do::Type(layouts) => self.typed_with.push(layouts),
                Do::Copy(text) => self.copied.push(text),
                Do::Close => self.closed = true,
            }
        }
    }

    pub fn act(&mut self, act: Act) -> &mut Bench {
        let goes_on = matches!(act, Act::Next | Act::Back).then(|| act.clone());
        let work = self.model.act(act);
        self.take(work);
        if let Some(again) = goes_on.clone().filter(|_| !self.sees_keyboard)
            && self.model.page() == Page::Keyboard
        {
            let work = self.model.act(again);
            self.take(work);
        }
        if let Some(again) = goes_on
            && self.model.page() == Page::TimeZone
        {
            if self.model.time_zone.is_none() {
                self.act(Act::TimeZone("UTC".into()));
            }
            let work = self.model.act(again);
            self.take(work);
        }
        self
    }

    pub fn hear(&mut self, news: News) -> &mut Bench {
        let work = self.model.hear(news);
        self.take(work);
        self
    }

    /// The newest open request of this kind.
    pub fn ticket(&self, kind: impl Fn(&Ask) -> bool) -> Option<Ticket> {
        self.open
            .iter()
            .rev()
            .find(|(_, ask)| kind(ask))
            .map(|(ticket, _)| *ticket)
    }

    /// Answers an open request.
    pub fn answer(&mut self, ticket: Ticket, answer: Answer) -> &mut Bench {
        self.open.retain(|(open, _)| *open != ticket);
        self.hear(News::Answer(ticket, Box::new(answer)))
    }

    /// Answers the newest open request that fits this answer.
    pub fn say(&mut self, answer: Answer) -> &mut Bench {
        let ticket = self.ticket(|ask| fits(ask, &answer));
        let ticket =
            ticket.unwrap_or_else(|| panic!("nobody asked for {answer:?}. Open: {:?}", self.open));
        self.answer(ticket, answer)
    }

    pub fn report(&mut self, kind: impl Fn(&Ask) -> bool, report: Report) -> &mut Bench {
        let ticket = self.ticket(kind).expect("an open request");
        self.hear(News::Report(ticket, report))
    }

    /// Answers everything that is open, and what follows from it, as a computer where all is well would.
    pub fn settle(&mut self) -> &mut Bench {
        for _ in 0..50 {
            let Some((ticket, ask)) = self
                .open
                .iter()
                .find(|(_, ask)| !matches!(ask, Ask::Install(_)))
                .cloned()
            else {
                return self;
            };
            self.answer(ticket, good(&ask));
        }
        panic!("it never settles: {:?}", self.open);
    }

    pub fn type_password(&mut self) -> &mut Bench {
        self.act(Act::Password(Secret::new("ship ahoy")))
            .act(Act::PasswordAgain(Secret::new("ship ahoy")))
    }

    /// From the first page to the last one before the question, on a new computer.
    pub fn up_to_confirm(&mut self) -> &mut Bench {
        self.settle().act(Act::Next).act(Act::Next);
        self.act(Act::FullName("Ana Lindqvist".into()))
            .type_password()
            .act(Act::Next);
        self.settle().act(Act::Next).act(Act::Next);
        assert_eq!(self.model.page(), Page::Disk);
        self.act(Act::PickDisk(fake::disks()[0].id.clone()))
            .settle()
            .act(Act::Next);
        assert_eq!(self.model.page(), Page::Confirm);
        self
    }

    pub fn type_passphrase(&mut self) -> &mut Bench {
        let text = "correct horse battery staple";
        self.act(Act::Passphrase(Secret::new(text)))
            .act(Act::PassphraseAgain(Secret::new(text)))
    }

    /// Up to the moment when steps 5 to 7 begin.
    pub fn installing(&mut self) -> &mut Bench {
        self.up_to_confirm()
            .type_passphrase()
            .act(Act::Install)
            .act(Act::Yes);
        assert_eq!(self.orders.len(), 1);
        self
    }
}

pub fn good(ask: &Ask) -> Answer {
    match ask {
        Ask::Hardware => Answer::Hardware(Ok(fake::hardware())),
        Ask::Drive => Answer::Drive(Ok(fake::drive(fake::someone_elses()))),
        Ask::GitKey => Answer::GitKey(Ok(fake::GIT_KEY.into())),
        Ask::Versions { .. } => Answer::Versions(Ok(fake::versions())),
        Ask::Keys { .. } => Answer::Keys(Ok(Some(fake::keys()))),
        Ask::Offer { .. } => Answer::Offer(Ok(fake::own())),
        Ask::Verify(_) => Answer::Verified(Ok(())),
        Ask::RecoveryKey { .. } => Answer::RecoveryKey(Ok(())),
        Ask::Disks => Answer::Disks(Ok(fake::disks())),
        Ask::Plan { disk, encrypted } => Answer::Plan(Ok(fake::plan(disk, *encrypted))),
        Ask::Install(_) => Answer::Installed(Ok(Installed::default())),
        Ask::Join { .. } => Answer::Joined(Ok(())),
        Ask::LookForNetworks => Answer::Looked(Ok(())),
        Ask::Restart => Answer::Restarting(Ok(())),
    }
}

#[allow(dead_code)]
pub fn network(online: bool) -> News {
    use doma_platform::network::{Link, NetworkState, Online, Security, Wifi, WifiNetwork};
    let wifi = |name: &str, waves, security| WifiNetwork {
        id: format!("id:{name}"),
        name: name.into(),
        waves: Some(waves),
        security,
        saved: false,
        hidden: false,
        link: if online && name == "Atelier" {
            Link::On
        } else {
            Link::Off
        },
        details: None,
    };
    let networks = vec![
        wifi("Atelier", 3, Security::Password),
        wifi("Harbor Cafe", 1, Security::Open),
        wifi("University", 2, Security::Login),
    ];
    News::Network(Box::new(NetworkState {
        available: true,
        online: if online { Online::Yes } else { Online::No },
        wifi: Some(Wifi {
            on: true,
            blocked: false,
            networks,
        }),
        ..NetworkState::default()
    }))
}

/// The same answer with a trouble in it.
#[allow(dead_code)]
pub fn bad(ask: &Ask, trouble: Trouble) -> Answer {
    match ask {
        Ask::Hardware => Answer::Hardware(Err(trouble)),
        Ask::Drive => Answer::Drive(Err(trouble)),
        Ask::GitKey => Answer::GitKey(Err(trouble)),
        Ask::Versions { .. } => Answer::Versions(Err(trouble)),
        Ask::Keys { .. } => Answer::Keys(Err(trouble)),
        Ask::Offer { .. } => Answer::Offer(Err(trouble)),
        Ask::Verify(_) => Answer::Verified(Err(trouble)),
        Ask::RecoveryKey { .. } => Answer::RecoveryKey(Err(trouble)),
        Ask::Disks => Answer::Disks(Err(trouble)),
        Ask::Plan { .. } => Answer::Plan(Err(trouble)),
        Ask::Install(_) => Answer::Installed(Err(trouble)),
        Ask::Join { .. } => Answer::Joined(Err(trouble)),
        Ask::LookForNetworks => Answer::Looked(Err(trouble)),
        Ask::Restart => Answer::Restarting(Err(trouble)),
    }
}

fn fits(ask: &Ask, answer: &Answer) -> bool {
    std::mem::discriminant(&good(ask)) == std::mem::discriminant(answer)
}
