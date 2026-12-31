//! The compositor on displays that a driver of the kernel shows. They belong to virtio-gpu, and vkms adds more. The VM test
//! of Nix does the same with its own driver.

use std::path::PathBuf;

use clap::Args;

use crate::machine::{Machine, Shared};
use crate::{Common, Result};

/// The first one is number 0. The rules for devices name them.
const GROUPS: [&str; 13] = [
    "root", "tty", "input", "video", "render", "kvm", "audio", "disk", "cdrom", "dialout", "tape",
    "lp", "users",
];

#[derive(Debug, Args)]
pub struct Displays {
    /// The program of compositor/tests/drm.rs
    program: PathBuf,
    #[command(flatten)]
    common: Common,
    /// A folder with nix/store/…-seatd, for changing consoles
    #[arg(long)]
    seatd: Option<PathBuf>,
    /// How many graphics cards
    #[arg(long, default_value_t = 1)]
    cards: u32,
    /// What kind they are
    #[arg(long, default_value = "virtio-gpu-pci,xres=1280,yres=800")]
    device: String,
}

impl Displays {
    pub fn run(self) -> Result<bool> {
        let shared = Shared::new(self.common.keep.as_deref())?;
        shared.copy(&self.program, "program")?;
        shared.write("start", include_str!("displays/start.sh"))?;
        shared.write("arguments", &self.common.name)?;
        shared.write("etc/passwd", "root:x:0:0:root:/root:/bin/bash\n")?;
        let groups = GROUPS.iter().enumerate();
        let groups: String = groups
            .map(|(number, name)| format!("{name}:x:{number}:\n"))
            .collect();
        shared.write("etc/group", &groups)?;
        for name in ["/etc/ld.so.cache", "/etc/udev/hwdb.bin"].map(PathBuf::from) {
            if let (true, Some(file)) = (name.exists(), name.file_name()) {
                shared.copy(&name, PathBuf::from("etc").join(file))?;
            }
        }
        if self.seatd.is_some() {
            shared.write("has-nix", "")?;
        }

        let mut machine = Machine::new("vkms.create_default_dev=0")?;
        machine.add(["-nic", "none"]);
        for card in 0..self.cards {
            machine.plug(&format!("{},id=card{card}", self.device));
        }
        machine.plug("virtio-keyboard-pci");
        machine.plug("virtio-mouse-pci");
        machine.share(&shared)?;
        if let Some(seatd) = &self.seatd {
            machine.share_folder("nix", &seatd.join("nix"), true);
        }
        // The tests wake it by themselves when they have put it to sleep.
        machine.run(shared, self.common.time, false)
    }
}
