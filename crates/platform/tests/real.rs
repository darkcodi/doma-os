//! The adapters with the real services of a Linux system, where the stand-ins in `contract` can't be wrong about them.
//!
//! They join networks, eject drives and put the computer to sleep, so they only run in a virtual machine, which
//! `tests/vm/run.py` starts. It has the routers, drives and the password that are named here.

use doma_platform::Error;
use doma_platform::bluetooth::{Answer, Ask, BlueZ, Bluetooth, Radio};
use doma_platform::drives::{Access, Drives, Sort, UDisks};
use doma_platform::login::{Before, Event, Leave, Login, Logind};
use doma_platform::network::{Link, Network, NetworkManager, Online, Security, Through};
use doma_platform::power::{Power, PowerState, UPower};
use doma_platform::region::{Region, SystemRegion};
use std::fmt::Debug;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use tokio::sync::watch;
use zbus::{Connection, ObjectPath, OwnedObjectPath, Variant};

const DEADLINE: Duration = Duration::from_secs(60);

async fn system_bus() -> Connection {
    assert!(
        std::env::var_os("DOMA_TEST_VM").is_some(),
        "this changes the computer it runs on: start it with tests/vm/run.py"
    );
    Connection::system().await.unwrap()
}

#[track_caller]
fn until<S: Clone + Debug + Send + Sync>(
    state: &mut watch::Receiver<S>,
    what: impl FnMut(&S) -> bool + Send,
) -> impl Future<Output = S> + Send {
    let place = std::panic::Location::caller();
    async move {
        let found = tokio::time::timeout(DEADLINE, state.wait_for(what)).await;
        match found.map(|state| state.map(|state| state.clone())) {
            Ok(Ok(state)) => state,
            Ok(Err(_)) => panic!("{place}: the adapter ended"),
            Err(_) => panic!("{place}: it stays {:#?}", state.borrow()),
        }
    }
}

