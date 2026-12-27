//! The keeper with a made-up kernel, NetworkManager and BlueZ. Each `run` is the time from one start of the computer to the
//! next, and only the folder with the choices is there in all of them.

use doma_radio_keeper::bus::Bus;
use doma_radio_keeper::{Places, keep, keep_bluetooth};
use doma_switches::Sort::{All, Bluetooth, Wifi, Wwan};
use doma_switches::fake::{Kernel, Switches};
use doma_switches::{Sort, turn};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::{oneshot, watch};
use zbus::{Connection, Variant, connection};

const DEADLINE: Duration = Duration::from_secs(30);

struct Computer {
    folder: TempDir,
    /// Where NetworkManager and BlueZ are, if this computer has them.
    bus: Bus,
}

impl Computer {
    fn new() -> Computer {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("kept")).unwrap();
        let bus = Bus(Some(format!(
            "unix:path={}/no-bus",
            folder.path().display()
        )));
        Computer { folder, bus }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    /// What is written down for the next start.
    fn kept(&self, sort: Sort) -> String {
        std::fs::read_to_string(self.file("kept").join(sort.name())).unwrap_or_default()
    }

    fn places(&self, kernel: &Kernel) -> Places {
        Places {
            events: kernel.events(),
            wishes: kernel.wishes(),
            listed: kernel.listed(),
            kept: self.file("kept"),
            network_manager: self.file("NetworkManager.state"),
        }
    }

    /// Starts with these switches, does something, and ends. Everything that has happened has counted then.
    async fn run(&self, sorts: &[Sort], work: impl AsyncFnOnce(&Kernel)) {
        let folder = tempfile::tempdir().unwrap();
        let kernel = Kernel::new(folder.path()).unwrap();
        for sort in sorts {
            kernel.add(*sort, None);
        }
        let places = self.places(&kernel);
        let (tell, ready) = oneshot::channel();
        let (stop, stopped) = oneshot::channel();
        let tell = move || tell.send(()).unwrap();
        let keeps = keep(&places, &self.bus, tell, async { stopped.await.unwrap() });
        let work = async {
            ready.await.unwrap();
            work(&kernel).await;
            stop.send(()).unwrap();
        };
        let both = tokio::time::timeout(DEADLINE, async { tokio::join!(keeps, work) });
        both.await.expect("it hangs").0.unwrap();
    }
}

/// Waits until all switches of a sort are like this.
#[track_caller]
fn are(kernel: &Kernel, sort: Sort, wanted: &[bool]) -> impl Future<Output = ()> {
    let place = std::panic::Location::caller();
    let mut switches = kernel.switches();
    async move {
        let on = |all: &Switches| -> Vec<bool> {
            let all = all.values().filter(|(one, _)| *one == sort);
            all.map(|(_, switch)| !switch.soft).collect()
        };
        let right = switches.wait_for(|all| on(all) == wanted);
        if tokio::time::timeout(DEADLINE, right).await.is_err() {
            panic!("{place}: they are {:?}", switches.borrow());
        }
    }
}

#[tokio::test]
async fn a_choice_is_there_after_a_restart() {
    let computer = Computer::new();
    let both = [Wifi, Bluetooth];
    computer
        .run(&both, async |kernel| {
            // A new computer has both on.
            are(kernel, Wifi, &[true]).await;
            are(kernel, Bluetooth, &[true]).await;
            // Nothing waits between the key and the end.
            kernel.press(Bluetooth);
        })
        .await;
    assert_eq!(computer.kept(Bluetooth), "off\n");
    assert_eq!(computer.kept(Wifi), "on\n");
    computer
        .run(&both, async |kernel| {
            are(kernel, Bluetooth, &[false]).await;
            are(kernel, Wifi, &[true]).await;
            // The kernel knows how it is, so the key turns it around at once.
            kernel.press(Bluetooth);
            are(kernel, Bluetooth, &[true]).await;
        })
        .await;
    assert_eq!(computer.kept(Bluetooth), "on\n");
}

