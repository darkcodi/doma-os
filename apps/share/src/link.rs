//! Between a model and whoever answers it: Doma's services on the bus, or the stand-in of a test.

use crate::ask::{Ask, Asked, Failure, News, Reply, Ticket};
use crate::service::Service;
use crate::single::{self, Call};
use doma_toolkit::Cx;

/// What comes back. An app wraps it into a message of its own.
#[derive(Clone)]
pub enum Back {
    Connected(Service),
    Answer(Ticket, Reply),
    News(News),
    /// Another program asks this app for something.
    Called(Call),
    /// What another app needs to come to the front, for a question that waits for it.
    Token(Asked, String),
    /// There is no bus at all.
    NoBus(Failure),
}

/// Carries questions out. Nothing here waits.
pub struct Link<M> {
    wrap: fn(Back) -> M,
    to: To,
    /// Asked before the connection was there.
    early: Vec<Asked>,
}

enum To {
    Connecting,
    Service(Service),
    Nobody(Failure),
    #[cfg(any(test, feature = "fake"))]
    Fake(crate::fake::StandIn),
}

impl<M: Send + 'static> Link<M> {
    /// Connects to the owner's session bus and listens there from now on, also to whoever calls `app`.
    pub fn to_the_bus(app: &'static str, cx: &mut Cx<M>, wrap: fn(Back) -> M) -> Link<M> {
        cx.listen(move |sender| async move {
            let connected = async {
                let bus = zbus::Connection::session().await.map_err(|e| {
                    tracing::error!("There is no session bus: {e}");
                    Failure::gone()
                })?;
                let (service, listener) = Service::connect(&bus).await?;
                Ok::<_, Failure>((bus, service, listener))
            };
            match connected.await {
                Ok((bus, service, listener)) => {
                    sender.send(wrap(Back::Connected(service)));
                    let called = sender.clone();
                    let call = move |call| called.send(wrap(Back::Called(call)));
                    if let Err(e) = single::serve(&bus, app, call).await {
                        tracing::info!("Other programs can't reach this window: {e}");
                    }
                    listener
                        .listen(|news| sender.send(wrap(Back::News(news))))
                        .await;
                }
                Err(failure) => sender.send(wrap(Back::NoBus(failure))),
            }
        });
        Link {
            wrap,
            to: To::Connecting,
            early: Vec::new(),
        }
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn to_a_stand_in(
        fake: crate::fake::StandIn,
        cx: &mut Cx<M>,
        wrap: fn(Back) -> M,
    ) -> Link<M> {
        let sender = cx.sender();
        fake.listen(move |news| sender.send(wrap(Back::News(news))));
        Link {
            wrap,
            to: To::Fake(fake),
            early: Vec::new(),
        }
    }

    pub fn send(&mut self, asks: Vec<Asked>, cx: &mut Cx<M>) {
        let wrap = self.wrap;
        for Asked { ticket, ask } in asks {
            if matches!(ask, Ask::Show { .. }) {
                let asked = Asked { ticket, ask };
                cx.activation_token(move |token| wrap(Back::Token(asked, token)));
                continue;
            }
            self.carry(Asked { ticket, ask }, String::new(), cx);
        }
    }

    fn carry(&mut self, asked: Asked, token: String, cx: &mut Cx<M>) {
        let wrap = self.wrap;
        let Asked { ticket, ask } = asked;
        match &self.to {
            To::Connecting => self.early.push(Asked { ticket, ask }),
            To::Service(service) => {
                let service = service.clone();
                cx.spawn(async move {
                    let reply = match ask {
                        Ask::Show { app, what } => service.show(&app, &what, &token).await,
                        ask => service.answer(ask).await,
                    };
                    wrap(Back::Answer(ticket, reply))
                });
            }
            To::Nobody(failure) => {
                let failure = failure.clone();
                cx.spawn(async move { wrap(Back::Answer(ticket, Err(failure))) });
            }
            #[cfg(any(test, feature = "fake"))]
            To::Fake(fake) => {
                if let Some(reply) = fake.answer(&ask) {
                    cx.spawn(async move { wrap(Back::Answer(ticket, reply)) });
                }
            }
        }
    }

    /// The connection is there, or never will be. What was asked meanwhile goes out now.
    pub fn heard(&mut self, back: Back, cx: &mut Cx<M>) {
        self.to = match back {
            Back::Token(asked, token) => return self.carry(asked, token, cx),
            Back::Connected(service) => To::Service(service),
            Back::NoBus(failure) => To::Nobody(failure),
            _ => return,
        };
        let early = std::mem::take(&mut self.early);
        self.send(early, cx);
    }
}