/// Plugs a drive in or pulls it out. QEMU does it, and the way there is a file.
fn usb(what: &str, drive: &str) {
    let more = match what {
        "device_add" => format!(r#","driver":"usb-storage","drive":"{drive}","removable":true"#),
        _ => String::new(),
    };
    let request = format!(r#"{{"execute":"{what}","arguments":{{"id":"{drive}"{more}}}}}"#);
    std::fs::write("/out/ask-usb.new", request).unwrap();
    std::fs::rename("/out/ask-usb.new", "/out/ask-usb").unwrap();
    let answer = Path::new("/out/answer-usb");
    while !answer.exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let words = std::fs::read_to_string(answer).unwrap();
    std::fs::remove_file(answer).unwrap();
    assert!(words.contains("return"), "{words}");
}

const HOME: &str = "password:Doma Home";
const GUEST: &str = "open:Doma Guest";
const THREE: &str = "password:Doma Three";
const MUTE: &str = "open:Doma Mute";
const RIGHT: &str = "right password";

/// `None` without radios.
async fn wifi() -> Option<NetworkManager> {
    let bus = system_bus().await;
    if std::env::var_os("DOMA_TEST_WIFI").is_none() {
        println!("left out, because there is no mac80211_hwsim");
        return None;
    }
    let network = NetworkManager::start(&bus).await;
    until(&mut network.state(), |state| state.wifi.is_some()).await;
    network.set_wifi(true).await.unwrap();
    let mut state = network.state();
    let look = async {
        while ![HOME, GUEST, THREE, MUTE].iter().all(|id| {
            let state = state.borrow_and_update();
            state.network(id).is_some_and(|n| n.bars.is_some())
        }) {
            // NetworkManager may be busy with its own first look around.
            let _ = network.scan().await;
            let _ = tokio::time::timeout(Duration::from_secs(1), state.changed()).await;
        }
    };
    let found = tokio::time::timeout(DEADLINE, look).await;
    found.unwrap_or_else(|_| panic!("the routers aren't there: {:#?}", network.state().borrow()));
    Some(network)
}

async fn uses(network: &NetworkManager, id: &str, address: &str) {
    assert_eq!(network.state().borrow().link(id), Link::On);
    // The router says that it leads somewhere. NetworkManager believes it a moment after it has joined.
    let state = until(&mut network.state(), |s| s.online == Online::Yes).await;
    let found = state.network(id).unwrap();
    assert_eq!((found.link, found.saved), (Link::On, true), "{found:?}");
    let details = found.details.unwrap();
    let ours = details.address.unwrap().to_string();
    assert!(ours.starts_with(address), "{ours}");
}

#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn wifi_with_a_password() {
    let Some(network) = wifi().await else { return };
    let state = network.state();
    {
        let state = state.borrow();
        assert_eq!(state.network(HOME).unwrap().security, Security::Password);
        assert_eq!(state.network(GUEST).unwrap().security, Security::Open);
    }
    let missing = network.join(HOME, None).await;
    assert!(
        matches!(missing, Err(Error::WrongPassword(_))),
        "{missing:?}"
    );
    let wrong = network.join(HOME, Some("wrong password")).await;
    assert!(matches!(wrong, Err(Error::WrongPassword(_))), "{wrong:?}");
    until(&mut network.state(), |s| !s.network(HOME).unwrap().saved).await;

    network.join(HOME, Some(RIGHT)).await.unwrap();
    uses(&network, HOME, "10.0.1.").await;
    assert_eq!(network.password(HOME).await, Ok(Some(RIGHT.into())));

    // A password that has changed at the router, and back again.
    let wrong = network.join(HOME, Some("wrong password")).await;
    assert!(matches!(wrong, Err(Error::WrongPassword(_))), "{wrong:?}");
    network.join(HOME, Some(RIGHT)).await.unwrap();

    network.disconnect(HOME).await.unwrap();
    assert_eq!(network.state().borrow().link(HOME), Link::Off);
    network.join(HOME, None).await.unwrap();
    uses(&network, HOME, "10.0.1.").await;
    network.forget(HOME).await.unwrap();
    let left = network.state().borrow().network(HOME).cloned();
    assert!(left.is_none_or(|n| !n.saved));
}

#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn wifi_with_wpa3_alone() {
    let Some(network) = wifi().await else { return };
    let wrong = network.join(THREE, Some("wrong password")).await;
    assert!(matches!(wrong, Err(Error::WrongPassword(_))), "{wrong:?}");
    network.join(THREE, Some(RIGHT)).await.unwrap();
    uses(&network, THREE, "10.0.3.").await;
    network.forget(THREE).await.unwrap();
}

/// This one has WPA3 alone, too, and nobody can see that before.
#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn wifi_that_keeps_its_name_to_itself() {
    let Some(network) = wifi().await else { return };
    let near = network.state().borrow().wifi.clone().unwrap().networks;
    assert!(near.iter().all(|n| n.name != "Doma Hidden"), "{near:?}");
    network
        .join_hidden("Doma Hidden", Some(RIGHT))
        .await
        .unwrap();
    uses(&network, "password:Doma Hidden", "10.0.4.").await;
    network.forget("password:Doma Hidden").await.unwrap();
}

#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn wifi_for_everybody() {
    let Some(network) = wifi().await else { return };
    network.join(GUEST, None).await.unwrap();
    uses(&network, GUEST, "10.0.2.").await;
    network.forget(GUEST).await.unwrap();
}

/// It turns the routers off as well, because they are in the same machine.
#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn afterwards_no_wifi() {
    let Some(network) = wifi().await else { return };
    network.join(GUEST, None).await.unwrap();
    network.set_wifi(false).await.unwrap();
    let off = until(&mut network.state(), |s| s.link(GUEST) == Link::Off).await;
    assert!(!off.wifi.unwrap().on);
    network.set_wifi(true).await.unwrap();
    assert!(network.state().borrow().wifi.as_ref().unwrap().on);
}

