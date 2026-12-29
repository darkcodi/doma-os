//! The pages as they look and as a person uses them: clicks and keys, through layout and hit test.
//!
//! With `DOMA_PICTURES` set to a folder, each state leaves a picture there to look at.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use doma_desktop::several::Several;
use doma_look::LookPlace;
use doma_platform::network::Network as _;
use doma_profile::{Display, Projection};
use doma_toolkit::{Harness, MouseButton};
use tokio::sync::watch;

use super::system::Computer;
use crate::app::{APP, ControlPanel};
use crate::folders::Folders;
use crate::gallery;
use crate::page::AnyPage;
use crate::pages::devices::Known;
use crate::pages::devices::bluetooth_page::BluetoothPage;
use crate::pages::devices::displays::{Mode, SECONDS, Screen, Seen};
use crate::pages::devices::screens::Screens;
use crate::pages::devices::view::displays::LAYOUT;
use crate::pages::devices::wifi_page::WifiPage;
use crate::pages::display::Display as Properties;
use crate::service::{Answer, Fault};
use crate::testing::{Fake, NOW};
use crate::words::Clock;

/// The two screens of the mock, without a socket.
struct Desk {
    state: watch::Sender<Known<Seen>>,
    before: Mutex<Option<Vec<Screen>>>,
    projected: Mutex<Vec<(Projection, Option<u32>)>>,
}

impl Desk {
    fn new() -> Arc<Desk> {
        let screen = |name: &str, x, y, width, height, modes: &[(u32, u32, u32)]| Screen {
            display: Display {
                main: false,
                name: format!("Maker {name} 001"),
                on: true,
                x,
                y,
                width,
                height,
                refresh: modes[0].2,
                scale: 1.0,
                rotation: 0,
            },
            title: name.into(),
            copy: false,
            modes: modes
                .iter()
                .map(|&(width, height, refresh)| Mode {
                    width,
                    height,
                    refresh,
                })
                .collect(),
        };
        let screens = vec![
            screen(
                "Studio 27",
                0,
                0,
                2560,
                1440,
                &[
                    (2560, 1440, 144_000),
                    (2560, 1440, 60_000),
                    (1920, 1200, 60_000),
                    (1920, 1080, 60_000),
                    (1280, 720, 60_000),
                ],
            ),
            screen("Side 24", 2560, 140, 1920, 1200, &[(1920, 1200, 60_000)]),
        ];
        Arc::new(Desk {
            state: watch::Sender::new(Known::Seen(Seen {
                screens,
                trial: None,
                several: Several::default(),
            })),
            before: Mutex::default(),
            projected: Mutex::default(),
        })
    }

    /// What the compositor says after a choice, on a laptop or on another computer.
    fn show(&self, show: Projection, laptop: bool) {
        let mut screens = self.screens();
        let first = &mut screens[0];
        first.display.on = show != Projection::OnlySecond;
        first.title = if laptop { "Laptop" } else { "Studio 27" }.into();
        let second = &mut screens[1];
        second.display.on = matches!(show, Projection::Extend | Projection::OnlySecond);
        second.copy = show == Projection::Duplicate;
        let plugged = screens.iter().map(|screen| doma_desktop::Screen {
            name: screen.display.name.clone(),
            title: screen.title.clone(),
            built_in: screen.title == "Laptop",
            ..Default::default()
        });
        let several = Several::of(&plugged.collect::<Vec<_>>(), Some(show));
        self.state.send_replace(Known::Seen(Seen {
            screens,
            trial: None,
            several,
        }));
    }

    fn screens(&self) -> Vec<Screen> {
        let state = self.state.borrow();
        state.seen().expect("screens").screens.clone()
    }

    fn go_back_now(&self) {
        if let Some(screens) = self.before.lock().expect("no panic").take() {
            self.state.send_replace(Known::Seen(Seen {
                screens,
                trial: None,
                several: Several::default(),
            }));
        }
    }
}

