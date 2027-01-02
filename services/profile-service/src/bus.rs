//! `os.doma.Profile1` on the session bus. Every method is here, and none of them does anything itself.

use crate::caller::Caller;
use crate::error::{Failure, Result};
use crate::service::{News, Service};
use crate::{
    arrivals, builds, changes, downloads, file_apps, flathub, folders, others, own, services,
    visits,
};
use serde::Serialize;
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedReceiver;
use zbus::message::Header;
use zbus::object_server::SignalEmitter;

/// What is served.
pub struct Interface {
    pub service: Arc<Service>,
}

/// What a method answers. Spelled out in each of them, because zbus recognizes a method that can fail by the name of
/// its result.
type Error = doma_bus::Error;

fn json(value: impl Serialize) -> std::result::Result<String, Error> {
    serde_json::to_string(&value).map_err(|error| Failure::failed(error.to_string()).into())
}

impl Interface {
    async fn apart<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Arc<Service>) -> Result<T> + Send + 'static,
    ) -> std::result::Result<T, Error> {
        Ok(self.service.apart(work).await?)
    }

    /// Returns if the owner agrees to what a program wants.
    async fn confirm(
        &self,
        bus: &zbus::Connection,
        header: &Header<'_>,
        wants: &str,
    ) -> std::result::Result<(), Error> {
        let caller = Caller::new(bus, header);
        Ok(caller
            .confirm(&self.service.places, wants, Vec::new())
            .await?)
    }
}

#[zbus::interface(name = "os.doma.Profile1")]
impl Interface {
    async fn setup(&self) -> Result<String, Error> {
        json(self.service.setup()?)
    }

    async fn preferences(&self, app: String) -> Result<(String, String), Error> {
        self.apart(move |service| crate::preferences::read_app(service, &app))
            .await
    }

    async fn apply_preferences(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        app: String,
        target: String,
        before: String,
        after: String,
    ) -> Result<(), Error> {
        let caller = Caller::new(bus, &header);
        let request = self
            .apart(move |_| crate::preferences::request(&app, &before, &after))
            .await?;
        own::apply_to(&self.service, &caller, "", request, Some(target)).await?;
        Ok(())
    }

    async fn startup(&self) -> Result<String, Error> {
        self.apart(|service| {
            let loaded = service.loaded()?;
            Ok(serde_json::to_string(&crate::preferences::startup(
                service, &loaded,
            )?)?)
        })
        .await
    }

    async fn set_startup(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        target: String,
        entry: String,
        starts: bool,
    ) -> Result<(), Error> {
        let caller = Caller::new(bus, &header);
        let entry = serde_json::from_str(&entry).map_err(Failure::from)?;
        let request = own::Request::Startup { entry, starts };
        own::apply_to(&self.service, &caller, "", request, Some(target)).await?;
        Ok(())
    }

    async fn create(&self, name: String, computer: String) -> Result<(), Error> {
        self.apart(move |service| own::create(service, &name, &computer))
            .await
    }

    async fn problems(&self) -> Result<String, Error> {
        json(self.apart(|service| own::problems(service)).await?)
    }

    async fn displays(&self) -> Result<String, Error> {
        json(&self.service.loaded()?.displays)
    }

    async fn projection(&self) -> Result<String, Error> {
        json(&self.service.loaded()?.projection)
    }

    async fn status(&self) -> Result<String, Error> {
        json(changes::status(&self.service).await?)
    }

    async fn apply(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        changes: String,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        json(own::apply(&self.service, &caller, "", &changes).await?)
    }

    async fn apply_in(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        page: String,
        changes: String,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        json(own::apply(&self.service, &caller, &page, &changes).await?)
    }

    async fn closed_page(&self, #[zbus(header)] header: Header<'_>, page: String) {
        if let Some(sender) = header.sender() {
            self.service.automatic.closed(sender.as_str(), Some(&page));
        }
    }

    async fn signing_out(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) {
        if Caller::new(bus, &header)
            .is_trusted(&self.service.places)
            .await
        {
            self.service.automatic.signing_out();
            self.service.carrier.signing_out();
        }
    }

