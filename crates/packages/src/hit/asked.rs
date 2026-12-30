//! What somebody asks about: `arrayref@0.3.10`, `npm:left-pad@>=1.3,<1.4`, or a name alone.

use crate::Ecosystem;
use semver::{Comparator, Op, Version, VersionReq};
use serde::{Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use std::sync::Arc;

/// The longest name on npm has 214 letters.
const LONGEST: usize = 214;

#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub ecosystem: Ecosystem,
    pub name: String,
    pub versions: Versions,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Versions {
    Any,
    /// As it is written in a lock file.
    One(String),
    /// Any of these.
    Ranges {
        written: String,
        ranges: Vec<VersionReq>,
    },
    /// Those that an entry in a public list of holes is about.
    Listed {
        /// `RUSTSEC-2026-0724`
        id: String,
        is_in: IsIn,
    },
}

/// Whether a version belongs to such an entry.
#[derive(Clone)]
pub struct IsIn(Arc<dyn Fn(&str) -> bool + Send + Sync>);

impl IsIn {
    pub fn new(is_in: impl Fn(&str) -> bool + Send + Sync + 'static) -> IsIn {
        IsIn(Arc::new(is_in))
    }
}

impl fmt::Debug for IsIn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("IsIn")
    }
}

impl PartialEq for IsIn {
    fn eq(&self, other: &IsIn) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Why nobody can look for that, in a full sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoSense(pub String);

impl fmt::Display for NoSense {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NoSense {}

/// The word before the colon in `npm:left-pad`.
pub fn prefix(ecosystem: Ecosystem) -> &'static str {
    match ecosystem {
        Ecosystem::CratesIo => "cargo",
        Ecosystem::Npm => "npm",
        Ecosystem::PyPi => "pypi",
    }
}

impl Asked {
    pub fn new(ecosystem: Ecosystem, name: &str, versions: Versions) -> Result<Asked, NoSense> {
        let is_plain = |b: u8| b.is_ascii_alphanumeric() || b"-_.@/".contains(&b);
        let scoped = ecosystem == Ecosystem::Npm && name.starts_with('@');
        let slashes = name.bytes().filter(|b| *b == b'/').count();
        let is_name = (1..=LONGEST).contains(&name.len())
            && name.bytes().all(is_plain)
            && !name[usize::from(scoped)..].contains('@')
            && slashes == usize::from(scoped)
            && !name
                .split('/')
                .any(|part| matches!(part, "" | "." | ".." | "@"));
        if !is_name {
            let kind = ecosystem.name();
            return Err(NoSense(format!(
                "\"{}\" can't be the name of a package on {kind}. Write it like arrayref@0.3.10.",
                clean(name)
            )));
        }
        Ok(Asked {
            ecosystem,
            name: name.into(),
            versions,
        })
    }

    /// Whether the lists of this kind take the two for the same name.
    pub fn is_named(&self, name: &str) -> bool {
        let same = |a: u8, b: u8| match self.ecosystem {
            // crates.io gives nobody `a_b` once there is `a-b`.
            Ecosystem::CratesIo => fold(a) == fold(b),
            Ecosystem::Npm => a == b,
            Ecosystem::PyPi => fold(a) == fold(b),
        };
        name.len() == self.name.len()
            && name.bytes().zip(self.name.bytes()).all(|(a, b)| same(a, b))
    }

    pub fn is(&self, name: &str, version: &str) -> bool {
        self.is_named(name) && self.versions.have(version)
    }

    /// The longest part of the name that every way to write it has. Looking for that is much quicker than reading a lock file.
    pub(crate) fn needle(&self) -> &str {
        let parts = self.name.split(['-', '_', '.', '/', '@']);
        parts.max_by_key(|part| part.len()).unwrap_or(&self.name)
    }

    /// The version in a name such as `arrayref-0.3.10`, if it is one of those asked for.
    pub(crate) fn version_in<'a>(&self, name: &'a str) -> Option<&'a str> {
        let (head, rest) = name.split_at_checked(self.name.len())?;
        let version = rest.strip_prefix('-')?;
        // `arrayref-derive-1.0.0` belongs to another package.
        (version.starts_with(|c: char| c.is_ascii_digit()) && self.is(head, version))
            .then_some(version)
    }
}

