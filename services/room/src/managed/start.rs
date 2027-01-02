//! Start on the trusted session bus, before creating a group. The connection
//! belongs to this launch alone. Closing it ends the permission service's run.
use super::{
    Broker, FirstXdg, Group, LIMIT, Live, PermissionsProxy, Source, Started, check, client::Client,
};
use anyhow::{Context, Result, bail, ensure};
use doma_bus::PERMISSIONS;
use doma_launch_proof::{launch::Verified, registered_peer};
use doma_permissions::Start;
use futures_util::StreamExt;
use std::{
    fs,
    os::fd::{AsFd, AsRawFd, OwnedFd},
    path::Path,
};
use tokio::{io::unix::AsyncFd, sync::Mutex, time::timeout};
use zbus::{Connection, fdo::DBusProxy, names::OwnedUniqueName, proxy::CacheProperties};

mod session;
pub use session::{Outcome, ProfileGuest, XdgProfile};

pub struct Launcher {
    bus: Connection,
    permissions: OwnedUniqueName,
    owner: u32,
    slot: usize,
}

pub struct Opening {
    pub group: Group,
    pub live: Live,
    pub image: Verified,
    pub run: String,
}

enum Service {
    Owner(Box<Client>),
    Fixture,
}

struct Admitted<'a> {
    group: Group,
    live: Live,
    run: String,
    image: &'a Verified,
    first: Option<FirstXdg<'a>>,
}

// Keep the subscription across the gap between Start and supervision.
// The unique destination alone would miss a release without a disconnect.
pub(super) enum Origin {
    Owner(Box<Client>),
    Direct {
        names: Mutex<Option<Box<zbus::proxy::OwnerChangedStream<'static>>>>,
        process: AsyncFd<OwnedFd>,
    },
}

impl Origin {
    pub(super) async fn lost(&self) {
        let (names, process) = match self {
            Self::Owner(client) => return client.lost().await,
            Self::Direct { names, process } => (names, process),
        };
        let mut names = names.lock().await;
        let Some(stream) = names.as_mut() else { return };
        tokio::select! {
            _ = stream.next() => (),
            _ = process.readable() => (),
        }
        *names = None;
    }
}

impl Launcher {
    /// The private guest driver supplies its own dedicated connection.
    pub fn new(bus: Connection, permissions: OwnedUniqueName, owner: u32, slot: usize) -> Self {
        Self {
            bus,
            permissions,
            owner,
            slot,
        }
    }

    async fn for_owner(
        app: &str,
        image: &Verified,
        owner: u32,
        gid: u32,
        slot: usize,
    ) -> Result<(Self, Service, OwnedFd)> {
        let (client, bus, name, portal) = Client::open(&request(app, image)?, owner, gid).await?;
        Ok((
            Self::new(bus, name, owner, slot),
            Service::Owner(Box::new(client)),
            portal,
        ))
    }

    /// The same owner client and installed service checks, for the fixed
    /// verified worker of the disposable driver alone.
    pub async fn open_owner_guest(
        digest: &str,
        owner: u32,
        gid: u32,
        slot: usize,
    ) -> Result<Option<(Opening, OwnedFd)>> {
        let app = format!("proof.{digest}");
        let image = Self::guest_image(&app, digest)?;
        let (launcher, service, portal) = Self::for_owner(&app, &image, owner, gid, slot).await?;
        Ok(launcher
            .open(&app, image, service)
            .await?
            .map(|open| (open, portal)))
    }

    /// The private guest runs the real service inside its test driver. Only
    /// its fixed verified worker can use that fixture in place of the guard.
    pub async fn open_guest(self, digest: &str) -> Result<Option<Opening>> {
        let app = format!("proof.{digest}");
        let image = Self::guest_image(&app, digest)?;
        self.open(&app, image, Service::Fixture).await
    }

    fn check_guest_driver() -> Result<()> {
        ensure!(
            rustix::process::geteuid().is_root()
                && std::env::var("DOMA_TEST_VM").as_deref() == Ok("yes")
                && std::env::current_exe()? == Path::new("/opt/proof/doma-room")
        );
        Ok(())
    }

    fn guest_image(app: &str, digest: &str) -> Result<Verified> {
        Self::check_guest_driver()?;
        Ok(Verified::open(
            app,
            Path::new("/opt/proof/managed"),
            digest,
        )?)
    }

