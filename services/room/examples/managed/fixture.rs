//! The real service on a private message bus. The main workers and the
//! first profile call Start over the bus on dedicated connections.
#[path = "../../../../crates/fakes/tests/common/ends.rs"]
mod ends;

use anyhow::{Context, Result, ensure};
use doma_bus::{ASK, PERMISSIONS, PermissionsProxy};
use doma_launch_proof::Identity;
use doma_permission_service::{
    bus::Interface,
    places::Places,
    service::{Pace, Service},
};
use doma_permissions::{Change, FileRule, FirstStart, Kind, Level, May, Source, Start, Started};
use doma_room::managed::{Launcher, Live, Opening};
use std::{fs, path::Path, sync::Arc};

pub struct Fixture {
    pub service: Arc<Service>,
    client: zbus::Connection,
    bus: ends::Bus,
}

pub fn bus_config(root: &Path) -> Result<std::path::PathBuf> {
    let config = root.join("bus.conf");
    fs::write(
        &config,
        format!(
            r#"<busconfig>
          <type>session</type><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth>
          <policy context="default"><allow send_destination="*" eavesdrop="true"/>
          <allow eavesdrop="true"/><allow own="*"/></policy>
        </busconfig>"#,
            root.display()
        ),
    )?;
    Ok(config)
}

impl Fixture {
    pub async fn new(root: &Path) -> Result<Self> {
        let bus = ends::Bus::start(&bus_config(root)?, |_| {});
        let connect = || zbus::connection::Builder::address(bus.address.as_str()).build();
        let server = connect().await?;
        let client = connect().await?;
        let places = Places {
            home: root.join("home"),
            state: root.join("state"),
            runtime: None,
            programs: root.join("bin"),
            systems: Vec::new(),
            data: Vec::new(),
        };
        let service = Service::new(places, Pace::default(), server.clone()).await?;
        server
            .object_server()
            .at(
                PERMISSIONS.path,
                Interface {
                    service: service.clone(),
                },
            )
            .await?;
        server.request_name(PERMISSIONS.bus).await?;
        service.begin();
        Ok(Self {
            service,
            client,
            bus,
        })
    }

    pub async fn launcher(root: &Path) -> Result<Self> {
        fs::create_dir(root.join("bin"))?;
        std::os::unix::fs::symlink(super::kernel::LAUNCHER, root.join("bin/doma-room"))?;
        Self::new(root).await
    }

    pub async fn first_window(&self, app: &str, cancel_once: bool, internet: Level) -> Result<()> {
        let window = FirstWindow {
            app: app.into(),
            start: !cancel_once,
            internet,
        };
        ensure!(
            self.client
                .object_server()
                .at(ASK.path, window)
                .await?
                .is_none()
        );
        self.client.request_name(ASK.bus).await?;
        Ok(())
    }

    pub async fn close_first_window(&self) -> Result<()> {
        self.client
            .object_server()
            .remove::<FirstWindow, _>(ASK.path)
            .await?;
        self.client.release_name(ASK.bus).await?;
        Ok(())
    }

    pub async fn connection(&self, slot: usize) -> Result<(Launcher, PermissionsProxy<'static>)> {
        let service = self.service.bus.unique_name().unwrap().to_owned();
        let client = zbus::connection::Builder::address(self.bus.address.as_str())
            .build()
            .await?;
        let proxy = PermissionsProxy::builder(&client)
            .destination(service.clone())
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
            .await?;
        Ok((
            Launcher::new(client, service, super::kernel::OWNER, slot),
            proxy,
        ))
    }

    pub async fn open(&self, digest: &str) -> Result<(Opening, PermissionsProxy<'static>)> {
        self.first_window(&format!("proof.{digest}"), true, Level::Yes)
            .await?;
        let attempt = async || -> Result<_> {
            let (launcher, proxy) = self.connection(1).await?;
            Ok((launcher.open_guest(digest).await?, proxy))
        };
        ensure!(attempt().await?.0.is_none());
        let (opening, proxy) = attempt().await?;
        self.close_first_window().await?;
        let opening = opening.context("The second first-start answer was Start")?;
        // Only the connection that called Start may act for this run.
        ensure!(self.choose(&opening.run).await.is_err());
        println!(
            "Authenticated Start respected Cancel, then admitted the verified worker. A second connection could not act for it."
        );
        Ok((opening, proxy))
    }

    pub async fn start(&self, name: &str, internet: Level) -> Result<Started> {
        let levels = Kind::ALL.map(|kind| Change::Level {
            kind,
            level: if kind == Kind::Internet {
                internet
            } else {
                Level::No
            },
        });
        self.service.change(name, &[Change::AllowListed])?;
        self.service.change(name, &levels)?;
        self.reopen(name).await
    }

