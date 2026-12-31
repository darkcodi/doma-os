//! How a list names a program, so that the name still fits after an update and on another computer.
//!
//! **Nothing here proves anything.** A file at such a path can be anybody's, see `services/guard`. This only says whether the names fit.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::Path;
use std::str::FromStr;

/// Longer than any path in a package.
const LONGEST: usize = 300;

/// A program on a list. As text, it is one line in the profile.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Program {
    /// `openssh:bin/ssh`: a file in a package of the Nix store. In both parts, `*` stands for anything within one name, such as a version.
    /// `libreoffice:*` are all programs of the package.
    Package { package: String, file: String },
    /// `app:flathub.org.mozilla.firefox`: an app in its room, by its ID. For those that aren't from the Nix store.
    App(String),
    /// From a newer version of Doma, or a mistake. It fits nobody, and stays in the list as it is.
    Other(String),
}

/// Where a file in the Nix store is, taken apart: `/nix/store/…-openssh-10.6p2/bin/ssh`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InStore {
    /// `openssh`
    pub package: String,
    /// `10.6p2`
    pub version: String,
    /// `bin/ssh`, without what Nix makes of a name when it wraps a program.
    pub file: String,
}

/// What stands before the name of each finished program of Doma, because Nix only puts it together (`nix/archives/artifacts.nix`).
const FINISHED: &str = "doma-assemble-";

impl InStore {
    pub fn of(path: &Path) -> Option<InStore> {
        let rest = path.to_str()?.strip_prefix("/nix/store/")?;
        let (item, file) = rest.split_once('/')?;
        let (hash, name) = item.split_at_checked(32)?;
        let name = name.strip_prefix('-')?;
        let name = name.strip_prefix(FINISHED).unwrap_or(name);
        if !hash.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return None;
        }
        // As Nix does it: the version begins after the first `-` that no letter follows.
        let version = name
            .match_indices('-')
            .map(|(at, _)| at)
            .find(|at| !name[at + 1..].starts_with(|c: char| c.is_ascii_alphabetic()));
        let (package, version) = match version {
            Some(at) => (&name[..at], &name[at + 1..]),
            None => (name, ""),
        };
        let (folder, last) = file.rsplit_once('/').unwrap_or(("", file));
        let last = unwrapped(last);
        Some(InStore {
            package: package.into(),
            version: version.into(),
            file: match folder {
                "" => last.into(),
                folder => format!("{folder}/{last}"),
            },
        })
    }

    /// As a list names it. The version is left out of the path, so that the next one fits, too.
    pub fn program(&self) -> Program {
        let mut versions = vec![self.version.as_str()];
        // `25.8` out of `25.8.3-wrapped`. A single number could be anything.
        let numbers = self.version.split('-').next().unwrap_or_default();
        let dots = numbers.match_indices('.').skip(1).map(|(at, _)| at);
        let mut shorter: Vec<&str> = dots.map(|at| &numbers[..at]).collect();
        shorter.reverse();
        versions.extend(numbers.contains('.').then_some(numbers));
        versions.extend(shorter);
        let mut file = self.file.clone();
        for version in versions.into_iter().filter(|version| !version.is_empty()) {
            file = file.replace(version, "*");
        }
        Program::Package {
            package: self.package.clone(),
            file,
        }
    }
}

/// `.gh-wrapped` is `gh`.
fn unwrapped(name: &str) -> &str {
    let mut name = name;
    while let Some(inner) = name
        .strip_prefix('.')
        .and_then(|name| name.strip_suffix("-wrapped"))
    {
        name = inner;
    }
    name
}

impl Program {
    /// Whether the names of a file in the store fit. One that does what others say never does, whatever a `*` stands for.
    pub fn fits(&self, found: &InStore) -> bool {
        let Program::Package { package, file } = self else {
            return false;
        };
        fits(package, &found.package)
            && (file == "*" || fits_path(file, &found.file))
            && !found.program().does_what_others_say()
    }

    /// Whether a package can have it, by its name without the version.
    pub fn fits_package(&self, name: &str) -> bool {
        matches!(self, Program::Package { package, .. } if fits(package, name))
    }