    async fn open(self, app: &str, image: Verified, service: Service) -> Result<Option<Opening>> {
        let Some(Admitted {
            group, live, run, ..
        }) = self.admit(app, &image, service, false).await?
        else {
            return Ok(None);
        };
        Ok(Some(Opening {
            group,
            live,
            image,
            run,
        }))
    }

    async fn admit<'a>(
        self,
        app: &str,
        image: &'a Verified,
        service: Service,
        first: bool,
    ) -> Result<Option<Admitted<'a>>> {
        ensure!(self.owner != 0 && self.owner != u32::MAX);
        let request = request(app, image)?;
        let Some((start, proxy, origin, first)) = self
            .ask(&request, service, async |proxy| {
                if first {
                    Ok(Some(FirstXdg::before_start(proxy, app, image).await?))
                } else {
                    Ok(None)
                }
            })
            .await?
        else {
            return Ok(None);
        };
        let run = start.run.clone();
        let group = Group::create(self.slot, &start.app, self.owner)?;
        let mut live = Live::new(group.identity(), proxy, start)?;
        live.origin = Some(origin);
        Ok(Some(Admitted {
            group,
            live,
            run,
            image,
            first,
        }))
    }

    async fn current(&self) -> Result<()> {
        let daemon = DBusProxy::new(&self.bus).await?;
        ensure!(daemon.get_name_owner(PERMISSIONS.bus.try_into()?).await? == self.permissions);
        Ok(())
    }

    async fn pin(&self, service: Service) -> Result<(PermissionsProxy<'static>, Origin)> {
        let proxy = PermissionsProxy::builder(&self.bus)
            .destination(self.permissions.clone())
            .cache_properties(CacheProperties::No)
            .build()
            .await?;
        if let Service::Owner(client) = service {
            ensure!(!self.bus.is_bus());
            return Ok((proxy, Origin::Owner(client)));
        }
        ensure!(self.bus.is_bus());
        let named = PermissionsProxy::builder(&self.bus)
            .cache_properties(CacheProperties::No)
            .build()
            .await?;
        let names = named.inner().receive_owner_changed().await?;
        self.current().await?;
        let daemon = DBusProxy::new(&self.bus).await?;
        let known = daemon
            .get_connection_credentials(self.permissions.inner().to_owned().into())
            .await?;
        let pid = known.process_id().context("Missing service PID")?;
        let uid = known.unix_user_id().context("Missing service UID")?;
        let peer = OwnedFd::from(known.into_process_fd().context("Missing service pidfd")?);
        ensure!(pid == std::process::id() && uid == rustix::process::geteuid().as_raw());
        ensure!(registered_peer(peer.as_fd(), pid)?.is_none());
        // SAFETY: AsyncFd takes sole ownership of the original process handle.
        let process = unsafe { AsyncFd::register(peer)? };
        Ok((
            proxy,
            Origin::Direct {
                names: Mutex::new(Some(Box::new(names))),
                process,
            },
        ))
    }

    async fn ask<T>(
        &self,
        request: &Start,
        service: Service,
        before_start: impl AsyncFnOnce(&PermissionsProxy<'static>) -> Result<T>,
    ) -> Result<Option<(Started, PermissionsProxy<'static>, Origin, T)>> {
        let (proxy, origin) = timeout(LIMIT, self.pin(service)).await??;
        let (reply, first) = tokio::select! {
            biased;
            _ = origin.lost() => bail!("The permission service changed."),
            result = async {
                // Start itself writes a record. Check on the authenticated
                // connection before asking, even for an undecided app.
                let first = before_start(&proxy).await?;
                // The first-start window waits for a person. Only bus checks
                // have a short deadline, just as during the supervised run.
                let answer = proxy.start(&serde_json::to_string(request)?).await?;
                if self.bus.is_bus() {
                    timeout(LIMIT, self.current()).await??;
                }
                Ok::<_, anyhow::Error>((accepted(&request.app, &answer)?, first))
            } => result?,
        };
        Ok(reply.map(|start| (start, proxy, origin, first)))
    }
}

fn request(app: &str, image: &Verified) -> Result<Start> {
    let file = image.for_app(app)?;
    ensure!(Source::of(app) == Source::Nixpkgs);
    // Only this output and this exact desktop file were proved by the guard.
    let exe = fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    let browser = if let Some(output) = crate::store::item(&exe) {
        let entry = output
            .join("share/applications")
            .join(format!("{app}.desktop"));
        ensure!(doma_launch_proof::protected(&entry)?.is_file());
        crate::run::web_browser(&fs::read_to_string(entry)?)
    } else {
        false
    };
    Ok(Start {
        app: app.into(),
        source: Source::Nixpkgs,
        at_first: crate::run::nix_at_first(browser),
        ..Start::default()
    })
}

