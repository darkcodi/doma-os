//! Names, paths, addresses and commands come from strangers, and a question must not be readable as another one.
//!
//! Nothing invisible stays: line breaks could fake a line of Doma's, and characters that change the writing direction could
//! make `gpj.exe` out of `exe.jpg`. What is too long loses its middle, because the end says the most: the ending of a file, the
//! owner of an address. A name that could be read as a part of the sentence stands in quotes.

/// How long the names of apps, files and folders may be inside of a sentence.
const NAME: usize = 48;
/// The same for the name of an app, which stands in a question up to four times.
const APP: usize = 32;
/// And for a program that wants something.
const PROGRAM: usize = 60;
/// So many pixels a name may have on a button. An ordinary letter counts 7, and there are two more buttons beside it.
const ON_A_BUTTON: usize = 154;
/// The name of an address can have 253 letters. So many show.
const HOST: usize = 72;
/// Nobody reads more of a command, and all of it has to be laid out.
const COMMAND: usize = 2000;

/// Draws nothing, changes the direction, or looks like a space and is none.
fn is_odd(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffd}'
            | '\u{e000}'..='\u{f8ff}' | '\u{e0000}'..='\u{10ffff}')
}

/// Inside of an emoji or a word of some languages. Elsewhere nobody sees it, and it goes.
fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
}

/// One line in which everything can be seen. A question mark stands for what can't be.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let last = out.chars().next_back();
        match c {
            c if is_joiner(c) => {
                if last.is_some_and(|last| !last.is_ascii()) {
                    out.push(c);
                }
            }
            c if is_odd(c) => {
                if last != Some('?') {
                    out.push('?');
                }
            }
            c if c.is_whitespace() => {
                if last.is_some_and(|last| last != ' ') {
                    out.push(' ');
                }
            }
            c => out.push(c),
        }
    }
    out.trim_end().to_owned()
}

/// At most so many letters, of which the last ones are `tail`.
pub fn cut(text: &str, most: usize, tail: usize) -> String {
    let count = text.chars().count();
    if count <= most {
        return text.to_owned();
    }
    let head = most.saturating_sub(tail + 1);
    let front: String = text.chars().take(head).collect();
    let back: String = text.chars().skip(count - tail).collect();
    format!("{}…{}", front.trim_end(), back.trim_start())
}

/// Puts a name into quotes if it could be read as a part of the sentence around it.
fn quoted(name: String, is_plain: impl Fn(&str) -> bool) -> String {
    if is_plain(&name) {
        return name;
    }
    let inside: String = name
        .chars()
        .map(|c| {
            if "“”„\"«»".contains(c) {
                '\''
            } else {
                c
            }
        })
        .collect();
    format!("“{inside}”")
}

fn is_one_word(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "._-+~".contains(c))
        && !name.ends_with('.')
}

/// The name of a file, folder or program, for a sentence.
pub fn name(text: &str) -> String {
    quoted(cut(&clean(text), NAME, 20), is_one_word)
}

/// The same for a button.
pub fn short_name(text: &str) -> String {
    quoted(narrow(text), is_one_word)
}

fn narrow(text: &str) -> String {
    let name = clean(text);
    let width = |name: &str| -> usize {
        let wide = |c: char| matches!(c, 'W' | 'M' | 'm' | 'w' | '@' | '%' | '…');
        let letters = name.chars();
        letters
            .map(|c| if wide(c) || c > '\u{10ff}' { 14 } else { 7 })
            .sum()
    };
    let mut most = name.chars().count();
    let mut short = name.clone();
    while most > 6 && width(&short) > ON_A_BUTTON {
        most -= 1;
        short = cut(&name, most, most * 2 / 5);
    }
    short
}

/// The name of an app where there is only one line for it, such as beside a box.
pub fn short_app(text: &str) -> String {
    called(&narrow(text), APP)
}

/// The same for whoever the guard has found out, such as *A build script of the project shop*. It stands in a question only once or twice.
pub fn program(text: &str) -> String {
    called(text, PROGRAM)
}

/// The name of an app. It comes from the service, but the maker of the app chose it.
pub fn app(text: &str) -> String {
    called(text, APP)
}