#[tokio::test]
async fn one_press_of_the_key_for_all_radios_turns_them_on_after_a_restart() {
    let computer = Computer::new();
    let both = [Wifi, Bluetooth];
    computer.run(&both, async |kernel| kernel.press(All)).await;
    computer
        .run(&both, async |kernel| {
            are(kernel, Wifi, &[false]).await;
            are(kernel, Bluetooth, &[false]).await;
            kernel.press(All);
            are(kernel, Wifi, &[true]).await;
            are(kernel, Bluetooth, &[true]).await;
        })
        .await;
    assert_eq!(computer.kept(Wifi) + &computer.kept(Bluetooth), "on\non\n");
}

/// The one in a ThinkPad comes when its driver is loaded, and turns all others like itself.
#[tokio::test]
async fn a_switch_with_a_memory_of_its_own_chooses_nothing() {
    for (chosen, word) in [(false, "off\n"), (true, "on\n")] {
        let computer = Computer::new();
        std::fs::write(computer.file("kept/bluetooth"), word).unwrap();
        computer
            .run(&[Bluetooth], async |kernel| {
                are(kernel, Bluetooth, &[chosen]).await;
                kernel.add(Bluetooth, Some(!chosen));
                are(kernel, Bluetooth, &[chosen; 2]).await;
            })
            .await;
        assert_eq!(computer.kept(Bluetooth), word);
        // It can also be there before.
        computer
            .run(&[], async |kernel| {
                kernel.add(Bluetooth, Some(!chosen));
                are(kernel, Bluetooth, &[chosen]).await;
            })
            .await;
        assert_eq!(computer.kept(Bluetooth), word);
    }
}

#[tokio::test]
async fn a_radio_that_is_plugged_in_later_is_like_the_others() {
    let computer = Computer::new();
    computer
        .run(&[Bluetooth], async |kernel| {
            turn(&kernel.wishes(), Bluetooth, false).unwrap();
            are(kernel, Bluetooth, &[false]).await;
        })
        .await;
    computer
        .run(&[], async |kernel| {
            let stick = kernel.add(Bluetooth, None);
            are(kernel, Bluetooth, &[false]).await;
            // Pulling it out isn't a choice, and neither is something that no program can change.
            kernel.remove(stick);
            let stick = kernel.add(Bluetooth, None);
            kernel.block(stick, true);
        })
        .await;
    assert_eq!(computer.kept(Bluetooth), "off\n");
}

#[tokio::test]
async fn an_odd_file_is_no_file() {
    for odd in [
        "",
        "of",
        "off on",
        "block; reboot",
        "\u{0}\u{0}\u{0}",
        &"off\n".repeat(9),
    ] {
        let computer = Computer::new();
        std::fs::write(computer.file("kept/bluetooth"), odd).unwrap();
        // Left over from a power cut.
        std::fs::write(computer.file("kept/.new"), "off\n").unwrap();
        computer
            .run(&[Bluetooth], async |kernel| {
                are(kernel, Bluetooth, &[true]).await
            })
            .await;
        assert_eq!(computer.kept(Bluetooth), "on\n", "{odd:?}");
    }
}

// --- With a bus

struct Daemon {
    process: Child,
    address: String,
}

impl Daemon {
    /// Doesn't know how to start anything.
    fn start(computer: &mut Computer) -> Daemon {
        let config = computer.file("bus.conf");
        let text = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <listen>unix:path={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
            computer.file("bus").display()
        );
        std::fs::write(&config, text).unwrap();
        let mut process = Command::new("dbus-daemon")
            .arg("--config-file")
            .arg(&config)
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon has to be installed");
        let mut address = String::new();
        let said = process.stdout.take().unwrap();
        BufReader::new(said).read_line(&mut address).unwrap();
        let address = address.trim().to_owned();
        computer.bus = Bus(Some(address.clone()));
        Daemon { process, address }
    }