#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn wifi_from_a_router_that_is_broken() {
    let Some(network) = wifi().await else { return };
    let answer = network.join(MUTE, None).await;
    let Err(Error::Failed(words)) = answer else {
        panic!("{answer:?}");
    };
    assert!(words.contains("no address"), "{words}");
    until(&mut network.state(), |s| !s.network(MUTE).unwrap().saved).await;
}

#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn a_cable() {
    let network = NetworkManager::start(&system_bus().await).await;
    let wired = Some(Through::Wired);
    let state = until(&mut network.state(), |s| s.through == wired).await;
    // QEMU gives an address and no way to go on from there.
    assert_eq!(state.online, Online::Local);
    let socket = state.wired[0].clone();
    assert!(socket.cable);
    assert_eq!(socket.link, Link::On);
    network.disconnect(&socket.id).await.unwrap();
    assert_eq!(network.state().borrow().link(&socket.id), Link::Off);
    network.connect_wired(&socket.id).await.unwrap();
    assert_eq!(network.state().borrow().link(&socket.id), Link::On);
}

#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn a_usb_stick() {
    let drives = UDisks::start(&system_bus().await).await;
    let mut state = drives.state();
    assert!(state.borrow().available);
    assert_eq!(state.borrow().drives, []);
    usb("device_add", "stick");
    let now = until(&mut state, |s| {
        s.drives.iter().any(|drive| !drive.volumes.is_empty())
    })
    .await;
    let drive = &now.drives[0];
    let volume = &drive.volumes[0];
    assert_eq!(
        (drive.name.as_str(), drive.sort),
        ("QEMU HARDDISK", Sort::Usb)
    );
    assert_eq!(drive.size, 64 << 20);
    assert_eq!(
        (volume.label.as_str(), volume.format.as_str()),
        ("HOLIDAY", "vfat")
    );
    assert_eq!(volume.access, Access::Closed);

    let folder = drives.mount(&volume.id).await.unwrap();
    let shown = state.borrow().volume(&volume.id).unwrap().access.clone();
    assert_eq!(shown, Access::Open(folder.clone()));
    let letter = folder.join("LETTER.TXT");
    assert_eq!(std::fs::read_to_string(&letter).unwrap(), "sun and sea\n");
    std::fs::write(folder.join("answer"), "snow").unwrap();

    let open = std::fs::File::open(&letter).unwrap();
    let busy = drives.eject(&volume.id).await;
    assert!(matches!(busy, Err(Error::Busy(_))), "{busy:?}");
    drop(open);
    drives.eject(&volume.id).await.unwrap();
    assert_eq!(state.borrow().drives, []);

    // Somebody pulls it out without asking, and what was written before is there.
    usb("device_del", "stick");
    usb("device_add", "stick");
    let now = until(&mut state, |s| {
        s.drives.iter().any(|drive| !drive.volumes.is_empty())
    })
    .await;
    let folder = drives.mount(&now.drives[0].volumes[0].id).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(folder.join("answer")).unwrap(),
        "snow"
    );
    usb("device_del", "stick");
    until(&mut state, |s| s.drives.is_empty()).await;
}

#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn an_encrypted_drive() {
    let drives = UDisks::start(&system_bus().await).await;
    let mut state = drives.state();
    usb("device_add", "locked");
    let now = until(&mut state, |s| {
        s.drives.iter().any(|drive| !drive.volumes.is_empty())
    })
    .await;
    let volume = &now.drives[0].volumes[0];
    assert_eq!(volume.access, Access::Locked);
    let locked = drives.mount(&volume.id).await;
    assert!(matches!(locked, Err(Error::WrongPassword(_))), "{locked:?}");
    let wrong = drives.unlock(&volume.id, "open barley").await;
    assert!(matches!(wrong, Err(Error::WrongPassword(_))), "{wrong:?}");
    drives.unlock(&volume.id, "open sesame").await.unwrap();
    let folder = drives.mount(&volume.id).await.unwrap();
    let open = state.borrow().volume(&volume.id).unwrap().clone();
    assert_eq!(
        (open.label.as_str(), open.access),
        ("Secrets", Access::Open(folder.clone()))
    );
    std::fs::write(folder.join("diary"), "nobody knows").unwrap();
    drives.eject(&volume.id).await.unwrap();
    assert_eq!(state.borrow().drives, []);
    usb("device_del", "locked");
}

