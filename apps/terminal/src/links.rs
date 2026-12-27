//! Addresses and files that the screen names.
//!
//! What a program writes is hostile. It can put any address behind any words, so an address opens only when somebody
//! holds `Ctrl` and clicks, it is shown before that, and it has to be one that goes where it says.

use std::path::{Path, PathBuf};

use alacritty_terminal::{
    Term,
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{
        cell::{Cell, Flags},
        search::Match,
    },
};

use crate::words;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// `http`, `https` or `mailto`.
    Address(String),
    File(PathBuf),
    /// It may be the name of a file. Somebody has to look whether it is there.
    Perhaps(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub target: Target,
    pub cells: Match,
}

/// Longer ones are cut, so that nobody waits for a line of a million letters.
const MOST_ROWS: i32 = 12;

/// What the screen has at this place.
pub fn at<T>(term: &Term<T>, point: Point) -> Option<Link> {
    let cell = &term.grid()[point];
    if let Some(link) = cell.hyperlink() {
        return named(term, point, link.uri(), |other| {
            other.hyperlink().is_some_and(|other| other == link)
        });
    }
    let (first, last) = around(term, point.line);
    let mut text = String::new();
    // Where each letter is. The second half of a wide one has none.
    let mut places = Vec::new();
    let mut under = None;
    for line in first..=last {
        for column in 0..term.columns() {
            let at = Point::new(Line(line), Column(column));
            let cell = &term.grid()[at];
            if at == point {
                under = Some(places.len());
            }
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            places.push((text.len(), at));
            text.push(cell.c);
        }
    }
    let under = places.get(under?)?.0;
    let (from, to) = word(&text, under)?;
    let target = target(&text[from..to])?;
    let place = |at: usize| {
        places
            .binary_search_by_key(&at, |(at, _)| *at)
            .ok()
            .map(|found| places[found].1)
    };
    let last = text[..to].char_indices().next_back()?.0;
    Some(Link {
        target,
        cells: place(from)?..=place(last)?,
    })
}

/// The rows that one line of a program takes, as far as they are near.
fn around<T>(term: &Term<T>, line: Line) -> (i32, i32) {
    let goes_on = |line: i32| {
        let last = Column(term.columns() - 1);
        term.grid()[Line(line)][last]
            .flags
            .contains(Flags::WRAPLINE)
    };
    let (top, bottom) = (term.topmost_line().0, term.bottommost_line().0);
    let (mut first, mut last) = (line.0, line.0);
    while first > top.max(line.0 - MOST_ROWS) && goes_on(first - 1) {
        first -= 1;
    }
    while last < bottom.min(line.0 + MOST_ROWS) && goes_on(last) {
        last += 1;
    }
    (first, last)
}

/// An address that a program has put behind words of its own.
fn named<T>(
    term: &Term<T>,
    point: Point,
    address: &str,
    same: impl Fn(&Cell) -> bool,
) -> Option<Link> {
    let target = checked(address)?;
    let columns = term.columns();
    let (first, last) = around(term, point.line);
    let at = |place: i32| {
        let line = first + place.div_euclid(columns as i32);
        Point::new(
            Line(line),
            Column(place.rem_euclid(columns as i32) as usize),
        )
    };
    let own = (point.line.0 - first) * columns as i32 + point.column.0 as i32;
    let end = (last - first + 1) * columns as i32;
    let is_same = |place: &i32| same(&term.grid()[at(*place)]);
    let from = (0..=own).rev().take_while(is_same).last()?;
    let to = (own..end).take_while(is_same).last()?;
    // Words that look like another address are a lie.
    let says: String = (from..=to).map(|place| term.grid()[at(place)].c).collect();
    if let (Some(says), Target::Address(address)) = (host(says.trim()), &target)
        && Some(says.trim_start_matches("www."))
            != host(address).map(|host| host.trim_start_matches("www."))
    {
        return None;
    }
    Some(Link {
        target,
        cells: at(from)..=at(to),
    })
}