    fn service(&self, name: &'static str) -> connection::Builder<'_> {
        connection::Builder::address(self.address.as_str()).name(name)
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        _ = self.process.kill();
        _ = self.process.wait();
    }
}

/// What it was told, in this order.
#[derive(Clone, Default)]
struct NetworkManager(Arc<watch::Sender<Vec<(&'static str, bool)>>>);

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl NetworkManager {
    #[zbus(property)]
    fn wireless_enabled(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn set_wireless_enabled(&self, on: bool) {
        self.0.send_modify(|told| told.push(("Wi-Fi", on)));
    }
    #[zbus(property)]
    fn wwan_enabled(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn set_wwan_enabled(&self, on: bool) {
        self.0.send_modify(|told| told.push(("mobile", on)));
    }
}

#[tokio::test]
async fn network_manager_hears_what_it_has_not_done_itself() {
    let mut computer = Computer::new();
    let daemon = Daemon::start(&mut computer);
    let told = NetworkManager::default();
    let service = daemon.service("org.freedesktop.NetworkManager");
    let place = "/org/freedesktop/NetworkManager";
    let _service = service.serve_at(place, told.clone()).build().await.unwrap();
    let mut told = told.0.subscribe();
    let state = computer.file("NetworkManager.state");
    computer
        .run(&[Wifi, Wwan, Bluetooth], async |kernel| {
            // A key. Without a file, everything is on for NetworkManager.
            kernel.press(Wifi);
            told.wait_for(|told| told[..] == [("Wi-Fi", false)])
                .await
                .unwrap();
            std::fs::write(&state, "[main]\nWirelessEnabled=false\nWWANEnabled=true\n").unwrap();
            kernel.press(Wifi);
            told.wait_for(|told| told[1..] == [("Wi-Fi", true)])
                .await
                .unwrap();
            // NetworkManager itself writes it down and turns the switch then.
            std::fs::write(&state, "[main]\nWirelessEnabled=false\nWWANEnabled=true\n").unwrap();
            turn(&kernel.wishes(), Wifi, false).unwrap();
            are(kernel, Wifi, &[false]).await;
            kernel.press(Bluetooth);
            kernel.press(Wwan);
            told.wait_for(|told| told.len() > 2).await.unwrap();
        })
        .await;
    assert_eq!(told.borrow()[2..], [("mobile", false)]);
    assert_eq!(computer.kept(Wifi), "off\n");
}

/// The state of each radio, as BlueZ says it.
struct BlueZ(Arc<Mutex<Vec<&'static str>>>);

type Objects = HashMap<zbus::OwnedObjectPath, HashMap<String, HashMap<String, zbus::OwnedVariant>>>;

#[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
impl BlueZ {
    fn get_managed_objects(&self) -> Objects {
        let radios = self.0.lock().unwrap().clone();
        let object = |(number, state): (usize, &str)| {
            let path = format!("/org/bluez/hci{number}").try_into().unwrap();
            let state = Variant::from(state).try_into().unwrap();
            let radio = HashMap::from([("PowerState".to_owned(), state)]);
            (
                path,
                HashMap::from([("org.bluez.Adapter1".to_owned(), radio)]),
            )
        };
        radios.into_iter().enumerate().map(object).collect()
    }
}

#[tokio::test]
async fn bluetooth_that_a_program_has_turned_off_stays_off() {
    let mut computer = Computer::new();
    let daemon = Daemon::start(&mut computer);
    let states = Arc::new(Mutex::new(Vec::new()));
    let mut service: Option<Connection> = None;
    let cases: [(&[&str], bool); 7] = [
        // It doesn't run.
        (&[], true),
        // No radio is there, one that is on, and one that is just coming.
        (&[], true),
        (&["on"], true),
        (&["off-enabling"], true),
        // Off means all of them.
        (&["off", "on"], true),
        // The switch has done it, and says so itself.
        (&["off-blocked"], true),
        (&["off", "off"], false),
    ];
    for (number, (now, on)) in cases.into_iter().enumerate() {
        if number == 1 {
            let bluez = daemon.service("org.bluez");
            let bluez = bluez.serve_at("/", BlueZ(Arc::clone(&states)));
            service = Some(bluez.build().await.unwrap());
        }
        *states.lock().unwrap() = now.to_vec();
        computer
            .run(&[Bluetooth], async |kernel| {
                let places = computer.places(kernel);
                keep_bluetooth(&places, &computer.bus).await.unwrap();
                are(kernel, Bluetooth, &[on]).await;
            })
            .await;
        let word = if on { "on\n" } else { "off\n" };
        assert_eq!(computer.kept(Bluetooth), word, "{now:?}");
    }
    drop(service);
}
