//! What a display is called.
//!
//! The profile knows a display by maker, model and serial number, so that it finds its place on any connector. A panel that
//! says nothing about itself, as in many laptops, has the name of its connector.

use smithay_drm_extras::display_info;

/// Who made it, and which one it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub name: String,
    /// What is printed on it.
    pub title: String,
    pub make: String,
    pub model: String,
    pub serial: String,
}

/// Reads what the display says about itself.
pub fn identify(
    device: &impl smithay::reexports::drm::control::Device,
    connector: smithay::reexports::drm::control::connector::Handle,
    label: &str,
) -> Identity {
    let info = display_info::for_connector(device, connector);
    let info = info.as_ref();
    combine(
        label,
        info.and_then(|info| info.make()),
        info.and_then(|info| info.model()),
        info.and_then(|info| info.serial()),
    )
}

fn combine(
    label: &str,
    make: Option<String>,
    model: Option<String>,
    serial: Option<String>,
) -> Identity {
    let clean = |text: Option<String>| {
        let text = text.unwrap_or_default();
        // It comes from the display, and ends up in files and on the screen.
        let words = text
            .split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|word| !word.is_empty());
        words.collect::<Vec<_>>().join(" ")
    };
    let (make, model, serial) = (short(&clean(make)), clean(model), clean(serial));
    // Without a name in plain text, the model is a number that means nothing to anybody.
    let model_says_something = !model.is_empty() && !model.starts_with("0x");
    if !model_says_something && serial.is_empty() {
        return Identity {
            name: label.into(),
            title: label.into(),
            make: or_unknown(make),
            model: or_unknown(model),
            serial,
        };
    }
    let parts = [make.as_str(), model.as_str(), serial.as_str()];
    let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    Identity {
        name: parts.join(" "),
        title: if model_says_something {
            model.clone()
        } else {
            label.into()
        },
        make: or_unknown(make),
        model: or_unknown(model),
        serial,
    }
}

fn or_unknown(text: String) -> String {
    if text.is_empty() {
        "Unknown".into()
    } else {
        text
    }
}

/// `Dell Inc.` is `Dell` to everybody but its lawyers.
fn short(make: &str) -> String {
    let mut rest = make;
    let endings = [
        ".",
        ",",
        " Inc",
        " Corp",
        " Corporation",
        " Co",
        " Ltd",
        " Company",
        " GmbH",
        " AG",
        " LLC",
    ];
    while let Some(shorter) = endings
        .iter()
        .find_map(|ending| rest.strip_suffix(ending))
        .filter(|shorter| !shorter.trim().is_empty())
    {
        rest = shorter.trim_end();
    }
    rest.into()
}

/// Two displays of one kind without serial numbers would share a place. From the second one on, the connector is part of the
/// name.
pub fn tell_apart(names: &mut [(String, String)]) {
    for index in 1..names.len() {
        let (before, rest) = names.split_at_mut(index);
        let (name, label) = &mut rest[0];
        if before.iter().any(|(other, _)| other == name) {
            *name = format!("{name} ({label})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(make: &str, model: &str, serial: &str) -> Identity {
        let some = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        combine("DP-1", some(make), some(model), some(serial))
    }

    #[test]
    fn a_name_is_maker_model_and_serial_number() {
        let display = named("Dell Inc.", "U2723QE", "7J2K");
        assert_eq!(display.name, "Dell U2723QE 7J2K");
        assert_eq!(display.title, "U2723QE");
        assert_eq!(named("Example Co., Ltd.", "EX", "").name, "Example EX");
        assert_eq!(named("Inc.", "EX", "").name, "Inc EX");
    }

    #[test]
    fn a_panel_that_says_nothing_has_the_name_of_its_connector() {
        for display in [
            named("", "", ""),
            named("AU Optronics", "", ""),
            named("AU Optronics", "0x213D", ""),
        ] {
            assert_eq!((&*display.name, &*display.title), ("DP-1", "DP-1"));
        }
        assert_eq!(named("", "", "").make, "Unknown");
        assert_eq!(named("Maker", "0x213D", "99").name, "Maker 0x213D 99");
    }

    #[test]
    fn a_display_cant_put_control_characters_into_a_file() {
        assert_eq!(named("A\nB", " C\u{1b}[0m\t", "D").name, "A B C [0m D");
    }

    #[test]
    fn twins_are_told_apart_by_their_connectors() {
        let mut names = ["DP-1", "DP-2", "HDMI-A-1"].map(|label| ("Same".into(), label.into()));
        names[2].0 = "Other".into();
        tell_apart(&mut names);
        assert_eq!(
            names.map(|(name, _)| name),
            ["Same", "Same (DP-2)", "Other"]
        );
    }
}
