//! Values that say what they are by the name in front of them: `password = "..."`, `"token": "..."`, `DB_PASS=...`.

use crate::coding::base64;
use crate::place::Place;
use crate::random::{is_example, is_random};
use crate::{Hit, Kind, Sure};
use std::ops::Range;

/// What a name has in it, for the first look. [`kind`] looks at the whole name.
pub const WORDS: &[&str] = &[
    "passw",
    "passphrase",
    "passcode",
    "pwd",
    "pass",
    "psk",
    "secret",
    "token",
    "credential",
    "key",
    "auth",
    "bearer ",
];

/// No name is longer.
const MOST_NAME: usize = 100;
const MOST_VALUE: usize = 4096;

/// What the value of such a name is, or nothing for `token_type`, `password_file` and `public_key`.
fn kind(name: &str) -> Option<Kind> {
    let words = split(name);
    let mut words: &[String] = &words;
    // `password_1`, `TOKEN_PROD`, `secret_key_base`.
    const AFTER: &[&str] = &[
        "value",
        "string",
        "str",
        "text",
        "plain",
        "plaintext",
        "raw",
        "b64",
        "base64",
        "hex",
        "default",
        "prod",
        "production",
        "live",
        "staging",
        "dev",
        "base",
        "old",
        "new",
        "primary",
        "secondary",
    ];
    while let [rest @ .., last] = words {
        if rest.is_empty() || !AFTER.contains(&last.as_str()) && last.parse::<u32>().is_err() {
            break;
        }
        words = rest;
    }
    let (last, before) = words.split_last()?;
    let has =
        |word: &str| before.iter().any(|b| b == word) || last.starts_with(word) && last != word;
    // `password2` is one, too.
    let last = last.trim_end_matches(|c: char| c.is_ascii_digit());
    let what = match last {
        "pass" | "pwd" | "pw" | "psk" | "passcode" => Kind::Password,
        l if ["password", "passwd", "passphrase", "passwort"]
            .iter()
            .any(|word| l.ends_with(word)) =>
        {
            Kind::Password
        }
        "secret" | "secrets" | "credential" | "credentials" => Kind::Secret,
        l if l.ends_with("secret") => Kind::Secret,
        l if l.ends_with("token") => {
            const NOT: &[&str] = &[
                "next",
                "page",
                "continuation",
                "cancellation",
                "cancel",
                "sync",
                "pad",
                "eos",
                "bos",
                "unk",
                "mask",
                "special",
                "stop",
                "start",
                "end",
                "csrf",
                "xsrf",
                "design",
                "syntax",
                "public",
                "last",
                "first",
                "prev",
                "previous",
                "max",
                "resume",
                "cursor",
                "request",
                "idempotency",
                "lex",
                "parse",
                "current",
                "expected",
                "key",
            ];
            if before.last().is_some_and(|b| NOT.contains(&b.as_str())) {
                return None;
            }
            Kind::Token
        }
        "key" => {
            const OF: &[&str] = &[
                "api",
                "access",
                "secret",
                "private",
                "signing",
                "sign",
                "encryption",
                "encrypt",
                "master",
                "auth",
                "account",
                "service",
                "jwt",
                "hmac",
                "aes",
                "storage",
                "deploy",
                "admin",
                "webhook",
                "subscription",
                "session",
                "cookie",
                "license",
                "shared",
                "authentication",
                "authorization",
            ];
            before.last().filter(|b| OF.contains(&b.as_str()))?;
            Kind::Secret
        }
        l if [
            "apikey",
            "secretkey",
            "accesskey",
            "authkey",
            "privatekey",
            "accountkey",
            "masterkey",
        ]
        .iter()
        .any(|w| l.ends_with(w)) =>
        {
            Kind::Secret
        }
        _ => return None,
    };
    if before.iter().any(|b| {
        matches!(
            b.as_str(),
            "public" | "encrypted" | "hashed" | "hash" | "enc" | "sealed" | "crypted"
        )
    }) {
        return None;
    }
    let owner = [
        (Kind::Aws, &["aws", "s3"][..]),
        (Kind::Hetzner, &["hcloud", "hetzner"]),
        (Kind::Cloudflare, &["cloudflare", "cf"]),
        (Kind::GitHub, &["github", "gh"]),
        (Kind::GitLab, &["gitlab"]),
        (Kind::Azure, &["azure"]),
        (Kind::Google, &["google", "gcp", "gcloud"]),
        (Kind::OpenAi, &["openai"]),
        (Kind::Anthropic, &["anthropic", "claude"]),
        (Kind::Stripe, &["stripe"]),
        (Kind::Slack, &["slack"]),
        (Kind::Docker, &["docker"]),
        (Kind::Npm, &["npm"]),
        (Kind::CratesIo, &["cargo"]),
    ];
    let owner = owner
        .iter()
        .find(|(_, words)| words.iter().any(|word| has(word)));
    Some(owner.map_or(what, |(kind, _)| *kind))
}