/// What is at the other end of a pairing: it shows a code, and its owner finds that it is the same.
struct Headphones(tokio::sync::mpsc::UnboundedSender<u32>);

#[zbus::interface(name = "org.bluez.Agent1")]
impl Headphones {
    fn request_confirmation(&self, _device: OwnedObjectPath, passkey: u32) {
        let _ = self.0.send(passkey);
    }
    fn request_authorization(&self, _device: OwnedObjectPath) {}
    fn authorize_service(&self, _device: OwnedObjectPath, _uuid: String) {}
    fn cancel(&self) {}
    fn release(&self) {}
}

#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn bluetooth_headphones() {
    let bus = system_bus().await;
    if std::env::var_os("DOMA_TEST_BLUETOOTH").is_none() {
        return println!("left out, because there is no btvirt");
    }
    let bluetooth = BlueZ::start(&bus).await;
    let mut state = bluetooth.state();
    until(&mut state, |s| s.radio != Radio::Missing).await;
    bluetooth.set_on(false).await.unwrap();
    assert_eq!(state.borrow().radio, Radio::Off);
    bluetooth.set_on(true).await.unwrap();
    assert_eq!(state.borrow().radio, Radio::On);

    // The second radio plays the headphones.
    let theirs = Connection::system().await.unwrap();
    let (tell, mut codes) = tokio::sync::mpsc::unbounded_channel();
    let agent = ObjectPath::try_from("/headphones").unwrap();
    let server = theirs.object_server();
    server.at(&agent, Headphones(tell)).await.unwrap();
    let agents = "org.bluez.AgentManager1";
    let service = Some("org.bluez");
    theirs
        .call_method(
            service,
            "/org/bluez",
            Some(agents),
            "RegisterAgent",
            &(&agent, "KeyboardDisplay"),
        )
        .await
        .unwrap();
    theirs
        .call_method(
            service,
            "/org/bluez",
            Some(agents),
            "RequestDefaultAgent",
            &agent,
        )
        .await
        .unwrap();
    let properties = "org.freedesktop.DBus.Properties";
    let radio = "org.bluez.Adapter1";
    let settings: [(&str, Variant<'_>); 4] = [
        ("Powered", true.into()),
        ("Alias", "Buds".into()),
        ("Pairable", true.into()),
        ("Discoverable", true.into()),
    ];
    for (name, value) in settings {
        let body = (radio, name, value);
        let path = "/org/bluez/hci1";
        let set = theirs.call_method(service, path, Some(properties), "Set", &body);
        set.await.unwrap();
    }

    bluetooth.look().await.unwrap();
    let near = until(&mut state, |s| s.devices.iter().any(|d| d.name == "Buds")).await;
    let buds = near.devices.iter().find(|d| d.name == "Buds").unwrap();
    assert!(!buds.paired);
    bluetooth.rest().await.unwrap();
    until(&mut state, |s| !s.looking).await;

    // No is no.
    let mut person = async |answer: Answer| {
        let asked = until(&mut bluetooth.state(), |s| s.question.is_some()).await;
        match asked.question.unwrap().ask {
            Ask::Same(code) => {
                let theirs = tokio::time::timeout(DEADLINE, codes.recv()).await;
                assert_eq!(Ok(Some(code.parse().unwrap())), theirs);
            }
            ask => panic!("another question: {ask:?}"),
        }
        bluetooth.answer(answer).await.unwrap();
    };
    let (pairing, ()) = tokio::join!(bluetooth.pair(&buds.address), person(Answer::No));
    assert!(matches!(pairing, Err(Error::Failed(_))), "{pairing:?}");
    let now = state.borrow().clone();
    assert!(now.question.is_none() && !now.device(&buds.address).is_some_and(|d| d.paired));

    bluetooth.look().await.unwrap();
    until(&mut state, |s| s.device(&buds.address).is_some()).await;
    let (pairing, ()) = tokio::join!(bluetooth.pair(&buds.address), person(Answer::Yes));
    pairing.unwrap();
    let now = state.borrow().clone();
    assert!(now.question.is_none() && now.device(&buds.address).unwrap().paired);
    bluetooth.rest().await.unwrap();
    bluetooth.disconnect(&buds.address).await.unwrap();
    bluetooth.forget(&buds.address).await.unwrap();
    let left = state.borrow().device(&buds.address).cloned();
    assert!(left.is_none_or(|device| !device.paired));
}

