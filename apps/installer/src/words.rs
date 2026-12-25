//! The sentences on screen, and how sizes and names are written.

use crate::engine::{Disk, Step};

pub const TITLE: &str = "Install Doma";

/// Holds until step 5, and stands at the bottom of the window as long as it does.
pub const UNTOUCHED: &str = "No disk has been changed.";

pub fn erased(disk: &str) -> String {
    format!("{disk} has been erased.")
}

/// `1.4 GB`, as disks and files are labelled everywhere in Doma.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (bytes as f64, 0);
    while value >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    let tenths = (value * 10.0).round() / 10.0;
    if unit < 2 || value >= 9.95 || tenths.fract() == 0.0 {
        let whole = value.round();
        let unit = if unit == 0 && whole == 1.0 {
            "byte"
        } else {
            UNITS[unit]
        };
        format!("{whole} {unit}")
    } else {
        format!("{tenths:.1} {}", UNITS[unit])
    }
}

/// `1 app`, `14 apps`.
pub fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// `Firefox`, `Firefox and Blender`, `Firefox, Blender and 3 more`.
pub fn some_of(names: &[&str], shown: usize) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        _ if names.len() > shown + 1 => {
            format!(
                "{} and {} more",
                names[..shown].join(", "),
                names.len() - shown
            )
        }
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What is on a disk now, for the list and for the question before it is erased.
pub fn contents(disk: &Disk) -> String {
    let named: Vec<&str> = disk
        .parts
        .iter()
        .filter(|part| !part.free)
        .map(|part| part.name.as_str())
        .collect();
    if named.is_empty() {
        "Empty".into()
    } else {
        some_of(&named, 3)
    }
}

pub fn step(step: Step) -> &'static str {
    match step {
        Step::Partition => "Partition the disk",
        Step::SetUp => "Set up this computer",
        Step::Install => "Install the system",
    }
}

/// A computer's name from its model: `Lenovo ThinkPad T460s` becomes `thinkpad-t460s`.
pub fn suggested_computer_name(model: &str, taken: &[&str]) -> String {
    const LONGEST: usize = 20;
    let mut words: Vec<String> = model
        .split_whitespace()
        .map(slug)
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() > 1 {
        words.remove(0); // The maker.
    }
    let mut name = String::new();
    for word in words {
        let gap = usize::from(!name.is_empty());
        if name.len() + gap + word.len() > LONGEST {
            break;
        }
        if gap == 1 {
            name.push('-');
        }
        name.push_str(&word);
    }
    if doma_profile::check_computer_name(&name).is_err() {
        name = "doma".into();
    }
    if !taken.contains(&name.as_str()) {
        return name;
    }
    let mut number = 2;
    while taken.contains(&format!("{name}-{number}").as_str()) {
        number += 1;
    }
    format!("{name}-{number}")
}

/// `Ana Lindqvist` becomes `ana`. Empty if nothing in the name can be part of a login name.
pub fn suggested_login(full_name: &str) -> String {
    let name = full_name
        .split_whitespace()
        .map(slug)
        .find(|word| !word.is_empty());
    let name = name.unwrap_or_default().replace('-', "");
    let name = name.trim_start_matches(|c: char| c.is_ascii_digit());
    name.chars().take(32).collect()
}

/// Lower-case letters and digits, with accents taken off.
fn slug(word: &str) -> String {
    let mut out = String::new();
    for letter in word.chars().flat_map(char::to_lowercase) {
        match letter {
            'a'..='z' | '0'..='9' => out.push(letter),
            '-' | '_' if !out.is_empty() => out.push('-'),
            'à' | 'á' | 'â' | 'ã' | 'å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'ä' | 'æ' => out.push_str("ae"),
            'ç' | 'ć' | 'č' => out.push('c'),
            'ď' | 'đ' | 'ð' => out.push('d'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => out.push('e'),
            'ğ' => out.push('g'),
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => out.push('i'),
            'ł' | 'ľ' => out.push('l'),
            'ñ' | 'ń' | 'ň' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ø' | 'ō' | 'ő' => out.push('o'),
            'ö' | 'œ' => out.push_str("oe"),
            'ř' => out.push('r'),
            'ś' | 'š' | 'ş' | 'ș' => out.push('s'),
            'ß' => out.push_str("ss"),
            'ť' | 'ţ' | 'ț' => out.push('t'),
            'þ' => out.push_str("th"),
            'ù' | 'ú' | 'û' | 'ů' | 'ū' | 'ű' => out.push('u'),
            'ü' => out.push_str("ue"),
            'ý' | 'ÿ' => out.push('y'),
            'ź' | 'ż' | 'ž' => out.push('z'),
            _ => {}
        }
    }
    out.trim_matches('-').to_string()
}

/// What is wrong with a login name, if anything.
pub fn login_problem(login: &str) -> Option<String> {
    /// Accounts that the system itself has.
    const TAKEN: &[&str] = &[
        "root",
        "nobody",
        "greeter",
        "messagebus",
        "polkituser",
        "sshd",
        "avahi",
        "nscd",
        "cups",
        "rtkit",
        "systemd-network",
        "systemd-resolve",
        "systemd-timesync",
        "systemd-coredump",
        "systemd-oom",
    ];
    if login.is_empty() {
        return Some("Choose a short name to sign in with.".into());
    }
    if let Some(bad) = login
        .chars()
        .find(|c| !matches!(c, 'a'..='z' | '0'..='9' | '_' | '-'))
    {
        return Some(if bad.is_ascii_uppercase() {
            "Write it in lower-case letters.".into()
        } else if bad.is_whitespace() {
            "It can't contain a space.".into()
        } else {
            format!(
                "It can't contain “{}”. Letters from a to z, digits, - and _ are fine.",
                bad.escape_debug()
            )
        });
    }
    if !login.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') {
        return Some("It has to begin with a letter.".into());
    }
    if login.len() > 32 {
        return Some("It can have up to 32 letters.".into());
    }
    if TAKEN.contains(&login) || login.starts_with("nixbld") {
        return Some(format!(
            "The system itself uses “{login}”. Take another name."
        ));
    }
    None
}