/// `clientSecretKey`, `CLIENT_SECRET_KEY` and `client-secret-key` are three words.
fn split(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let bytes = name.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        let before = at.checked_sub(1).map_or(b'_', |at| bytes[at]);
        let after = bytes.get(at + 1).copied().unwrap_or(b'_');
        // The last capital of `APIKey` begins a word, too.
        let begins = byte.is_ascii_uppercase()
            && (before.is_ascii_lowercase()
                || before.is_ascii_uppercase() && after.is_ascii_lowercase());
        if begins || !byte.is_ascii_alphanumeric() {
            words.push(String::new());
        }
        if byte.is_ascii_alphanumeric() {
            words
                .last_mut()
                .expect("there is one")
                .push(char::from(byte.to_ascii_lowercase()));
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

/// Looks at the whole name around a word, and at the value behind it. It says where the name ends, too: everything before has
/// been looked at.
pub fn look(bytes: &[u8], word: Range<usize>, place: &Place) -> (Option<Hit>, usize) {
    if bytes[word.clone()].ends_with(b" ") {
        return (bearer(bytes, word.end, place), word.end);
    }
    let is_name = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-');
    let before = bytes[word.start.saturating_sub(MOST_NAME)..word.start]
        .iter()
        .rev()
        .take_while(|b| is_name(b))
        .count();
    let after = bytes[word.end..]
        .iter()
        .take(MOST_NAME)
        .take_while(|b| is_name(b))
        .count();
    let name = word.start - before..word.end + after;
    let end = name.end;
    let hit = || {
        if place.lock {
            return None;
        }
        let text = std::str::from_utf8(&bytes[name.clone()]).ok()?;
        // Most words that somebody has written are no names of values, so what stands behind them is looked at first.
        let value = value(bytes, &name, place)?;
        let kind = match kind(text) {
            Some(kind) => kind,
            None if text == "auth" && place.name == "config.json" => {
                let inside = base64(&bytes[value.range.clone()])?;
                (inside.contains(&b':') && inside.is_ascii()).then_some(Kind::Docker)?
            }
            None => return None,
        };
        let sure = judge(&bytes[value.range.clone()], kind, &value, place)?;
        let sure = if place.is_test_at(end)
            || is_comment(bytes, name.start, place)
            || is_for_test(bytes, value.range.start)
        {
            Sure::Unsure
        } else {
            sure
        };
        Some(Hit {
            kind,
            sure,
            locked: false,
            range: value.range,
            shape: false,
        })
    };
    (hit(), end)
}

struct Value {
    range: Range<usize>,
    quoted: bool,
}

/// The value behind a name, if there is one on the same line.
fn value(bytes: &[u8], name: &Range<usize>, place: &Place) -> Option<Value> {
    let line = &bytes[name.end..bytes.len().min(name.end + MOST_VALUE + 200)];
    let blanks = |from: usize| {
        from + line[from..]
            .iter()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count()
    };
    let is_quote = |b: &u8| matches!(b, b'"' | b'\'' | b'`');
    // What closes the name: `"password"`, `["password"]`, `env("password")`.
    let closing = line
        .iter()
        .take(4)
        .take_while(|b| matches!(b, b'"' | b'\'' | b'`' | b']' | b')' | b'\\'))
        .count();
    let was_quoted = line[..closing].iter().any(is_quote);
    let mut at = blanks(closing);
    let is_after = |at: usize| line.get(at).copied();
    // Its type, as in `password: &str = "..."`.
    if is_after(at) == Some(b':') && !is_after(blanks(at + 1)).is_some_and(|b| is_quote(&b)) {
        let long = line[at..]
            .iter()
            .take(60)
            .take_while(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(
                        b,
                        b'_' | b'&' | b'\'' | b'<' | b'>' | b' ' | b'[' | b']' | b';' | b':'
                    )
            })
            .count();
        if is_after(at + long) == Some(b'=') && line[at + long - 1] == b' ' {
            at += long;
        }
    }
    at += match (is_after(at)?, is_after(at + 1)) {
        (b':' | b'?', Some(b'=')) | (b'=', Some(b'>')) => 2,
        (b'=', Some(b'=' | b'~')) => return None,
        (b'=' | b':', _) => 1,
        (b',', _) if was_quoted => 1,
        (b'>', _) if name.start > 0 && bytes[name.start - 1] == b'<' => {
            let long = line[at + 1..]
                .iter()
                .position(|b| matches!(b, b'<' | b'\n'))?;
            let from = name.end + at + 1;
            return Some(Value {
                range: from..from + long,
                quoted: true,
            });
        }
        _ => return None,
    };
    at = blanks(at);
    // `Some("...")`, `String::from("...")`, `b"..."`, `r#"..."#`.
    let wrapped = line[at..]
        .iter()
        .take(40)
        .take_while(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'.' | b'(' | b'&' | b'#')
        })
        .count();
    let is_wrapped = wrapped > 0
        && is_after(at + wrapped).is_some_and(|b| is_quote(&b))
        && (matches!(line[at + wrapped - 1], b'(' | b'#') || wrapped <= 2);
    if is_wrapped {
        at += wrapped;
    }
    // A string in a string: `{\"password\": \"...\"}`.
    if is_after(at) == Some(b'\\') && is_after(at + 1) == Some(b'"') {
        at += 1;
    }
    let first = is_after(at)?;
    let from = name.end + at;
    if is_quote(&first) {
        let long = line[at + 1..]
            .iter()
            .position(|b| *b == first || *b == b'\n')?;
        let end = from + 1 + long;
        // The line ended first.
        if bytes[end] == b'\n' {
            return None;
        }
        let end = if bytes[end - 1] == b'\\' {
            end - 1
        } else {
            end
        };
        return (from + 1 < end).then_some(Value {
            range: from + 1..end,
            quoted: true,
        });
    }
    if !place.bare {
        return None;
    }
    let ends = |b: &u8| {
        b.is_ascii_whitespace()
            || is_quote(b)
            || !place.env && matches!(b, b',' | b';' | b')' | b'}' | b']')
    };
    let long = line[at..].iter().position(ends).unwrap_or(line.len() - at);
    (long > 0 && long <= MOST_VALUE).then_some(Value {
        range: from..from + long,
        quoted: false,
    })
}

