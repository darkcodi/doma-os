//! Device Manager as a person sees it: clicks and keys through the real layout, on a made-up laptop.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-devices --test window` writes a picture of every state.

use doma_devices::app::{APP, DeviceManager, Msg};
use doma_devices::outside::Outside;
use doma_hardware::devices::{Beside, Devices};
use doma_hardware::{Files, fake};
use doma_toolkit::{Cx, Harness};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};

const FINGERS: &str = "devices.device.1-9";
const WIFI: &str = "devices.device.0000:04:00.0";

/// The laptop, and what was opened from its windows.
struct Laptop {
    root: tempfile::TempDir,
    beside: Mutex<Beside>,
    opened: Mutex<Vec<(String, Vec<String>)>>,
}

#[derive(Clone)]
struct Pretended(Arc<Laptop>);

impl Outside for Pretended {
    fn listen(&mut self, _: &mut Cx<Msg>) {}

    fn look(&mut self, cx: &mut Cx<Msg>) {
        let laptop = self.0.clone();
        cx.work(move || {
            let files = Files::new(laptop.root.path());
            let found = Devices::read(&files, &laptop.beside.lock().unwrap());
            Msg::Found(Box::new(found), true)
        });
    }

    fn open(&mut self, app: &'static str, what: &'static [&'static str], _: &mut Cx<Msg>) {
        let what = what.iter().map(|what| what.to_string()).collect();
        self.0.opened.lock().unwrap().push((app.into(), what));
    }
}

type App = Harness<DeviceManager>;

fn laptop() -> Arc<Laptop> {
    let root = tempfile::tempdir().unwrap();
    fake::thinkpad(root.path()).unwrap();
    Arc::new(Laptop {
        root,
        beside: Mutex::new(fake::beside()),
        opened: Mutex::default(),
    })
}

impl Laptop {
    fn at(&self) -> &Path {
        self.root.path()
    }
}

fn open(laptop: &Arc<Laptop>) -> App {
    let pretended = Pretended(laptop.clone());
    let mut app = Harness::with(APP, 1.0, Value::Null, Vec::new(), move |start, cx| {
        DeviceManager::with(pretended.clone(), start, cx)
    });
    app.wait();
    app
}

fn picture(app: &mut App, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let path = Path::new(&folder).join(format!("{name}.png"));
        app.set_scale(1.5);
        app.save_picture(path).unwrap();
        app.set_scale(1.0);
    }
}

fn windows(app: &App) -> Vec<String> {
    app.windows()
        .iter()
        .map(|window| window.title.clone())
        .collect()
}

#[test]
fn the_problem_is_there_at_once() {
    let laptop = laptop();
    let mut app = open(&laptop);
    picture(&mut app, "devices");
    assert_eq!(app.node("devices.sum").name, "1 device has a problem");
    // Its group is open, and the others are closed.
    assert_eq!(app.node(FINGERS).value.as_deref(), Some("No driver"));
    assert!(!app.has(WIFI));
    app.double_click(FINGERS);
    app.wait();
    picture(&mut app, "problem");
    let status = "This device has no driver, so it can't be used.";
    assert_eq!(app.node("device.status").name, status);
    assert!(
        app.node("device.advice")
            .name
            .contains("sign in with your password")
    );
    assert_eq!(
        app.node("device.place").name,
        "Port 9 of USB bus 1, built in"
    );
    app.click("device.copy");
    let text = app.clipboard().clone();
    assert!(text.contains("Hardware ID: USB 138a:0090"), "{text}");
    assert!(text.contains("Computer: Lenovo ThinkPad T460s"), "{text}");
    assert!(
        !text.contains("d2a5eb7c5c1f"),
        "a serial number is nobody's business"
    );
    app.click("device.details");
    picture(&mut app, "problem-details");
    app.click("device.private");
    app.click("device.copy");
    assert!(app.clipboard().contains("d2a5eb7c5c1f"));
    app.press("Escape");
    assert_eq!(windows(&app), ["Device Manager"]);
}

#[test]
fn a_device_shows_its_driver() {
    let laptop = laptop();
    let mut app = open(&laptop);
    // By keyboard: to the group, open it, and to the device.
    app.type_text("net");
    app.press("Right");
    app.press("Down");
    app.press("Down");
    assert!(app.node(WIFI).selected);
    app.press("Return");
    app.wait();
    assert_eq!(windows(&app)[1], "Intel Wireless 8260 Properties");
    assert_eq!(
        app.node("device.status").name,
        "This device is working properly."
    );
    picture(&mut app, "wifi");
    app.click("device.driver");
    picture(&mut app, "wifi-driver");
    assert_eq!(app.node("device.driver").name, "Driver");
    assert_eq!(app.node("device.version").name, "Comes with Linux 6.18.2");
    let firmware = "36.ca7b901d.0 8000C-36.ucode";
    assert_eq!(app.node("device.firmware").name, firmware);
    app.click("device.details");
    picture(&mut app, "wifi-details");
    assert_eq!(
        app.node("device.fact.hardware-id").value.as_deref(),
        Some("PCI 8086:24f3")
    );
    app.click("device.close");
    assert_eq!(windows(&app), ["Device Manager"]);
}

