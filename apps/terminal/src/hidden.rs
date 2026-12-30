//! Leaves out of a paste what nobody can see in it.
//!
//! A page can put more on the clipboard than it shows: letters without a width, some that turn the words around them, whole
//! sentences in *tags*, which only a language model reads, or the keys that end a paste. Some of the same letters belong to
//! real writing. They join the parts of an emoji, and of words in Persian or Hindi, and stay where they do that.

/// The text without them, and how many there were.
pub fn without(text: &str) -> (String, usize) {
    let mut left = String::with_capacity(text.len());
    let mut count = 0;
    let mut signs = text.chars().peekable();
    // The ones in front that stayed: the last one, and the last one that isn't a joiner or a form.
    let (mut last, mut base) = ('\0', '\0');
    // In a flag of England or Wales, which has its letters behind it as tags.
    let mut in_flag = false;
    while let Some(sign) = signs.next() {
        if sign == '\u{1b}' || sign == '\u{9b}' {
            count += 1 + mark_of_paste(&mut signs, sign);
            continue;
        }
        let next = signs.peek().copied().unwrap_or('\0');
        let is_tag = matches!(sign, '\u{e0020}'..='\u{e007f}');
        in_flag = sign == '\u{1f3f4}' || in_flag && is_tag && last != '\u{e007f}';
        let stays = match sign {
            '\t' | '\n' | '\r' => true,
            _ if is_tag => in_flag,
            '\u{200d}' => is_emoji(last) && is_emoji(next) || joins(last),
            '\u{200c}' => joins(last),
            // Marks for the direction do nothing to words that all go one way, and can't turn any around.
            '\u{200e}' | '\u{200f}' | '\u{61c}' => {
                is_leftward(last) || is_leftward(next) && !is_direction(last)
            }
            // Whether a sign is an emoji. One is enough, and more of them can carry a text.
            '\u{fe0e}' | '\u{fe0f}' => {
                last == base && (is_emoji(base) || is_key(base) && next == '\u{20e3}')
            }
            '\u{fe00}'..='\u{fe0d}' => last == base && !base.is_ascii(),
            '\u{e0100}'..='\u{e01ef}' => last == base && is_han(base),
            '\u{180b}'..='\u{180d}' | '\u{180f}' => matches!(last, '\u{1820}'..='\u{18aa}'),
            '\u{115f}' | '\u{1160}' => is_jamo(last) || is_jamo(next),
            _ => !is_hidden(sign),
        };
        if !stays {
            count += 1;
            continue;
        }
        left.push(sign);
        last = sign;
        if !matches!(sign, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}') {
            base = sign;
        }
    }
    (left, count)
}

/// `[200~` and `[201~` behind the key `Esc` say where a paste begins and ends. Says how many letters it has taken.
fn mark_of_paste(signs: &mut std::iter::Peekable<std::str::Chars>, first: char) -> usize {
    let after = match first {
        '\u{1b}' => "[20",
        _ => "20",
    };
    let mut look = signs.clone();
    let is_mark = after.chars().all(|sign| look.next() == Some(sign))
        && matches!(look.next(), Some('0' | '1'))
        && look.next() == Some('~');
    if !is_mark {
        return 0;
    }
    *signs = look;
    after.len() + 2
}

