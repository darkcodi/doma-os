//! Between a model and whoever answers it: Doma's services on the bus, or the stand-in of a test.

use crate::ask::{Asked, Failure, News, Reply, Ticket};
use crate::service::Service;
use doma_toolkit::Cx;

/// What comes back. An app wraps it into a message of its own.
#[derive(Clone)]
pub enum Back {
    Connected(Service),
    Answer(Ticket, Reply),
    News(News),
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
    /// Connects to the owner's session bus and listens there from now on.
    pub fn to_the_bus(cx: &mut Cx<M>, wrap: fn(Back) -> M) -> Link<M> {
        cx.listen(move |sender| async move {
            let connected = async {
                let bus = zbus::Connection::session().await.map_err(|e| {
                    tracing::error!("There is no session bus: {e}");
                    Failure::gone()
                })?;
                Service::connect(&bus).await
            };
            match connected.await {
                Ok((service, listener)) => {
                    sender.send(wrap(Back::Connected(service)));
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
    pub fn to_a_stand_in(fake: crate::fake::StandIn, wrap: fn(Back) -> M) -> Link<M> {
        Link {
            wrap,
            to: To::Fake(fake),
            early: Vec::new(),
        }
    }

    pub fn send(&mut self, asks: Vec<Asked>, cx: &mut Cx<M>) {
        let wrap = self.wrap;
        for Asked { ticket, ask } in asks {
            match &self.to {
                To::Connecting => self.early.push(Asked { ticket, ask }),
                To::Service(service) => {
                    let service = service.clone();
                    cx.spawn(async move { wrap(Back::Answer(ticket, service.answer(ask).await)) });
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
    }

    /// The connection is there, or never will be. What was asked meanwhile goes out now.
    pub fn connected(&mut self, back: Back, cx: &mut Cx<M>) {
        self.to = match back {
            Back::Connected(service) => To::Service(service),
            Back::NoBus(failure) => To::Nobody(failure),
            _ => return,
        };
        let early = std::mem::take(&mut self.early);
        self.send(early, cx);
    }
}