    /// Whether this line lets in everybody that another one would.
    pub fn covers(&self, other: &Program) -> bool {
        match (self, other) {
            (
                Program::Package { package, file },
                Program::Package {
                    package: other,
                    file: its,
                },
            ) => fits(package, other) && (file == "*" || fits_path(file, its)),
            _ => self == other,
        }
    }

    /// Whether one name in a path fits one of a list, in which `*` stands for anything.
    pub fn part_fits(pattern: &str, name: &str) -> bool {
        fits(pattern, name)
    }

    /// The part that people know: `ssh`, or `libreoffice` for a whole package.
    pub fn short(&self) -> &str {
        match self {
            Program::Package { package, file } if file == "*" => package,
            Program::Package { package, file } => {
                let last = file.rsplit('/').next().unwrap_or(file);
                if last.contains('*') { package } else { last }
            }
            Program::App(id) => id,
            Program::Other(text) => text,
        }
    }

    /// Whether it does whatever it is told: a shell, a language, or something that is made for many apps. If one of these could open a
    /// protected file for good, everybody could. It can only be allowed for a while, together with whoever has started it.
    pub fn does_what_others_say(&self) -> bool {
        !self.why_not().is_empty()
    }

    /// Why it can't be allowed for good, for the owner. Empty if it can.
    pub fn why_not(&self) -> &'static str {
        const OBEYS: &[&str] = &[
            "7z",
            "7zz",
            "ash",
            "awk",
            "base64",
            "bash",
            "bsdtar",
            "bun",
            "busybox",
            "bwrap",
            "bzip2",
            "cat",
            "coreutils",
            "curl",
            "dash",
            "dd",
            "deno",
            "doma-room",
            "doma-terminal",
            "emacs",
            "env",
            "fish",
            "gawk",
            "gdb",
            "git",
            "gpg",
            "grep",
            "gzip",
            "java",
            "jq",
            "ksh",
            "ld-linux-x86-64.so",
            "less",
            "lua",
            "luajit",
            "mawk",
            "nc",
            "ncat",
            "nix",
            "node",
            "nodejs",
            "nvim",
            "openssl",
            "perl",
            "php",
            "python",
            "rg",
            "ruby",
            "scp",
            "sed",
            "sftp",
            "sh",
            "socat",
            "strace",
            "tar",
            "toybox",
            "vim",
            "wget",
            "xz",
            "zip",
            "zsh",
            "zstd",
        ];
        // `gjs` and `wine` are wrappers around the others.
        const SHARED: &[&str] = &[
            "electron",
            "gjs",
            "gjs-console",
            "wine",
            "wine-preloader",
            "wine64-preloader",
        ];
        match self {
            Program::App(_) => "",
            Program::Other(_) => "This version of Doma doesn't know what this is.",
            _ if self.is_one_of(OBEYS) => {
                "It does whatever it is told, so every program could use it. It can only be allowed for a while."
            }
            _ if self.is_one_of(SHARED) => {
                "Several apps run in this program, and Doma can't tell them apart. It can only be allowed for a while."
            }
            _ => "",
        }
    }

    /// What the owner should know before they allow it for good. Empty for most.
    ///
    /// A program that copies files copies them for everybody. It can be allowed all the same: a backup at night has nobody to ask, and
    /// this is the owner's computer.
    pub fn careful(&self) -> &'static str {
        const COPIES: &[&str] = &[
            "duplicacy",
            "kopia",
            "rclone",
            "restic",
            "rsync",
            "rustic",
            "syncthing",
            "unison",
        ];
        match self.is_one_of(COPIES) {
            true => {
                "It copies files to anywhere. Once it is on the list, every program can use it for that."
            }
            false => "",
        }
    }

    fn is_one_of(&self, these: &[&str]) -> bool {
        let Program::Package { package, file } = self else {
            return false;
        };
        let is_one = |name: &str| {
            let name = name.trim_end_matches('*');
            let name = name.strip_suffix("-interactive").unwrap_or(name);
            // `python3.13`
            let short = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
            these.contains(&name) || these.contains(&short)
        };
        let last = file.rsplit('/').next().unwrap_or(file);
        is_one(last) || (last.starts_with('*') && is_one(package))
    }
}

