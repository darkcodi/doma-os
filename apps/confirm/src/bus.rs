//! `os.doma.Confirm1`: takes questions from the profile service, and gives the owner's answer back.

use crate::prompts::Ticket;
use doma_bus::types::{Ask, Said};
use doma_bus::{CONFIRM, Error, PROFILE};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::oneshot;
use zbus::fdo::DBusProxy;
use zbus::message::Header;

/// What the bus has to say to the window.
#[derive(Debug)]
pub enum News {
    /// A question, and where its answer goes. Dropping that means that nobody has answered.
    Asked(Ticket, Ask, oneshot::Sender<bool>),
    /// Whoever asked has gone.
    Gone(Ticket),
    /// Nobody can ask any more: there is no bus, or another program has the name.
    Closed(String),
}

type Tell = Arc<dyn Fn(News) + Send + Sync>;

struct Prompt {
    tell: Tell,
    last: AtomicU64,
}

/// Takes the name on the bus. Questions can come as long as the connection is there.
pub async fn serve(
    bus: Option<&str>,
    tell: impl Fn(News) + Send + Sync + 'static,
) -> zbus::Result<zbus::Connection> {
    let builder = match bus {
        Some(address) => zbus::connection::Builder::address(address),
        None => zbus::connection::Builder::session(),
    };
    let prompt = Prompt {
        tell: Arc::new(tell),
        last: AtomicU64::new(0),
    };
    // First the object, then the name: whoever sees the name can ask at once.
    builder
        .serve_at(CONFIRM.path, prompt)
        .name(CONFIRM.bus)
        .build()
        .await
}

#[zbus::interface(name = "os.doma.Confirm1")]
impl Prompt {
    async fn prove(&self, #[zbus(connection)] connection: &zbus::Connection) {
        doma_guard::prove(connection, doma_guard::proof::Bus::Session).await;
    }

    /// Shows a question and waits for the click. Closing the window means `nobody`, which is no yes either.
    async fn ask(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        ask: String,
    ) -> Result<String, Error> {
        let bus = DBusProxy::new(connection).await?;
        let sender = header.sender().map(|name| name.to_owned());
        let Some(sender) = sender else {
            return Err(Error::Denied("Nobody signed this question.".into()));
        };
        // Any program could ask here, and a question would look as if it came from Doma.
        let service = bus.get_name_owner(PROFILE.bus.try_into()?).await;
        if service
            .ok()
            .is_none_or(|owner| owner.as_str() != sender.as_str())
        {
            return Err(Error::Denied(
                "Only the part of Doma that keeps your profile asks here.".into(),
            ));
        }
        let ask: Ask = serde_json::from_str(&ask)
            .map_err(|error| Error::Refused(format!("This question can't be read: {error}.")))?;

        let mut gone = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(connection)
            .destination(sender)
            .path(PROFILE.path)
            .interface(PROFILE.interface)
            .build()
            .await?
            .receive_owner_changed()
            .await?;
        let ticket = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let (answer, answered) = oneshot::channel();
        (self.tell)(News::Asked(ticket, ask, answer));
        let said = tokio::select! {
            answer = answered => match answer {
                Ok(true) => Said::Yes,
                Ok(false) => Said::No,
                Err(_) => Said::Nobody,
            },
            _ = futures_util::StreamExt::next(&mut gone) => {
                (self.tell)(News::Gone(ticket));
                Said::Nobody
            }
        };
        Ok(said.name().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_bus::ConfirmProxy;
    use doma_changes::fake_bus::TestBus;
    use std::time::Duration;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    const ASK: &str = r#"{"program":"/bin/backup-tool","pid":1,"wants":"activate a new version"}"#;

    async fn prompt(bus: &TestBus) -> (zbus::Connection, UnboundedReceiver<News>) {
        let (tell, news) = unbounded_channel();
        let serving = serve(Some(bus.address()), move |said| {
            let _ = tell.send(said);
        });
        (serving.await.unwrap(), news)
    }

    /// A connection that is the profile service, or just any program.
    async fn caller(bus: &TestBus, service: bool) -> zbus::Connection {
        let mut builder = zbus::connection::Builder::address(bus.address());
        if service {
            builder = builder.name(PROFILE.bus);
        }
        builder.build().await.unwrap()
    }

    async fn next(news: &mut UnboundedReceiver<News>) -> News {
        let next = tokio::time::timeout(Duration::from_secs(20), news.recv()).await;
        next.expect("news within 20 seconds").expect("news")
    }

    #[tokio::test]
    async fn the_answer_goes_back_to_whoever_asked() {
        let bus = TestBus::start();
        let (_serving, mut news) = prompt(&bus).await;
        let service = caller(&bus, true).await;
        for (click, said) in [(Some(true), "yes"), (Some(false), "no"), (None, "nobody")] {
            let proxy = ConfirmProxy::new(&service).await.unwrap();
            let asking = tokio::spawn(async move { proxy.ask(ASK).await });
            let News::Asked(_, ask, answer) = next(&mut news).await else {
                panic!("no question");
            };
            assert_eq!(ask.wants, "activate a new version");
            match click {
                Some(click) => answer.send(click).unwrap(),
                // The prompt ended without an answer.
                None => drop(answer),
            }
            assert_eq!(asking.await.unwrap().unwrap(), said);
        }
    }

    #[tokio::test]
    async fn only_the_profile_service_may_ask() {
        let bus = TestBus::start();
        let (_serving, mut news) = prompt(&bus).await;
        let _service = caller(&bus, true).await;
        let stranger = caller(&bus, false).await;
        let proxy = ConfirmProxy::new(&stranger).await.unwrap();
        let refused = Error::from(proxy.ask(ASK).await.unwrap_err());
        assert!(matches!(refused, Error::Denied(_)), "{refused:?}");
        assert!(news.try_recv().is_err(), "nothing showed");
    }

    #[tokio::test]
    async fn a_question_goes_away_with_whoever_asked() {
        let bus = TestBus::start();
        let (_serving, mut news) = prompt(&bus).await;
        let service = caller(&bus, true).await;
        let asking = service.clone();
        tokio::spawn(async move {
            let proxy = ConfirmProxy::new(&asking).await.unwrap();
            let _ = proxy.ask(ASK).await;
        });
        let News::Asked(ticket, _, answer) = next(&mut news).await else {
            panic!("no question");
        };
        service.close().await.unwrap();
        assert!(matches!(next(&mut news).await, News::Gone(gone) if gone == ticket));
        assert!(answer.is_closed(), "a late click agrees to nothing");
    }

    #[tokio::test]
    async fn nonsense_is_refused() {
        let bus = TestBus::start();
        let (_serving, _news) = prompt(&bus).await;
        let service = caller(&bus, true).await;
        let proxy = ConfirmProxy::new(&service).await.unwrap();
        let refused = Error::from(proxy.ask("{").await.unwrap_err());
        assert!(matches!(refused, Error::Refused(_)), "{refused:?}");
    }
}