/// What a value is worth, or nothing if it is none.
fn judge(value: &[u8], kind: Kind, how: &Value, place: &Place) -> Option<Sure> {
    let is_address = value.windows(3).any(|w| w == b"://");
    let is_path = value.starts_with(b"/") || value.starts_with(b"~") || value.starts_with(b"./");
    // `$2b$10$...` is what a password was turned into, and `password: !vault` says where it is.
    let is_other = value.starts_with(b"$")
        || value.starts_with(b"SCRAM-")
        || value.starts_with(b"!") && !how.quoted
        || value.starts_with(b"&");
    if value.len() < 6 || value.len() > MOST_VALUE || is_address || is_other || is_example(value) {
        return None;
    }
    if is_random(value) && value.len() >= 16 && !(is_path && !is_aws(value)) {
        return Some(match is_uuid(value) {
            // In a program, that is the name of something more often than a key.
            true if !place.env => Sure::Unsure,
            _ => Sure::Likely,
        });
    }
    // A person has thought of it. In `.env`, that is what they sign in with.
    const USUAL: &[&[u8]] = &[
        b"postgres",
        b"mysql",
        b"admin",
        b"administrator",
        b"guest",
        b"rabbitmq",
        b"minio",
        b"minioadmin",
        b"localhost",
        b"develop",
        b"development",
        b"public",
        b"private",
        b"default",
        b"disabled",
        b"enabled",
        b"optional",
        b"required",
        b"prompt",
        b"qwerty",
        b"letmein",
        b"welcome",
        b"docker",
        b"ubuntu",
        b"vagrant",
    ];
    let usual = USUAL.iter().any(|word| value.eq_ignore_ascii_case(word)) || is_path;
    if place.env && !usual {
        return Some(Sure::Likely);
    }
    let has = |sort: fn(&u8) -> bool| value.iter().any(sort);
    let is_chosen = kind == Kind::Password
        && has(u8::is_ascii_digit)
        && has(u8::is_ascii_alphabetic)
        && value.len() >= 8;
    (is_chosen && !usual).then_some(Sure::Unsure)
}