#[derive(Clone)]
struct Shared(Arc<Desk>);

impl Screens for Shared {
    fn state(&self) -> watch::Receiver<Known<Seen>> {
        self.0.state.subscribe()
    }

    fn try_layout(&self, displays: Vec<Display>) -> Answer<()> {
        let mut screens = self.0.screens();
        let old = screens.clone();
        self.0.before.lock().expect("no panic").get_or_insert(old);
        for (screen, display) in screens.iter_mut().zip(displays) {
            screen.display = display;
        }
        self.0.state.send_replace(Known::Seen(Seen {
            screens,
            trial: Some(SECONDS),
            several: Several::default(),
        }));
        Box::pin(async { Ok(()) })
    }

    fn keep(&self) -> Answer<()> {
        let kept = self.0.before.lock().expect("no panic").take().is_some();
        let screens = self.0.screens();
        self.0.state.send_replace(Known::Seen(Seen {
            screens,
            trial: None,
            several: Several::default(),
        }));
        Box::pin(async move { kept.then_some(()).ok_or_else(|| Fault::new("Too late.")) })
    }

    fn go_back(&self) -> Answer<()> {
        self.0.go_back_now();
        Box::pin(async { Ok(()) })
    }

    fn project(&self, show: Projection, seconds: Option<u32>) {
        let mut projected = self.0.projected.lock().expect("no panic");
        projected.push((show, seconds));
        drop(projected);
        self.0.show(show, true);
    }
}

/// What a control says about itself.
struct Shown {
    name: String,
    value: Option<String>,
    checked: Option<bool>,
    disabled: bool,
    rows: usize,
}

struct Sheet {
    app: Harness<ControlPanel>,
    computer: Computer,
    service: Fake,
    desk: Arc<Desk>,
}

impl Sheet {
    fn open(page: &'static str) -> Sheet {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime");
        let mut computer = runtime.block_on(Computer::new());
        let desk = Desk::new();
        computer.screens = Some(Arc::new(Shared(desk.clone())));
        let service = Fake::new();
        let (system, services) = (Arc::new(computer.clone()), service.clone());
        let app = Harness::new(APP, move |mut start, cx| {
            let folders = Folders {
                home: "/nowhere".into(),
                profile: "/nowhere".into(),
            };
            let gallery = Arc::new(gallery::Look(LookPlace::built_in()));
            let pages: Vec<Box<dyn AnyPage>> = vec![
                Box::new(WifiPage::new(system.clone())),
                Box::new(BluetoothPage::new(system.clone())),
                Box::new(Properties::new(folders, gallery, system.clone())),
            ];
            start.args = vec![format!("doma:settings/{page}")];
            ControlPanel::new(
                Arc::new(services.clone()),
                Clock::fixed(NOW),
                pages,
                start,
                cx,
            )
        });
        Sheet {
            app,
            computer,
            service,
            desk,
        }
    }

    fn until(&mut self, what: &str, id: &str, is_so: impl Fn(&Shown) -> bool) {
        self.app.wait_until(what, |app| {
            if !app.has(id) {
                return false;
            }
            let node = app.node(id);
            is_so(&Shown {
                name: node.name,
                value: node.value,
                checked: node.checked,
                disabled: node.disabled,
                rows: node.children.iter().map(|group| group.children.len()).sum(),
            })
        });
    }

    fn picture(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("DOMA_PICTURES").map(PathBuf::from) {
            std::fs::create_dir_all(&folder).expect("a folder for pictures");
            let path = folder.join(format!("{name}.png"));
            self.app.save_picture(path).expect("a picture");
        }
        let window = self.app.active_window().to_owned();
        let (forgotten, _) = self.app.repaint(&window);
        // The laptop of 1920 × 1080 has this much room at 200%, between the taskbar and the title.
        let (_, height) = self.app.size_of(&window);
        assert!(height <= 473.0, "{name} is {height} high");
        assert_eq!(forgotten, 0, "{name}: something changed and wasn't drawn");
    }

