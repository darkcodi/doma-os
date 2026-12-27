//! What is on USB, inside of the computer and plugged into it.

use super::{Device, Finder, Group, Place, Problem, State};
use crate::files::Files;
use crate::names::{maker, plain, with_maker};

/// One of the things that a device does. Each can have a driver of its own.
struct Part {
    at: String,
    /// What it is for: class, subclass and protocol.
    class: [u8; 3],
    has_driver: bool,
}

fn parts(files: &Files, name: &str) -> Vec<Part> {
    let at = format!("sys/bus/usb/devices/{name}");
    let start = format!("{name}:");
    let inside = files.names(&at);
    let inside = inside.iter().filter(|inside| inside.starts_with(&start));
    let parts = inside.map(|part| {
        let at = format!("{at}/{part}");
        let number = |what: &str| {
            let text = files.read(format!("{at}/{what}")).unwrap_or_default();
            u8::from_str_radix(&text, 16).unwrap_or(0xff)
        };
        Part {
            class: [
                "bInterfaceClass",
                "bInterfaceSubClass",
                "bInterfaceProtocol",
            ]
            .map(number),
            has_driver: files.has(format!("{at}/driver")),
            at,
        }
    });
    parts.collect()
}

/// `1-9.2` is port 2 of the hub in port 9 of bus 1.
pub(super) fn place(name: &str, built_in: bool) -> Option<Place> {
    let (bus, ports) = name.split_once('-')?;
    let ports: Result<Vec<u32>, _> = ports.split('.').map(str::parse).collect();
    Some(Place::Usb {
        bus: bus.parse().ok()?,
        ports: ports.ok()?,
        built_in,
    })
}

/// The device on USB that something in this folder is a part of.
pub(super) fn around(files: &Files, folder: &std::path::Path) -> Option<String> {
    let mut above = folder.ancestors();
    let found = above.find(|folder| folder.join("idVendor").exists())?;
    let name = crate::last(found);
    (files.has(format!("sys/bus/usb/devices/{name}")) && !name.starts_with("usb"))
        .then(|| name.to_owned())
}

/// Its name, and that of its maker, by what it says itself. Many built-in ones say nothing, and the list of all devices helps.
pub(super) fn name(files: &Files, usb: &str) -> (String, String) {
    let at = format!("sys/bus/usb/devices/{usb}");
    let numbers = files.read(format!("{at}/dev")).unwrap_or_default();
    let notes = files.notes(&format!("c{numbers}"));
    let known = |key: &str| notes.get(key).cloned().unwrap_or_default();
    let own = |what: &str| plain(&files.read(format!("{at}/{what}")).unwrap_or_default());
    let or = |text: String, other: &str| {
        if text.is_empty() {
            plain(&known(other))
        } else {
            text
        }
    };
    let from = or(own("manufacturer"), "ID_VENDOR_FROM_DATABASE");
    let model = or(own("product"), "ID_MODEL_FROM_DATABASE");
    let name = match model.is_empty() {
        true => String::new(),
        false => with_maker(&maker(&from), &model),
    };
    (name, from)
}

/// Fingerprint readers have no class of their own. Their makers are few, though, and most of them say it in the name.
fn reads_fingers(name: &str, vendor: &str, parts: &[Part]) -> bool {
    let makers = [
        "138a", "08ff", "147e", "1c7a", "27c6", "2808", "10a5", "06cb",
    ];
    let name = name.to_lowercase();
    let is_open = parts.iter().all(|part| !part.has_driver);
    let silent = parts.iter().any(|part| part.class[0] == 0xff);
    is_open && (name.contains("fingerprint") || silent && makers.contains(&vendor))
}

/// The models of Validity for which libfprint has no driver, by its own list.
fn has_no_reader(vendor: &str, product: &str) -> bool {
    let known = [
        "0006", "0007", "003a", "003c", "003d", "003f", "0090", "0092", "0094", "0097", "009d",
        "00a6", "00ab",
    ];
    vendor == "138a" && known.contains(&product)
}

