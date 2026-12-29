//! `os.doma.Ask1`: takes questions from the permission service, and gives the owner's answers back.

use crate::queue::{Asked, Said, Ticket};
use doma_bus::{ASK, Error, PERMISSIONS};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::oneshot;
use zbus::fdo::DBusProxy;
use zbus::message::Header;
use zbus::names::OwnedUniqueName;

/// What the bus has to say to the window.
#[derive(Debug)]
pub enum News {
    /// A question, and where its answer goes. Dropping that means no.
    Asked(Ticket, Asked, oneshot::Sender<Said>),
    /// Whoever asked has gone.
    Gone(Ticket),
    /// This app has ended.
    AppGone(String),
    /// Nobody can ask any more: there is no bus, or another program has the name.
    Closed(String),
}

type Tell = Arc<dyn Fn(News) + Send + Sync>;

struct Window {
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
    let window = Window {
        tell: Arc::new(tell),
        last: AtomicU64::new(0),
    };
    // First the object, then the name: whoever sees the name can ask at once.
    builder
        .serve_at(ASK.path, window)
        .name(ASK.bus)
        .build()
        .await
}

/// Any program could ask here, and a question would look as if it came from Doma. Only the service may.
async fn service(
    connection: &zbus::Connection,
    header: &Header<'_>,
) -> Result<OwnedUniqueName, Error> {
    let Some(sender) = header.sender() else {
        return Err(Error::Denied("Nobody signed this question.".into()));
    };
    let bus = DBusProxy::new(connection).await?;
    let service = bus.get_name_owner(PERMISSIONS.bus.try_into()?).await;
    match service {
        Ok(owner) if owner.as_str() == sender.as_str() => Ok(owner),
        _ => Err(Error::Denied(
            "Only the part of Doma that keeps your answers asks here.".into(),
        )),
    }
}

fn read<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, Error> {
    serde_json::from_str(text)
        .map_err(|error| Error::Refused(format!("This question can't be read: {error}.")))
}

impl Window {
    /// Shows it and waits. If the caller goes, so does the question.
    async fn show(
        &self,
        connection: &zbus::Connection,
        caller: OwnedUniqueName,
        asked: Asked,
    ) -> Result<Said, Error> {
        let mut gone = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(connection)
            .destination(caller)
            .path(PERMISSIONS.path)
            .interface(PERMISSIONS.interface)
            .build()
            .await?
            .receive_owner_changed()
            .await?;
        let unanswered = asked.unanswered();
        let ticket = self.last.fetch_add(1, Ordering::Relaxed) + 1;
        let (answer, answered) = oneshot::channel();
        (self.tell)(News::Asked(ticket, asked, answer));
        Ok(tokio::select! {
            said = answered => said.unwrap_or(unanswered),
            _ = futures_util::StreamExt::next(&mut gone) => {
                (self.tell)(News::Gone(ticket));
                unanswered
            }
        })
    }
}

fn written(said: &Said) -> Result<String, Error> {
    let text = match said {
        Said::Answer(answer) => serde_json::to_string(answer),
        Said::FirstStart(first) => serde_json::to_string(first),
    };
    text.map_err(|error| Error::Failed(error.to_string()))
}

#[zbus::interface(name = "os.doma.Ask1")]
impl Window {
    /// Shows a question and waits for the click. Closing the window is a no that counts once.
    async fn ask(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        question: String,
    ) -> Result<String, Error> {
        let caller = service(connection, &header).await?;
        let asked = Asked::Question(read(&question)?);
        written(&self.show(connection, caller, asked).await?)
    }

    /// Shows the window of the first start.
    async fn first_start(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        first_start: String,
    ) -> Result<String, Error> {
        let caller = service(connection, &header).await?;
        let asked = Asked::FirstStart(read(&first_start)?);
        written(&self.show(connection, caller, asked).await?)
    }