    fn names(&self, list: &str) -> Vec<String> {
        let rows = self.app.node(list).children;
        rows.into_iter().map(|row| row.name).collect()
    }
}

/// The tray leads here when a network needs a password.
#[test]
fn an_address_leads_to_the_password_of_a_network() {
    let mut settings = Sheet::open("wifi/network/Lindqvist%20%C3%B6");
    settings.until("the networks", "settings.wifi.network.atelier", |_| true);
    assert!(
        !settings.app.has("settings.wifi.password"),
        "nobody has that name"
    );
    let mut settings = Sheet::open("wifi/network/%4Cindqvist");
    settings.until("the field", "settings.wifi.password", |_| true);
    assert!(settings.app.node("settings.wifi.password").focused);
}

#[test]
fn connects_to_a_network_by_mouse_and_keyboard() {
    let mut settings = Sheet::open("wifi");
    settings.picture("wifi-1-opening");
    settings.until("the networks", "settings.wifi.network.atelier", |_| true);
    settings.picture("wifi-2-connected");
    assert_eq!(
        settings.names("settings.wifi.networks.group.0"),
        [
            "Atelier",
            "Atelier Guests",
            "Harbor Cafe",
            "Lindqvist",
            "Printer-7F20"
        ]
    );
    let app = &mut settings.app;
    app.click("settings.wifi.network.lindqvist");
    assert!(app.node("settings.wifi.connect").disabled);
    app.click("settings.wifi.password");
    app.type_text("just a guess");
    let field = app.node("settings.wifi.password");
    assert_ne!(field.value.as_deref(), Some("just a guess"));
    settings.picture("wifi-3-password");
    settings.app.press("Return");
    settings.until("a sentence", "settings.wifi.trouble", |node| {
        node.name.contains("Lindqvist")
    });
    assert!(settings.app.node("settings.wifi.password").focused);
    settings.picture("wifi-4-wrong-password");

    // The keyboard alone is enough.
    settings.app.click("settings.wifi.network.lindqvist");
    settings.app.press("Down");
    settings.app.press("Up");
    settings.app.press("Up");
    settings.app.press("Return");
    settings.until(
        "a connection",
        "settings.wifi.network.harbor-cafe",
        |node| node.value.as_deref() == Some("Connected"),
    );
    settings.picture("wifi-5-open-network");
}

#[test]
fn includes_a_password() {
    let mut settings = Sheet::open("wifi");
    let include = "settings.wifi.password-in-repo";
    settings.until("the tick box", include, |node| node.checked == Some(false));
    settings.app.click(include);
    settings.until("a tick", include, |node| node.checked == Some(true));
    let service = settings.service.clone();
    settings.app.wait_until("an entry", |_| {
        service
            .file("doma.toml")
            .contains("password = \"wifi-atelier\"")
    });
    settings.picture("wifi-6-included");
}

#[test]
fn includes_the_password_of_a_network_that_is_somewhere_else() {
    let mut settings = Sheet::open("wifi");
    let far = "settings.wifi.network.summer-house";
    settings.until("the networks", far, |node| {
        node.value.as_deref() == Some("Saved")
    });
    settings.app.click(far);
    let include = "settings.wifi.password-in-repo";
    settings.until("the tick box", include, |node| node.checked == Some(false));
    assert!(settings.app.has("settings.wifi.forget"));
    settings.app.click(include);
    let service = settings.service.clone();
    settings.app.wait_until("an entry", |_| {
        let profile = service.file("doma.toml");
        profile.contains("password = \"wifi-summer-house\"")
    });
    settings.picture("wifi-11-remembered");
    let passwords = settings.computer.kept().passwords.clone();
    assert_eq!(passwords["wifi-summer-house"], "mind the step");
    // An open one has nothing that could be included, and says so.
    settings.app.click("settings.wifi.network.train");
    assert!(!settings.app.has(include));
    let about = settings.app.node("settings.wifi.about-include");
    assert!(about.name.starts_with("It has no password"));
    settings.picture("wifi-12-nothing-to-include");
}

