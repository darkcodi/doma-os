//! Letters as QEMU's `sendkey` wants them, on an American keyboard.

/// The key or keys for this letter. Everything else has a name of its own there already.
pub(crate) fn key(letter: char) -> String {
    // In the order of the keyboard's own numbers, without and with the shift key.
    const NUMBERED: [(&str, u32); 5] = [
        ("!@#$%^&*()_+", 0x02),
        ("{}", 0x1a),
        (":\"~", 0x27),
        ("|", 0x2b),
        ("<>?", 0x33),
    ];
    const PLAIN: [(&str, u32); 5] = [
        ("-=", 0x0c),
        ("[]", 0x1a),
        (";'`", 0x27),
        ("\\", 0x2b),
        (",./", 0x33),
    ];
    let number = |all: &[(&str, u32)]| {
        all.iter().find_map(|(letters, first)| {
            let at = letters.chars().position(|one| one == letter)?;
            Some(first + at as u32)
        })
    };
    match letter {
        '\n' => "ret".into(),
        ' ' => "spc".into(),
        '\t' => "tab".into(),
        letter if letter.is_ascii_uppercase() => format!("shift-{}", letter.to_ascii_lowercase()),
        letter => match (number(&PLAIN), number(&NUMBERED)) {
            (Some(number), _) => format!("0x{number:02x}"),
            (_, Some(number)) => format!("shift-0x{number:02x}"),
            _ => letter.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::key;

    #[test]
    fn every_letter_has_its_key() {
        let expected = [
            ('a', "a"),
            ('7', "7"),
            ('Q', "shift-q"),
            ('\n', "ret"),
            (' ', "spc"),
            ('-', "0x0c"),
            ('_', "shift-0x0c"),
            ('+', "shift-0x0d"),
            ('!', "shift-0x02"),
            (')', "shift-0x0b"),
            ('}', "shift-0x1b"),
            ('\'', "0x28"),
            ('~', "shift-0x29"),
            ('\\', "0x2b"),
            ('|', "shift-0x2b"),
            ('/', "0x35"),
            ('>', "shift-0x34"),
        ];
        for (letter, keys) in expected {
            assert_eq!(key(letter), keys, "{letter:?}");
        }
    }
}
