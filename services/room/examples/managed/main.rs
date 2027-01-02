//! Only a disposable test environment. See docs/PERMISSIONS_WITHOUT_ROOMS.md.
mod builds;
mod capture;
#[cfg(feature = "cargo-proof")]
mod cargo;
#[cfg(feature = "downloaded-proof")]
mod claude;
mod display;
mod firefox;
mod fixture;
mod galculator;
mod kernel;
mod lifetime;
#[path = "../../../../crates/launch-proof/src/launch/mounts.rs"]
mod mounts;
#[cfg(feature = "nested-proof")]
mod nested;
mod owner_bus;
mod profile;
#[cfg(feature = "push-proof")]
mod push;
mod sign_in;
#[path = "../../../../crates/launch-proof/src/launch/display/tests/window.rs"]
mod window;
mod worker;

use anyhow::{Result, ensure};
use doma_permissions::Level;
use doma_room::managed::End;
use fixture::Fixture;
use std::time::Duration;
use tokio::time::timeout;

const PAIR_LIMIT: Duration = Duration::from_secs(10);

// Even the minimal guest checks profiles and paste before both sign-in pairs.
// Leave ten seconds of the VM's fifty for boot and shutdown.
const GUEST_LIMIT: Duration = Duration::from_secs(40);

fn main() -> Result<()> {
    doma_launch_proof::group::watch_group();
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--owner-client")) {
        std::process::exit(doma_room::managed::owner_client());
    }
    if std::env::args().skip(1).eq(["--owner-ready"]) {
        return owner_bus::ready();
    }
    if std::env::args_os().skip(1).eq([lifetime::MODE]) {
        return lifetime::launcher();
    }
    use rustix::thread::{UnshareFlags, unshare_unsafe};
    if let [mode, source, app] = std::env::args().skip(1).collect::<Vec<_>>().as_slice()
        && mode == "--capture-worker"
        && rustix::process::geteuid().as_raw() == kernel::OWNER
    {
        return capture::worker(source, app);
    }
    #[cfg(feature = "nested-proof")]
    if std::env::args().skip(1).eq(["--nested-worker"])
        && rustix::process::geteuid().as_raw() == nested::OWNER
    {
        return nested::worker();
    }
    if let [mode] = std::env::args().skip(1).collect::<Vec<_>>().as_slice()
        && matches!(mode.as_str(), "--copy" | "--copy-twice" | "--paste")
    {
        return display::other(mode);
    }
    #[cfg(feature = "downloaded-proof")]
    if let [mode, uid, gid, name, version] = std::env::args().skip(1).collect::<Vec<_>>().as_slice()
        && mode == "--read-package"
    {
        return doma_room::managed::read_package(uid.parse()?, gid.parse()?, name, version);
    }
    if let [mode, grep, denied, record, profile] =
        std::env::args().skip(1).collect::<Vec<_>>().as_slice()
        && (mode == "--worker" || cfg!(feature = "cargo-proof") && mode == "--cargo-worker")
        && rustix::process::geteuid().as_raw() == kernel::OWNER
    {
        return worker::run(grep, denied, record, profile, mode == "--cargo-worker");
    }
    if let [mode, app, visit] = std::env::args().skip(1).collect::<Vec<_>>().as_slice()
        && mode == "--profile-worker"
        && rustix::process::geteuid().as_raw() == kernel::OWNER
    {
        return profile::first::worker(app, visit);
    }
    if let [mode, role, caller] = std::env::args().skip(1).collect::<Vec<_>>().as_slice()
        && mode == "--return"
        && rustix::process::geteuid().as_raw() == kernel::OWNER
    {
        return sign_in::worker(role, caller);
    }
    if rustix::process::geteuid().as_raw() == kernel::OWNER
        && let [mode, slot, app] = std::env::args().skip(1).collect::<Vec<_>>().as_slice()
        && mode == "--firefox-caller"
    {
        return firefox::caller(slot.parse()?, app);
    }
    if rustix::process::geteuid().as_raw() == firefox::USER
        && let [link] = std::env::args().skip(1).collect::<Vec<_>>().as_slice()
        && link.starts_with("claude://auth?")
    {
        return firefox::handler(link);
    }
    let galculator = std::env::args().skip(1).eq(["--isolated", "--galculator"]);
    let firefox = std::env::args().skip(1).eq(["--isolated", "--firefox"]);
    let owner_bus = std::env::args().skip(1).eq(["--isolated", "--owner-bus"]);
    let capture = std::env::args().skip(1).eq(["--isolated", "--capture"]);
    let signed = cfg!(feature = "downloaded-proof")
        && std::env::args().skip(1).eq(["--isolated", "--claude"]);
    let push =
        cfg!(feature = "push-proof") && std::env::args().skip(1).eq(["--isolated", "--push"]);
    let cargo = push
        || cfg!(feature = "cargo-proof") && std::env::args().skip(1).eq(["--isolated", "--cargo"]);
    ensure!(
        std::env::var("DOMA_TEST_VM").as_deref() == Ok("yes")
            && (signed
                || owner_bus
                || galculator
                || capture
                || firefox
                || cargo
                || std::env::args().skip(1).eq(["--isolated"]))
            && rustix::process::geteuid().is_root(),
        "Run only in an isolated privileged fixture."
    );
    let workers = std::env::current_exe()? == std::path::Path::new(kernel::LAUNCHER);
    if workers && !owner_bus {
        // Only the driver's launcher inherits its already isolated network.
        let parent = rustix::process::getppid().unwrap();
        ensure!(
            !signed
                && !capture
                && !firefox
                && std::fs::read_link(format!("/proc/{parent}/exe"))?
                    == std::path::Path::new("/opt/proof/managed")
        );
    } else {
        // SAFETY: single threaded, before starting the runtime or changing any rules.
        unsafe {
            unshare_unsafe(UnshareFlags::NEWNET)?;
        }
    }
    let _settings = (!workers && !signed && !capture && !firefox && !galculator)
        .then(builds::settings)
        .transpose()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    // The dispatcher lives throughout the check. Keep its size independent
    // of the largest optional guest compiled into this binary.
    tokio::task::LocalSet::new().block_on(&runtime, async {
        if owner_bus {
            ensure!(workers);
            return timeout(Duration::from_secs(20), Box::pin(owner_bus::prove())).await?;
        }
        if galculator {
            if workers {
                return timeout(Duration::from_secs(20), Box::pin(galculator::prove())).await?;
            }
            kernel::install()?;
            return kernel::run_launcher(Some("--galculator")).await;
        }
        if workers {
            return timeout(GUEST_LIMIT, Box::pin(kernel::workers(cargo, push))).await?;
        }
        if firefox {
            kernel::install()?;
            return timeout(Duration::from_secs(40), Box::pin(firefox::prove())).await?;
        }
        if capture {
            kernel::install()?;
            return timeout(Duration::from_secs(20), Box::pin(capture::prove())).await?;
        }
        #[cfg(feature = "downloaded-proof")]
        if signed {
            kernel::install()?;
            return timeout(Duration::from_secs(40), Box::pin(claude::prove())).await?;
        }
        timeout(GUEST_LIMIT, Box::pin(kernel::prove(cargo, push))).await?
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_launch_proof::Identity;
    use doma_permissions::{FileRule, May, Request, Verdict};

    struct OldService;

    #[test]
    fn nested_guest_has_time_for_both_pairs_and_the_other_launches() {
        assert!(GUEST_LIMIT > PAIR_LIMIT * 2);
        assert!(GUEST_LIMIT <= Duration::from_secs(40));
    }

    #[tokio::test]
    async fn revoking_a_selected_tool_stops_the_run() -> Result<()> {
        use doma_permissions::{Change, From, Program};
        let root = tempfile::tempdir()?;
        let fixture = Fixture::new(root.path()).await?;
        let who = Identity {
            app: "one".into(),
            group: 101,
        };
        let start = fixture.start(&who.app, Level::Yes).await?;
        let live = fixture.live(&who, start).await?;
        let allow = |level| {
            fixture.service.change(
                &who.app,
                &[Change::Program {
                    program: Program {
                        program: "grep".into(),
                        from: From::YourApps,
                        answer: Some(level),
                        last_started: None,
                        until_closed: false,
                    },
                }],
            )
        };
        let tool = |name: &str| Request::Program {
            program: name.into(),
            from: From::YourApps,
            command: name.into(),
        };
        allow(Level::Yes)?;
        let work = async {
            ensure!(live.gate().may(tool("grep")).await == Verdict::Yes);
            ensure!(live.gate().may(tool("coreutils")).await == Verdict::No);
            allow(Level::No)?;
            std::future::pending().await
        };
        ensure!(timeout(Duration::from_secs(5), live.supervise(work)).await?? == End::Revoked);
        Ok(())
    }

    #[zbus::interface(name = "os.doma.Permissions1")]
    impl OldService {
        fn ask(&self, _run: &str, _request: &str) -> String {
            serde_json::to_string(&Verdict::Yes).unwrap()
        }
    }

    #[tokio::test]
    async fn timed_questions_require_a_service_that_understands_deadlines() -> Result<()> {
        use doma_bus::PERMISSIONS;
        use doma_permission_service::bus::Interface;
        use std::time::Instant;

        let root = tempfile::tempdir()?;
        let fixture = Fixture::new(root.path()).await?;
        let who = Identity {
            app: "one".into(),
            group: 101,
        };
        let start = fixture.start(&who.app, Level::Yes).await?;
        let gate = fixture.live(&who, start).await?.gate();
        let site = Request::Internet {
            name: Some("site.example".into()),
            ip: None,
            port: None,
        };
        let timed = || gate.ask_until(site.clone(), Instant::now() + Duration::from_secs(5));
        ensure!(timed().await == Verdict::Yes);
        ensure!(gate.ask_until(site.clone(), Instant::now()).await == Verdict::No);

        let server = fixture.service.bus.object_server();
        server.remove::<Interface, _>(PERMISSIONS.path).await?;
        server.at(PERMISSIONS.path, OldService).await?;
        ensure!(timed().await == Verdict::No);
        ensure!(gate.ask(site).await == Verdict::Yes);
        Ok(())
    }

    #[tokio::test]
    async fn losing_the_service_stops_even_a_previous_yes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let fixture = Fixture::new(root.path()).await?;
        let who = Identity {
            app: "one".into(),
            group: 101,
        };
        let live = fixture
            .live(&who, fixture.start(&who.app, Level::Yes).await?)
            .await?;
        let work = async {
            fixture
                .service
                .bus
                .release_name(doma_bus::PERMISSIONS.bus)
                .await?;
            std::future::pending().await
        };
        let end = timeout(Duration::from_secs(5), live.supervise(work)).await?;
        ensure!(end.is_err());
        ensure!(
            live.network()
                .resolve("site.example", |_| async { panic!("reached DNS") })
                .await
                .is_err()
        );
        Ok(())
    }

    #[tokio::test]
    async fn remembering_a_site_keeps_the_launch_alive_until_the_grant_is_removed() -> Result<()> {
        use doma_permissions::{Address, Change};
        let root = tempfile::tempdir()?;
        let fixture = Fixture::new(root.path()).await?;
        let who = Identity {
            app: "one".into(),
            group: 101,
        };
        let live = fixture
            .live(&who, fixture.start(&who.app, Level::Ask).await?)
            .await?;
        let mut answers = live.answers();
        let site = "site.example";
        let mut reached = false;
        let work = async {
            let grant = Change::Address {
                address: Address {
                    address: site.into(),
                    allow: true,
                    last_used: None,
                    until_closed: false,
                },
            };
            fixture.service.change(&who.app, &[grant])?;
            answers
                .wait_for(|(app, _)| app.addresses.iter().any(|a| a.address == site && a.allow))
                .await?;
            let ip = "203.0.113.6".parse()?;
            ensure!(
                live.network()
                    .resolve(site, |_| async { Ok(vec![ip]) })
                    .await?
                    == [ip]
            );
            reached = true;
            fixture.service.change(
                &who.app,
                &[Change::RemoveAddress {
                    address: site.into(),
                }],
            )?;
            std::future::pending().await
        };
        let end = timeout(Duration::from_secs(5), live.supervise(work)).await??;
        ensure!(reached && end == End::Revoked);
        Ok(())
    }

    #[tokio::test]
    async fn losing_either_permission_cancels_the_handoff_and_both_networks() -> Result<()> {
        use std::sync::Arc;
        for revoked in ["one", "firefox"] {
            let root = tempfile::tempdir()?;
            let fixture = Fixture::new(root.path()).await?;
            let one = Identity {
                app: "one".into(),
                group: 101,
            };
            let two = Identity {
                app: "firefox".into(),
                group: 102,
            };
            let caller = fixture
                .live(&one, fixture.start(&one.app, Level::Yes).await?)
                .await?;
            let browser = fixture
                .live(&two, fixture.start(&two.app, Level::Yes).await?)
                .await?;
            let (waiting, mut cancelled) = tokio::sync::oneshot::channel::<()>();
            let handoff = caller.supervise_sign_in(&browser, async |handoff| {
                let _waiting = waiting;
                ensure!(handoff.caller == &one && handoff.browser == &two);
                ensure!(std::ptr::eq(handoff.network, browser.network()));
                ensure!(std::ptr::eq(handoff.gate, Arc::as_ref(&caller.gate())));
                fixture.revoke(revoked)?;
                std::future::pending().await
            });
            ensure!(timeout(Duration::from_secs(5), handoff).await?? == End::Revoked);
            ensure!(cancelled.try_recv() == Err(tokio::sync::oneshot::error::TryRecvError::Closed));
            for run in [&caller, &browser] {
                ensure!(
                    run.network()
                        .resolve("site.example", |_| async {
                            panic!("a cancelled handoff reached DNS")
                        })
                        .await
                        .is_err()
                );
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn chosen_is_live_only_for_its_app_and_revoking_stops_lookup() -> Result<()> {
        let root = tempfile::tempdir()?;
        let fixture = Fixture::new(root.path()).await?;
        let a = Identity {
            app: "one".into(),
            group: 101,
        };
        let b = Identity {
            app: "two".into(),
            group: 102,
        };
        let first = fixture.start(&a.app, Level::Yes).await?;
        let run = first.run.clone();
        let yes = fixture.live(&a, first).await?;
        let no = fixture
            .live(&b, fixture.start(&b.app, Level::No).await?)
            .await?;
        let work = async {
            let project = Request::File {
                path: "~/work/note".into(),
                is_folder: false,
                change: true,
            };
            ensure!(yes.gate().peek(&project) == Verdict::No);
            let mut now = yes.answers();
            fixture.choose(&run).await?;
            now.wait_for(|(app, all)| app.verdict(all, &project) == Verdict::Yes)
                .await?;
            ensure!(yes.gate().peek(&project) == Verdict::Yes);
            ensure!(no.gate().peek(&project) == Verdict::No);
            let ip = "203.0.113.6".parse()?;
            let looked_up = yes
                .network()
                .resolve("site.example", |_| async { Ok(vec![ip]) })
                .await?;
            ensure!(looked_up == [ip]);
            ensure!(
                no.network()
                    .resolve("site.example", |_| async { panic!("reached DNS") })
                    .await
                    .is_err()
            );
            fixture.revoke(&a.app)?;
            std::future::pending().await
        };
        let end = timeout(Duration::from_secs(5), yes.supervise(work)).await??;
        ensure!(end == End::Revoked);
        ensure!(
            yes.network()
                .resolve("site.example", |_| async { panic!("reached DNS") })
                .await
                .is_err()
        );
        Ok(())
    }

    #[tokio::test]
    async fn removing_a_saved_project_stops_even_a_launch_with_folders_allowed() -> Result<()> {
        use doma_permissions::{Change, Kind};
        let root = tempfile::tempdir()?;
        let fixture = Fixture::new(root.path()).await?;
        let who = Identity {
            app: "one".into(),
            group: 101,
        };
        fixture.remember_project(&who.app)?;
        let start = fixture.start(&who.app, Level::No).await?;
        fixture.service.change(
            &who.app,
            &[Change::Level {
                kind: Kind::Folders,
                level: Level::Yes,
            }],
        )?;
        let live = fixture.live(&who, start).await?;
        let mut checked = false;
        let work = async {
            let saved = Request::File {
                path: "~/saved/note".into(),
                is_folder: false,
                change: false,
            };
            ensure!(live.gate().peek(&saved) == Verdict::Yes);
            ensure!(live.answers().borrow().0.level(Kind::Folders) == Level::Yes);
            ensure!(live.gate().has_line("~/saved"));
            checked = true;
            fixture.service.change(
                &who.app,
                &[Change::RemoveFile {
                    path: "~/saved".into(),
                }],
            )?;
            std::future::pending().await
        };
        let end = timeout(Duration::from_secs(5), live.supervise(work)).await??;
        ensure!(checked && end == End::Revoked);
        Ok(())
    }

    #[tokio::test]
    async fn refuses_unrelated_legacy_empty_or_cancelled_answers() -> Result<()> {
        let root = tempfile::tempdir()?;
        let fixture = Fixture::new(root.path()).await?;
        let who = Identity {
            app: "one".into(),
            group: 101,
        };
        let start = fixture.start(&who.app, Level::Yes).await?;
        for bad in [
            "wrong app",
            "legacy",
            "from before",
            "empty",
            "cancelled",
            "missing run",
        ] {
            let mut changed = start.clone();
            match bad {
                "wrong app" => changed.app.app = "two".into(),
                "legacy" => changed.app.everything = true,
                "from before" => changed.app.from_before = Some(true),
                "empty" => changed.app.files.push(FileRule {
                    path: "~/private".into(),
                    may: May::EmptyFolder,
                    is_folder: true,
                    last_used: None,
                    until_closed: true,
                }),
                "cancelled" => changed.start = false,
                _ => changed.run.clear(),
            }
            ensure!(fixture.live(&who, changed).await.is_err(), "{bad}");
        }
        Ok(())
    }
}