pub(super) fn add(finder: &mut Finder) {
    let files = finder.files;
    let mut overloads = Vec::new();
    for usb in files.names("sys/bus/usb/devices") {
        if usb.contains(':') {
            continue;
        }
        let at = format!("sys/bus/usb/devices/{usb}");
        for port in overloaded(files, &usb) {
            overloads.push((files.place(&at), port));
        }
        // What the kernel makes up for each bus. The controller stands for it.
        if usb.starts_with("usb") {
            continue;
        }
        let say = |what: &str| files.read(format!("{at}/{what}")).unwrap_or_default();
        let (name, maker) = name(files, &usb);
        let (vendor, product) = (say("idVendor"), say("idProduct"));
        let parts = parts(files, &usb);
        let (group, main) = sort(files, &parts, &name, &vendor);
        let folder = files.place(&at);
        // A keyboard or a mouse, and nothing else.
        let is_input = main.is_some_and(|part| part.class[0] == 0x03);
        if is_input
            && finder
                .owner(&folder.join("x"))
                .is_some_and(|d| d.folder == folder)
        {
            continue;
        }
        let mut device = Device {
            id: usb.clone(),
            group,
            name,
            maker,
            place: place(&usb, say("removable") == "fixed").unwrap_or_default(),
            folder,
            called: vec![usb.clone()],
            ..Device::default()
        };
        let driven = parts.iter().filter(|part| part.has_driver);
        let driven = main
            .filter(|part| part.has_driver)
            .or(driven.into_iter().next());
        if let Some(part) = driven {
            device.driven_by(files, &part.at);
        }
        device.state = state(files, main, &device, &vendor, &product);
        if say("authorized") == "0" {
            device.state = State::Problem(Problem::LockedOut);
        }
        if matches!(device.state, State::Problem(Problem::NoDriver)) {
            let wants = main.and_then(|part| files.read(format!("{}/modalias", part.at)));
            device.wants = wants;
        }
        about(files, &at, &mut device);
        for part in &parts {
            for network in files.names(format!("{}/net", part.at)) {
                finder.beside.about_network(files, &network, &mut device);
            }
            for radio in files.names(format!("{}/bluetooth", part.at)) {
                device.called.push(radio);
            }
        }
        finder.all.push(device);
    }
    for (folder, port) in overloads {
        finder.blame(&folder, Problem::Overload { port });
    }
    for name in finder.log.unrecognized() {
        // It worked with the next try, or it has gone.
        if is_empty(files, &name) || finder.all.iter().any(|device| device.id == name) {
            continue;
        }
        finder.all.push(Device {
            place: place(&name, false).unwrap_or_default(),
            state: State::Problem(Problem::Unrecognized),
            id: name,
            ..Device::default()
        });
    }
}

/// Whether nothing is in the port for a device with this name. Older kernels don't say.
fn is_empty(files: &Files, name: &str) -> bool {
    let port = match (name.rsplit_once('.'), name.split_once('-')) {
        (Some((hub, port)), _) => format!("{hub}/{hub}:1.0/{hub}-port{port}"),
        (None, Some((bus, port))) => format!("usb{bus}/{bus}-0:1.0/usb{bus}-port{port}"),
        _ => return true,
    };
    let state = files.read(format!("sys/bus/usb/devices/{port}/state"));
    state.as_deref() == Some("not attached")
}

/// Whether a part does this.
type Is = fn(&Files, &Part) -> bool;