    /// The app has ended, and nobody waits for its answers.
    async fn gone(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        app: String,
    ) -> Result<(), Error> {
        service(connection, &header).await?;
        (self.tell)(News::AppGone(app));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_bus::AskProxy;
    use doma_changes::fake_bus::TestBus;
    use doma_permissions::{Answer, FirstStart};
    use std::time::Duration;
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    const CAMERA: &str = r#"{"app":"zoom","name":"Zoom","request":{"wants":"camera"}}"#;

    async fn window(bus: &TestBus) -> (zbus::Connection, UnboundedReceiver<News>) {
        let (tell, news) = unbounded_channel();
        let serving = serve(Some(bus.address()), move |said| {
            let _ = tell.send(said);
        });
        (serving.await.unwrap(), news)
    }

    /// A connection that is the permission service, or just any program.
    async fn caller(bus: &TestBus, is_service: bool) -> zbus::Connection {
        let mut builder = zbus::connection::Builder::address(bus.address());
        if is_service {
            builder = builder.name(PERMISSIONS.bus);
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
        let (_serving, mut news) = window(&bus).await;
        let service = caller(&bus, true).await;
        let yes = Answer {
            allow: true,
            until_closed: true,
            ..Answer::default()
        };
        for click in [Some(yes.clone()), None] {
            let proxy = AskProxy::new(&service).await.unwrap();
            let asking = tokio::spawn(async move { proxy.ask(CAMERA).await });
            let News::Asked(_, Asked::Question(question), answer) = next(&mut news).await else {
                panic!("no question");
            };
            assert_eq!(question.name, "Zoom");
            match &click {
                Some(click) => answer.send(Said::Answer(click.clone())).unwrap(),
                // The window ended without an answer.
                None => drop(answer),
            }
            let said: Answer = serde_json::from_str(&asking.await.unwrap().unwrap()).unwrap();
            assert_eq!(said.allow, click.is_some());
            assert_eq!(said.once, click.is_none());
        }
        let proxy = AskProxy::new(&service).await.unwrap();
        let asking = tokio::spawn(async move {
            proxy
                .first_start(r#"{"app":"blender","name":"Blender","levels":{"camera":"yes"}}"#)
                .await
        });
        let News::Asked(_, Asked::FirstStart(first), answer) = next(&mut news).await else {
            panic!("no window");
        };
        let start = FirstStart {
            start: true,
            ..first
        };
        answer.send(Said::FirstStart(start.clone())).unwrap();
        let said: FirstStart = serde_json::from_str(&asking.await.unwrap().unwrap()).unwrap();
        assert_eq!(said, start);
    }

    #[tokio::test]
    async fn only_the_permission_service_may_ask() {
        let bus = TestBus::start();
        let (_serving, mut news) = window(&bus).await;
        let stranger = caller(&bus, false).await;
        for _ in 0..2 {
            let proxy = AskProxy::new(&stranger).await.unwrap();
            for refused in [
                proxy.ask(CAMERA).await.unwrap_err(),
                proxy.first_start("{}").await.unwrap_err(),
                proxy.gone("zoom").await.unwrap_err(),
            ] {
                let refused = Error::from(refused);
                assert!(matches!(refused, Error::Denied(_)), "{refused:?}");
            }
            // First nobody is the service, and then somebody else is.
            let _service = caller(&bus, true).await;
        }
        assert!(news.try_recv().is_err(), "nothing showed");
    }

    #[tokio::test]
    async fn a_question_goes_away_with_whoever_asked() {
        let bus = TestBus::start();
        let (_serving, mut news) = window(&bus).await;
        let service = caller(&bus, true).await;
        let proxy = AskProxy::new(&service).await.unwrap();
        proxy.gone("zoom").await.unwrap();
        assert!(matches!(next(&mut news).await, News::AppGone(app) if app == "zoom"));
        let asking = service.clone();
        tokio::spawn(async move {
            let proxy = AskProxy::new(&asking).await.unwrap();
            let _ = proxy.ask(CAMERA).await;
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
        let (_serving, _news) = window(&bus).await;
        let service = caller(&bus, true).await;
        let proxy = AskProxy::new(&service).await.unwrap();
        for nonsense in [
            "{",
            r#"{"app":"zoom","name":"Zoom","request":{"wants":"the-moon"}}"#,
        ] {
            let refused = Error::from(proxy.ask(nonsense).await.unwrap_err());
            assert!(matches!(refused, Error::Refused(_)), "{refused:?}");
        }
    }
}
