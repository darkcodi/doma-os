//! Numbers and lists, the way Software and Doma Update say them.

/// `desktop`, `desktop and thinkpad`, `desktop, laptop and thinkpad`.
pub fn and<S: AsRef<str>>(names: &[S]) -> String {
    match names {
        [] => String::new(),
        [only] => only.as_ref().into(),
        [first @ .., last] => {
            let first: Vec<&str> = first.iter().map(AsRef::as_ref).collect();
            format!("{} and {}", first.join(", "), last.as_ref())
        }
    }
}

/// `1.4 GB`, `312 MB`, `40 KB`. One digit after the point below ten, as Explorer says it.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    // 999.6 MB would be written as 1000 MB.
    while value >= 999.5 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    // 9.96 would be written as 10.0.
    if unit > 0 && value < 9.95 && (value * 10.0).round() % 10.0 != 0.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{} {}", value.round().max(1.0), UNITS[unit])
    }
}

/// `112,000`.
pub fn number(value: usize) -> String {
    let digits = value.to_string();
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// Large numbers without the digits nobody reads: 112,347 is `112,000`.
pub fn about(value: usize) -> String {
    number(if value >= 10_000 {
        value / 1000 * 1000
    } else {
        value
    })
}

/// `Super + B` for `Super+B`.
pub fn keys(keys: &str) -> String {
    // The key itself can be a plus sign: `Ctrl++`.
    match keys.strip_suffix("++") {
        Some(modifiers) => format!("{} + +", modifiers.replace('+', " + ")),
        None => keys.replace('+', " + "),
    }
}

/// The words of the question that comes before every change during a visit.
pub fn earlier_version(version: &str) -> (String, &'static str) {
    (
        format!("You are looking at an earlier version, \u{201c}{version}\u{201d}."),
        "To change something here, keep this version first. It becomes the current one, and the newer versions stay in \
         History.",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computers_are_listed_like_in_a_sentence() {
        assert_eq!(and::<&str>(&[]), "");
        assert_eq!(and(&["desktop"]), "desktop");
        assert_eq!(and(&["desktop", "thinkpad"]), "desktop and thinkpad");
        assert_eq!(and(&["a", "b", "c"]), "a, b and c");
    }

    #[test]
    fn sizes_have_as_many_digits_as_people_read() {
        for (bytes, text) in [
            (0, "1 KB"),
            (39_600, "40 KB"),
            (312_000_000, "312 MB"),
            (1_000_000_000, "1 GB"),
            (1_400_000_000, "1.4 GB"),
            (999_700_000, "1 GB"),
            (9_960_000_000, "10 GB"),
            (14_200_000_000, "14 GB"),
        ] {
            assert_eq!(size(bytes), text, "{bytes}");
        }
    }

    #[test]
    fn numbers_have_commas() {
        assert_eq!(number(7), "7");
        assert_eq!(number(1204), "1,204");
        assert_eq!(number(112_347), "112,347");
        assert_eq!(about(112_347), "112,000");
        assert_eq!(about(42), "42");
    }

    #[test]
    fn keys_have_room_between_them() {
        assert_eq!(keys("Super+B"), "Super + B");
        assert_eq!(keys("Ctrl++"), "Ctrl + +");
    }
}