    async fn folder(&self, path: String) -> Result<String, Error> {
        json(
            self.apart(move |service| folders::folder(service, &path))
                .await?,
        )
    }

    async fn keep(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        path: String,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(folders::keep(
            &self.service,
            &path,
            caller.origin(&self.service.places, "").await,
        )
        .await?)
    }

    async fn stop_keeping(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        path: String,
    ) -> Result<(), Error> {
        let caller = Caller::new(bus, &header);
        Ok(folders::stop_keeping(
            &self.service,
            &path,
            caller.origin(&self.service.places, "").await,
        )
        .await?)
    }

    async fn at_risk(&self) -> Result<Vec<String>, Error> {
        self.apart(|service| folders::at_risk(service)).await
    }

    async fn let_go(&self, paths: Vec<String>) -> Result<(), Error> {
        self.apart(move |service| folders::let_go(service, &paths))
            .await
    }

    async fn file_versions(&self, path: String) -> Result<String, Error> {
        json(others::file_versions(&self.service, &path).await?)
    }

    async fn bring_back(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        path: String,
        version: String,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(others::bring_back(&self.service, &caller, &path, &version).await?)
    }

    async fn file_version(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        path: String,
        version: String,
    ) -> Result<Vec<u8>, Error> {
        let caller = Caller::new(bus, &header);
        Ok(others::file_version(&self.service, &caller, &path, &version).await?)
    }

    async fn diff(&self, changes: Vec<String>) -> Result<String, Error> {
        self.apart(move |service| changes::diff(service, &changes))
            .await
    }

    async fn commit(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        message: String,
        changes: Vec<String>,
    ) -> Result<String, Error> {
        let from_window = Caller::new(bus, &header)
            .origin(&self.service.places, "")
            .await
            .is_some();
        self.apart(move |service| changes::commit(service, &message, &changes, from_window))
            .await
    }

    async fn push(&self) -> Result<String, Error> {
        Ok(changes::push(&self.service)?)
    }

    async fn look(&self) -> Result<String, Error> {
        Ok(changes::look_there(&self.service)?)
    }

    async fn incoming(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        let is_owner = caller.is_trusted(&self.service.places).await;
        json(
            self.apart(move |service| arrivals::incoming(service, is_owner))
                .await?,
        )
    }

    async fn get_changes(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        answers: String,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(arrivals::get_changes(&self.service, &caller, &answers).await?)
    }

    async fn versions(&self, limit: u32) -> Result<String, Error> {
        json(
            self.apart(move |service| visits::versions(service, limit))
                .await?,
        )
    }

    async fn compare(&self, version: String) -> Result<String, Error> {
        json(
            self.apart(move |service| visits::compare(service, &version))
                .await?,
        )
    }

    async fn changes_in(&self, version: String) -> Result<String, Error> {
        json(
            self.apart(move |service| visits::changes_in(service, &version))
                .await?,
        )
    }

    async fn diff_of(&self, version: String) -> Result<String, Error> {
        self.apart(move |service| visits::diff_of(service, &version))
            .await
    }

    async fn visit(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        version: String,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(visits::visit(&self.service, &caller, &version).await?)
    }

    async fn end_visit(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(visits::end_visit(&self.service, &caller).await?)
    }

    async fn keep_version(&self) -> Result<String, Error> {
        Ok(visits::keep_version(&self.service).await?)
    }

    async fn build(&self) -> Result<String, Error> {
        Ok(builds::build(&self.service).await?)
    }

    async fn activate(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        snapshot: String,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(builds::activate(&self.service, &caller, &snapshot).await?)
    }

    async fn service(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        name: String,
        act: String,
    ) -> Result<(), Error> {
        let caller = Caller::new(bus, &header);
        Ok(services::act(&self.service, &caller, &name, &act).await?)
    }

    async fn undo(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        change: String,
    ) -> Result<(), Error> {
        let caller = Caller::new(bus, &header);
        Ok(changes::undo(&self.service, &caller, &change).await?)
    }

    async fn answers_changed(&self) {
        // One of them says where Firefox has its home folder.
        self.service.firefox.is_another();
        let service = Arc::clone(&self.service);
        tokio::spawn(async move {
            let looked = service.apart(|service| crate::answers::look(service)).await;
            if let Err(failure) = looked {
                tracing::warn!("What apps may do isn't in the profile yet: {failure}");
            }
        });
    }