#[test]
fn the_list_moves_only_when_nobody_is_there() {
    use doma_platform::network::Security;
    let mut settings = Sheet::open("wifi");
    let list = "settings.wifi.networks";
    settings.until("the networks", "settings.wifi.network.train", |_| true);
    let air = settings.computer.network.clone();
    let rows = |settings: &Sheet| {
        let groups = settings.app.node(list).children.into_iter();
        let rows = groups.flat_map(|group| group.children);
        rows.map(|row| row.name).collect::<Vec<String>>()
    };
    let before = rows(&settings);
    settings.app.hover("settings.wifi.network.harbor-cafe");
    air.router("Printer-7F20", Security::Open, None, 3);
    air.router("Phone", Security::Open, None, 3);
    let phone = "settings.wifi.network.phone";
    settings.until("the new one", phone, |_| true);
    let mut now = rows(&settings);
    assert_eq!(now.pop().as_deref(), Some("Phone"));
    now.retain(|name| name != "New");
    assert_eq!(now, before);
    settings.picture("wifi-13-held");
    settings.app.hover("settings.wifi.on");
    let now = rows(&settings);
    let place = |name: &str| now.iter().position(|row| row == name).expect("a row");
    assert!(place("Phone") < place("Harbor Cafe"));
    assert!(place("Printer-7F20") < place("Harbor Cafe"));

    // The same for the arrow keys, until something has been chosen with them.
    settings.app.click("settings.wifi.network.harbor-cafe");
    settings.app.hover("settings.wifi.on");
    settings.app.press("Down");
    let before = rows(&settings);
    air.router(
        "Lindqvist",
        Security::Password,
        Some("the neighbour's own"),
        0,
    );
    let lindqvist = "settings.wifi.network.lindqvist";
    settings.app.wait_until("a weaker signal", |app| {
        let row = app.node(lindqvist);
        row.children
            .iter()
            .any(|sign| sign.name == "Very weak, secured")
    });
    assert_eq!(rows(&settings), before);
}

#[test]
fn wifi_off_dims_the_list_and_long_names_are_cut() {
    use doma_platform::network::Security;
    let mut settings = Sheet::open("wifi");
    let air = settings.computer.network.clone();
    for n in 0..30 {
        let name = format!("{n:02} The network of number {n}");
        air.router(&name, Security::Password, Some("long enough"), n % 4);
    }
    settings.until("more networks", "settings.wifi.networks", |node| {
        node.rows > 10
    });
    settings.picture("wifi-7-many");
    settings.app.click("settings.wifi.on");
    settings.until("the switch", "settings.wifi.on", |node| {
        node.checked == Some(false)
    });
    settings.app.wait_until("a state without Wi-Fi", |_| {
        air.state()
            .borrow()
            .wifi
            .as_ref()
            .is_some_and(|wifi| !wifi.on)
    });
    settings.picture("wifi-8-off");
    air.stop();
    settings.until("words", "settings.wifi.state", |_| true);
    settings.picture("wifi-9-gone");
    assert!(settings.app.has("settings.wifi.try-again"));
}

#[test]
fn pairs_a_device() {
    let mut settings = Sheet::open("bluetooth");
    settings.until("the devices", "settings.bluetooth.device.0", |_| true);
    settings.picture("bluetooth-1-devices");
    settings.app.click("settings.bluetooth.add");
    settings.until("devices nearby", "settings.bluetooth.near.1", |_| true);
    settings.picture("bluetooth-2-near");
    settings.app.click("settings.bluetooth.near.0");
    settings.app.click("settings.bluetooth.pair");
    settings.until("a question", "settings.bluetooth.question", |node| {
        node.name.contains("493 021")
    });
    settings.picture("bluetooth-3-question");
    settings.app.press("Return");
    settings.app.wait_until("a new device", |app| {
        let names = app.node("settings.bluetooth.devices").children;
        names.iter().any(|row| row.name == "Ana's phone")
    });
    settings.picture("bluetooth-4-paired");
}