fn called(text: &str, most: usize) -> String {
    let name = cut(&clean(text), most, 10);
    let name = if name.is_empty() {
        "An app".into()
    } else {
        name
    };
    quoted(name, |name| {
        let sentence =
            name.contains(". ") || name.contains(": ") || name.ends_with(['.', ':', '?', '!']);
        !sentence && !name.contains(['“', '”', '„', '"', '«', '»', '\n'])
    })
}

/// The name of a computer on the internet or at home, as it was looked up. `xn--` stays, because letters of other alphabets can
/// look like Latin ones.
pub fn host(text: &str) -> String {
    let host: String = text
        .trim_end_matches('.')
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            c if c.is_ascii_alphanumeric() || "-._:[]%".contains(c) => c,
            _ => '?',
        })
        .collect();
    // Its end says whose it is.
    cut(&host, HOST, HOST - 16)
}

/// A whole command. A line break in it separates commands, so it has to be seen.
pub fn command(text: &str) -> String {
    let lines: Vec<String> = text
        .lines()
        .map(|line| clean(&line.replace('\t', " ")))
        .filter(|line| !line.is_empty())
        .collect();
    cut(&lines.join(" ¶ "), COMMAND, COMMAND / 2)
}

/// A path as somebody types it, with `~` for Home.
pub fn path(text: &str) -> String {
    cut(&clean(text), 400, 200)
}

/// Lets a line break inside of long words. Text only breaks between words, and what doesn't fit into a line would be cut off.
pub fn breakable(text: &str) -> String {
    /// Of the widest letter, so many fit into the narrowest place.
    const PIECE: usize = 8;
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut since = 0;
    for c in text.chars() {
        // Never between a letter and what belongs to it.
        let joins = is_joiner(c) || matches!(c, '\u{300}'..='\u{36f}' | '\u{fe00}'..='\u{fe0f}');
        if since >= PIECE && !joins && c != ' ' {
            out.push('\u{200b}');
            since = 0;
        }
        since = if c == ' ' { 0 } else { since + 1 };
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_invisible_stays() {
        assert_eq!(clean("photo\u{202e}gpj.exe"), "photo?gpj.exe");
        assert_eq!(clean("a\u{200b}\u{200b}b\u{2066}"), "a?b?");
        assert_eq!(clean("  two \t words\u{a0} "), "two ? words");
        assert_eq!(clean("a\nDoma: allow this"), "a?Doma: allow this");
        assert_eq!(clean("👩\u{200d}💻 a\u{200d}b"), "👩\u{200d}💻 ab");
        assert_eq!(clean("\u{3164}"), "?");
    }

    #[test]
    fn a_name_cant_go_on_with_the_sentence() {
        assert_eq!(name("sea.png"), "sea.png");
        assert_eq!(name("Holiday 2026"), "“Holiday 2026”");
        assert_eq!(
            name("sea.png in Pictures. It is safe."),
            "“sea.png in Pictures. It is safe.”"
        );
        assert_eq!(name("a” in “b"), "“a' in 'b”");
        assert_eq!(name(""), "“”");
        assert_eq!(app("Calculator Plus"), "Calculator Plus");
        assert_eq!(app("Doma. Click Allow"), "“Doma. Click Allow”");
        assert_eq!(app("\u{200d}"), "An app");
    }

    #[test]
    fn what_is_long_keeps_its_end() {
        let long = format!("{}.exe", "holiday".repeat(40));
        let cut = name(&long);
        assert!(cut.ends_with(".exe”") && cut.contains('…'), "{cut}");
        assert!(cut.chars().count() <= NAME + 2);
        assert_eq!(short_name("Holiday"), "Holiday");
        assert_eq!(short_name("Holiday in Norway"), "“Holiday in Norway”");
        assert_eq!(short_name(&"Wm".repeat(100)).chars().count(), 13);
        assert_eq!(short_app("Visual Studio Code"), "Visual Studio Code");
        assert_eq!(short_app(&"Wm".repeat(100)).chars().count(), 11);
        let trick = format!("www.blender.org.{}evil.example", "a.".repeat(100));
        assert!(host(&trick).ends_with(".evil.example"));
        assert_eq!(host("XN--BLNDER-7OF.org."), "xn--blnder-7of.org");
        assert_eq!(host("blender.org/ok"), "blender.org?ok");
        assert_eq!(command("ls\nrm -rf ~\r\n"), "ls ¶ rm -rf ~");
        assert_eq!(breakable("0123456789 ab"), "01234567\u{200b}89 ab");
    }
}
