//! What this computer is, in words. The facts come from [`doma_hardware`], which reads them once, when the window opens.

use doma_hardware::{Battery, Disk, Display, Machine};
use doma_share::words::{plain, size};

/// One line of what is built in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    pub icon: &'static str,
    pub what: &'static str,
    pub is: String,
}

/// Those that say something, with commas between them.
fn joined<const N: usize>(parts: [String; N]) -> String {
    let parts: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    parts.join(", ")
}

fn cores(machine: &Machine) -> String {
    match machine.cores {
        0 => String::new(),
        1 => "1 core".into(),
        n => format!("{n} cores"),
    }
}

fn gigabytes(machine: &Machine) -> String {
    const GIB: u64 = 1 << 30;
    match machine.memory {
        0 => String::new(),
        bytes => format!("{} GB", (bytes + GIB / 2) / GIB),
    }
}

/// `Intel Core i5-6300U, 2 cores`
pub fn processor(machine: &Machine) -> String {
    joined([plain(&machine.processor), cores(machine)])
}

/// `20 GB of memory`
pub fn memory(machine: &Machine) -> String {
    match gigabytes(machine) {
        none if none.is_empty() => none,
        some => format!("{some} of memory"),
    }
}

/// `256 GB, 118 GB free, SAMSUNG MZNTY256HDHP-000L7`
fn disk(disk: &Disk) -> String {
    let free = match disk.free {
        None => String::new(),
        Some(0) => "nothing free".into(),
        Some(free) => format!("{} free", size(free)),
    };
    joined([size(disk.size), free, plain(&disk.name)])
}

/// `Built in, 14″, 1920 × 1080`
fn display(display: &Display) -> String {
    let name = match display.built_in {
        true => "Built in".into(),
        false => plain(&display.name),
    };
    let inches = display.inches.map(|inches| {
        let inches = format!("{inches:.1}");
        format!("{}″", inches.trim_end_matches(".0"))
    });
    let pixels = display.pixels.map(|(w, h)| format!("{w} × {h}"));
    joined([name, inches.unwrap_or_default(), pixels.unwrap_or_default()])
}

/// `Holds 84% of what it held when new, 412 cycles`
fn battery(battery: &Battery) -> String {
    let holds = battery.health.map(|health| match health {
        100.. => "Holds as much as when it was new".into(),
        health => format!("Holds {health}% of what it held when new"),
    });
    let cycles = battery.cycles.map(|cycles| match cycles {
        1 => "1 cycle".into(),
        n => format!("{n} cycles"),
    });
    joined([holds.unwrap_or_default(), cycles.unwrap_or_default()])
}

/// Everything that is built in, in the order in which people ask about it. A line that would say nothing isn't there.
pub fn built_in(machine: &Machine) -> Vec<Built> {
    let gigabytes = joined([gigabytes(machine), plain(&machine.memory_kind)]);
    let first = [
        ("computer", "Computer", plain(&machine.model)),
        ("processor", "Processor", processor(machine)),
        ("memory", "Memory", gigabytes),
    ];
    let disks = machine.disks.iter().map(|d| ("storage", "Disk", disk(d)));
    let cards = machine.cards.iter();
    let cards = cards.map(|name| ("graphics", "Graphics", plain(name)));
    let displays = machine.displays.iter();
    let displays = displays.map(|d| ("display", "Display", display(d)));
    let network = machine.network.iter().map(|adapter| {
        let name = match adapter.name.as_str() {
            "" => "There, without a name".into(),
            name => plain(name),
        };
        match adapter.wireless {
            true => ("wifi", "Wi-Fi", name),
            false => ("tray-wired", "Network", name),
        }
    });
    let sound = machine.sound.iter();
    let sound = sound.map(|name| ("speaker", "Sound", plain(name)));
    let batteries = machine.batteries.iter();
    let batteries = batteries.map(|b| ("battery", "Battery", battery(b)));
    first
        .into_iter()
        .chain(disks)
        .chain(cards)
        .chain(displays)
        .chain(network)
        .chain(sound)
        .chain(batteries)
        .filter(|(_, _, is)| !is.is_empty())
        .map(|(icon, what, is)| Built { icon, what, is })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_hardware::fake;

    #[test]
    fn a_laptop_in_words() {
        let root = tempfile::tempdir().unwrap();
        let machine = fake::machine(root.path()).unwrap();
        let lines = built_in(&machine);
        let words: Vec<(&str, &str)> = lines.iter().map(|b| (b.what, b.is.as_str())).collect();
        let expected = [
            ("Computer", "Lenovo ThinkPad T460s"),
            ("Processor", "Intel Core i5-6300U, 2 cores"),
            ("Memory", "20 GB, DDR4"),
            ("Disk", "256 GB, 118 GB free, SAMSUNG MZNTY256HDHP-000L7"),
            ("Graphics", "Intel HD Graphics 520"),
            ("Display", "Built in, 14″, 1920 × 1080"),
            ("Wi-Fi", "Intel Wireless 8260"),
            ("Network", "Intel Ethernet Connection I219-LM"),
            ("Sound", "Realtek ALC293"),
            ("Battery", "Holds 84% of what it held when new, 412 cycles"),
            ("Battery", "Holds 80% of what it held when new"),
        ];
        assert_eq!(words, expected);
    }

    #[test]
    fn a_computer_that_says_nothing_has_no_empty_lines() {
        assert_eq!(built_in(&Machine::default()), []);
    }
}
