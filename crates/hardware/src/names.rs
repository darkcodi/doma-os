//! The names of devices, as people know them. The lists of all devices have them in the words of their makers.

use crate::files::Notes;

/// `Intel` for "Intel Corporation", and `AMD` for "Advanced Micro Devices, Inc. [AMD/ATI]".
pub fn maker(name: &str) -> String {
    const ENDS: &[&str] = &[
        ",",
        " Inc",
        " Corp",
        " Co.",
        " Co ",
        " Ltd",
        " Limited",
        " Semiconductor",
        " Sensors",
        " Electronics",
        " Technologies",
        " Technology",
        " COMPUTER",
    ];
    let name = name.trim();
    if let Some((_, short)) = name.strip_suffix(']').and_then(|n| n.rsplit_once('[')) {
        return short.split('/').next().unwrap_or_default().into();
    }
    let end = ENDS.iter().filter_map(|end| name.find(end)).min();
    match name[..end.unwrap_or(name.len())].trim() {
        "LENOVO" => "Lenovo".into(),
        name => name.into(),
    }
}

/// The name on the box. The list of devices has up to three for one: "Navi 48 [Radeon RX 9070/9070 XT] (Radeon RX 9070 XT
/// 16GB)". In front is what its makers called it, then what graphics are sold as, and at last what is on exactly this one.
/// That last name can also be the one of the laptop it is built into, and then it says nothing.
pub fn short_model(name: &str, is_graphics: bool) -> String {
    let split = |name: &str, open: char, close: char| {
        let (front, inside) = name.trim().strip_suffix(close)?.rsplit_once(open)?;
        Some((front.trim().to_string(), inside.trim().to_string()))
    };
    let (rest, exact) = match split(name, '(', ')') {
        Some((rest, exact)) => (rest, Some(exact)),
        None => (name.trim().to_string(), None),
    };
    let name = match split(&rest, '[', ']') {
        Some((_, sold_as)) if is_graphics => sold_as,
        Some((front, _)) => front,
        None => rest,
    };
    let first = |name: &str| name.split([' ', '(']).next().map(str::to_string);
    let exact = exact.filter(|exact| first(exact) == first(&name));
    exact.unwrap_or(name)
}

/// `Intel HD Graphics 520`, from the notes of udev. `None` if nobody has a name for it.
pub fn device_name(notes: &Notes, is_graphics: bool) -> Option<String> {
    let model = match (notes.get("ID_MODEL_FROM_DATABASE"), notes.get("ID_MODEL")) {
        (Some(name), _) => short_model(name, is_graphics),
        // What the device says itself, with a line for each blank.
        (None, Some(name)) => name.replace('_', " "),
        (None, None) => return None,
    };
    let from = notes.get("ID_VENDOR_FROM_DATABASE");
    Some(with_maker(
        &from.map(|name| maker(name)).unwrap_or_default(),
        &model,
    ))
}

/// Many a name begins with its maker already.
pub fn with_maker(maker: &str, model: &str) -> String {
    let first = maker.split(' ').next().unwrap_or_default();
    match model.to_lowercase().starts_with(&first.to_lowercase()) {
        true => model.into(),
        false => format!("{maker} {model}"),
    }
}

/// A name that a device says, made safe to show: one line, and nothing in it that turns the text around or hides the rest.
pub fn plain(name: &str) -> String {
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}' | '\u{fffd}')
    };
    let name = name.replace(odd, " ");
    let words: Vec<&str> = name.split_whitespace().collect();
    words.join(" ").chars().take(200).collect()
}

/// `Intel Core i5-6300U`, for "Intel(R) Core(TM) i5-6300U CPU @ 2.40GHz".
pub fn processor(name: &str) -> String {
    let mut words = Vec::new();
    let name = name.replace("(R)", "").replace("(TM)", "");
    for word in name.replace("(tm)", "").split_whitespace() {
        match word {
            // From here on, it says how fast it is, or which graphics are in it.
            "@" | "w/" | "with" => break,
            "CPU" | "Processor" => {}
            word if word.ends_with("-Core") => {}
            word => words.push(word.to_string()),
        }
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makers_are_called_what_people_call_them() {
        for (whole, short) in [
            ("Intel Corporation", "Intel"),
            ("Advanced Micro Devices, Inc. [AMD/ATI]", "AMD"),
            ("Realtek Semiconductor Co., Ltd.", "Realtek"),
            ("Samsung Electronics Co Ltd", "Samsung"),
            ("NVIDIA Corporation", "NVIDIA"),
            ("Dell Inc.", "Dell"),
            ("LENOVO", "Lenovo"),
            ("Framework", "Framework"),
            ("", ""),
        ] {
            assert_eq!(maker(whole), short);
        }
    }

    #[test]
    fn a_device_has_the_name_that_is_on_the_box() {
        let radeon = "Navi 48 [Radeon RX 9070/9070 XT/9070 GRE] (Radeon RX 9070 XT 16GB)";
        assert_eq!(short_model(radeon, true), "Radeon RX 9070 XT 16GB");
        let intel = "Skylake GT2 [HD Graphics 520]";
        assert_eq!(short_model(intel, true), "HD Graphics 520");
        assert_eq!(
            short_model(&format!("{intel} (ThinkPad T460s)"), true),
            "HD Graphics 520",
            "the laptop isn't its name"
        );
        let wifi = "Wi-Fi 6E(802.11ax) AX210/AX1675* 2x2 [Typhoon Peak] (Wi-Fi 6 AX210 160MHz)";
        assert_eq!(short_model(wifi, false), "Wi-Fi 6 AX210 160MHz");
        assert_eq!(short_model("Wireless 8260", false), "Wireless 8260");
    }

    #[test]
    fn a_name_cant_turn_the_text_around() {
        assert_eq!(plain(" USB\u{202e} ksiD\n\u{1b}[2J"), "USB ksiD [2J");
        assert_eq!(plain(&"x".repeat(500)).len(), 200);
    }

    #[test]
    fn a_processor_has_no_speed_in_its_name() {
        for (whole, short) in [
            (
                "Intel(R) Core(TM) i5-6300U CPU @ 2.40GHz",
                "Intel Core i5-6300U",
            ),
            (
                "11th Gen Intel(R) Core(TM) i7-1165G7 @ 2.80GHz",
                "11th Gen Intel Core i7-1165G7",
            ),
            ("AMD Ryzen 7 7700X 8-Core Processor", "AMD Ryzen 7 7700X"),
            (
                "AMD Ryzen 7 PRO 7840U w/ Radeon 780M Graphics",
                "AMD Ryzen 7 PRO 7840U",
            ),
        ] {
            assert_eq!(processor(whole), short);
        }
    }
}
