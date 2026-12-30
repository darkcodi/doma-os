//! Reads a text as a shell would, without running anything: which commands are in it, what goes from one into the next, and what
//! is written inside of others.
//!
//! It knows as much as [`crate::risk`] needs to find out what a paste would run. The text comes from strangers, so it is read
//! in one go from its beginning to its end, and nothing in it can go deeper than [`DEEPEST`].

/// Brackets inside of brackets. Nobody writes more, and each one takes some of the stack.
const DEEPEST: usize = 24;
/// Something to calculate is shorter, and brackets with commands in them are looked through more than once.
const LONGEST_NUMBERS: usize = 100;

/// A part of a word.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    /// `$name`. Empty if nobody can say what it is without running something.
    Variable(String),
    /// `$(…)` and backticks: what these commands write.
    Output(Script),
    /// `<(…)`: a file with what these commands write.
    From(Script),
    /// `>(…)`: a file that goes to these commands.
    Into(Script),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub part: Part,
    /// In quotes, where a space doesn't begin a new word.
    pub quoted: bool,
}

pub type Word = Vec<Piece>;

#[derive(Debug, Clone, PartialEq)]
pub enum Redirect {
    /// `< file`
    From(Word),
    /// `<<< text`, and the lines behind `<<`.
    Text(Word),
    /// `> file`, also at the end of it. Where only errors go is left out.
    Into(Word),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Command {
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
    /// `( … )` and `{ …; }` stand in place of words.
    pub group: Option<Script>,
}

impl Command {
    fn is_empty(&self) -> bool {
        self.words.is_empty() && self.redirects.is_empty() && self.group.is_none()
    }
}

/// Commands with `|` between them, and where they are in the text, counted in letters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pipeline {
    pub commands: Vec<Command>,
    pub from: usize,
    pub to: usize,
}

pub type Script = Vec<Pipeline>;

/// `comments`: whether `#` begins one. When somebody types it into `zsh`, it doesn't.
pub fn read(text: &str, comments: bool) -> Script {
    read_at(text, comments, 0)
}

fn read_at(text: &str, comments: bool, depth: usize) -> Script {
    let text: Vec<char> = text.chars().collect();
    let mut reader = Reader {
        text: &text,
        at: 0,
        comments,
        depth,
        waiting: Vec::new(),
    };
    reader.script(End::Text)
}

#[derive(Clone, Copy, PartialEq)]
enum End {
    Text,
    /// `)`
    Bracket,
    /// `}`
    Brace,
}

/// The end of the lines behind a `<<`, which begin after this one.
struct Waiting {
    end: String,
    /// Nothing in them is replaced.
    is_plain: bool,
    /// Tabs in front don't count.
    indented: bool,
    /// Which command they are for: the pipeline and the command in it, or the one that isn't finished yet.
    place: (usize, usize),
}

struct Reader<'a> {
    text: &'a [char],
    at: usize,
    comments: bool,
    depth: usize,
    waiting: Vec<Waiting>,
}

/// Words that only say when a command runs.
const LEADING: [&str; 13] = [
    "if", "then", "else", "elif", "fi", "do", "done", "while", "until", "!", "time", "coproc",
    "esac",
];

fn is_name(sign: char) -> bool {
    sign.is_ascii_alphanumeric() || sign == '_'
}