#[test]
fn there_is_room_for_a_list_and_a_warning() {
    use doma_platform::bluetooth::{FakeDevice, Sort};
    use doma_platform::network::Security;
    let mut settings = Sheet::open("wifi");
    for n in 0..3 {
        let air = &settings.computer.network;
        air.router(&format!("Boat {n}"), Security::Open, None, 1);
    }
    settings.computer.kept().needs_recovery_key = true;
    let include = "settings.wifi.password-in-repo";
    settings.until("the last network", "settings.wifi.network.boat-2", |_| true);
    settings.app.click(include);
    settings.until("the way out", "settings.wifi.recovery-key", |_| true);
    let height = |settings: &Sheet, id: &str| settings.app.node(id).bounds.height;
    let networks = height(&settings, "settings.wifi.networks");
    assert!(networks >= 4.0 * 18.0 + 23.0, "{networks}");
    settings.picture("wifi-10-no-recovery-key");

    let mut settings = Sheet::open("bluetooth");
    for n in 0..3 {
        settings.computer.bluetooth.device(FakeDevice {
            address: format!("5{n}"),
            name: format!("Old printer {n}"),
            sort: Sort::Other,
            battery: None,
            ask: None,
            code: String::new(),
        });
    }
    settings.until("the devices", "settings.bluetooth.device.2", |_| true);
    settings.app.click("settings.bluetooth.add");
    settings.until("devices nearby", "settings.bluetooth.near.3", |_| true);
    settings.computer.bluetooth.script().deny();
    settings.app.click("settings.bluetooth.pair");
    let trouble = "settings.bluetooth.pair-trouble";
    settings.until("a sentence", trouble, |_| true);
    settings.picture("bluetooth-5-trouble");
    // Both lists still have something to choose.
    let (header, row) = (19.0 + 1.0 + 4.0, 18.0);
    let devices = height(&settings, "settings.bluetooth.devices");
    assert!(devices >= header + row, "{devices}");
    let near = height(&settings, "settings.bluetooth.near");
    assert!(near >= header + 2.0 * row, "{near}");
}

#[test]
fn long_names_stay_in_their_places() {
    use doma_platform::bluetooth::{FakeDevice, Sort};
    use doma_platform::network::Security;
    let mut settings = Sheet::open("wifi");
    // As long as a name can be, and with wide letters.
    let name = "WWW Museum of the Moon and Waves";
    let air = &settings.computer.network;
    air.router(name, Security::Password, Some("moon and waves"), 4);
    let row = "settings.wifi.network.www-museum-of-the-moon-and-waves";
    settings.until("the network", row, |_| true);
    settings.app.click(row);
    settings.until("the field", "settings.wifi.password", |_| true);
    settings.picture("wifi-14-long");

    let mut settings = Sheet::open("bluetooth");
    settings.computer.bluetooth.device(FakeDevice {
        address: "77".into(),
        name: "The headphones of somebody who gives everything a name that never ends ".repeat(3),
        sort: Sort::Other,
        battery: None,
        ask: None,
        code: String::new(),
    });
    settings.until("the devices", "settings.bluetooth.device.2", |_| true);
    settings.app.click("settings.bluetooth.add");
    settings.until("devices nearby", "settings.bluetooth.near.1", |_| true);
    settings.picture("bluetooth-6-long");
}