/// Draws nothing, whatever is around it.
fn is_hidden(sign: char) -> bool {
    sign.is_control()
        || matches!(sign,
            '\u{ad}' | '\u{34f}' | '\u{17b4}' | '\u{17b5}' | '\u{180e}' | '\u{200b}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
            | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

fn is_direction(sign: char) -> bool {
    matches!(sign, '\u{200e}' | '\u{200f}' | '\u{61c}')
}

/// Anything that can be a part of an emoji.
fn is_emoji(sign: char) -> bool {
    matches!(sign,
        '\u{a9}' | '\u{ae}' | '\u{203c}' | '\u{2049}' | '\u{2122}' | '\u{2139}' | '\u{2190}'..='\u{21ff}'
        | '\u{2300}'..='\u{23ff}' | '\u{24c2}' | '\u{25a0}'..='\u{27bf}' | '\u{2900}'..='\u{297f}'
        | '\u{2b00}'..='\u{2bff}' | '\u{3030}' | '\u{303d}' | '\u{3297}' | '\u{3299}' | '\u{fe0f}'
        | '\u{1f000}'..='\u{1faff}')
}

/// `1`, `#` and `*` in a box are emoji, too.
fn is_key(sign: char) -> bool {
    sign.is_ascii_digit() || sign == '#' || sign == '*'
}

fn is_han(sign: char) -> bool {
    matches!(sign, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}')
}

fn is_jamo(sign: char) -> bool {
    matches!(sign, '\u{1100}'..='\u{11ff}' | '\u{a960}'..='\u{a97f}' | '\u{d7b0}'..='\u{d7ff}')
}

/// Letters of Hebrew, Arabic and others that are read from the right.
fn is_leftward(sign: char) -> bool {
    matches!(sign, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}' | '\u{10800}'..='\u{10fff}'
        | '\u{1e800}'..='\u{1efff}')
        && !is_direction(sign)
}

/// Letters whose form depends on whether the next one is joined to them: from Arabic over those of India to Mongolian.
fn joins(sign: char) -> bool {
    matches!(sign, '\u{620}'..='\u{8ff}' | '\u{900}'..='\u{109f}' | '\u{1780}'..='\u{18aa}' | '\u{1900}'..='\u{1cff}'
        | '\u{a800}'..='\u{abff}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}' | '\u{10a00}'..='\u{10fff}'
        | '\u{11000}'..='\u{11fff}' | '\u{1e900}'..='\u{1e95f}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_nobody_sees_is_left_out_and_counted() {
        let tags: String = "rm -rf"
            .chars()
            .map(|sign| char::from_u32(0xe0000 + sign as u32).unwrap())
            .collect();
        let forms: String = (0..20)
            .map(|at| char::from_u32(0xe0100 + at).unwrap())
            .collect();
        for (text, is, count) in [
            ("ls -la\n\tcd", "ls -la\n\tcd", 0),
            ("cu\u{200b}rl\u{2060} \u{feff}x\u{ad}", "curl x", 4),
            ("a\u{202e}b\u{2066}c\u{200f}d\u{200e}", "abcd", 4),
            ("a\u{7}\u{8}b\u{0}\u{7f}\u{85}", "ab", 5),
            ("a\u{1b}[201~\nrm x\n\u{1b}[200~b", "a\nrm x\nb", 12),
            ("a\u{9b}201~b", "ab", 5),
            ("a\u{1b}[20\u{1b}[201~1~b", "a[201~b", 7),
            ("\u{1b}[31mred", "[31mred", 1),
            (&format!("hi{tags}"), "hi", 6),
            (&format!("👍{tags}"), "👍", 6),
            (&format!("👍{forms}"), "👍", 20),
            ("👍\u{fe0f}\u{fe0f}\u{fe0e}", "👍\u{fe0f}", 2),
            ("s\u{200d}h a\u{200c}b 1\u{fe0f}", "sh ab 1", 3),
            ("\u{3164}x\u{ffa0}\u{115f}", "x", 3),
        ] {
            assert_eq!(without(text), (is.into(), count), "{text:?}");
        }
    }

    #[test]
    fn real_writing_stays_whole() {
        for text in [
            // Joined, with a color of skin, with a form, as a key, and flags.
            "👩\u{200d}💻 👩🏽\u{200d}🚀 🧑\u{200d}🤝\u{200d}🧑 👨\u{200d}👩\u{200d}👧\u{200d}👦",
            "❤\u{fe0f}\u{200d}🔥 👁\u{fe0f}\u{200d}🗨\u{fe0f} 🏳\u{fe0f}\u{200d}🌈 🐻\u{200d}❄\u{fe0f} 🏃🏽\u{200d}♀\u{fe0f}\u{200d}➡\u{fe0f}",
            "1\u{fe0f}\u{20e3} #\u{fe0f}\u{20e3} ☎\u{fe0e} ©\u{fe0f}",
            "🇩🇪 🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f} 🏴\u{e0067}\u{e0062}\u{e0077}\u{e006c}\u{e0073}\u{e007f}",
            // Persian, Hindi, Malayalam, Sinhala.
            "می\u{200c}خواهم کتاب\u{200c}ها",
            "क्\u{200d}ष क्\u{200c}ष",
            "ന്\u{200d} ශ්\u{200d}රී",
            // Hebrew and Arabic, with a mark for the direction.
            "שלום!\u{200f} C++\u{200e}",
            "مرحبا\u{200f}! (\u{200f}نعم)",
            "葛\u{e0100} 日本語 한국어 Größe é ü",
            // Signs in the prompts of shells.
            "\u{e0b0} \u{f015} ⠿⠀⠿",
        ] {
            // Behind `!` and `+` nothing needs one.
            let kept = text.replace("!\u{200f}", "!").replace("+\u{200e}", "+");
            assert_eq!(without(text).0, kept);
        }
        assert_eq!(without("👩\u{200d}💻").1, 0);
    }
}
