//! The lid of a laptop that exists only in the virtual machine. Its displays are no panels, so a closed lid switches none of
//! them off: this is the laptop in its dock.

use std::{fs::File, io::Write};

use rustix::ioctl::{IntegerSetter, NoArg, Setter, ioctl};

pub const NAME: &str = "Doma's lid of a test";

const SWITCH: u16 = 5;
const LID: u16 = 0;

#[repr(C)]
struct Setup {
    bus: u16,
    vendor: u16,
    product: u16,
    version: u16,
    name: [u8; 80],
    effects: u32,
}

pub struct Lid(File);

impl Lid {
    /// It is open.
    pub fn plug_in() -> Lid {
        let device = File::options()
            .write(true)
            .open("/dev/uinput")
            .expect("the driver uinput");
        let mut name = [0; 80];
        name[..NAME.len()].copy_from_slice(NAME.as_bytes());
        let setup = Setup {
            bus: 0x19,
            vendor: 0,
            product: 5,
            version: 1,
            name,
            effects: 0,
        };
        // SAFETY for all of them: the numbers and the memory are what linux/uinput.h says.
        unsafe {
            ioctl(
                &device,
                IntegerSetter::<0x4004_5564>::new_usize(SWITCH.into()),
            )
            .expect("a kind");
            ioctl(&device, IntegerSetter::<0x4004_556d>::new_usize(LID.into())).expect("a switch");
            ioctl(&device, Setter::<0x405c_5503, _>::new(setup)).expect("a name");
            ioctl(&device, NoArg::<0x5501>::new()).expect("a lid");
        }
        Lid(device)
    }

    pub fn close(&mut self, closed: bool) {
        for (kind, code, value) in [(SWITCH, LID, i32::from(closed)), (0, 0, 0)] {
            // The kernel fills in the time.
            let mut event = [0_u8; 24];
            event[16..18].copy_from_slice(&kind.to_ne_bytes());
            event[18..20].copy_from_slice(&code.to_ne_bytes());
            event[20..].copy_from_slice(&value.to_ne_bytes());
            self.0.write_all(&event).expect("an event");
        }
    }
}