/// An AWS secret has 40 letters, and one of them can be a `/` at the start.
fn is_aws(value: &[u8]) -> bool {
    value.len() == 40
        && value
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
}

fn is_uuid(value: &[u8]) -> bool {
    value.len() == 36
        && value.iter().enumerate().all(|(at, b)| {
            if matches!(at, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

/// Comments show how something is done.
fn is_comment(bytes: &[u8], at: usize, place: &Place) -> bool {
    let line = bytes[at.saturating_sub(300)..at]
        .rsplit(|b| *b == b'\n')
        .next()
        .unwrap_or_default()
        .trim_ascii_start();
    // In `.npmrc`, a line begins with the address without `https:`.
    let marks = if place.env {
        &[&b"#"[..], b";"][..]
    } else {
        &[&b"//"[..], b"#", b"*", b"/*", b"--", b"<!--", b";"]
    };
    marks.iter().any(|mark| line.starts_with(mark))
}

/// `Authorization: Bearer ...`
fn bearer(bytes: &[u8], at: usize, place: &Place) -> Option<Hit> {
    let is_of = |b: &&u8| {
        b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'+' | b'/' | b'=')
    };
    let long = bytes[at..]
        .iter()
        .take(MOST_VALUE)
        .take_while(is_of)
        .count();
    let value = &bytes[at..at + long];
    if value.len() < 20 || !is_random(value) {
        return None;
    }
    let sure = if place.is_test_at(at) || is_comment(bytes, at, place) {
        Sure::Unsure
    } else {
        Sure::Likely
    };
    Some(Hit {
        kind: Kind::Token,
        sure,
        locked: false,
        range: at..at + long,
        shape: false,
    })
}

/// The password in `https://name:password@example.org`.
pub fn address(bytes: &[u8], at: usize, place: &Place) -> Option<Hit> {
    let from = at + 3;
    let is_end = |b: &u8| {
        b.is_ascii_whitespace()
            || matches!(
                b,
                b'/' | b'"' | b'\'' | b'`' | b'?' | b'#' | b'<' | b'>' | b'\\' | b')' | b'('
            )
    };
    let long = bytes[from..]
        .iter()
        .take(500)
        .position(is_end)
        .unwrap_or(bytes[from..].len().min(500));
    let text = &bytes[from..from + long];
    let sign = text.iter().rposition(|b| *b == b'@')?;
    let colon = text[..sign].iter().position(|b| *b == b':')?;
    let (user, value, host) = (&text[..colon], &text[colon + 1..sign], &text[sign + 1..]);
    if value.len() < 6
        || value.starts_with(b"$")
        || is_example(value)
        || is_example(host)
        || is_example(user)
        || user == value
    {
        return None;
    }
    let host = host.split(|b| *b == b':').next().unwrap_or_default();
    // `db` and `localhost` are on somebody's own computer.
    let is_near = !host.contains(&b'.')
        || host.starts_with(b"127.")
        || host.ends_with(b".local")
        || host.ends_with(b".test");
    let is_real = place.env && !is_near || is_random(value) || place.name == ".git-credentials";
    let sure = match is_real && !place.is_test_at(at) && !is_comment(bytes, at, place) {
        true => Sure::Likely,
        false => Sure::Unsure,
    };
    Some(Hit {
        kind: Kind::Password,
        sure,
        locked: false,
        range: from + colon + 1..from + sign,
        shape: true,
    })
}

/// Files that have their own way to write a password down.
pub fn whole_files(bytes: &[u8], place: &Place, hits: &mut Vec<Hit>) {
    let mut add = |range: Range<usize>| {
        if range.len() >= 4 && !is_example(&bytes[range.clone()]) {
            hits.push(Hit {
                kind: Kind::Password,
                sure: Sure::Likely,
                locked: false,
                range,
                shape: true,
            });
        }
    };
    let start = bytes.as_ptr() as usize;
    match place.name.as_str() {
        // `machine example.org login me password ...`
        ".netrc" | "_netrc" => {
            let mut words = bytes
                .split(u8::is_ascii_whitespace)
                .filter(|word| !word.is_empty());
            while let Some(word) = words.next() {
                if word == b"password"
                    && let Some(value) = words.next()
                {
                    let at = value.as_ptr() as usize - start;
                    add(at..at + value.len());
                }
            }
        }
        // `host:port:database:user:password`
        ".pgpass" => {
            for line in bytes
                .split(|b| *b == b'\n')
                .filter(|line| !line.starts_with(b"#"))
            {
                if let Some(value) = line.splitn(5, |b| *b == b':').nth(4) {
                    let at = value.as_ptr() as usize - start;
                    add(at..at + value.len());
                }
            }
        }
        _ => {}
    }
}

/// Whether the name in front of a value says that it is made up, as in `TEST_KEY = "..."`.
pub fn is_for_test(bytes: &[u8], at: usize) -> bool {
    let line = bytes[at.saturating_sub(200)..at]
        .rsplit(|b| *b == b'\n')
        .next()
        .unwrap_or_default();
    let name = before(line)
        .and_then(|(name, _)| std::str::from_utf8(name).ok())
        .unwrap_or_default();
    split(name).iter().any(|word| {
        matches!(
            word.as_str(),
            "test" | "tests" | "example" | "fake" | "dummy" | "mock" | "sample" | "demo"
        )
    })
}

/// The name in front of a value, for people: `AWS_SECRET = "`.
pub fn before(line: &[u8]) -> Option<(&[u8], &'static str)> {
    let quoted = line
        .last()
        .is_some_and(|b| matches!(b, b'"' | b'\'' | b'`'));
    // Everything between the name and the value that is no name.
    let is_between = |b: &u8| !b.is_ascii_alphanumeric() && !matches!(b, b'/' | b'@' | b'.');
    let mut rest = line;
    let mut sign = None;
    for _ in 0..5 {
        let between = rest.iter().rev().take_while(|b| is_between(b)).count();
        let part = &rest[rest.len() - between..];
        sign = sign
            .or_else(|| part.contains(&b'=').then_some('='))
            .or_else(|| (part.contains(&b':') && part != b"::").then_some(':'));
        rest = &rest[..rest.len() - between];
        let long = rest
            .iter()
            .rev()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            .count();
        let word = &rest[rest.len() - long..];
        let is_type = matches!(
            word,
            b"str"
                | b"static"
                | b"String"
                | b"string"
                | b"Some"
                | b"from"
                | b"new"
                | b"b"
                | b"r"
                | b"u8"
        );
        if !is_type {
            let after = match (sign?, quoted) {
                ('=', true) => " = \"",
                ('=', false) => "=",
                (_, true) => ": \"",
                (_, false) => ": ",
            };
            return (long > 0 && long <= MOST_NAME).then_some((word, after));
        }
        rest = &rest[..rest.len() - long];
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telling_names() {
        for name in [
            "password",
            "DB_PASS",
            "dbPassword",
            "mysqlpassword",
            "client_secret",
            "clientSecret",
            "APIKey",
            "api-key",
            "x-api-key",
            "secret_key_base",
            "access_token",
            "authToken",
            "_authToken",
            "JWT_SECRET",
            "signing_key",
            "TOKEN_PROD",
            "password2",
        ] {
            assert!(kind(name).is_some(), "{name}");
        }
        for name in [
            "token_type",
            "password_file",
            "public_key",
            "key",
            "keyboard",
            "next_token",
            "tokenizer",
            "author",
            "secret_name",
            "pass_through",
            "hashedPassword",
            "encrypted_token",
            "passwordHash",
            "primary_key",
            "foreignKey",
            "compass",
            "bypass",
            "cache-key",
        ] {
            assert!(kind(name).is_none(), "{name}");
        }
        assert_eq!(kind("AWS_SECRET_ACCESS_KEY"), Some(Kind::Aws));
        assert_eq!(kind("HCLOUD_TOKEN"), Some(Kind::Hetzner));
    }
}
