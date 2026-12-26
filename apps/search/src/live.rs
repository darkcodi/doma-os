//! The real desktop around Search.

use crate::app::{Around, Msg};
use crate::apps::{Offer, Picture};
use crate::files::{Files, Limits};
use crate::installed::{Installed, Places};
use crate::model::{Effect, Input};
use crate::outside::{Application, Services};
use doma_toolkit::{Cx, Sender};
use doma_updates::Catalog;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::OnceCell;

/// Files, installed apps, the catalog and Doma's services.
pub struct Live {
    home: Option<PathBuf>,
    files: Option<Files>,
    installed: Option<Installed>,
    services: Arc<OnceCell<Services>>,
    sender: Option<Sender<Msg>>,
}

impl Live {
    pub fn new() -> Live {
        Live {
            home: std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|home| home.is_absolute()),
            files: None,
            installed: None,
            services: Arc::default(),
            sender: None,
        }
    }

    fn index(&mut self) {
        let (Some(home), Some(sender)) = (self.home.clone(), self.sender.clone()) else {
            return;
        };
        let tell = move |found| sender.send(Msg::In(Input::Files(found)));
        self.files = Files::start(home, Limits::default(), tell)
            .inspect_err(|e| tracing::error!("Search can't look through your files: {e}"))
            .ok();
    }
}

impl Default for Live {
    fn default() -> Self {
        Live::new()
    }
}

impl Around for Live {
    fn begin(&mut self, cx: &mut Cx<Msg>) {
        self.sender = Some(cx.sender());
        self.index();

        let sender = cx.sender();
        let places = Places::from_environment(|name| std::env::var_os(name));
        self.installed = Installed::start(places, move |apps| {
            sender.send(Msg::In(Input::Apps(apps)));
        })
        .inspect_err(|e| tracing::error!("Search can't follow the installed apps: {e}"))
        .ok();

        if let Some(home) = self.home.clone() {
            cx.work(move || Msg::In(Input::Offers(offers(&home))));
        }

        let services = Arc::clone(&self.services);
        cx.listen(move |sender| async move {
            let application = Application::new({
                let sender = sender.clone();
                move |typed: Option<String>| {
                    sender.send(Msg::In(typed.map_or(Input::Toggle, Input::Begin)));
                }
            });
            let follow = async {
                let services = services.get_or_try_init(Services::connect).await?;
                services.serve(application).await?;
                let tell = move |input| {
                    sender.send(Msg::In(input));
                    true
                };
                services.clone().follow(tell).await
            };
            if let Err(e) = follow.await {
                tracing::error!("Search runs without Doma's services: {e}");
            }
        });
    }

    fn files(&mut self, effect: Effect, _: &mut Cx<Msg>) {
        match effect {
            Effect::Index(true) => self.index(),
            Effect::Index(false) => self.files = None,
            Effect::Opened => {
                if let Some(files) = &self.files {
                    files.opened();
                }
            }
            Effect::Closed => {
                if let Some(files) = &self.files {
                    files.closed();
                }
            }
            Effect::AskFiles {
                request,
                query,
                chosen,
            } => {
                if let Some(files) = &self.files {
                    files.ask(request, query, chosen);
                }
            }
            _ => {}
        }
    }

    fn open(
        &mut self,
        app: String,
        files: Vec<String>,
        token: String,
        name: String,
        cx: &mut Cx<Msg>,
    ) {
        let services = Arc::clone(&self.services);
        cx.spawn(async move {
            match services.get_or_try_init(Services::connect).await {
                Ok(services) => services
                    .open(&app, &files, &token, name)
                    .await
                    .map_or(Msg::Done, Msg::In),
                Err(e) => {
                    tracing::error!("{name} can't be opened without the message bus: {e}");
                    Msg::Done
                }
            }
        });
    }

    fn notify(&mut self, title: String, text: String, cx: &mut Cx<Msg>) {
        let services = Arc::clone(&self.services);
        cx.spawn(async move {
            if let Some(services) = services.get() {
                services.notify(&title, &text).await;
            }
            Msg::Done
        });
    }
}

/// The best-known apps in the catalog. Software has all the others.
fn offers(home: &Path) -> Vec<Offer> {
    let shipped = doma_beside::build().unwrap_or_default().join("share/doma");
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|cache| cache.is_absolute())
        .unwrap_or_else(|| home.join(".cache"));
    let catalog = match Catalog::newest(&shipped, &cache.join("doma")) {
        Ok(catalog) => catalog,
        Err(e) => {
            tracing::info!("Search can't name apps to install: {e}");
            return Vec::new();
        }
    };
    let apps = catalog.well_known().filter(|at| catalog.is_offered(*at));
    apps.filter_map(|at| catalog.app(at))
        .filter(|app| app.has_window != Some(false))
        .map(|app| Offer {
            picture: match (app.icon, app.picture) {
                (Some(icon), _) if doma_look::icon_names().any(|name| name == icon) => {
                    Picture::Look(icon)
                }
                (_, Some(file)) => Picture::File(file),
                _ => Picture::look("app"),
            },
            app: app.name,
            name: app.title,
            summary: app.summary,
        })
        .collect()
}