    pub async fn reopen(&self, name: &str) -> Result<Started> {
        let start = Start {
            app: name.into(),
            ..Start::default()
        };
        Ok(self
            .service
            .start(self.client.unique_name().unwrap(), None, start)
            .await?)
    }

    pub fn remember_project(&self, app: &str) -> Result<()> {
        self.service.change(
            app,
            &[Change::File {
                file: FileRule {
                    path: "~/saved".into(),
                    may: May::Read,
                    is_folder: true,
                    last_used: None,
                    until_closed: false,
                },
            }],
        )?;
        Ok(())
    }

    pub async fn live(&self, who: &Identity, start: Started) -> Result<Live> {
        Live::new(who, self.proxy().await?, start)
    }

    pub async fn proxy(&self) -> Result<PermissionsProxy<'static>> {
        Ok(PermissionsProxy::new(&self.client).await?)
    }

    pub async fn choose(&self, run: &str) -> Result<()> {
        Self::choose_on(&self.proxy().await?, run).await
    }

    pub async fn choose_on(service: &PermissionsProxy<'_>, run: &str) -> Result<()> {
        let rules = [FileRule {
            path: "~/work".into(),
            may: May::ReadAndChange,
            is_folder: true,
            last_used: None,
            until_closed: false,
        }];
        service.chosen(run, &serde_json::to_string(&rules)?).await?;
        Ok(())
    }

    pub fn revoke(&self, app: &str) -> Result<()> {
        self.service.change(
            app,
            &[Change::Level {
                kind: Kind::Internet,
                level: Level::No,
            }],
        )?;
        Ok(())
    }
}

// After a Cancel, the next open of the same app still needs the window.
struct FirstWindow {
    app: String,
    start: bool,
    internet: Level,
}

#[zbus::interface(name = "os.doma.Ask1")]
impl FirstWindow {
    fn first_start(&mut self, first: String) -> zbus::fdo::Result<String> {
        let wrong = || zbus::fdo::Error::Failed("Unexpected first-start window.".into());
        let mut answer: FirstStart = serde_json::from_str(&first).map_err(|_| wrong())?;
        if answer.app != self.app
            || answer.source != Source::Nixpkgs
            || answer.start
            || !Kind::ALL
                .into_iter()
                .all(|kind| answer.levels.get(&kind) == Some(&kind.at_first()))
        {
            return Err(wrong());
        }
        answer.start = self.start;
        self.start = true;
        answer
            .levels
            .values_mut()
            .for_each(|level| *level = Level::No);
        answer.levels.insert(Kind::Internet, self.internet);
        serde_json::to_string(&answer).map_err(|_| wrong())
    }
}

// The guest has a real permission service. Stand in only for its window.
type Click = tokio::sync::oneshot::Sender<doma_permissions::Answer>;
struct Window(tokio::sync::mpsc::Sender<(doma_permissions::Question, Click)>);

#[zbus::interface(name = "os.doma.Ask1")]
impl Window {
    async fn ask(&self, question: String) -> zbus::fdo::Result<String> {
        let gone = || zbus::fdo::Error::Failed("The file question ended.".into());
        let question = serde_json::from_str(&question).map_err(|_| gone())?;
        let (click, clicked) = tokio::sync::oneshot::channel();
        self.0.send((question, click)).await.map_err(|_| gone())?;
        serde_json::to_string(&clicked.await.map_err(|_| gone())?).map_err(|_| gone())
    }
}

impl Fixture {
    pub async fn reads(
        &self,
        app: &str,
        line: &tokio::net::UnixDatagram,
        picker: impl Future<Output = Result<()>>,
    ) -> Result<()> {
        use doma_permissions::{Answer, Request};

        let (send, mut questions) = tokio::sync::mpsc::channel(1);
        self.client
            .object_server()
            .at(ASK.path, Window(send))
            .await?;
        self.client.request_name(ASK.bus).await?;
        let check = async {
            let mut picker = Some(picker);
            for (leaf, allow) in [("poem", true), ("letter", false)] {
                let (question, click) = questions.recv().await.context("Missing file question")?;
                ensure!(
                    question.app == app
                        && question.request
                            == Request::File {
                                path: format!("~/Inbox/{leaf}"),
                                is_folder: false,
                                change: false,
                            },
                    "Unexpected question: {question:?}"
                );
                if allow {
                    // This other open must finish before the first answer.
                    let other = self.service.places.home.join("Inbox/letter");
                    ensure!(tokio::fs::read(other).await? == b"letter");
                } else {
                    // Keep the second question open through a real picker grant.
                    picker.take().unwrap().await?;
                }
                click
                    .send(Answer {
                        allow,
                        once: true,
                        ..Answer::default()
                    })
                    .map_err(|_| anyhow::anyhow!("The file question expired."))?;
            }
            super::kernel::expect(line, b'q').await
        };
        tokio::select! {
            _ = self.service.clone().conduct() => anyhow::bail!("The question service ended."),
            result = check => result,
        }
    }
}
