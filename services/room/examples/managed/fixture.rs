//! The real service on a private message bus. Only the fixture calls Start
//! and changes the answers in-process. No installed program or session.
#[path = "../../../../crates/fakes/tests/common/ends.rs"]
mod ends;

use anyhow::Result;
use doma_bus::{PERMISSIONS, PermissionsProxy};
use doma_launch_proof::Identity;
use doma_permission_service::{
    bus::Interface,
    places::Places,
    service::{Pace, Service},
};
use doma_permissions::{Change, FileRule, Kind, Level, May, Start, Started};
use doma_room::managed::Live;
use std::{fs, path::Path, sync::Arc};

pub struct Fixture {
    pub service: Arc<Service>,
    client: zbus::Connection,
    _bus: ends::Bus,
}

impl Fixture {
    pub async fn new(root: &Path) -> Result<Self> {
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
        let bus = ends::Bus::start(&config, |_| {});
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
            _bus: bus,
        })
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

    pub async fn live(&self, who: &Identity, start: Started) -> Result<Live> {
        Live::new(who, self.proxy().await?, start)
    }

    pub async fn proxy(&self) -> Result<PermissionsProxy<'static>> {
        Ok(PermissionsProxy::new(&self.client).await?)
    }

    pub async fn choose(&self, run: &str) -> Result<()> {
        let rules = [FileRule {
            path: "~/work".into(),
            may: May::ReadAndChange,
            is_folder: true,
            last_used: None,
            until_closed: false,
        }];
        self.proxy()
            .await?
            .chosen(run, &serde_json::to_string(&rules)?)
            .await?;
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
