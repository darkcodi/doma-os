//! The helper on a bus of its own, as other programs meet it.

mod common;

use common::{World, path, world};
use doma_bus::FoldersProxy;
use doma_bus::types::Cleared;
use doma_folder_helper::path::encode;
use doma_folder_helper::service;
use doma_guard::fake::Fake;
use doma_guard::files::Step;
use futures_util::StreamExt;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;
use zbus::connection::Builder;
use zbus::{Connection, MatchRule, MessageStream};

const PATIENCE: Duration = Duration::from_secs(30);

/// A bus with the rules of the real one: only root owns the name, and everybody may ask.
struct Bus {
    daemon: Child,
    address: String,
}

impl Bus {
    fn start(w: &World) -> Bus {
        let me = rustix::process::geteuid().as_raw();
        let config = w.base.join("bus.conf");
        // An abstract address, because Amber can't get into the folder of this test.
        let address = format!(
            "unix:abstract=doma-test-{}",
            w.base.file_name().unwrap().display()
        );
        std::fs::write(
            &config,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>system</type>
  <listen>{address}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <deny own="*"/>
    <allow send_type="method_call" send_destination="org.freedesktop.DBus"/>
    <allow send_type="signal"/>
    <allow send_requested_reply="true" send_type="method_return"/>
    <allow send_requested_reply="true" send_type="error"/>
    <allow receive_type="method_call"/>
    <allow receive_type="method_return"/>
    <allow receive_type="error"/>
    <allow receive_type="signal"/>
    <allow send_destination="os.doma.Folders"/>
    <allow send_destination="os.doma.Guard"/>
  </policy>
  <policy user="{me}"><allow own="os.doma.Folders"/><allow own="os.doma.Guard"/></policy>
</busconfig>"#
            ),
        )
        .unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        Bus { daemon, address }
    }

    fn builder(&self) -> Builder<'static> {
        Builder::address(self.address.as_str())
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// Runs a client as this user on a thread of its own. The kernel tells the bus who a connection belongs to.
fn as_user<T: Send + 'static>(
    w: &World,
    bus: &Bus,
    uid: u32,
    client: impl AsyncFnOnce(Connection) -> T + Send + 'static,
) -> T {
    let (real, builder) = (w.real, bus.builder());
    std::thread::spawn(move || {
        if real && uid != 0 {
            // Only this thread changes, not the helper in the same process.
            let uid = rustix::process::Uid::from_raw(uid);
            rustix::thread::set_thread_res_uid(uid, uid, uid).unwrap();
        }
        runtime().block_on(async {
            let connection = builder.build().await.unwrap();
            tokio::time::timeout(PATIENCE, client(connection))
                .await
                .expect("an answer in time")
        })
    })
    .join()
    .unwrap()
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

/// Serves the helper of this world while the test runs, and makes sure that it ends when told to.
fn serving(w: &World, bus: &Bus, test: impl FnOnce()) {
    serving_with(w, bus, service::judge(), test);
}

fn serving_with(w: &World, bus: &Bus, judge: service::Judge, test: impl FnOnce()) {
    let helper = Arc::new(w.helper());
    let (builder, for_helper) = (bus.builder(), bus.builder());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let (ready, is_ready) = std::sync::mpsc::channel();
    let service = std::thread::spawn(move || {
        runtime().block_on(async {
            let watcher = builder.build().await.unwrap();
            let dbus = zbus::fdo::DBusProxy::new(&watcher).await.unwrap();
            let mut owners = dbus.receive_name_owner_changed().await.unwrap();
            let stop = async {
                let _ = stopped.await;
            };
            let serving = service::serve_with(helper, for_helper, stop, PATIENCE, judge);
            tokio::pin!(serving);
            loop {
                tokio::select! {
                    result = &mut serving => return result.unwrap(),
                    Some(change) = owners.next() => {
                        let change = change.args().unwrap();
                        if change.name() == "os.doma.Folders" && change.new_owner().is_some() {
                            let _ = ready.send(());
                        }
                    }
                }
            }
        })
    });
    is_ready.recv_timeout(PATIENCE).unwrap();
    test();
    stop.send(()).unwrap();
    service.join().unwrap();
}

fn error_name(e: &zbus::Error) -> &str {
    match e {
        zbus::Error::MethodError(name, _, _) => name.as_str(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn keeps_and_tells_how_it_goes() {
    world("keeps_and_tells_how_it_goes", |w| {
        w.put("~/Scratch/b", "b");
        w.keep("~/Scratch").unwrap();
        w.helper()
            .stop_keeping(&w.person, &path("~/Scratch"))
            .unwrap();
        w.reboot();
        w.put("~/Sample/a", vec![0; 1000]);
        let bus = Bus::start(w);
        let uid = w.person.uid;
        serving(w, &bus, || {
            as_user(w, &bus, uid, async |connection| {
                let folders = FoldersProxy::new(&connection).await.unwrap();
                let mut progress = folders.receive_moving().await.unwrap();
                folders.keep("~/Sample").await.unwrap();
                // All of it has arrived before the answer.
                let mut phases = Vec::new();
                while phases.last().is_none_or(|p| p != "switching") {
                    let signal = progress.next().await.unwrap();
                    let signal = signal.args().unwrap();
                    assert_eq!(signal.path, "~/Sample");
                    phases.push(signal.phase.clone());
                }
                assert_eq!(phases.first().unwrap(), "copying");
                assert!(phases.contains(&"checking".to_string()), "{phases:?}");
                assert_eq!(folders.list().await.unwrap(), ["~/Sample"]);

                let cleared = folders.cleared("~/").await.unwrap();
                let cleared: Vec<Cleared> = serde_json::from_str(&cleared).unwrap();
                assert_eq!(cleared.len(), 1);
                let back = folders.bring_back(&cleared[0].id).await.unwrap();
                assert_eq!(back, "~/Scratch");

                folders.set_list(&["~/Sample", "~/New"]).await.unwrap();
                folders.stop_keeping("~/Sample").await.unwrap();
                assert_eq!(folders.list().await.unwrap(), ["~/New"]);
                folders.erase(&[]).await.unwrap();
                folders.tidy(0).await.unwrap();
                connection
                    .call_method(
                        Some("os.doma.Folders"),
                        "/os/doma/Folders",
                        Some("os.doma.Folders1"),
                        "SetCarried",
                        &(vec!["~/test.txt"],),
                    )
                    .await
                    .unwrap();

                for (asked, name, text) in [
                    ("~/nothing", "NotFound", "~/nothing doesn't exist."),
                    (
                        "/etc",
                        "Refused",
                        "/etc isn't in your home folder. Its path has to start with ~/.",
                    ),
                ] {
                    let e = folders.keep(asked).await.unwrap_err();
                    assert_eq!(error_name(&e), format!("os.doma.Error.{name}"));
                    assert!(e.to_string().contains(text), "{e}");
                }
            });
        });
        assert_eq!(fs_entries(w, "old-roots"), 0);
        assert_eq!(
            w.helper().list(&w.person).unwrap().carried,
            [path("~/test.txt")]
        );
    });
}

fn fs_entries(w: &World, folder: &str) -> usize {
    std::fs::read_dir(w.base.join(folder)).unwrap().count()
}

#[test]
fn others_hear_nothing_and_may_not_ask() {
    world("others_hear_nothing_and_may_not_ask", |w| {
        if !w.real {
            return;
        }
        w.put("~/Private name/a", "a");
        std::fs::create_dir_all(w.root().join("etc/doma")).unwrap();
        std::fs::write(
            w.root().join("etc/doma/system.json"),
            r#"{"version":1,"owner":"amber","uid":1000,"computer":"desktop"}"#,
        )
        .unwrap();
        let bus = Bus::start(w);
        serving(w, &bus, || {
            let (listening, is_listening) = std::sync::mpsc::channel();
            let (done, is_done) = tokio::sync::oneshot::channel::<()>();
            std::thread::scope(|scope| {
                // Somebody the bus knows. On most systems that is `nobody`.
                let stranger = scope.spawn(|| {
                    as_user(w, &bus, 65534, async move |connection| {
                        let rule = MatchRule::builder()
                            .msg_type(zbus::message::Type::Signal)
                            .interface("os.doma.Folders1")
                            .build()
                            .unwrap();
                        let mut heard = MessageStream::for_match_rule(rule, &connection, None)
                            .await
                            .unwrap();
                        let folders = FoldersProxy::new(&connection).await.unwrap();
                        for e in [
                            folders.keep("~/x").await.unwrap_err(),
                            folders.list().await.unwrap_err(),
                            folders.cleared("~/").await.unwrap_err(),
                            folders.tidy(0).await.unwrap_err(),
                            folders.set_list(&[]).await.unwrap_err(),
                        ] {
                            assert_eq!(error_name(&e), "os.doma.Error.Denied");
                            assert!(e.to_string().contains("Only amber can choose"), "{e}");
                        }
                        // Nobody but root can pretend to be the helper.
                        assert!(connection.request_name("os.doma.Folders").await.is_err());
                        listening.send(()).unwrap();
                        is_done.await.unwrap();
                        // A question to the bus itself: whatever it had for us is here before the answer.
                        let dbus = zbus::fdo::DBusProxy::new(&connection).await.unwrap();
                        dbus.get_id().await.unwrap();
                        let nothing = tokio::time::timeout(Duration::ZERO, heard.next()).await;
                        assert!(nothing.is_err(), "{nothing:?}");
                    });
                });
                is_listening.recv_timeout(PATIENCE).unwrap();
                // Root asks for the owner, as a timer of the system would.
                as_user(w, &bus, 0, async |connection| {
                    let folders = FoldersProxy::new(&connection).await.unwrap();
                    folders.keep("~/Private name").await.unwrap();
                });
                done.send(()).unwrap();
                stranger.join().unwrap();
            });
        });
        assert_eq!(w.list(), ["~/Private name"]);
    });
}

#[test]
fn a_caller_that_goes_away_leaves_the_rest_to_the_next_boot() {
    world(
        "a_caller_that_goes_away_leaves_the_rest_to_the_next_boot",
        |w| {
            w.put("~/Sample/a", "a");
            let mut shell = Command::new("bash")
                .args(["-c", r#"cd "$0"; echo ready; read"#])
                .arg(w.at("~/Sample"))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut line = String::new();
            BufReader::new(shell.stdout.take().unwrap())
                .read_line(&mut line)
                .unwrap();
            let bus = Bus::start(w);
            let uid = w.person.uid;
            serving(w, &bus, || {
                let pid = shell.id();
                as_user(w, &bus, uid, async move |connection| {
                    let folders = FoldersProxy::new(&connection).await.unwrap();
                    let mut progress = folders.receive_moving().await.unwrap();
                    let keep = folders.keep("~/Sample");
                    tokio::pin!(keep);
                    loop {
                        tokio::select! {
                            result = &mut keep => panic!("{result:?}"),
                            Some(signal) = progress.next() => {
                                let signal = signal.args().unwrap();
                                if signal.phase == "waiting" {
                                    assert_eq!(signal.detail, format!("bash ({pid})"));
                                    break;
                                }
                            }
                        }
                    }
                    // The session ends, and the connection with it.
                });
                // `serving` ends only once nothing is running any more. The shell is still there, so that is the caller's
                // leaving or the end of the service. Either one interrupts the move.
            });
            shell.kill().unwrap();
            shell.wait().unwrap();
            w.reboot();
            assert_eq!(w.read("~/Sample/a"), "a");
            assert_eq!(w.list(), ["~/Sample"]);
        },
    );
}

#[test]
fn ends_by_itself_when_nobody_needs_it() {
    world("ends_by_itself_when_nobody_needs_it", |w| {
        let bus = Bus::start(w);
        let helper = Arc::new(w.helper());
        let builder = bus.builder();
        let idle = Duration::from_millis(50);
        runtime().block_on(async {
            let forever = std::future::pending();
            let served = service::serve_until(helper, builder, forever, idle);
            tokio::time::timeout(PATIENCE, served)
                .await
                .expect("it ends")
                .unwrap();
        });
        as_user(w, &bus, w.person.uid, async |connection| {
            let dbus = zbus::fdo::DBusProxy::new(&connection).await.unwrap();
            let name = "os.doma.Folders".try_into().unwrap();
            assert!(!dbus.name_has_owner(name).await.unwrap());
        });
    });
}

/// What `Cleared` calls something that was at this path in the previous root.
fn cleared_id(w: &World, relative: &str) -> String {
    let root = w.previous();
    let root = root.file_name().unwrap().to_str().unwrap();
    format!("{root}/{}", encode(relative.as_bytes()))
}

/// Also after a restart that didn't keep it, and with a new folder in its place.
#[test]
fn what_is_protected_comes_out_of_a_previous_root_only_by_a_click() {
    world(
        "what_is_protected_comes_out_of_a_previous_root_only_by_a_click",
        |w| {
            for file in [".ssh/id", ".config/gh/hosts.yml", ".config/app/x"] {
                w.put(&format!("~/{file}"), file);
            }
            let folders = ["~/.ssh", "~/.config"];
            for folder in folders {
                w.keep(folder).unwrap();
            }
            w.reboot();
            w.put("~/Scratch/a", "Scratch/a");
            for folder in folders {
                w.helper().stop_keeping(&w.person, &path(folder)).unwrap();
            }
            w.reboot();
            for folder in folders {
                w.put(&format!("{folder}/new"), "new");
            }
            let bus = Bus::start(w);
            let closed = [
                ".ssh",
                ".ssh/id",
                ".config",
                ".config/gh",
                ".config/gh/hosts.yml",
            ]
            .map(|item| cleared_id(w, item));
            let open = [".config/app/x", "Scratch"].map(|item| cleared_id(w, item));
            serving(w, &bus, || {
                as_user(w, &bus, w.person.uid, async move |connection| {
                    let folders = FoldersProxy::new(&connection).await.unwrap();
                    for id in &closed {
                        let e = folders.bring_back(id).await.expect_err(id);
                        assert_eq!(error_name(&e), "os.doma.Error.Denied", "{id}: {e}");
                        let e = folders.erase(&[&open[1], id]).await.expect_err(id);
                        assert_eq!(error_name(&e), "os.doma.Error.Denied", "{id}: {e}");
                    }
                    for id in &open {
                        folders.bring_back(id).await.unwrap();
                    }
                });
            });
            assert!(!w.exists("~/.ssh 2") && !w.exists("~/.config 2"));
            assert_eq!(w.read("~/Scratch/a"), "Scratch/a");
            assert_eq!(w.read("~/.config/app/x"), ".config/app/x");
        },
    );
}

#[test]
fn a_click_brings_back_and_erases_everything() {
    world("a_click_brings_back_and_erases_everything", |w| {
        w.put("~/.ssh/id", "key");
        w.put("~/.config/gh/hosts.yml", "token");
        w.reboot();
        w.put("~/.ssh/known_hosts", "new");
        let [ssh, gh] = [".ssh", ".config/gh"].map(|item| cleared_id(w, item));
        let bus = Bus::start(w);
        let click: service::Judge = Arc::new(|_, _| Box::pin(async { true }));
        serving_with(w, &bus, click, || {
            as_user(w, &bus, w.person.uid, async move |connection| {
                let folders = FoldersProxy::new(&connection).await.unwrap();
                assert_eq!(folders.bring_back(&ssh).await.unwrap(), "~/.ssh 2");
                folders.erase(&[&gh]).await.unwrap();
                let e = folders.bring_back(&gh).await.unwrap_err();
                assert_eq!(error_name(&e), "os.doma.Error.NotFound");
            });
        });
        assert_eq!(w.read("~/.ssh 2/id"), "key");
    });
}

#[test]
fn the_guard_says_what_is_protected() {
    world("the_guard_says_what_is_protected", |w| {
        w.put("~/.ssh/id", "key");
        w.put("~/Taxes/2026", "income");
        w.reboot();
        let [ssh, taxes] = [".ssh", "Taxes/2026"].map(|item| cleared_id(w, item));
        let guard = Fake::default();
        let steps = [
            Step::Open {
                thing: "ssh-keys".into(),
            },
            Step::Add {
                folder: "~/Taxes".into(),
                programs: Default::default(),
            },
        ];
        for step in steps {
            assert!(guard.files.does(step));
        }
        let bus = Bus::start(w);
        let address = bus.address.clone();
        let (ready, is_ready) = std::sync::mpsc::channel();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let guard = std::thread::spawn(move || {
            runtime().block_on(async {
                let _there = guard.serve(&address).await.unwrap();
                ready.send(()).unwrap();
                let _ = stopped.await;
            });
        });
        is_ready.recv_timeout(PATIENCE).unwrap();
        serving(w, &bus, || {
            as_user(w, &bus, w.person.uid, async move |connection| {
                let folders = FoldersProxy::new(&connection).await.unwrap();
                assert_eq!(folders.bring_back(&ssh).await.unwrap(), "~/.ssh");
                let e = folders.bring_back(&taxes).await.unwrap_err();
                assert_eq!(error_name(&e), "os.doma.Error.Denied", "{e}");
            });
        });
        stop.send(()).unwrap();
        guard.join().unwrap();
        assert!(!w.exists("~/Taxes"));
    });
}