#[test]
fn drags_a_screen_and_keeps_the_layout() {
    let mut settings = Sheet::open("displays");
    settings.picture("displays-0-opening");
    let screen = "settings.displays.screen.1";
    settings.until("the screens", screen, |_| true);
    settings.app.wait();
    settings.picture("displays-1");
    let before = settings.desk.screens()[0].display.clone();

    settings.app.point_at(screen, 0.5, 0.5);
    settings.app.press_button(MouseButton::Left);
    let from = settings.app.node(screen).bounds;
    let (x, y) = (from.x + from.width / 2.0, from.y + from.height / 2.0);
    settings.app.move_to(x + 100.0, y + 20.0);
    settings.app.move_to(x + 220.0, y + 10.0);
    settings.picture("displays-2-dragging");
    settings.app.release_button(MouseButton::Left);
    let confirm = "settings.displays.confirm";
    settings.app.wait_until("the question", |app| {
        app.windows().iter().any(|window| window.key == LAYOUT)
    });
    settings.app.activate_window(LAYOUT);
    settings.picture("displays-3-countdown");
    settings.app.pass(Duration::from_secs(1));
    assert_eq!(
        settings.app.node("settings.displays.trial.more").name,
        "The previous one returns in 14 seconds."
    );
    settings.app.click(confirm);
    settings
        .app
        .wait_until("the answer", |app| app.windows().len() == 1);
    assert_ne!(settings.desk.screens()[0].display, before);
    let service = settings.service.clone();
    settings.app.wait_until("the hardware settings", |_| {
        service
            .file("hosts/desktop/hardware.toml")
            .contains("Studio 27")
    });
    settings.app.activate_window("display");
    settings.picture("displays-4-kept");
}

#[test]
fn changes_a_screen_by_keyboard_and_goes_back() {
    let mut settings = Sheet::open("displays");
    settings.until("the menus", "settings.displays.scale", |node| {
        node.value.as_deref() == Some("100%")
    });
    settings.app.click("settings.displays.scale");
    let items = settings.app.open_menu();
    let texts: Vec<&str> = items.iter().map(|item| item.text.as_str()).collect();
    assert_eq!(texts, ["100%", "125%", "150%", "200%"]);
    settings.picture("displays-5-menu");
    settings.app.click("settings.displays.scale.3");
    settings.app.wait_until("the question", |app| {
        app.windows().iter().any(|window| window.key == LAYOUT)
    });
    settings.app.activate_window(LAYOUT);
    // Closing the question means no.
    settings.app.close(LAYOUT);
    settings
        .app
        .wait_until("one window", |app| app.windows().len() == 1);
    assert_eq!(settings.desk.screens()[0].display.scale, 1.0);

    // With the arrow keys, the screen goes to the other side.
    settings.app.activate_window("display");
    settings.app.click("settings.displays.screen.2");
    settings.app.press("Left");
    let desk = settings.desk.clone();
    settings
        .app
        .wait_until("a new layout", |_| desk.screens()[1].display.x == 0);
}

#[test]
fn night_light_is_chosen() {
    let mut settings = Sheet::open("displays/night-light");
    let warmer = "settings.night-light.warmer";
    settings.until("the choices", warmer, |node| !node.disabled);
    settings.app.click(warmer);
    assert_eq!(settings.app.node(warmer).checked, Some(true));
    let service = settings.service.clone();
    settings.app.wait_until("the profile", |_| {
        service.file("doma.toml").contains("warmth = 2700")
    });
}

#[test]
fn the_screens_stand_in_the_middle_at_every_scale() {
    let mut settings = Sheet::open("displays");
    settings.until("the screens", "settings.displays.screen.2", |_| true);
    for scale in [1.0, 1.25, 1.5, 2.0] {
        settings.app.set_scale(scale);
        settings.app.wait();
        let bounds = |id: &str| settings.app.node(id).bounds;
        let plane = bounds("settings.displays.plane");
        let (first, second) = (
            bounds("settings.displays.screen.1"),
            bounds("settings.displays.screen.2"),
        );
        let left = first.x - plane.x;
        let right = plane.x + plane.width - (second.x + second.width);
        assert!((left - right).abs() <= 3.0, "{left} and {right} at {scale}");
        settings.picture(&format!("displays-6-{scale}"));
    }
}