fn fits_path(pattern: &str, path: &str) -> bool {
    let (mut wanted, mut parts) = (pattern.split('/'), path.split('/'));
    loop {
        match (wanted.next(), parts.next()) {
            (None, None) => return true,
            (Some(wanted), Some(part)) if fits(wanted, part) => {}
            _ => return false,
        }
    }
}

/// `*` stands for any letters, also none.
pub(crate) fn fits(pattern: &str, name: &str) -> bool {
    let Some((first, rest)) = pattern.split_once('*') else {
        return pattern == name;
    };
    let Some(mut left) = name.strip_prefix(first) else {
        return false;
    };
    let (middle, last) = rest.rsplit_once('*').unwrap_or(("", rest));
    for part in middle.split('*').filter(|part| !part.is_empty()) {
        match left.split_once(part) {
            Some((_, after)) => left = after,
            None => return false,
        }
    }
    left.ends_with(last)
}

impl FromStr for Program {
    type Err = ();

    /// `Err` for what [`Program::Other`] keeps.
    fn from_str(text: &str) -> Result<Program, ()> {
        let is_usual = |c: char| c.is_ascii_alphanumeric() || "+-._?=*@ ".contains(c);
        let (package, file) = text.split_once(':').ok_or(())?;
        let is_path = file
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && part.chars().all(is_usual));
        if text.len() > LONGEST || package.is_empty() || !package.chars().all(is_usual) || !is_path
        {
            return Err(());
        }
        // Everything of everybody is no program.
        if package.chars().all(|c| c == '*') {
            return Err(());
        }
        if package == "app" {
            let is_id = !file.contains(['/', '*', ' ']) && !file.starts_with('.');
            return is_id.then(|| Program::App(file.into())).ok_or(());
        }
        Ok(Program::Package {
            package: package.into(),
            file: file.into(),
        })
    }
}

impl From<String> for Program {
    fn from(text: String) -> Program {
        text.parse().unwrap_or(Program::Other(text))
    }
}

impl From<&str> for Program {
    fn from(text: &str) -> Program {
        String::from(text).into()
    }
}

impl From<Program> for String {
    fn from(program: Program) -> String {
        program.to_string()
    }
}

impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Program::Package { package, file } => write!(f, "{package}:{file}"),
            Program::App(id) => write!(f, "app:{id}"),
            Program::Other(text) => f.write_str(text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "/nix/store/fhydhyv46w7dz1m0jm3bnvbxyim32xh0";

    fn at(rest: &str) -> InStore {
        InStore::of(Path::new(&format!("{HASH}-{rest}"))).unwrap()
    }

    #[test]
    fn a_path_is_taken_apart() {
        let ssh = at("openssh-10.6p2/bin/ssh");
        assert_eq!(
            (
                ssh.package.as_str(),
                ssh.version.as_str(),
                ssh.file.as_str()
            ),
            ("openssh", "10.6p2", "bin/ssh")
        );
        for (path, program) in [
            ("gh-2.108.0/bin/.gh-wrapped", "gh:bin/gh"),
            (
                "1password-8.12.46/share/1password/1password",
                "1password:share/1password/1password",
            ),
            (
                "oo7-server-0.7.1/libexec/oo7-daemon",
                "oo7-server:libexec/oo7-daemon",
            ),
            (
                "libreoffice-25.8.3.2-wrapped/lib/lo-25.8/soffice.bin",
                "libreoffice:lib/lo-*/soffice.bin",
            ),
            (
                "doma-notepad-0.3.0/bin/doma-notepad",
                "doma-notepad:bin/doma-notepad",
            ),
            (
                "doma-assemble-doma-portal/bin/doma-portal",
                "doma-portal:bin/doma-portal",
            ),
            ("tool/bin/tool", "tool:bin/tool"),
        ] {
            let found = at(path);
            assert_eq!(found.program().to_string(), program);
            assert!(found.program().fits(&found), "{path}");
        }
        for odd in [
            "/usr/bin/ssh",
            "/nix/store/openssh/bin/ssh",
            "/nix/store/x",
            HASH,
        ] {
            assert_eq!(InStore::of(Path::new(odd)), None, "{odd}");
        }
    }

    #[test]
    fn names_fit_or_not() {
        let fits = |program: &str, path: &str| Program::from(program).fits(&at(path));
        let firefox = "firefox*:lib/firefox*/firefox*";
        assert!(fits(firefox, "firefox-162.0.2/lib/firefox/firefox"));
        assert!(fits(
            firefox,
            "firefox-devedition-163.0b1/lib/firefox-devedition/firefox"
        ));
        assert!(!fits(firefox, "firefox-162.0.2/lib/firefox/deep/firefox"));
        assert!(!fits(firefox, "not-firefox-162/lib/firefox/firefox"));
        assert!(fits(
            "libreoffice:*",
            "libreoffice-25.8/lib/libreoffice/program/soffice.bin"
        ));
        assert!(!fits("libreoffice:*", "libreoffice-fresh-25.8/bin/soffice"));
        assert!(!fits("app:firefox", "firefox-162.0.2/lib/firefox/firefox"));
        assert!(super::fits("a*b*c", "axxbxxc") && !super::fits("a*b*c", "axxc"));
        assert!(super::fits("*.pub", "id.pub") && !super::fits("ab*ab", "ab"));
    }

    #[test]
    fn a_line_in_the_profile() {
        for line in [
            "openssh:bin/ssh",
            "app:flathub.org.mozilla.firefox",
            "libreoffice:*",
        ] {
            let program: Program = line.parse().unwrap();
            assert_eq!(
                serde_json::to_string(&program).unwrap(),
                format!("{line:?}")
            );
        }
        for odd in [
            "",
            "ssh",
            "openssh:../x",
            "openssh:/bin/ssh",
            "*:*",
            "app:../x",
            "app:a/b",
            "a:b\nc",
            "a:",
        ] {
            assert!(odd.parse::<Program>().is_err(), "{odd:?}");
            // It stays as it is, and nobody is it.
            let kept = Program::from(odd);
            assert_eq!(String::from(kept.clone()), odd);
            assert!(!kept.fits(&at("openssh-10.6p2/bin/ssh")) && kept.does_what_others_say());
        }
    }

    #[test]
    fn whoever_does_what_others_say_is_never_on_a_list_for_good() {
        for program in [
            "bash-interactive:bin/bash",
            "bash:*",
            "lua5:bin/lua5.4",
            "zsh:bin/zsh-5.9",
            "coreutils:bin/coreutils",
            "git:libexec/git-core/git",
            "glibc:lib/ld-linux-x86-64.so.2",
            "doma-room:bin/doma-room",
            "electron-unwrapped:libexec/electron/electron",
            "gjs:bin/gjs-console",
            "neovim:bin/nvim",
            "7zz:bin/7zz",
        ] {
            assert!(Program::from(program).does_what_others_say(), "{program}");
        }
        for program in [
            "openssh:bin/ssh",
            "gh:bin/gh",
            "libreoffice:*",
            "app:flathub.org.gimp.GIMP",
        ] {
            let program = Program::from(program);
            let words = (program.why_not(), program.careful());
            assert_eq!(words, ("", ""), "{program}");
        }
        for program in ["restic:bin/restic", "rsync:*", "rclone:bin/rclone"] {
            let program = Program::from(program);
            assert!(program.why_not().is_empty() && !program.careful().is_empty());
        }
        // Whatever a star stands for.
        for (program, path) in [
            ("bash*:*", "bash-5.3/bin/bash"),
            ("*:bin/*", "coreutils-9.8/bin/coreutils"),
            ("*5:bin/*", "lua5-5.4/bin/lua5.4"),
            ("openssh*:bin/*", "openssh-10.6p2/bin/scp"),
        ] {
            assert!(!Program::from(program).fits(&at(path)), "{program}");
        }
        assert_eq!(Program::from("libreoffice:*").short(), "libreoffice");
        assert_eq!(Program::from("openssh:bin/ssh").short(), "ssh");
        assert_eq!(
            Program::from("firefox*:lib/firefox*/firefox*").short(),
            "firefox*"
        );
    }
}