#[test]
fn what_comes_and_goes_shows() {
    let laptop = laptop();
    let mut app = open(&laptop);
    assert_eq!(app.node("devices.status").name, "36 devices");
    let words = [
        ("manufacturer", "Prolific"),
        ("product", "USB-Serial Controller"),
        ("removable", "removable"),
    ];
    let at = fake::usb(
        laptop.at(),
        "1-2",
        ["067b", "2303"],
        &[(["ff", "00", "00"], "")],
        &words,
    )
    .unwrap();
    app.press("F5");
    app.wait();
    assert_eq!(app.node("devices.sum").name, "2 devices have a problem");
    app.double_click("devices.device.1-2");
    app.wait();
    app.click("device.step");
    assert_eq!(laptop.opened.lock().unwrap()[0].0, "updates");
    // Its window goes with it.
    std::fs::remove_file(laptop.at().join("sys/bus/usb/devices/1-2")).unwrap();
    std::fs::remove_dir_all(laptop.at().join(at)).unwrap();
    app.activate_window("main");
    app.press("F5");
    app.wait();
    assert_eq!(windows(&app), ["Device Manager"]);
    assert_eq!(app.node("devices.status").name, "36 devices");
}

#[test]
fn a_radio_that_is_off_leads_to_its_switch() {
    let laptop = laptop();
    fake::write(laptop.at(), "sys/class/rfkill/rfkill2/soft", "1\n").unwrap();
    let mut app = open(&laptop);
    app.click("devices.group.network.open");
    app.wait();
    assert_eq!(app.node(WIFI).value.as_deref(), Some("Switched off"));
    app.double_click(WIFI);
    app.wait();
    picture(&mut app, "wifi-off");
    app.click("device.step");
    let wifi = vec!["doma:settings/wifi".to_string()];
    assert_eq!(
        *laptop.opened.lock().unwrap(),
        [("settings".to_string(), wifi)]
    );
}

#[test]
fn profile_groups_devices_but_keeps_this_laptops_windows_local() {
    let mut app = open(&laptop());
    assert_eq!(app.preferences(), json!({"by": "Sort"}));
    app.resize("main", 440.0, 1000.0);
    app.click("devices.menu.view");
    app.click("devices.by-connection");
    app.double_click(FINGERS);
    app.wait();
    assert_eq!(app.preferences(), json!({"by": "Connection"}));
    let mut saved = app.saved();
    assert!(saved["app"].get("by").is_none());
    assert_eq!(saved["app"]["sheets"][0]["id"], "1-9");
    saved["app"]["by"] = json!("Sort");
    app.restart_with(saved);
    app.wait();
    assert_eq!(windows(&app).len(), 2);
    app.activate_window("main");
    assert!(!app.has("devices.group.network"));
    app.set_preferences(json!({}));
    assert!(app.has("devices.group.network"));
    assert_eq!(windows(&app).len(), 2);
    app.set_preferences(json!({"by": "Connection"}));
    assert!(!app.has("devices.group.network"));
    app.click("devices.menu.view");
    app.click("devices.by-sort");
    assert_eq!(app.preferences(), json!({"by": "Sort"}));
}

#[test]
fn by_connection_a_device_is_below_its_port() {
    let laptop = laptop();
    let mut app = open(&laptop);
    // High enough for all of them.
    app.resize("main", 440.0, 1000.0);
    app.click("devices.menu.view");
    app.click("devices.by-connection");
    app.wait();
    picture(&mut app, "by-connection");
    let row = app.node("devices.device.0000:00:14.0");
    assert_eq!(row.expanded, Some(true));
    assert!(app.has(FINGERS));
    // The same after a restart, and what was selected and open, too.
    app.click(FINGERS);
    app.press("Alt+Return");
    app.wait();
    app.restart();
    app.wait();
    assert_eq!(windows(&app).len(), 2);
    app.activate_window("main");
    assert!(app.node(FINGERS).selected);
    app.press("Ctrl+C");
    assert!(app.clipboard().starts_with("Validity VFS7500"));
}

#[test]
fn a_computer_that_says_nothing_shows_itself() {
    let laptop = Arc::new(Laptop {
        root: tempfile::tempdir().unwrap(),
        beside: Mutex::default(),
        opened: Mutex::default(),
    });
    let mut app = open(&laptop);
    assert_eq!(app.node("devices.device.computer").name, "This computer");
    assert_eq!(app.node("devices.sum").name, "No problems found");
    app.click("devices.device.computer");
    app.press("Alt+Return");
    app.wait();
    assert_eq!(app.node("device.name").name, "This computer");
}