/// What a device is by the most important thing it does, and which of its parts that is.
fn sort<'a>(
    files: &Files,
    parts: &'a [Part],
    name: &str,
    vendor: &str,
) -> (Group, Option<&'a Part>) {
    if reads_fingers(name, vendor, parts) {
        return (Group::Fingerprint, parts.first());
    }
    let ways: [(Group, Is); 13] = [
        (Group::Bluetooth, |_, part| part.class == [0xe0, 0x01, 0x01]),
        (Group::Cameras, |_, part| part.class[0] == 0x0e),
        (Group::Printers, |_, part| part.class[0] == 0x07),
        (Group::SmartCards, |_, part| part.class[0] == 0x0b),
        (Group::Network, |files, part| {
            files.has(format!("{}/net", part.at))
        }),
        (Group::Sound, |_, part| part.class[0] == 0x01),
        (Group::Storage, |_, part| part.class[0] == 0x08),
        (Group::Network, |_, part| {
            matches!(
                part.class,
                [0x02, 0x06 | 0x0d | 0x0e, _] | [0xe0, 0x01, 0x03]
            )
        }),
        (Group::Ports, |files, part| {
            let inside = files.names(&part.at);
            inside
                .iter()
                .any(|name| name == "tty" || name.starts_with("ttyUSB"))
        }),
        (Group::Usb, |_, part| part.class[0] == 0x09),
        (Group::Others, |_, part| part.class[0] == 0x03),
        // Pictures from a camera or a phone: programs ask for them by themselves.
        (Group::Others, |_, part| part.class[0] == 0x06),
        (Group::Others, |_, part| part.class[0] != 0xfe),
    ];
    let found = ways.iter().find_map(|(group, is)| {
        let part = parts.iter().find(|part| is(files, part))?;
        Some((*group, Some(part)))
    });
    found.unwrap_or((Group::Others, None))
}

fn state(
    files: &Files,
    main: Option<&Part>,
    device: &Device,
    vendor: &str,
    product: &str,
) -> State {
    if device.group == Group::Fingerprint {
        let never = has_no_reader(vendor, product);
        return State::Problem(Problem::NoFingerprints { never });
    }
    // These have no driver in the kernel. A program or a service talks to them.
    let open = |part: &Part| {
        let says = files
            .read(format!("{}/interface", part.at))
            .unwrap_or_default();
        matches!(part.class[0], 0x06 | 0x07 | 0x0b | 0xfe) || says.contains("MTP")
    };
    match main {
        Some(part) if part.has_driver => State::Works,
        Some(part) if open(part) => State::Alone,
        _ if device.driver.is_some() => State::Works,
        _ => State::Problem(Problem::NoDriver),
    }
}

fn about(files: &Files, at: &str, device: &mut Device) {
    let say = |what: &str| files.read(format!("{at}/{what}")).unwrap_or_default();
    device.fact(
        "Hardware ID",
        format!("USB {}:{}", say("idVendor"), say("idProduct")),
    );
    let version = say("bcdDevice");
    if let Some((whole, part)) = version.split_at_checked(2) {
        device.fact(
            "Revision",
            format!("{}.{part}", whole.trim_start_matches('0')),
        );
    }
    let speed = match say("speed").as_str() {
        "1.5" => "USB 1, 1.5 Mbit/s",
        "12" => "USB 1, 12 Mbit/s",
        "480" => "USB 2, 480 Mbit/s",
        "5000" => "USB 3, 5 Gbit/s",
        "10000" => "USB 3, 10 Gbit/s",
        "20000" => "USB 3, 20 Gbit/s",
        _ => "",
    };
    device.fact("Connection", speed);
    device.fact("Power", say("bMaxPower").replace("mA", " mA at most"));
    device.private("Serial number", say("serial"));
}

/// The ports of a hub that were switched off since the computer started, because something took too much power.
fn overloaded(files: &Files, hub: &str) -> Vec<u32> {
    let bus = hub.strip_prefix("usb");
    let part = match bus {
        Some(bus) => format!("{bus}-0:1.0"),
        None => format!("{hub}:1.0"),
    };
    let at = format!("sys/bus/usb/devices/{hub}/{part}");
    let ports = files.names(&at);
    let ports = ports.iter().filter_map(|port| {
        let number = port.rsplit_once("-port")?.1.parse().ok()?;
        let times = files.number(format!("{at}/{port}/over_current_count"))?;
        (times > 0).then_some(number)
    });
    ports.collect()
}