pub(super) fn accepted(app: &str, text: &str) -> Result<Option<Started>> {
    let reply: Started = serde_json::from_str(text)?;
    // The wire types default missing fields for older rooms. Missing answers
    // cannot stand in for an explicit Cancel or a managed launch.
    let fields: serde_json::Value = serde_json::from_str(text)?;
    ensure!(
        fields["start"].is_boolean()
            && fields["run"].is_string()
            && fields["app"]["source"].is_string()
            && fields["app"]["everything"].is_boolean()
            && fields["app"]["files"].is_array()
            && fields["app"]["levels"].is_object()
            && fields["everywhere"]["closed-folders"].is_array()
            && fields["everywhere"]["camera-off"].is_boolean()
            && fields["everywhere"]["microphone-off"].is_boolean()
    );
    ensure!(reply.app.app == app && reply.app.source == Source::Nixpkgs);
    if !reply.start {
        ensure!(reply.run.is_empty());
        return Ok(None);
    }
    check(app, &reply.app)?;
    ensure!(
        reply
            .run
            .strip_prefix("run-")
            .is_some_and(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
    );
    Ok(Some(reply))
}

#[cfg(test)]
#[path = "../../../../crates/fakes/tests/common/ends.rs"]
mod ends;

#[cfg(test)]
mod tests {
    use super::*;
    use doma_permissions::{App, FileRule, May};
    use tokio::sync::{mpsc, oneshot};

    fn reply() -> Started {
        Started {
            start: true,
            run: format!("run-{}", "a".repeat(32)),
            app: App {
                app: "one".into(),
                decided: true,
                ..App::default()
            },
            ..Started::default()
        }
    }

    #[test]
    fn ordinary_callers_cannot_select_either_profile_guest() {
        assert!(ProfileGuest::calculator().is_err());
        assert!(ProfileGuest::worker(&"a".repeat(64), XdgProfile::Existing).is_err());
    }

    #[test]
    fn only_an_explicit_answer_for_the_verified_app_can_start() -> Result<()> {
        let read = |answer: &Started| accepted("one", &serde_json::to_string(answer)?);
        ensure!(read(&reply())? == Some(reply()));
        let mut cancel = reply();
        cancel.start = false;
        ensure!(read(&cancel).is_err());
        cancel.run.clear();
        ensure!(read(&cancel)?.is_none());
        for text in ["{", "{}", r#"{"start":true,"run":"bad"}"#] {
            ensure!(accepted("one", text).is_err());
        }
        let mut broken = serde_json::to_value(reply())?;
        broken.as_object_mut().unwrap().remove("everywhere");
        ensure!(accepted("one", &broken.to_string()).is_err());
        for error in [
            "wrong ID",
            "wrong source",
            "undecided",
            "legacy",
            "old",
            "empty",
            "run",
        ] {
            let mut bad = reply();
            match error {
                "wrong ID" => bad.app.app = "two".into(),
                "wrong source" => bad.app.source = Source::Flathub,
                "undecided" => bad.app.decided = false,
                "legacy" => bad.app.everything = true,
                "old" => bad.app.from_before = Some(false),
                "empty" => bad.app.files.push(FileRule {
                    path: "~/private".into(),
                    may: May::EmptyFolder,
                    is_folder: true,
                    last_used: None,
                    until_closed: false,
                }),
                _ => bad.run = "not a run".into(),
            }
            ensure!(read(&bad).is_err(), "{error}");
        }
        Ok(())
    }

    struct Waiting(mpsc::Sender<(String, oneshot::Sender<()>)>);

    #[zbus::interface(name = "os.doma.Permissions1")]
    impl Waiting {
        async fn start(&self, start: String) -> String {
            let (send, answer) = oneshot::channel();
            self.0.send((start, send)).await.unwrap();
            let _ = answer.await;
            serde_json::to_string(&reply()).unwrap()
        }
    }

    fn bus(root: &Path) -> Result<ends::Bus> {
        let config = root.join("bus.conf");
        fs::write(
            &config,
            format!(
                r#"<busconfig>
            <type>session</type><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth>
            <policy context="default"><allow send_destination="*" eavesdrop="true"/>
            <allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
                root.display()
            ),
        )?;
        Ok(ends::Bus::start(&config, |_| {}))
    }

    struct Records {
        answers: std::collections::VecDeque<&'static str>,
        calls: mpsc::UnboundedSender<(&'static str, String)>,
    }

    #[zbus::interface(name = "os.doma.Permissions1")]
    impl Records {
        fn apps(&mut self, #[zbus(header)] header: zbus::message::Header<'_>) -> String {
            self.calls
                .send(("Apps", header.sender().unwrap().to_string()))
                .unwrap();
            self.answers.pop_front().unwrap().into()
        }

        fn start(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            _request: String,
        ) -> String {
            self.calls
                .send(("Start", header.sender().unwrap().to_string()))
                .unwrap();
            serde_json::to_string(&reply()).unwrap()
        }
    }

    #[tokio::test]
    async fn earlier_or_broken_records_stop_the_open_before_start_on_the_same_connection()
    -> Result<()> {
        let root = tempfile::tempdir()?;
        let bus = bus(root.path())?;
        let connect = || zbus::connection::Builder::address(bus.address.as_str()).build();
        let server = connect().await?;
        let (calls, mut log) = mpsc::unbounded_channel();
        let answers = [
            r#"[{"app":"other"}]"#,
            r#"[{"app":"one"}]"#,
            "[{}]",
            "broken",
        ]
        .into();
        server
            .object_server()
            .at(PERMISSIONS.path, Records { answers, calls })
            .await?;
        server.request_name(PERMISSIONS.bus).await?;
        let client = connect().await?;
        let caller = client.unique_name().unwrap().to_string();
        let launcher = Launcher::new(client, server.unique_name().unwrap().to_owned(), 65534, 1);
        let wanted = Start {
            app: "one".into(),
            ..Start::default()
        };
        let attempt = || {
            launcher.ask(&wanted, Service::Fixture, async |proxy| {
                crate::managed::launch::no_record(proxy, &wanted.app).await
            })
        };
        ensure!(attempt().await?.is_some());
        for method in ["Apps", "Start"] {
            ensure!(log.try_recv()? == (method, caller.clone()));
        }
        for _ in 0..3 {
            ensure!(attempt().await.is_err());
            ensure!(log.try_recv()? == ("Apps", caller.clone()) && log.is_empty());
        }
        Ok(())
    }

    #[tokio::test]
    async fn replacing_the_service_during_or_after_start_loses_the_run() -> Result<()> {
        let root = tempfile::tempdir()?;
        let bus = bus(root.path())?;
        let connect = || zbus::connection::Builder::address(bus.address.as_str()).build();
        let (send, mut calls) = mpsc::channel(1);
        let server = connect().await?;
        server
            .object_server()
            .at(PERMISSIONS.path, Waiting(send))
            .await?;
        server.request_name(PERMISSIONS.bus).await?;
        let next = connect().await?;
        let client = connect().await?;
        let launch = |owner: &Connection| {
            Launcher::new(
                client.clone(),
                owner.unique_name().unwrap().to_owned(),
                65534,
                1,
            )
        };
        ensure!(launch(&next).pin(Service::Fixture).await.is_err());
        let launcher = launch(&server);
        let wanted = Start {
            app: "one".into(),
            ..Start::default()
        };
        let switch = async || -> Result<()> {
            server.release_name(PERMISSIONS.bus).await?;
            next.request_name(PERMISSIONS.bus).await?;
            Ok(())
        };
        for during in [true, false] {
            let attempt = launcher.ask(&wanted, Service::Fixture, async |_| Ok(()));
            let respond = async {
                let (request, send) = calls.recv().await.context("No Start")?;
                ensure!(serde_json::from_str::<Start>(&request)? == wanted);
                if during {
                    switch().await?;
                }
                let _ = send.send(());
                Ok::<_, anyhow::Error>(())
            };
            let (result, sent) = timeout(LIMIT, async { tokio::join!(attempt, respond) }).await?;
            sent?;
            if during {
                ensure!(result.is_err());
                next.release_name(PERMISSIONS.bus).await?;
                server.request_name(PERMISSIONS.bus).await?;
            } else {
                let (started, proxy, origin, _) = result?.context("No run")?;
                ensure!(
                    started == reply()
                        && proxy.inner().connection().unique_name() == client.unique_name()
                );
                ensure!(
                    proxy.inner().destination().as_str() == server.unique_name().unwrap().as_str()
                );
                switch().await?;
                timeout(LIMIT, origin.lost()).await?;
            }
        }
        Ok(())
    }
}