    async fn downloads(&self) -> Result<String, Error> {
        json(self.apart(|service| Ok(downloads::list(service))).await?)
    }

    async fn add_download(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        file: String,
    ) -> Result<String, Error> {
        let wants = format!("unpack {file} and add it to your apps");
        Caller::new(bus, &header)
            .confirm(&self.service.places, &wants, Vec::new())
            .await?;
        Ok(downloads::add(&self.service, &file)?)
    }

    async fn look_at_download(&self, file: String) -> Result<String, Error> {
        Ok(file_apps::look_at(&self.service, &file)?)
    }

    async fn check_download_address(&self, file: String, address: String) -> Result<String, Error> {
        Ok(file_apps::check_address(&self.service, &file, &address)?)
    }

    async fn install_download(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        file: String,
        options: String,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(file_apps::install(&self.service, &caller, &file, &options).await?)
    }

    async fn remove_download(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        id: String,
    ) -> Result<(), Error> {
        let wants = format!("remove {id} and everything that it kept");
        let caller = Caller::new(bus, &header);
        caller
            .confirm(&self.service.places, &wants, Vec::new())
            .await?;
        Ok(file_apps::remove(&self.service, &caller, id).await?)
    }

    async fn install_from_flathub(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        id: String,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(flathub::install(&self.service, &caller, &id).await?)
    }

    async fn read_flathub(&self) -> Result<String, Error> {
        Ok(flathub::read_catalog(&self.service))
    }

    async fn read_debian(&self, query: String) -> Result<String, Error> {
        Ok(crate::debian::read(&self.service, query)?)
    }

    async fn install_from_debian(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        id: String,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(crate::debian::install(&self.service, &caller, id).await?)
    }

    async fn get_usual_linux(&self) -> Result<String, Error> {
        Ok(downloads::get_usual_linux(&self.service))
    }

    async fn apps(&self) -> Result<String, Error> {
        json(self.apart(|service| own::apps(&*service.loaded()?)).await?)
    }

    async fn updates(&self) -> Result<String, Error> {
        json(others::updates(&self.service).await?)
    }

    async fn look_for_updates(&self) -> Result<String, Error> {
        Ok(others::look_for_updates(&self.service).await?)
    }

    async fn update(&self) -> Result<String, Error> {
        Ok(others::update(&self.service).await?)
    }

    async fn install_updates(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        known: Vec<String>,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(others::install_updates(&self.service, &caller, known).await?)
    }

    async fn check_repository(&self, address: String) -> Result<String, Error> {
        json(others::check_repository(&self.service, &address).await?)
    }

    async fn git_key(&self) -> Result<String, Error> {
        Ok(others::git_key(&self.service).await?)
    }

    async fn git_state(&self) -> Result<String, Error> {
        json(others::git_state(&self.service).await?)
    }

    async fn git_author(&self) -> Result<String, Error> {
        json(
            self.apart(|service| Ok(service.repository()?.author()?))
                .await?,
        )
    }

    pub(crate) async fn set_git_author(&self, name: String, email: String) -> Result<(), Error> {
        self.apart(move |service| {
            let _writer = service.write()?;
            service.loaded()?;
            service
                .repository()?
                .set_author(&doma_bus::types::GitAuthor { name, email })?;
            service.automatic.changed.notify_one();
            Ok(())
        })
        .await
    }

    async fn choose_git_key(&self, path: String) -> Result<(), Error> {
        Ok(others::choose_git_key(&self.service, &path).await?)
    }

    async fn own(&self) -> Result<Vec<String>, Error> {
        Ok(own::own(&*self.service.loaded()?))
    }

    async fn computers(&self) -> Result<String, Error> {
        json(self.apart(|service| own::computers(service)).await?)
    }

    async fn asking(&self) -> Result<String, Error> {
        json(others::asking(&self.service).await?)
    }

    async fn allow(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        computer: String,
        code: String,
    ) -> Result<(), Error> {
        let wants = format!("let the computer {computer} read your secrets");
        self.confirm(bus, &header, &wants).await?;
        Ok(others::allow(&self.service, &computer, &code).await?)
    }

