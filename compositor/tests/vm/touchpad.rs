//! A touchpad, a mouse and a TrackPoint that exist only in the virtual machine, to see what becomes of the hands on them.

use std::{fs::File, io::Write, time::Duration};

use rustix::ioctl::{IntegerSetter, NoArg, Setter, ioctl};

/// What it says about itself. The kernel, udev and libinput have to take it for a real one.
pub const NAME: &str = "Doma's touchpad of a test";
/// 100 × 60 millimeters.
const SIZE: (i32, i32) = (100 * DOTS, 60 * DOTS);
/// Steps in a millimeter.
pub const DOTS: i32 = 40;

const KEY: u16 = 1;
const REL: u16 = 2;
const ABS: u16 = 3;
pub const LEFT: u16 = 0x110;
const RIGHT: u16 = 0x111;
pub const MIDDLE: u16 = 0x112;
const TOUCHED: u16 = 0x14a;
/// How many fingers there are: one, two.
const COUNT: [u16; 2] = [0x145, 0x14d];
const X: u16 = 0;
const Y: u16 = 1;
const WHEEL: u16 = 8;
const SLOT: u16 = 0x2f;
const FINGER_X: u16 = 0x35;
const FINGER_Y: u16 = 0x36;
const FINGER: u16 = 0x39;

#[repr(C)]
struct Setup {
    bus: u16,
    vendor: u16,
    product: u16,
    version: u16,
    name: [u8; 80],
    effects: u32,
}

#[repr(C)]
struct AxisSetup {
    code: u16,
    value: i32,
    least: i32,
    most: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

/// What a device can do, as numbers of the kernel.
#[derive(Default)]
struct Parts<'a> {
    kinds: &'a [u16],
    keys: &'a [u16],
    /// Ways that it can go, and wheels.
    ways: &'a [u16],
    properties: &'a [u16],
    /// Each with its end and how fine it is.
    axes: &'a [(u16, i32, i32)],
}

fn plug_in(name: &str, bus: u16, parts: &Parts) -> File {
    let device = File::options()
        .write(true)
        .open("/dev/uinput")
        .expect("the driver uinput");
    // SAFETY for all of them: the numbers and the memory are what linux/uinput.h says.
    for kind in parts.kinds {
        let kind = usize::from(*kind);
        unsafe { ioctl(&device, IntegerSetter::<0x4004_5564>::new_usize(kind)) }.expect("a kind");
    }
    for key in parts.keys {
        let key = usize::from(*key);
        unsafe { ioctl(&device, IntegerSetter::<0x4004_5565>::new_usize(key)) }.expect("a key");
    }
    for way in parts.ways {
        let way = usize::from(*way);
        unsafe { ioctl(&device, IntegerSetter::<0x4004_5566>::new_usize(way)) }.expect("a way");
    }
    for property in parts.properties {
        let property = usize::from(*property);
        unsafe { ioctl(&device, IntegerSetter::<0x4004_556e>::new_usize(property)) }
            .expect("a property");
    }
    for (code, most, resolution) in parts.axes {
        let axis = AxisSetup {
            code: *code,
            value: 0,
            least: 0,
            most: *most,
            fuzz: 0,
            flat: 0,
            resolution: *resolution,
        };
        unsafe { ioctl(&device, Setter::<0x401c_5504, _>::new(axis)) }.expect("an axis");
    }
    let mut letters = [0; 80];
    letters[..name.len()].copy_from_slice(name.as_bytes());
    let setup = Setup {
        bus,
        vendor: 0,
        product: 1,
        version: 1,
        name: letters,
        effects: 0,
    };
    unsafe { ioctl(&device, Setter::<0x405c_5503, _>::new(setup)) }.expect("a name");
    unsafe { ioctl(&device, NoArg::<0x5501>::new()) }.expect("a device");
    device
}

/// All of it happens at once.
fn happen(mut device: &File, events: &[(u16, u16, i32)]) {
    for (kind, code, value) in events.iter().chain(&[(0, 0, 0)]) {
        // The kernel fills in the time.
        let mut event = [0_u8; 24];
        event[16..18].copy_from_slice(&kind.to_ne_bytes());
        event[18..20].copy_from_slice(&code.to_ne_bytes());
        event[20..].copy_from_slice(&value.to_ne_bytes());
        device.write_all(&event).expect("an event");
    }
    // Hands are slow. What comes faster than this isn't taken for one.
    std::thread::park_timeout(Duration::from_millis(12));
}