impl Reader<'_> {
    fn next(&self, far: usize) -> Option<char> {
        self.text.get(self.at + far).copied()
    }

    fn is_next(&self, words: &str) -> bool {
        words
            .chars()
            .enumerate()
            .all(|(far, sign)| self.next(far) == Some(sign))
    }

    fn take(&mut self, words: &str) -> bool {
        let is = self.is_next(words);
        if is {
            self.at += words.chars().count();
        }
        is
    }

    fn script(&mut self, end: End) -> Script {
        // Those that wait outside have their lines behind the end of this one.
        let outside = std::mem::take(&mut self.waiting);
        let mut script = Script::new();
        let mut line = Pipeline {
            from: self.at,
            ..Pipeline::default()
        };
        let mut command = Command::default();
        while let Some(sign) = self.next(0) {
            let begins = command.words.is_empty() && command.group.is_none();
            match sign {
                ' ' | '\t' | '\r' => self.at += 1,
                '\\' if self.next(1) == Some('\n') => self.at += 2,
                '#' if self.comments => {
                    while self.next(0).is_some_and(|sign| sign != '\n') {
                        self.at += 1;
                    }
                }
                '\n' => {
                    self.at += 1;
                    self.lines(&mut script, &mut line, &mut command);
                    // After `|` it goes on in the next line.
                    if !command.is_empty() || line.commands.is_empty() {
                        self.finish(&mut script, &mut line, &mut command);
                    }
                }
                ';' => {
                    self.at += 1;
                    self.finish(&mut script, &mut line, &mut command);
                }
                '&' if self.is_next("&>") => {
                    self.at += 1;
                    self.redirect(&script, &line, &mut command, true);
                }
                '&' => {
                    self.at += 1;
                    self.finish(&mut script, &mut line, &mut command);
                }
                '|' if self.take("||") => self.finish(&mut script, &mut line, &mut command),
                '|' => {
                    self.at += 1;
                    self.take("&");
                    line.commands.push(std::mem::take(&mut command));
                }
                '(' if begins && self.is_next("((") && self.skip_numbers(1) => {}
                '(' if self.depth >= DEEPEST => self.at += 1,
                '(' => {
                    self.at += 1;
                    let inside = self.inner(End::Bracket);
                    if begins {
                        command.group = Some(inside);
                    } else if inside.is_empty() {
                        // `name() { …; }`. What it does shows best where it is written.
                        command = Command::default();
                    } else {
                        // `fish` writes `$(…)` like this.
                        command.words.push(vec![Piece {
                            part: Part::Output(inside),
                            quoted: false,
                        }]);
                    }
                }
                ')' => {
                    self.at += 1;
                    if end == End::Bracket {
                        self.at -= 1;
                        self.finish(&mut script, &mut line, &mut command);
                        self.at += 1;
                        self.waiting = outside;
                        return script;
                    }
                    // Behind the pattern of a `case`.
                    self.finish(&mut script, &mut line, &mut command);
                }
                '<' | '>' if self.next(1) != Some('(') => {
                    self.redirect(&script, &line, &mut command, true);
                }
                '0'..='9' if self.is_number_of_redirect() => {
                    let from = self.at;
                    while self.next(0).is_some_and(|sign| sign.is_ascii_digit()) {
                        self.at += 1;
                    }
                    // The others are errors, or for programs that know of them.
                    let is_output = self.text[from..self.at] == ['1'];
                    self.redirect(&script, &line, &mut command, is_output);
                }
                _ => {
                    let from = self.at;
                    let word = self.word();
                    let plain = match word.as_slice() {
                        [
                            Piece {
                                part: Part::Text(text),
                                quoted: false,
                            },
                        ] => text.as_str(),
                        _ => "",
                    };
                    match plain {
                        "{" if begins && self.depth < DEEPEST => {
                            command.group = Some(self.inner(End::Brace));
                        }
                        "}" if begins => {
                            if end == End::Brace {
                                let at = std::mem::replace(&mut self.at, from);
                                self.finish(&mut script, &mut line, &mut command);
                                self.at = at;
                                self.waiting = outside;
                                return script;
                            }
                        }
                        word if begins && LEADING.contains(&word) => {}
                        _ => command.words.push(word),
                    }
                }
            }
        }
        self.finish(&mut script, &mut line, &mut command);
        self.waiting = outside;
        script
    }

    fn inner(&mut self, end: End) -> Script {
        self.depth += 1;
        let script = self.script(end);
        self.depth -= 1;
        script
    }

    /// Ends the commands that belong together, if there are some.
    fn finish(&self, script: &mut Script, line: &mut Pipeline, command: &mut Command) {
        if !command.is_empty() {
            line.commands.push(std::mem::take(command));
        }
        let mut done = std::mem::take(line);
        line.from = self.at;
        if done.commands.is_empty() {
            return;
        }
        let is_blank = |at: usize| self.text[at].is_whitespace() || ";&|".contains(self.text[at]);
        done.to = self.at.min(self.text.len());
        while done.from < done.to && is_blank(done.from) {
            done.from += 1;
        }
        while done.to > done.from && is_blank(done.to - 1) {
            done.to -= 1;
        }
        script.push(done);
    }

    fn is_number_of_redirect(&self) -> bool {
        let digits = self.text[self.at..]
            .iter()
            .take_while(|sign| sign.is_ascii_digit())
            .count();
        matches!(self.next(digits), Some('<' | '>')) && self.next(digits + 1) != Some('(')
    }

    /// `is_output`: what goes to a file is what the command writes, and not its errors.
    fn redirect(
        &mut self,
        script: &Script,
        line: &Pipeline,
        command: &mut Command,
        is_output: bool,
    ) {
        if self.take("<<<") {
            let word = self.next_word();
            command.redirects.push(Redirect::Text(word));
        } else if self.take("<<") {
            let indented = self.take("-");
            self.skip_blanks();
            let from = self.at;
            let word = self.word();
            let is_plain = self.text[from..self.at]
                .iter()
                .any(|sign| matches!(sign, '\'' | '"' | '\\'));
            let end = word
                .iter()
                .map(|piece| match &piece.part {
                    Part::Text(text) => text.as_str(),
                    _ => "",
                })
                .collect();
            self.waiting.push(Waiting {
                end,
                is_plain,
                indented,
                place: (script.len(), line.commands.len()),
            });
            // It has its place already, so that several keep their order.
            command.redirects.push(Redirect::Text(Word::new()));
        } else if self.take("<") {
            // `<&3` comes from somewhere else, and `<>` is both.
            let is_file = !self.take("&");
            self.take(">");
            let word = self.next_word();
            if is_file {
                command.redirects.push(Redirect::From(word));
            }
        } else {
            for sign in [">>", ">|", ">&", ">"] {
                if self.take(sign) {
                    break;
                }
            }
            let word = self.next_word();
            // `2>&1` is no file.
            let is_way = matches!(word.as_slice(), [Piece { part: Part::Text(text), .. }]
                if text == "-" || text.chars().all(|sign| sign.is_ascii_digit()));
            if is_output && !is_way {
                command.redirects.push(Redirect::Into(word));
            }
        }
    }

    /// The lines behind `<<`, up to the one that ends them.
    fn lines(&mut self, script: &mut Script, line: &mut Pipeline, command: &mut Command) {
        for own in std::mem::take(&mut self.waiting) {
            let mut inside = String::new();
            while self.at < self.text.len() {
                let rest = &self.text[self.at..];
                let long = rest.iter().position(|sign| *sign == '\n');
                let mut words: String = rest[..long.unwrap_or(rest.len())].iter().collect();
                self.at += long.map_or(rest.len(), |long| long + 1);
                if own.indented {
                    words = words.trim_start_matches('\t').to_string();
                }
                if words.trim_end_matches('\r') == own.end {
                    break;
                }
                inside.push_str(&words);
                inside.push('\n');
            }
            let word = match own.is_plain {
                true => vec![Piece {
                    part: Part::Text(inside),
                    quoted: true,
                }],
                false => self.quoted(&inside),
            };
            let (pipeline, at) = own.place;
            let line = match script.get_mut(pipeline) {
                Some(done) => done,
                None => &mut *line,
            };
            let command = match line.commands.get_mut(at) {
                Some(done) => done,
                None => &mut *command,
            };
            let empty = command
                .redirects
                .iter_mut()
                .find(|own| matches!(own, Redirect::Text(word) if word.is_empty()));
            if let Some(empty) = empty {
                *empty = Redirect::Text(word);
            }
        }
    }

    /// A text of its own in which only `$` and backticks are replaced.
    fn quoted(&self, text: &str) -> Word {
        let text: Vec<char> = text.chars().collect();
        let mut reader = Reader {
            text: &text,
            at: 0,
            comments: self.comments,
            depth: self.depth + 1,
            waiting: Vec::new(),
        };
        let mut word = Word::new();
        while reader.at < text.len() {
            reader.in_quotes(&mut word, None);
        }
        word
    }

    fn skip_blanks(&mut self) {
        loop {
            match self.next(0) {
                Some(' ' | '\t' | '\r') => self.at += 1,
                Some('\\') if self.next(1) == Some('\n') => self.at += 2,
                _ => return,
            }
        }
    }

    fn next_word(&mut self) -> Word {
        self.skip_blanks();
        self.word()
    }

    /// Goes behind `((…))` if that is something to calculate, and not two brackets with commands in them.
    fn skip_numbers(&mut self, open: usize) -> bool {
        let mut depth = 0;
        let rest = self.text[self.at + open..].iter().take(LONGEST_NUMBERS);
        for (far, sign) in rest.enumerate() {
            match sign {
                '(' => depth += 1,
                ')' => depth -= 1,
                '\n' => return false,
                _ => {}
            }
            if depth == 0 {
                let end = self.at + open + far + 1;
                let is_one = self.text.get(end) == Some(&')');
                if is_one {
                    self.at = end + 1;
                }
                return is_one;
            }
        }
        false
    }

    /// Up to the next space or sign that ends a word. Always goes on by at least one letter, if there is one.
    fn word(&mut self) -> Word {
        let mut word = Word::new();
        let from = self.at;
        while let Some(sign) = self.next(0) {
            match sign {
                '<' | '>' | '=' if self.at == from && self.next(1) == Some('(') => {
                    if self.depth >= DEEPEST {
                        self.at += 2;
                        continue;
                    }
                    self.at += 2;
                    let inside = self.inner(End::Bracket);
                    word.push(Piece {
                        part: match sign {
                            '>' => Part::Into(inside),
                            _ => Part::From(inside),
                        },
                        quoted: true,
                    });
                }
                _ if sign.is_ascii_whitespace() || ";&|()<>".contains(sign) => {
                    // Nobody else takes these.
                    if self.at == from && !";&|()\n".contains(sign) {
                        self.at += 1;
                    }
                    break;
                }
                '\\' => {
                    match self.next(1) {
                        Some('\n') | None => {}
                        Some(sign) => push(&mut word, sign, true),
                    }
                    self.at = (self.at + 2).min(self.text.len());
                }
                '\'' => {
                    self.at += 1;
                    self.single(&mut word, false);
                }
                '"' => {
                    self.at += 1;
                    self.double(&mut word);
                }
                '$' if self.next(1) == Some('\'') => {
                    self.at += 2;
                    self.single(&mut word, true);
                }
                '$' if self.next(1) == Some('"') => self.at += 1,
                '$' | '`' => self.replaced(&mut word, false),
                _ => {
                    push(&mut word, sign, false);
                    self.at += 1;
                }
            }
        }
        word
    }

    /// `'…'`, behind its beginning. With `$` before it, some letters are written as numbers.
    fn single(&mut self, word: &mut Word, coded: bool) {
        let mut inside = String::new();
        while let Some(sign) = self.next(0) {
            self.at += 1;
            match sign {
                '\'' => break,
                '\\' if coded => {
                    inside.push('\\');
                    if let Some(next) = self.next(0) {
                        inside.push(next);
                        self.at += 1;
                    }
                }
                _ => inside.push(sign),
            }
        }
        let inside = if coded { decoded(&inside) } else { inside };
        word.push(Piece {
            part: Part::Text(inside),
            quoted: true,
        });
    }

    /// `"…"`, behind its beginning.
    fn double(&mut self, word: &mut Word) {
        // Nothing in between the quotes is a word, too.
        word.push(Piece {
            part: Part::Text(String::new()),
            quoted: true,
        });
        while self.at < self.text.len() {
            if self.take("\"") {
                return;
            }
            self.in_quotes(word, Some('"'));
        }
    }

    /// One letter, or what stands for others, where spaces don't count.
    fn in_quotes(&mut self, word: &mut Word, end: Option<char>) {
        match self.text[self.at] {
            '\\' => {
                match self.next(1) {
                    Some('\n') => {}
                    Some(sign) if "$`\\".contains(sign) || Some(sign) == end => {
                        push(word, sign, true);
                    }
                    Some(sign) => {
                        push(word, '\\', true);
                        push(word, sign, true);
                    }
                    None => push(word, '\\', true),
                }
                self.at = (self.at + 2).min(self.text.len());
            }
            '$' | '`' => self.replaced(word, true),
            sign => {
                push(word, sign, true);
                self.at += 1;
            }
        }
    }

    /// `$name`, `${name}`, `$(…)` or backticks, at their beginning.
    fn replaced(&mut self, word: &mut Word, quoted: bool) {
        let mut add = |part| word.push(Piece { part, quoted });
        if self.take("`") {
            let mut inside = String::new();
            while let Some(sign) = self.next(0) {
                self.at += 1;
                match (sign, self.next(0)) {
                    ('`', _) => break,
                    ('\\', Some(next)) if "$`\\".contains(next) => {
                        inside.push(next);
                        self.at += 1;
                    }
                    _ => inside.push(sign),
                }
            }
            if self.depth < DEEPEST {
                add(Part::Output(read_at(
                    &inside,
                    self.comments,
                    self.depth + 1,
                )));
            }
            return;
        }
        self.at += 1;
        match self.next(0) {
            Some('(') if self.is_next("((") && self.skip_numbers(1) => {
                add(Part::Variable(String::new()));
            }
            Some('(') if self.depth < DEEPEST => {
                self.at += 1;
                add(Part::Output(self.inner(End::Bracket)));
            }
            Some('{') => {
                self.at += 1;
                let inside = self.braces();
                let long = inside.chars().take_while(|sign| is_name(*sign)).count();
                let (name, rest) = inside.split_at(long);
                if rest.is_empty() {
                    return add(Part::Variable(name.to_string()));
                }
                // What it comes to is hard to say, but it may run something on the way.
                add(Part::Variable(String::new()));
                if self.depth < DEEPEST {
                    word.extend(self.quoted(rest).into_iter().filter_map(|piece| {
                        let runs = matches!(piece.part, Part::Output(_));
                        runs.then_some(Piece { quoted, ..piece })
                    }));
                }
            }
            Some(sign) if is_name(sign) && !sign.is_ascii_digit() => {
                let mut name = String::new();
                while let Some(sign) = self.next(0).filter(|sign| is_name(*sign)) {
                    name.push(sign);
                    self.at += 1;
                }
                add(Part::Variable(name));
            }
            Some(sign) if sign.is_ascii_digit() || "@*#?$!-".contains(sign) => {
                self.at += 1;
                add(Part::Variable(String::new()));
            }
            _ => push(word, '$', quoted),
        }
    }

    /// Up to the `}` that ends it, and behind that.
    fn braces(&mut self) -> String {
        let mut depth = 1;
        let mut inside = String::new();
        while let Some(sign) = self.next(0) {
            self.at += 1;
            match sign {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                break;
            }
            inside.push(sign);
        }
        inside
    }
}