/// The word around this place that could be an address or a file.
fn word(text: &str, under: usize) -> Option<(usize, usize)> {
    let ends = |sign: char| {
        sign.is_whitespace() || !words::is_plain(sign) || "\"'`<>|│║┃「」“”‘’«»".contains(sign)
    };
    if text[under..].starts_with(ends) {
        return None;
    }
    let mut from = text[..under].rfind(ends).map_or(0, |at| {
        at + text[at..].chars().next().map_or(1, char::len_utf8)
    });
    let mut to = text[under..].find(ends).map_or(text.len(), |at| under + at);
    // An address can follow something else, such as a bracket or `url=`.
    let word = &text[from..to];
    let begins = ["https://", "http://", "mailto:", "file://"];
    let begin = begins
        .iter()
        .filter_map(|begin| word.rfind(begin))
        .filter(|at| from + at <= under)
        .max();
    if let Some(begin) = begin {
        from += begin;
    } else {
        from += word.len()
            - word
                .trim_start_matches(['(', '[', '{', '=', ',', ';'])
                .len();
    }
    // What belongs to the sentence around it isn't a part of it. A bracket is one if it was opened in there.
    loop {
        let word = &text[from..to];
        let last = word.chars().next_back()?;
        let open = match last {
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            '.' | ',' | ';' | ':' | '!' | '?' | '…' => None,
            _ => break,
        };
        let count = |sign: char| word.matches(sign).count();
        if open.is_some_and(|open| count(open) >= count(last)) {
            break;
        }
        to -= last.len_utf8();
    }
    (from <= under && under < to).then_some((from, to))
}

fn target(word: &str) -> Option<Target> {
    if word.contains("://") || word.starts_with("mailto:") {
        return checked(word);
    }
    // Whether it is there is a question for the disk.
    let could_be = word.contains(['/', '.']) && word.chars().any(char::is_alphanumeric)
        || word.starts_with('~');
    could_be.then(|| Target::Perhaps(word.to_string()))
}

/// Only addresses that a browser, a mail program or Explorer opens, and that lead where they seem to.
pub fn checked(address: &str) -> Option<Target> {
    if address
        .chars()
        .any(|sign| !words::is_plain(sign) || sign.is_whitespace())
    {
        return None;
    }
    let (scheme, rest) = address.split_once(':')?;
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => host(address).map(|_| Target::Address(address.to_string())),
        "mailto" => (rest.contains('@') && !rest.starts_with('/'))
            .then(|| Target::Address(address.to_string())),
        "file" => {
            let rest = rest.strip_prefix("//")?;
            let (computer, path) = rest.split_at(rest.find('/')?);
            let here = computer.is_empty()
                || computer.eq_ignore_ascii_case("localhost")
                || computer == own_name();
            let path = PathBuf::from(unescaped(path)?);
            here.then_some(Target::File(path))
        }
        _ => None,
    }
}

/// The computer that a web address leads to. None if it hides behind a name: `https://bank.example@evil.example` leads to the
/// second one.
fn host(address: &str) -> Option<&str> {
    let rest = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"));
    let rest = rest.or_else(|| address.starts_with("www.").then_some(address))?;
    let host = rest.split(['/', '?', '#', '\\']).next()?;
    let is_name = !host.is_empty()
        && !host.contains('@')
        && host.starts_with(|sign: char| sign.is_alphanumeric() || sign == '[');
    is_name.then_some(host)
}

fn unescaped(path: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = path.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(match byte {
            b'%' => {
                let code = [rest.next()?, rest.next()?];
                u8::from_str_radix(std::str::from_utf8(&code).ok()?, 16).ok()?
            }
            byte => byte,
        });
    }
    String::from_utf8(bytes)
        .ok()
        .filter(|path| path.chars().all(words::is_plain))
}

/// What this computer is called.
pub fn own_name() -> String {
    rustix::system::uname()
        .nodename()
        .to_string_lossy()
        .into_owned()
}