    async fn decline(&self, computer: String, code: String) -> Result<(), Error> {
        Ok(others::decline(&self.service, &computer, &code).await?)
    }

    async fn access(&self) -> Result<String, Error> {
        json(others::access(&self.service).await?)
    }

    async fn secrets(&self) -> Result<String, Error> {
        json(others::secrets_state(&self.service).await?)
    }

    async fn secrets_replaced(&self, computer: String) -> Result<(), Error> {
        Ok(others::secrets_replaced(&self.service, &computer).await?)
    }

    async fn set_recovery_key(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        words: zbus::OwnedFd,
    ) -> Result<(), Error> {
        self.confirm(bus, &header, "replace your recovery key")
            .await?;
        Ok(others::set_recovery_key(&self.service, words.into()).await?)
    }

    async fn recover(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        words: zbus::OwnedFd,
    ) -> Result<(), Error> {
        let wants = "open your secrets with the recovery key";
        self.confirm(bus, &header, wants).await?;
        Ok(others::recover(&self.service, words.into()).await?)
    }

    async fn set_secret(&self, name: String, value: zbus::OwnedFd) -> Result<(), Error> {
        Ok(others::set_secret(&self.service, &name, value.into()).await?)
    }

    async fn open(&self, source: String, computer: String) -> Result<String, Error> {
        json(others::open(&self.service, &source, &computer).await?)
    }

    async fn open_on(
        &self,
        source: String,
        computer: String,
        build: String,
    ) -> Result<String, Error> {
        json(others::open_on(&self.service, &source, &computer, &build).await?)
    }

    async fn check_build(&self, snapshot: String) -> Result<String, Error> {
        json(others::check_build(&self.service, &snapshot).await?)
    }

    async fn builds_at(&self, repository: String, branch: String) -> Result<String, Error> {
        json(others::builds_at(&self.service, &repository, &branch).await?)
    }

    async fn folder_preview(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        folder: String,
    ) -> Result<String, Error> {
        self.confirm(
            bus,
            &header,
            "read the commit history and file names of a Doma folder",
        )
        .await?;
        json(others::folder_preview::preview(&self.service, folder).await?)
    }

    async fn sources(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        json(others::sources(&self.service, &caller).await?)
    }

    async fn prepare_source(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        snapshot: String,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(others::prepare_source(&self.service, &caller, &snapshot).await?)
    }

    async fn source_preparation(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        json(others::source_preparation(&self.service, &caller).await?)
    }

    async fn use_here(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
        snapshot: String,
        computers: Vec<String>,
    ) -> Result<String, Error> {
        let caller = Caller::new(bus, &header);
        Ok(others::use_here(&self.service, &caller, &snapshot, computers).await?)
    }

    async fn job(&self, id: String) -> Result<String, Error> {
        json(self.service.jobs.get(&id)?)
    }

    async fn cancel(&self, id: String) -> Result<(), Error> {
        Ok(self.service.jobs.cancel(&id)?)
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, keys: Vec<String>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn job_changed(emitter: &SignalEmitter<'_>, job: String) -> zbus::Result<()>;
}

/// Tells the bus what happens, one thing after another. Never ends.
pub async fn speak(
    service: Arc<Service>,
    emitter: SignalEmitter<'static>,
    mut news: UnboundedReceiver<News>,
) {
    while let Some(news) = news.recv().await {
        let told = match news {
            News::Changed(keys) => Interface::changed(&emitter, keys).await,
            News::Status => Interface::status_changed(&emitter).await,
            News::Job(job) => match serde_json::to_string(&job) {
                Ok(job) => Interface::job_changed(&emitter, job).await,
                Err(error) => {
                    tracing::error!("A job can't be written down: {error}");
                    Ok(())
                }
            },
            News::JobLater(id, pause) => {
                let service = Arc::clone(&service);
                tokio::spawn(async move {
                    tokio::time::sleep(pause).await;
                    service.jobs.later(&id);
                });
                Ok(())
            }
        };
        if let Err(error) = told {
            tracing::warn!("A signal can't be sent: {error}");
        }
    }
}
