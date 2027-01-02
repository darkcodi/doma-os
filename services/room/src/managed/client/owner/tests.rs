//! Both sides are unnamed socket pairs. No login, installed programs or
//! actual permission service are needed to test the restricted interface.
use super::*;
use crate::managed::client::changes;
use doma_permissions::Started;
use rustix::process::{PidfdFlags, getpid, pidfd_open};
use zbus::Connection;

const RUN: &str = "run-0123456789abcdef0123456789abcdef";

struct Answers;

#[zbus::interface(name = "os.doma.Permissions1")]
impl Answers {
    fn apps(&self) -> &str {
        r#"[{"app":"other"},{"app":"paint"}]"#
    }
    fn start(&self, request: &str) -> String {
        let request: Start = serde_json::from_str(request).unwrap();
        serde_json::to_string(&Started {
            start: true,
            run: RUN.into(),
            app: App {
                app: request.app,
                decided: true,
                ..App::default()
            },
            ..Started::default()
        })
        .unwrap()
    }
    fn app(&self, app: &str) -> String {
        app.into()
    }
    fn everywhere(&self) -> &str {
        "{}"
    }
    fn ask(&self, run: &str, _request: &str) -> String {
        run.into()
    }
    fn ask_until(&self, _run: &str, _request: &str, limit: u64) -> String {
        limit.to_string()
    }
    fn used(&self, _run: &str, _requests: &str) {}
}

async fn pair(
    interface: impl zbus::object_server::Interface,
) -> Result<(Connection, PermissionsProxy<'static>)> {
    let (server, client) = UnixStream::pair()?;
    let (server, client) = tokio::try_join!(
        Builder::unix_stream(server)
            .p2p()
            .server(Guid::generate())
            .serve_at(PERMISSIONS.path, interface)
            .build(),
        Builder::unix_stream(client).p2p().build()
    )?;
    let proxy = PermissionsProxy::builder(&client)
        .destination(":1.42")
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    Ok((server, proxy))
}

async fn bridge() -> Result<(Connection, Bridge)> {
    let (server, service) = pair(Answers).await?;
    let pid = std::process::id();
    let fd = pidfd_open(getpid(), PidfdFlags::empty())?;
    let pins = (
        ":1.42".try_into()?,
        pid,
        fd.try_clone()?.into(),
        pid,
        fd.into(),
    );
    Ok((
        server,
        Bridge {
            service,
            pins: Some(pins),
            scope: Arc::default(),
            started: false,
            run: None,
        },
    ))
}

const PAINT: &str = r#"{"app":"paint"}"#;

#[test]
fn a_socket_of_our_own_cannot_stand_in_for_a_root_parent_or_service() -> Result<()> {
    let (socket, _peer) = UnixStream::pair()?;
    ensure!(parent(socket.as_fd()).is_err());
    let here = pidfd_open(getpid(), PidfdFlags::empty())?;
    ensure!(installed(&here, std::process::id(), getuid().as_raw(), SERVICE).is_err());
    Ok(())
}

#[tokio::test]
async fn only_one_app_and_one_run_can_cross_the_private_pair() -> Result<()> {
    timeout(LIMIT, async {
        let (_answers, bridge) = bridge().await?;
        let (server, proxy) = pair(bridge).await?;
        let client = proxy.inner().connection();
        ensure!(proxy.apps().await.is_err() && proxy.everywhere().await.is_err());
        let pins: Pins = client
            .call_method(
                None::<&str>,
                PERMISSIONS.path,
                Some(PERMISSIONS.interface),
                "Bind",
                &PAINT,
            )
            .await?
            .body()
            .deserialize()?;
        ensure!(pins.0.as_str() == ":1.42");
        for (pid, handle) in [(pins.1, pins.2), (pins.3, pins.4)] {
            ensure!(pid == std::process::id() && registered_peer(handle.as_fd(), pid)?.is_none());
        }
        let records: Vec<App> = serde_json::from_str(&proxy.apps().await?)?;
        ensure!(records.len() == 1 && records[0].app == "paint");
        ensure!(proxy.ask(RUN, "{}").await.is_err());
        let answer: Started = serde_json::from_str(&proxy.start(PAINT).await?)?;
        ensure!(answer.run == RUN && proxy.start(PAINT).await.is_err());
        ensure!(proxy.app("other").await.is_err() && proxy.app("paint").await? == "paint");
        ensure!(proxy.everywhere().await? == "{}" && proxy.apps().await.is_err());
        ensure!(
            proxy.ask(RUN, "{}").await? == RUN && proxy.ask_until(RUN, "{}", 76).await? == "76"
        );
        proxy.used(RUN, "[]").await?;
        ensure!(proxy.ask("another", "{}").await.is_err());
        ensure!(proxy.ask_until("another", "{}", 76).await.is_err());
        ensure!(proxy.used("another", "[]").await.is_err());
        ensure!(
            proxy.chosen(RUN, "[]").await.is_err() && proxy.change("paint", "[]").await.is_err()
        );
        ensure!(proxy.set_everywhere("{}").await.is_err());
        let mut updates = changes(&proxy).await?;
        server
            .emit_signal(
                None::<&str>,
                PERMISSIONS.path,
                PERMISSIONS.interface,
                "PermissionsChanged",
                &"paint",
            )
            .await?;
        ensure!(updates.next().await.context("missing change")?? == "paint");
        server.close().await?;
        client.closed().await;
        ensure!(proxy.ask(RUN, "{}").await.is_err());
        Ok(())
    })
    .await?
}

#[tokio::test]
async fn files_and_a_substituted_start_are_never_forwarded() -> Result<()> {
    timeout(LIMIT, async {
        let (_answers, mut bridge) = bridge().await?;
        for bad in [
            r#"{"app":"paint","files":["/home/owner"]}"#,
            r#"{"app":"paint","name":"Another app"}"#,
            r#"{"app":"download.paint"}"#,
            r#"{"app":"bad/name"}"#,
        ] {
            ensure!(bridge.bind(bad).is_err());
        }
        bridge.bind(PAINT)?;
        let other = r#"{"app":"other"}"#;
        ensure!(bridge.bind(other).is_err());
        ensure!(bridge.start(other).await.is_err());
        ensure!(bridge.start(PAINT).await.is_err() && bridge.ask(RUN, "{}").await.is_err());
        Ok(())
    })
    .await?
}