/// A hint, never a barrier: the owner has the last word.
pub fn weak_passphrase(passphrase: &str) -> Option<&'static str> {
    let letters = passphrase.chars().count();
    let words = passphrase.split_whitespace().count();
    let kinds = [
        passphrase.chars().any(char::is_lowercase),
        passphrase.chars().any(char::is_uppercase),
        passphrase.chars().any(|c| c.is_ascii_digit()),
        passphrase.chars().any(|c| !c.is_alphanumeric()),
    ];
    let kinds = kinds.into_iter().filter(|kind| *kind).count();
    let strong = letters >= 16 || (letters >= 12 && kinds >= 3) || (words >= 4 && letters >= 14);
    (letters > 0 && !strong)
        .then_some("Easy to guess. Four random words are stronger, and easier to remember.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_on_the_box() {
        let cases = [
            (0, "0 bytes"),
            (1, "1 byte"),
            (999, "999 bytes"),
            (1_000, "1 KB"),
            (999_600, "1 MB"),
            (6_200_000, "6.2 MB"),
            (134_217_728, "134 MB"),
            (9_990_000_000, "10 GB"),
            (1_400_000_000, "1.4 GB"),
            (1_000_204_886_016, "1 TB"),
            (18_000_000_000_000, "18 TB"),
            (u64::MAX, "18446744 TB"),
        ];
        for (bytes, text) in cases {
            assert_eq!(size(bytes), text);
        }
    }

    #[test]
    fn computers_get_a_short_name_that_is_free() {
        assert_eq!(
            suggested_computer_name("Lenovo ThinkPad T460s", &[]),
            "thinkpad-t460s"
        );
        assert_eq!(
            suggested_computer_name("Lenovo ThinkPad T460s", &["thinkpad-t460s"]),
            "thinkpad-t460s-2"
        );
        assert_eq!(suggested_computer_name("", &["doma", "doma-2"]), "doma-3");
        assert_eq!(
            suggested_computer_name("ASUSTeK COMPUTER INC. ROG STRIX B650E-F GAMING", &[]),
            "computer-inc-rog"
        );
        assert_eq!(suggested_computer_name("联想 小新", &[]), "doma");
    }

    #[test]
    fn login_names_come_from_the_first_name() {
        assert_eq!(suggested_login("Ana Lindqvist"), "ana");
        assert_eq!(suggested_login("  Jürgen "), "juergen");
        assert_eq!(suggested_login("Žofie-Anna"), "zofieanna");
        assert_eq!(suggested_login("3Dana"), "dana");
        assert_eq!(suggested_login("安娜"), "");
    }

    #[test]
    fn login_problems_say_what_to_change() {
        assert_eq!(login_problem("ana"), None);
        assert_eq!(login_problem("_ana-2"), None);
        for (login, part) in [
            ("", "short name"),
            ("Ana", "lower-case"),
            ("a b", "space"),
            ("ana/..", "“/”"),
            ("2ana", "begin with a letter"),
            ("root", "system itself"),
            ("nixbld1", "system itself"),
            (&"a".repeat(33), "32"),
            ("a\u{7}", "\\u{7}"),
        ] {
            let problem = login_problem(login).unwrap_or_else(|| panic!("{login:?} was fine"));
            assert!(problem.contains(part), "{login:?}: {problem}");
        }
    }

    #[test]
    fn long_lists_are_cut_short() {
        assert_eq!(some_of(&[], 3), "");
        assert_eq!(some_of(&["Windows"], 3), "Windows");
        assert_eq!(some_of(&["a", "b", "c", "d"], 3), "a, b, c and d");
        assert_eq!(some_of(&["a", "b", "c", "d", "e"], 3), "a, b, c and 2 more");
    }

    #[test]
    fn passphrases_get_a_hint_and_no_barrier() {
        assert!(weak_passphrase("hunter2").is_some());
        assert_eq!(weak_passphrase("correct horse battery staple"), None);
        assert_eq!(weak_passphrase("tG7#kq9!vBx2"), None);
        assert_eq!(weak_passphrase(""), None);
    }
}
