//! The sound devices of this computer, in words for people.

use doma_hardware::Files;
use doma_hardware::devices::{Device, Devices, Group, Place, State};
use doma_platform::sound::{Sort, SoundDevice};

/// A line in the list of the tab Hardware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub sort: &'static str,
    pub icon: &'static str,
    /// Empty if nobody says it.
    pub maker: String,
    pub place: &'static str,
    pub works: bool,
}

/// Those of the computer that this runs on. Takes a moment.
pub fn here() -> Vec<Part> {
    let all = Devices::read(&Files::here(), &Default::default()).all;
    let sound = all.iter().filter(|device| device.group == Group::Sound);
    sound.map(part).collect()
}

fn part(device: &Device) -> Part {
    let name = match device.name.as_str() {
        "" => "Sound device",
        name => name,
    };
    let name_says = |word: &str| name.to_lowercase().contains(word);
    let (sort, icon) = match device.place {
        _ if name_says("headset") => ("Headset", "headphones"),
        _ if name_says("headphone") => ("Headphones", "headphones"),
        _ if name_says("microphone") => ("Microphone", "microphone"),
        _ if name_says("speaker") => ("Loudspeaker", "speaker"),
        Place::Usb { .. } => ("Sound device", "speaker"),
        _ => ("Sound card", "speaker"),
    };
    let place = match device.place {
        Place::Usb {
            built_in: false, ..
        } => "USB",
        Place::Bluetooth => "Bluetooth",
        Place::Unknown => "Not known",
        _ => "Built in",
    };
    Part {
        name: name.into(),
        sort,
        icon,
        maker: device.maker.clone(),
        place,
        works: !matches!(device.state, State::Problem(_)),
    }
}

/// Adds what is connected without a cable, which only the sound server knows as a sound device.
pub fn with_bluetooth(
    parts: &[Part],
    outputs: &[SoundDevice],
    inputs: &[SoundDevice],
) -> Vec<Part> {
    let mut all = parts.to_vec();
    let without_cable = |list: &[SoundDevice]| {
        let list = list.iter().filter(|device| device.bluetooth);
        list.cloned().collect::<Vec<_>>()
    };
    let (outputs, inputs) = (without_cable(outputs), without_cable(inputs));
    let hears = |name: &str| inputs.iter().any(|input| input.name == name);
    let only_hears = |input: &&SoundDevice| !outputs.iter().any(|output| output.name == input.name);
    for device in outputs.iter().chain(inputs.iter().filter(only_hears)) {
        let (sort, icon) = match device.sort {
            Sort::Microphone => ("Microphone", "microphone"),
            _ if hears(&device.name) => ("Headset", "headphones"),
            Sort::Headphones => ("Headphones", "headphones"),
            _ => ("Loudspeaker", "speaker"),
        };
        all.push(Part {
            name: device.name.clone(),
            sort,
            icon,
            maker: String::new(),
            place: "Bluetooth",
            works: true,
        });
    }
    all
}