/// Capitals and the two kinds of dashes are the same letter to most lists.
fn fold(letter: u8) -> u8 {
    match letter {
        b'_' | b'.' => b'-',
        letter => letter.to_ascii_lowercase(),
    }
}

impl Versions {
    pub fn parse(written: &str) -> Result<Versions, NoSense> {
        let written = written.trim();
        let wrong = || {
            NoSense(format!(
                "\"{}\" is no version. Write 0.3.10, or a range like \">=0.3.10, <0.3.12\".",
                clean(written)
            ))
        };
        if written.is_empty() || written.len() > LONGEST {
            return Err(wrong());
        }
        if written == "*" {
            return Ok(Versions::Any);
        }
        let plain = written.strip_prefix('v').unwrap_or(written);
        let is_range = |c: char| "<>=^~*, |".contains(c);
        let numbers = plain.split(['-', '+']).next().unwrap_or_default();
        if !written.contains(is_range) {
            if !plain.starts_with(|c: char| c.is_ascii_digit())
                || !plain
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-+.!".contains(&b))
            {
                return Err(wrong());
            }
            if numbers.split('.').count() >= 3 || numbers.len() < plain.len() {
                return Ok(Versions::One(plain.into()));
            }
        }
        // `0.3` is every 0.3, as Cargo and npm say it.
        let one = |part: &str| {
            let part = part.trim();
            let bare = part.starts_with(|c: char| c.is_ascii_digit()) && !part.contains('*');
            let joined = part.split_whitespace().collect::<Vec<_>>().join(" ");
            // npm puts a space between two borders, and Cargo a comma.
            let mut text = String::new();
            for word in joined.replace(',', " , ").split_whitespace() {
                let after_border = text.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '*');
                if after_border && word != "," {
                    text.push(',');
                }
                text.push_str(word);
            }
            let text = if bare { format!("={text}") } else { text };
            VersionReq::parse(&text).ok()
        };
        let ranges: Option<Vec<_>> = written.split("||").map(one).collect();
        Ok(Versions::Ranges {
            written: written.into(),
            ranges: ranges.ok_or_else(wrong)?,
        })
    }

    pub fn have(&self, version: &str) -> bool {
        match self {
            Versions::Any => true,
            Versions::Listed { is_in, .. } => (is_in.0)(version),
            Versions::One(one) => {
                // What follows a plus says only how it was built.
                let short = |text: &str| text.split('+').next().unwrap_or_default().to_owned();
                version == one
                    || (!one.contains('+') && short(version) == *one)
                    || matches!((lenient(version), lenient(one)), (Some(a), Some(b)) if a == b && !one.contains('+'))
            }
            Versions::Ranges { ranges, .. } => {
                let Some(version) = lenient(version) else {
                    return false;
                };
                let inside = |range: &VersionReq| {
                    range
                        .comparators
                        .iter()
                        .all(|border| is_within(border, &version))
                };
                ranges.iter().any(inside)
            }
        }
    }
}

/// Python writes `2.31` and means `2.31.0`. What is before the third number is enough to compare.
fn lenient(version: &str) -> Option<Version> {
    if let Ok(mut version) = Version::parse(version) {
        version.build = semver::BuildMetadata::EMPTY;
        return Some(version);
    }
    let mut numbers = version.splitn(4, '.').map(|part| {
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse::<u64>().ok())?
    });
    let first = numbers.next()??;
    let mut next = || match numbers.next() {
        None => Some(0),
        Some(number) => number,
    };
    let (second, third) = (next()?, next()?);
    // A fourth number, or a word such as `post1`, belongs to no order that we know.
    numbers
        .next()
        .is_none()
        .then(|| Version::new(first, second, third))
}