/// The file that a word names, seen from this folder. Compilers put a line and a column behind it.
pub fn file(word: &str, folder: Option<&Path>) -> Option<PathBuf> {
    let home = std::env::home_dir();
    let find = |word: &str| {
        let path = match word.strip_prefix('~') {
            Some(rest) => home.as_ref()?.join(
                rest.strip_prefix('/')
                    .filter(|_| !rest.is_empty())
                    .unwrap_or(rest),
            ),
            None => folder.unwrap_or(Path::new("/")).join(word),
        };
        path.symlink_metadata().is_ok().then_some(path)
    };
    find(word).or_else(|| {
        let numbers = |word: &str| {
            let (front, number) = word.rsplit_once(':')?;
            number
                .bytes()
                .all(|digit| digit.is_ascii_digit())
                .then(|| front.to_string())
        };
        let once = numbers(word)?;
        find(&once).or_else(|| find(&numbers(&once)?))
    })
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::{
        event::VoidListener,
        term::{Config, test::TermSize},
        vte::ansi::Processor,
    };

    use super::*;

    fn screen(text: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize::new(30, 6), VoidListener);
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new()
            .advance(&mut term, text.as_bytes());
        term
    }

    fn found(text: &str, line: i32, column: usize) -> Option<Target> {
        at(&screen(text), Point::new(Line(line), Column(column))).map(|link| link.target)
    }

    fn address(text: &str) -> Option<Target> {
        Some(Target::Address(text.into()))
    }

    #[test]
    fn addresses_are_found_in_sentences() {
        assert_eq!(
            found("See https://doma.example/a.", 0, 8),
            address("https://doma.example/a")
        );
        assert_eq!(
            found("(http://x.org/a_(b))", 0, 5),
            address("http://x.org/a_(b)")
        );
        assert_eq!(
            found("url=\"https://x.org/?q=1&r=2\"", 0, 9),
            address("https://x.org/?q=1&r=2")
        );
        assert_eq!(
            found("mail mailto:ana@x.org!", 0, 9),
            address("mailto:ana@x.org")
        );
        assert_eq!(found("See https://x.org", 0, 1), None);
        assert_eq!(
            found("日本 https://x.org/ü", 0, 8),
            address("https://x.org/ü")
        );
    }

    #[test]
    fn a_long_one_goes_on_in_the_next_row() {
        let long = "https://doma.example/a/very/long/way/to/go/home";
        let term = screen(&format!("ab {long} cd"));
        let link = at(&term, Point::new(Line(1), Column(3))).unwrap();
        assert_eq!(link.target, Target::Address(long.into()));
        assert_eq!(
            link.cells,
            Point::new(Line(0), Column(3))..=Point::new(Line(1), Column(19))
        );
    }

    #[test]
    fn nothing_leads_somewhere_else_than_it_says() {
        for bad in [
            "javascript:alert(1)",
            "https://",
            "https://bank.example@evil.example/",
            "ssh://x.org",
            "data:text/html,x",
            "file://elsewhere/etc/passwd",
            "https://x.org/\u{202e}gpj.exe",
            "doma:settings/",
            "file:///a%0ab",
        ] {
            assert_eq!(checked(bad), None, "{bad}");
        }
        assert_eq!(
            checked("file:///home/ana/My%20notes.txt"),
            Some(Target::File("/home/ana/My notes.txt".into()))
        );

        let behind = |words: &str| {
            found(
                &format!("\x1b]8;;https://evil.example/x\x1b\\{words}\x1b]8;;\x1b\\"),
                0,
                2,
            )
        };
        assert_eq!(behind("the news"), address("https://evil.example/x"));
        assert_eq!(behind("https://bank.example"), None);
        assert_eq!(behind("www.bank.example/in"), None);
        assert_eq!(
            behind("https://evil.example"),
            address("https://evil.example/x")
        );
    }

    #[test]
    fn files_are_found_from_the_folder_of_the_shell() {
        let folder = tempfile::tempdir().unwrap();
        let own = folder.path().join("src/main.rs");
        std::fs::create_dir(folder.path().join("src")).unwrap();
        std::fs::write(&own, "").unwrap();
        assert_eq!(
            found("error in src/main.rs:12:5", 0, 12),
            Some(Target::Perhaps("src/main.rs:12:5".into()))
        );
        for word in [
            "src/main.rs",
            "src/main.rs:12",
            "src/main.rs:12:5",
            own.to_str().unwrap(),
        ] {
            assert_eq!(
                file(word, Some(folder.path())).as_deref(),
                Some(&*own),
                "{word}"
            );
        }
        assert_eq!(file("src/lib.rs", Some(folder.path())), None);
    }
}