async fn session() -> Logind {
    let bus = system_bus().await;
    let id = std::env::var("XDG_SESSION_ID").expect("pam_systemd gives one");
    Logind::start(&bus, Some(&id)).await
}

#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn the_session() {
    let login = session().await;
    let state = login.state().borrow().clone();
    assert!(state.available && state.active && !state.locked && !state.lid_closed);
    login.set_locked(true).await.unwrap();
    assert!(login.state().borrow().locked);
    login.set_locked(false).await.unwrap();
    login.set_idle(true).await.unwrap();
    assert!(login.state().borrow().idle);
    login.set_idle(false).await.unwrap();

    let mut events = login.events();
    let id = std::env::var("XDG_SESSION_ID").unwrap();
    let asked = Command::new("loginctl")
        .args(["lock-session", &id])
        .status();
    assert!(asked.unwrap().success());
    assert_eq!(events.next().await, Some(Event::Lock));
}

#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn afterwards_sleep_which_waits_for_the_lock_screen() {
    let login = session().await;
    login.may(Leave::ShutDown).await.unwrap();
    login.may(Leave::Restart).await.unwrap();
    login.may(Leave::Sleep).await.unwrap();

    let mut backup = Command::new("systemd-inhibit")
        .args([
            "--what=sleep",
            "--who=Backup",
            "--why=It is still writing",
            "cat",
        ])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let words = loop {
        if let Err(Error::Busy(words)) = login.may(Leave::Sleep).await {
            break words;
        }
        tokio::task::yield_now().await;
    };
    assert_eq!(words, "Backup asks to wait: It is still writing.");
    login.may(Leave::ShutDown).await.unwrap();
    drop(backup.stdin.take());
    backup.wait().unwrap();

    let mut events = login.events();
    let hold = login
        .hold(Before::Sleep, "The screen is locked first")
        .await;
    login.leave(Leave::Sleep, false).await.unwrap();
    assert_eq!(events.next().await, Some(Event::SleepComing));
    drop(hold);
    // The host presses a key as soon as the computer sleeps.
    let woke = tokio::time::timeout(DEADLINE, events.next()).await;
    assert_eq!(woke, Ok(Some(Event::Woke)));
    assert!(login.state().borrow().available);
}

#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn a_computer_without_a_battery() {
    let power = UPower::start(&system_bus().await).await;
    let state = PowerState {
        available: true,
        plugged_in: true,
        battery: None,
    };
    assert_eq!(*power.state().borrow(), state);
}

/// The machine starts timedated as NixOS does if the system was built with a time zone.
#[tokio::test]
#[ignore = "runs in tests/vm/run.py"]
async fn a_time_zone_that_is_built_in() {
    let region = SystemRegion::start(&system_bus().await);
    let zones = region.time_zones().await.unwrap();
    assert!(zones.iter().any(|zone| zone == "Europe/Berlin"));
    let wrong = region.set_time_zone("Mars/Base").await;
    assert!(matches!(wrong, Err(Error::NotFound(_))), "{wrong:?}");
    let answer = region.set_time_zone("Europe/Berlin").await;
    assert!(matches!(answer, Err(Error::Refused(_))), "{answer:?}");
}