/// Cargo leaves `1.1.0-beta` out of `>=1.0`, because nobody wants it by accident. A hole is in it all the same.
pub(crate) fn is_within(border: &Comparator, version: &Version) -> bool {
    let low = Version {
        major: border.major,
        minor: border.minor.unwrap_or(0),
        patch: border.patch.unwrap_or(0),
        pre: border.pre.clone(),
        build: semver::BuildMetadata::EMPTY,
    };
    // The first version after all that a short number means: 0.4.0 for 0.3.
    let after = match (border.minor, border.patch) {
        (None, _) => Version::new(border.major.saturating_add(1), 0, 0),
        (Some(minor), None) => Version::new(border.major, minor.saturating_add(1), 0),
        (Some(_), Some(_)) => low.clone(),
    };
    let is_short = border.patch.is_none();
    match border.op {
        Op::Greater if is_short => *version >= after,
        Op::Greater => *version > low,
        Op::GreaterEq => *version >= low,
        Op::Less => *version < low,
        Op::LessEq if is_short => *version < after,
        Op::LessEq => *version <= low,
        Op::Tilde => {
            let end = match border.minor {
                Some(minor) => Version::new(border.major, minor.saturating_add(1), 0),
                None => after,
            };
            *version >= low && *version < end
        }
        Op::Caret => {
            let next = |number: u64| number.saturating_add(1);
            let end = match (border.major, border.minor, border.patch) {
                (0, Some(0), Some(patch)) => Version::new(0, 0, next(patch)),
                (0, Some(minor), _) => Version::new(0, next(minor), 0),
                (major, ..) => Version::new(next(major), 0, 0),
            };
            *version >= low && *version < end
        }
        // `=0.3`, `0.3.*` and `*`.
        _ if is_short => *version >= low && *version < after,
        _ => *version == low,
    }
}

impl FromStr for Asked {
    type Err = NoSense;

    fn from_str(written: &str) -> Result<Asked, NoSense> {
        let written = written.trim();
        let (ecosystem, rest) = match written.split_once(':') {
            Some((kind, rest)) => {
                let ecosystem = match kind.to_ascii_lowercase().as_str() {
                    "cargo" | "crate" | "crates.io" => Ecosystem::CratesIo,
                    "npm" | "pnpm" => Ecosystem::Npm,
                    "pypi" | "pip" | "uv" => Ecosystem::PyPi,
                    _ => {
                        return Err(NoSense(format!(
                            "Doma can't look for packages of \"{}\". It knows cargo, npm and pypi.",
                            clean(kind)
                        )));
                    }
                };
                (ecosystem, rest)
            }
            None => (Ecosystem::CratesIo, written),
        };
        // The first letter of `@babel/core` is no border.
        let at = rest.char_indices().skip(1).find(|(_, c)| *c == '@');
        let (name, versions) = match at {
            Some((at, _)) => (&rest[..at], Versions::parse(&rest[at + 1..])?),
            None => (rest, Versions::Any),
        };
        Asked::new(ecosystem, name, versions)
    }
}

impl fmt::Display for Asked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ecosystem != Ecosystem::CratesIo {
            write!(f, "{}:", prefix(self.ecosystem))?;
        }
        f.write_str(&self.name)?;
        match &self.versions {
            Versions::Any => Ok(()),
            Versions::One(one) => write!(f, "@{one}"),
            Versions::Ranges { written, .. } => write!(f, "@{written}"),
            Versions::Listed { id, .. } => write!(f, " ({id})"),
        }
    }
}