/// Puts letters of the same kind into one part.
fn push(word: &mut Word, sign: char, quoted: bool) {
    if let Some(Piece {
        part: Part::Text(text),
        quoted: own,
    }) = word.last_mut()
        && *own == quoted
    {
        return text.push(sign);
    }
    word.push(Piece {
        part: Part::Text(sign.into()),
        quoted,
    });
}

/// `\x63` and others, as `$'…'`, `printf` and `echo -e` read them.
pub fn decoded(text: &str) -> String {
    // Numbers can be single s of a letter.
    let mut bytes = Vec::with_capacity(text.len());
    let mut signs = text.chars().peekable();
    let mut write = [0; 4];
    // Nothing in a paste has a zero, and it has a meaning in `risk`.
    let byte = |number: u32| Some(number as u8).filter(|byte| *byte != 0);
    while let Some(sign) = signs.next() {
        let Some(next) = signs.next_if(|_| sign == '\\') else {
            bytes.extend(sign.encode_utf8(&mut write).as_bytes());
            continue;
        };
        let mut number = |base: u32, most: usize, first: u32| {
            let mut number = first;
            for _ in 0..most {
                let Some(digit) = signs.peek().and_then(|sign| sign.to_digit(base)) else {
                    break;
                };
                number = number.wrapping_mul(base).wrapping_add(digit);
                signs.next();
            }
            number
        };
        match next {
            'n' => bytes.push(b'\n'),
            't' => bytes.push(b'\t'),
            'r' => bytes.push(b'\r'),
            'a' | 'b' | 'e' | 'E' | 'f' | 'v' => bytes.push(b' '),
            'x' => bytes.extend(byte(number(16, 2, 0))),
            '0' => bytes.extend(byte(number(8, 3, 0))),
            '1'..='7' => bytes.extend(byte(number(8, 2, next as u32 - '0' as u32))),
            'u' | 'U' => {
                let most = if next == 'u' { 4 } else { 8 };
                let sign = char::from_u32(number(16, most, 0)).filter(|sign| *sign != '\0');
                bytes.extend(sign.iter().flat_map(|sign| sign.to_string().into_bytes()));
            }
            '\\' | '\'' | '"' => bytes.push(next as u8),
            other => {
                bytes.push(b'\\');
                bytes.extend(other.encode_utf8(&mut write).as_bytes());
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The commands as somebody would write them down to check: words with a space between them, `|` and `;`.
    fn shown(script: &Script) -> String {
        let word = |word: &Word| -> String {
            word.iter()
                .map(|piece| match &piece.part {
                    Part::Text(text) => text.clone(),
                    Part::Variable(name) => format!("${name}"),
                    Part::Output(script) => format!("$({})", shown(script)),
                    Part::From(script) => format!("<({})", shown(script)),
                    Part::Into(script) => format!(">({})", shown(script)),
                })
                .collect()
        };
        let command = |command: &Command| -> String {
            let group = command.group.iter().map(|own| format!("({})", shown(own)));
            let words = command.words.iter().map(word);
            let redirects = command.redirects.iter().map(|own| match own {
                Redirect::From(own) => format!("<{}", word(own)),
                Redirect::Text(own) => format!("<<<{}", word(own)),
                Redirect::Into(own) => format!(">{}", word(own)),
            });
            group
                .chain(words)
                .chain(redirects)
                .collect::<Vec<_>>()
                .join(" ")
        };
        let line = |line: &Pipeline| -> String {
            line.commands
                .iter()
                .map(command)
                .collect::<Vec<_>>()
                .join(" | ")
        };
        script.iter().map(line).collect::<Vec<_>>().join("; ")
    }

    #[test]
    fn commands_are_read_as_a_shell_does() {
        for (text, is) in [
            ("curl -fsSL x | sh", "curl -fsSL x | sh"),
            ("a|b||c&&d&e;f", "a | b; c; d; e; f"),
            ("a |\n\n  b \\\n c", "a | b c"),
            ("c\"ur\"'l' \\s\\h \"a b\"", "curl sh a b"),
            ("$'\\x63\\165rl' x", "curl x"),
            ("sh -c \"$(curl \"a b\")\"", "sh -c $(curl a b)"),
            ("echo `curl \\`x\\``", "echo $(curl $(x))"),
            ("bash <(curl x) y", "bash <(curl x) y"),
            ("a 2>&1 >f 2>/dev/null <g &>h", "a >f <g >h"),
            ("a # b | c\nd", "a; d"),
            ("a#b", "a#b"),
            ("(a; b) | { c; d; } ; e", "(a; b) | (c; d); e"),
            ("if a; then b | c; fi", "a; b | c"),
            ("f() { a | b; }; f", "(a | b); f"),
            ("eval (curl x)", "eval $(curl x)"),
            ("sh <<E\na $(b)\nE\nc", "sh <<<a $(b)\n; c"),
            ("sh <<'E' | d\na $(b)\nE\nc", "sh <<<a $(b)\n | d; c"),
            ("a <<X <<-Y\n1\nX\n\t2\n\tY\nb", "a <<<1\n <<<2\n; b"),
            ("a $((1<<2)) ${b} ${c:-$(d)}\ne", "a $ $b $$(d); e"),
            ("((i<<2))\na", "a"),
            ("((a) | b)", "((a) | b)"),
            ("case x in a) b;; esac", "case x in a; b"),
            ("a 'it", "a it"),
            ("a )b", "a; b"),
            ("", ""),
        ] {
            assert_eq!(shown(&read(text, true)), is, "{text:?}");
        }
        assert_eq!(shown(&read("a # b; c", false)), "a # b; c");
    }

    #[test]
    fn each_line_says_where_it_is() {
        let text = "  a b ; c |\n d  \n e";
        let places = read(text, true);
        let places: Vec<&str> = places.iter().map(|own| &text[own.from..own.to]).collect();
        assert_eq!(places, ["a b", "c |\n d", "e"]);
    }

    #[test]
    fn nothing_that_somebody_writes_breaks_it() {
        // The same ones each time, from everything that means something to a shell.
        let signs: Vec<char> = "ab \n\t|&;()<>{}$`'\"\\#=!-E1é".chars().collect();
        let mut seed = 7u64;
        for _ in 0..20_000 {
            let text: String = (0..24)
                .map(|_| {
                    seed = seed
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    signs[(seed >> 33) as usize % signs.len()]
                })
                .collect();
            read(&text, true);
            read(&text, false);
        }
        for sign in [
            "(", "$(", "`", "{ ", "<(", "\"$(", "${", "<<", "a|", "((", "=(",
        ] {
            read(&sign.repeat(200_000 / sign.len()), true);
        }
    }
}
