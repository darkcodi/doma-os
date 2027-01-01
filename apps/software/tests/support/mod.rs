//! The fake profile service and session manager on a real bus.

use doma_bus::Error;
use doma_software::fake::FakeDoma;
use doma_software::service::{Ask, Kind, Reply, Told, Trouble};
use serde::Serialize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use zbus::object_server::SignalEmitter;

/// Shared between the bus and the test.
#[derive(Clone)]
pub struct Shared(pub Arc<Mutex<FakeDoma>>);

impl Shared {
    pub fn new(doma: FakeDoma) -> Shared {
        Shared(Arc::new(Mutex::new(doma)))
    }

    pub fn lock(&self) -> MutexGuard<'_, FakeDoma> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ask(&self, ask: Ask) -> Result<Reply, Error> {
        match self.lock().answer(&ask) {
            Told::Answer { reply, .. } => reply.map_err(|Trouble { kind, text }| match kind {
                Kind::NotFound => Error::NotFound(text),
                Kind::Gone => Error::Unavailable(text),
                Kind::Late => Error::Timeout(text),
                Kind::Unsupported | Kind::Refused => Error::Refused(text),
            }),
            other => Err(Error::Failed(format!("{other:?}"))),
        }
    }

    /// Sends what the fake has to say by itself.
    pub async fn send_news(&self, connection: &zbus::Connection) -> zbus::Result<()> {
        let news: Vec<Told> = std::mem::take(&mut self.lock().news);
        let emitter = SignalEmitter::new(connection, doma_bus::PROFILE.path)?;
        for told in news {
            match told {
                Told::Changed => Profile::status_changed(&emitter).await?,
                Told::JobChanged(job) => Profile::job_changed(&emitter, json(&*job)).await?,
                _ => {}
            }
        }
        Ok(())
    }

    /// Takes both names on this connection.
    pub async fn serve(&self, connection: &zbus::Connection) -> zbus::Result<()> {
        let server = connection.object_server();
        server
            .at(doma_bus::PROFILE.path, Profile(self.clone()))
            .await?;
        server
            .at(doma_bus::SESSION.path, Session(self.clone()))
            .await?;
        connection.request_name(doma_bus::PROFILE.bus).await?;
        connection.request_name(doma_bus::SESSION.bus).await
    }
}

fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("plain data")
}

struct Profile(Shared);

impl Profile {
    async fn job(&self, ask: Ask, connection: &zbus::Connection) -> Result<String, Error> {
        match self.answer(ask, connection).await? {
            Reply::Job(job) => Ok(job.id),
            other => Err(Error::Failed(format!("{other:?}"))),
        }
    }

    async fn answer(&self, ask: Ask, connection: &zbus::Connection) -> Result<Reply, Error> {
        let reply = self.0.ask(ask);
        self.0.send_news(connection).await?;
        reply
    }
}

#[zbus::interface(name = "os.doma.Profile1")]
impl Profile {
    fn setup(&self) -> Result<String, Error> {
        match self.0.ask(Ask::State)? {
            Reply::State(state) => Ok(json(&state.setup)),
            other => Err(Error::Failed(format!("{other:?}"))),
        }
    }

    fn status(&self) -> String {
        json(&self.0.lock().status)
    }

    fn updates(&self) -> String {
        json(&self.0.lock().updates)
    }

    async fn apply(
        &self,
        changes: &str,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<String, Error> {
        let changes = serde_json::from_str(changes).map_err(|e| Error::Failed(e.to_string()))?;
        match self.answer(Ask::Apply(changes), connection).await? {
            Reply::Applied(applied) => Ok(json(&applied)),
            other => Err(Error::Failed(format!("{other:?}"))),
        }
    }

    async fn build(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<String, Error> {
        self.job(Ask::Build, connection).await
    }

    async fn activate(
        &self,
        snapshot: String,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<String, Error> {
        self.job(Ask::Activate(snapshot), connection).await
    }

    async fn look_for_updates(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<String, Error> {
        self.job(Ask::LookForUpdates, connection).await
    }

    async fn read_debian(
        &self,
        query: String,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<String, Error> {
        self.job(Ask::ReadDebian(query), connection).await
    }

    async fn install_from_debian(
        &self,
        id: String,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<String, Error> {
        self.job(Ask::InstallFromDebian(id), connection).await
    }

    async fn update(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<String, Error> {
        self.job(Ask::Update, connection).await
    }

    async fn undo(
        &self,
        change: String,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<(), Error> {
        self.answer(Ask::Undo(change), connection).await.map(|_| ())
    }

    async fn cancel(
        &self,
        id: String,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<(), Error> {
        self.answer(Ask::Cancel(id), connection).await.map(|_| ())
    }

    async fn keep_version(
        &self,
        #[zbus(connection)] connection: &zbus::Connection,
    ) -> Result<String, Error> {
        self.answer(Ask::KeepVersion, connection).await?;
        Ok("3f2a".into())
    }

    #[zbus(name = "Job")]
    fn job_now(&self, id: &str) -> Result<String, Error> {
        match self.0.ask(Ask::Job(id.into()))? {
            Reply::Job(job) => Ok(json(&*job)),
            other => Err(Error::Failed(format!("{other:?}"))),
        }
    }

    #[zbus(signal)]
    async fn status_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn job_changed(emitter: &SignalEmitter<'_>, job: String) -> zbus::Result<()>;
}

struct Session(Shared);

#[zbus::interface(name = "os.doma.Session1")]
impl Session {
    fn open(&self, app: String, _files: Vec<String>, _token: String) -> Result<u32, Error> {
        self.0.ask(Ask::Open(app)).map(|_| 1)
    }
}