impl Serialize for Asked {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Words of a stranger in a sentence of ours.
pub(crate) fn clean(text: &str) -> String {
    let plain =
        |c: &char| c.is_ascii_graphic() || *c == ' ' || (c.is_alphanumeric() && !c.is_control());
    let mut short: String = text.chars().filter(plain).take(60).collect();
    if text.chars().count() > 60 {
        short.push('…');
    }
    short
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(written: &str) -> Asked {
        written
            .parse()
            .unwrap_or_else(|e: NoSense| panic!("{written}: {e}"))
    }

    #[test]
    fn a_name_has_a_kind_and_versions() {
        let one = asked("arrayref@0.3.10");
        assert_eq!(one.ecosystem, Ecosystem::CratesIo);
        assert_eq!(one.versions, Versions::One("0.3.10".into()));
        assert_eq!(asked("npm:@babel/core@7.0.0").name, "@babel/core");
        assert_eq!(asked("npm:@babel/core").versions, Versions::Any);
        assert_eq!(asked("pip:Requests@2.31").ecosystem, Ecosystem::PyPi);
        for same in ["arrayref@0.3.10", "npm:left-pad@>=1.3, <1.4", "serde"] {
            assert_eq!(asked(same).to_string(), same);
        }
        for wrong in [
            "",
            "@",
            "a b@1.0.0",
            "../../etc/passwd@1.0.0",
            "npm:../x@1.0.0",
            "npm:@/x@1.0.0",
            "a/b@1.0.0",
            "gem:rails@7.0.0",
            "arrayref@",
            "arrayref@latest",
            "arrayref@>=x",
            "arrayref@1.0.0\u{1b}[2J",
            "arrayref@0.3.10@0.3.11",
        ] {
            let error = wrong.parse::<Asked>().expect_err(wrong);
            assert!(!error.0.contains('\u{1b}'), "{error}");
        }
    }

    #[test]
    fn names_are_compared_as_their_list_does() {
        assert!(asked("proc-macro2").is_named("proc_macro2"));
        assert!(asked("inflector").is_named("Inflector"));
        assert!(!asked("proc-macro2").is_named("proc-macro"));
        assert!(asked("pypi:typing_extensions").is_named("typing-extensions"));
        assert!(!asked("npm:left-pad").is_named("left_pad"));
        assert_eq!(asked("proc_macro2").needle(), "macro2");
        assert_eq!(asked("a@0.3").version_in("a-0.3.10"), Some("0.3.10"));
        assert_eq!(asked("a").version_in("a-derive-1.0.0"), None);
        assert_eq!(asked("a").version_in("a"), None);
        assert_eq!(asked("a").version_in("ä-1"), None);
    }

    #[test]
    fn versions_and_ranges_have_what_they_say() {
        for (written, inside, outside) in [
            (
                "0.3.10",
                &["0.3.10", "0.3.10+meta"][..],
                &["0.3.1", "0.3.100", "0.3.10-beta"][..],
            ),
            ("0.3.10+a", &["0.3.10+a"], &["0.3.10", "0.3.10+b"]),
            ("0.3", &["0.3.0", "0.3.10"], &["0.4.0", "0.30.0"]),
            ("*", &["1.0.0", "weird"], &[]),
            ("^0.3.10", &["0.3.10", "0.3.12"], &["0.3.9", "0.4.0"]),
            ("^1.2", &["1.2.0", "1.9.0"], &["1.1.9", "2.0.0"]),
            ("~1.2.3", &["1.2.3", "1.2.9"], &["1.3.0"]),
            // Cargo itself would leave the beta out.
            (
                ">=0.3.10, <0.3.12",
                &["0.3.10", "0.3.11-beta.1"],
                &["0.3.12", "0.3.9"],
            ),
            (">=1.0.0 <1.2.0", &["1.1.0", "1.1.0-beta"], &["1.2.0"]),
            ("<1.0.0 || >2.0.0", &["0.1.0", "2.0.1"], &["1.5.0", "2.0.0"]),
            (">1", &["2.0.0"], &["1.9.9"]),
            ("<=1.4", &["1.4.9"], &["1.5.0"]),
        ] {
            let versions = Versions::parse(written).unwrap();
            for version in inside {
                assert!(versions.have(version), "{written} has {version}");
            }
            for version in outside {
                assert!(!versions.have(version), "{written} hasn't {version}");
            }
        }
        // Python leaves zeros out.
        assert!(asked("pypi:requests@2.31.0").is("requests", "2.31"));
        assert!(asked("pypi:requests@>=2.30").is("requests", "2.31"));
        assert!(!asked("pypi:x@>=2.30").is("x", "2.31.post1"));
    }
}
