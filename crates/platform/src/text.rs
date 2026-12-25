//! Names that come from strangers: networks, devices and drives.

/// Makes a name safe to show. Nothing in it may move the cursor, turn the direction of the text or hide the rest.
pub(crate) fn shown(name: &[u8]) -> String {
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    String::from_utf8_lossy(name).replace(odd, "\u{fffd}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_a_stranger_can_be_shown() {
        assert_eq!(shown(b"Home"), "Home");
        assert_eq!(
            shown("Caf\u{e9} \u{202e}moc".as_bytes()),
            "Caf\u{e9} \u{fffd}moc"
        );
        assert_eq!(shown(b"a\nb\x1b[2J"), "a\u{fffd}b\u{fffd}[2J");
        assert_eq!(shown(&[0xff, b'x']), "\u{fffd}x");
    }
}