/// A mouse, or the stick between the keys, which the kernel takes for a mouse too.
pub struct Mouse(File);

impl Mouse {
    pub const NAME: &str = "Doma's mouse of a test";
    pub const STICK: &str = "Doma's TrackPoint of a test";

    /// On USB.
    pub fn plug_in() -> Mouse {
        let parts = Parts {
            kinds: &[KEY, REL],
            keys: &[LEFT, RIGHT, MIDDLE],
            ways: &[X, Y, WHEEL],
            ..Parts::default()
        };
        Mouse(plug_in(Mouse::NAME, 3, &parts))
    }

    /// In a keyboard on USB, which is what can be taken for a mouse most easily.
    pub fn stick() -> Mouse {
        let parts = Parts {
            kinds: &[KEY, REL],
            keys: &[LEFT, RIGHT, MIDDLE],
            ways: &[X, Y],
            // It moves the pointer, and it is a stick.
            properties: &[0, 5],
            ..Parts::default()
        };
        Mouse(plug_in(Mouse::STICK, 3, &parts))
    }

    /// Goes this far, in 20 small steps.
    pub fn push(&self, x: i32, y: i32) {
        for _ in 0..20 {
            happen(&self.0, &[(REL, X, x / 20), (REL, Y, y / 20)]);
        }
    }

    pub fn turn_wheel(&self, by: i32) {
        happen(&self.0, &[(REL, WHEEL, by)]);
    }

    pub fn press(&self, button: u16, down: bool) {
        happen(&self.0, &[(KEY, button, i32::from(down))]);
    }
}

pub struct Touchpad {
    device: File,
    /// The number of each finger that is down.
    fingers: Vec<i32>,
    next: i32,
}

impl Touchpad {
    pub fn plug_in() -> Touchpad {
        let parts = Parts {
            kinds: &[KEY, ABS],
            keys: &[LEFT, TOUCHED, COUNT[0], COUNT[1]],
            // It moves the pointer, and all of it is one button.
            properties: &[0, 2],
            axes: &[
                (X, SIZE.0, DOTS),
                (Y, SIZE.1, DOTS),
                (SLOT, 4, 0),
                (FINGER_X, SIZE.0, DOTS),
                (FINGER_Y, SIZE.1, DOTS),
                (FINGER, 65535, 0),
            ],
            ..Parts::default()
        };
        Touchpad {
            device: plug_in(NAME, 0x18, &parts),
            fingers: Vec::new(),
            next: 0,
        }
    }

    /// From now on the fingers are here, in millimeters from the top left corner, and nowhere else.
    pub fn touch(&mut self, fingers: &[(i32, i32)]) {
        let mut events = Vec::new();
        for slot in 0..fingers.len().max(self.fingers.len()) {
            events.push((ABS, SLOT, slot as i32));
            let Some((x, y)) = fingers.get(slot) else {
                events.push((ABS, FINGER, -1));
                continue;
            };
            if slot >= self.fingers.len() {
                events.push((ABS, FINGER, self.next));
                self.fingers.push(self.next);
                self.next += 1;
            }
            events.push((ABS, FINGER_X, x * DOTS));
            events.push((ABS, FINGER_Y, y * DOTS));
        }
        self.fingers.truncate(fingers.len());
        if let Some((x, y)) = fingers.first() {
            events.extend([(ABS, X, x * DOTS), (ABS, Y, y * DOTS)]);
        }
        events.push((KEY, TOUCHED, i32::from(!fingers.is_empty())));
        for (index, key) in COUNT.into_iter().enumerate() {
            events.push((KEY, key, i32::from(fingers.len() == index + 1)));
        }
        happen(&self.device, &events);
    }

    /// Presses all of it down with fingers at these places, and lets go.
    pub fn click(&mut self, fingers: &[(i32, i32)]) {
        self.touch(fingers);
        self.touch(fingers);
        for down in [1, 0] {
            happen(&self.device, &[(KEY, LEFT, down)]);
        }
        self.touch(&[]);
    }

    pub fn tap(&mut self) {
        self.touch(&[(50, 25)]);
        self.touch(&[(50, 25)]);
        self.touch(&[]);
    }

    /// Two fingers push the paper up, by 20 millimeters.
    pub fn push_up(&mut self) {
        for step in 0..=20 {
            self.touch(&[(40, 40 - step), (60, 40 - step)]);
        }
        self.touch(&[]);
    }
}
