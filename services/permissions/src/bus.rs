//! `os.doma.Permissions1`. The types are in `crates/permissions`, as JSON.

use crate::caller::{self, PORTAL, ROOM};
use crate::service::{Service, Whose};
use doma_bus::Error;
use doma_permissions::{Change, Kind, Level};
use rustix::time::{ClockId, clock_gettime};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use zbus::message::Header;
use zbus::names::UniqueName;
use zbus::object_server::SignalEmitter;

pub struct Interface {
    pub service: Arc<Service>,
}

fn read<T: DeserializeOwned>(text: &str) -> Result<T, Error> {
    serde_json::from_str(text)
        .map_err(|error| Error::Refused(format!("This can't be read: {error}.")))
}

fn written(what: &impl Serialize) -> Result<String, Error> {
    serde_json::to_string(what).map_err(|error| Error::Failed(error.to_string()))
}

fn sender(header: &Header<'_>) -> Result<UniqueName<'static>, Error> {
    let sender = header.sender().map(|name| name.to_owned());
    sender.ok_or_else(|| Error::Denied("Nobody signed this request.".into()))
}

impl Interface {
    async fn program(&self, sender: &UniqueName<'_>) -> Option<String> {
        caller::program(&self.service.bus, &self.service.places, sender).await
    }

    async fn only_windows(&self, header: &Header<'_>) -> Result<(), Error> {
        let program = self.program(&sender(header)?).await;
        if program.as_deref().is_some_and(caller::is_window) {
            return Ok(());
        }
        Err(Error::Denied(
            "Only you change what apps may do, in Doma's own windows: Control Panel, App Permissions."
                .into(),
        ))
    }

    /// The owner changes what they like in Doma's own windows. The portal has one box that is an answer for good: **Always allow OBS
    /// Studio to record the screen**. So it may say just that, and only as long as the owner hasn't said no.
    async fn may_change(
        &self,
        header: &Header<'_>,
        app: &str,
        changes: &[Change],
    ) -> Result<(), Error> {
        let always_records = matches!(
            changes,
            [Change::Level {
                kind: Kind::Screen,
                level: Level::Yes
            }]
        );
        if always_records
            && self.program(&sender(header)?).await.as_deref() == Some(PORTAL)
            && self.service.app(app)?.level(Kind::Screen) != Level::No
        {
            return Ok(());
        }
        self.only_windows(header).await
    }

    async fn whose(&self, header: &Header<'_>, run: &str) -> Result<Whose, Error> {
        let sender = sender(header)?;
        let is_portal = async { self.program(&sender).await.as_deref() == Some(PORTAL) };
        self.service.whose(&sender, run, is_portal).await
    }
}

#[zbus::interface(name = "os.doma.Permissions1")]
impl Interface {
    async fn apps(&self) -> Result<String, Error> {
        let _busy = self.service.busy().await;
        written(&self.service.apps())
    }

    async fn app(&self, app: String) -> Result<String, Error> {
        let _busy = self.service.busy().await;
        written(&self.service.app(&app)?)
    }

    async fn change(
        &self,
        #[zbus(header)] header: Header<'_>,
        app: String,
        changes: String,
    ) -> Result<bool, Error> {
        let _busy = self.service.busy().await;
        let changes: Vec<Change> = read(&changes)?;
        self.may_change(&header, &app, &changes).await?;
        self.service.change(&app, &changes)
    }

    async fn everywhere(&self) -> Result<String, Error> {
        let _busy = self.service.busy().await;
        written(&self.service.everywhere())
    }

    async fn set_everywhere(
        &self,
        #[zbus(header)] header: Header<'_>,
        everywhere: String,
    ) -> Result<(), Error> {
        let _busy = self.service.busy().await;
        self.only_windows(&header).await?;
        self.service.set_everywhere(read(&everywhere)?)
    }

    async fn start(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] connection: &zbus::Connection,
        start: String,
    ) -> Result<String, Error> {
        let _busy = self.service.busy().await;
        let sender = sender(&header)?;
        if self.program(&sender).await.as_deref() != Some(ROOM) {
            return Err(Error::Denied("Only Doma starts apps.".into()));
        }
        let known = zbus::fdo::DBusProxy::new(connection).await?;
        let known = known
            .get_connection_credentials(sender.clone().into())
            .await;
        let pid = known.ok().and_then(|known| known.process_id());
        let started = self.service.start(&sender, pid, read(&start)?).await?;
        written(&started)
    }

    async fn ask(
        &self,
        #[zbus(header)] header: Header<'_>,
        run: String,
        request: String,
    ) -> Result<String, Error> {
        let _busy = self.service.busy().await;
        let whose = self.whose(&header, &run).await?;
        written(&self.service.ask(&whose, read(&request)?).await)
    }

    async fn ask_until(
        &self,
        #[zbus(header)] header: Header<'_>,
        run: String,
        request: String,
        deadline_ns: u64,
    ) -> Result<String, Error> {
        let _busy = self.service.busy().await;
        let whose = self.whose(&header, &run).await?;
        // Include time already spent in transit. Read Instant first so a
        // delay between the two clocks can only bring the deadline closer.
        let now = Instant::now();
        let clock = Duration::try_from(clock_gettime(ClockId::Monotonic))
            .map_err(|e| Error::Failed(e.to_string()))?;
        let left = Duration::from_nanos(deadline_ns).saturating_sub(clock);
        let until = now + left.min(self.service.pace.question);
        written(
            &self
                .service
                .ask_until(&whose, read(&request)?, Some(until))
                .await,
        )
    }

    async fn chosen(
        &self,
        #[zbus(header)] header: Header<'_>,
        run: String,
        files: String,
    ) -> Result<(), Error> {
        let _busy = self.service.busy().await;
        let whose = self.whose(&header, &run).await?;
        let files: Vec<doma_permissions::FileRule> = read(&files)?;
        self.service.chosen(&whose, &files)
    }

    async fn used(
        &self,
        #[zbus(header)] header: Header<'_>,
        run: String,
        requests: String,
    ) -> Result<(), Error> {
        let _busy = self.service.busy().await;
        let whose = self.whose(&header, &run).await?;
        self.service.used(&whose, read(&requests)?);
        Ok(())
    }

    async fn arrived(&self) {
        let _busy = self.service.busy().await;
        self.service.arrived();
    }

    #[zbus(signal)]
    pub async fn permissions_changed(emitter: &SignalEmitter<'_>, app: String) -> zbus::Result<()>;
}