#[test]
fn what_several_screens_show_is_a_list_below_them() {
    for scale in [1.0, 1.5, 2.0] {
        let mut settings = Sheet::open("displays");
        settings.app.set_scale(scale);
        let list = "settings.displays.projection";
        let value = |settings: &mut Sheet, wanted: &str| {
            settings.until("the list", list, |node| {
                node.value.as_deref() == Some(wanted)
            });
        };
        settings.until("the screens", "settings.displays.screen.1", |_| true);
        assert!(!settings.app.has(list), "nothing to choose");
        settings.desk.show(Projection::Extend, true);
        value(&mut settings, "Extend: one large desktop");
        settings.picture(&format!("projection-{scale}-1-extend"));
        settings.app.click(list);
        settings.picture(&format!("projection-{scale}-2-list"));
        settings.app.click("settings.displays.projection.1");
        value(&mut settings, "Duplicate: the same picture");
        let screen = settings.app.node("settings.displays.screen.1");
        assert_eq!(screen.name, "1 | 2: The same picture");
        settings.picture(&format!("projection-{scale}-3-duplicate"));
        let service = settings.service.clone();
        settings.app.wait_until("the hardware settings", |_| {
            let hardware = service.file("hosts/desktop/hardware.toml");
            hardware.contains("= \"duplicate\"")
        });
        // Super+P has changed it, on a computer without a panel.
        settings.desk.show(Projection::OnlySecond, false);
        value(&mut settings, "Screen 2 only");
        settings.picture(&format!("projection-{scale}-4-only"));
        // The taskbar asks about this one, and writes it down.
        settings.app.click(list);
        settings.app.click("settings.displays.projection.0");
        value(&mut settings, "Laptop only");
        let projected = settings.desk.projected.lock().expect("no panic").clone();
        let wanted = [
            (Projection::Duplicate, None),
            (Projection::OnlyFirst, Some(SECONDS)),
        ];
        assert_eq!(projected, wanted);
        assert_eq!(settings.app.windows().len(), 1);
        let hardware = service.file("hosts/desktop/hardware.toml");
        assert!(!hardware.contains("only-first"), "{hardware}");
    }
}

#[test]
fn main_screen_checkbox_writes_the_selected_display_without_starting_a_trial() {
    let mut settings = Sheet::open("displays");
    settings.until("the screens", "settings.displays.screen.2", |_| true);
    settings.app.click("settings.displays.screen.2");
    settings.app.click("settings.displays.main");
    let service = settings.service.clone();
    settings.app.wait_until("Main saved", |_| {
        service
            .file("hosts/desktop/hardware.toml")
            .contains("main = true")
    });
    assert_eq!(settings.app.windows().len(), 1);
    assert!(settings.desk.before.lock().unwrap().is_none());
}

#[test]
fn wifi_refresh_keeps_the_list_and_selected_network_on_screen() {
    let mut settings = Sheet::open("wifi");
    let refresh = "settings.wifi.refresh";
    let status = "settings.wifi.scanning";
    settings.until("opening scan finished", refresh, |node| !node.disabled);
    settings.app.click("settings.wifi.network.lindqvist");
    let gate = settings.computer.network.script().hold();
    settings.app.click(refresh);
    assert!(settings.app.node(refresh).disabled);
    assert_eq!(settings.app.node(status).name, "Looking for networks…");
    assert!(settings.app.has("settings.wifi.network.atelier"));
    assert!(settings.app.has("settings.wifi.password"));
    settings.picture("wifi-15-refresh");
    gate.open();
    settings.until("scan finished", status, |node| node.name.is_empty());
    assert!(settings.app.has("settings.wifi.password"));
}
