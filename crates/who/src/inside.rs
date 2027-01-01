//! What a process was started with and what runs in it, for whoever has to be sure that it is nothing but the file it says.

use crate::{Chain, End, Kind, Program, Reader, WHOLE, builds, is_watched, kind, read};
use std::fs;
use std::ops::Range;
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};

/// Starters of scripts that [`builds`] doesn't know, because a permission for a while goes through them.
const RUNNERS: [&str; 52] = [
    "ant",
    "ava",
    "bazel",
    "bazelisk",
    "buck2",
    "cabal",
    "composer",
    "conda",
    "corepack",
    "ctest",
    "deno",
    "direnv",
    "doma-build-worker",
    "esbuild",
    "go",
    "go-task",
    "gradle",
    "gradlew",
    "hatch",
    "home-manager",
    "husky",
    "java",
    "jest",
    "just",
    "lefthook",
    "lerna",
    "mamba",
    "mocha",
    "mvn",
    "nix",
    "nix-build",
    "nix-daemon",
    "nix-shell",
    "node-gyp",
    "nox",
    "nx",
    "pdm",
    "pipenv",
    "pipx",
    "pre-commit",
    "pytest",
    "rake",
    "rollup",
    "rustc",
    "samu",
    "scons",
    "stack",
    "task",
    "tox",
    "turbo",
    "vitest",
    "webpack",
];

/// Code that a process has in its memory, from a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    /// As the kernel names it, and for a file that is gone without the words that it adds.
    pub file: PathBuf,
    /// Nobody can look at the file any more.
    pub is_gone: bool,
    /// Where it is in the memory of the process.
    pub at: Range<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inside {
    /// What it has started with, line by line.
    pub environment: Vec<String>,
    /// Everything that can run in it and that comes from a file. Nobody can say where the rest is from, such as what a language has
    /// translated.
    pub code: Vec<Code>,
}

impl Reader {
    /// `None` if the process has ended or something about it can't be read. Also for one in a container or in a sandbox, for one that
    /// somebody looks into, and if somebody else finds another file at the place that the kernel names.
    pub fn inside(&self, program: &Program) -> Option<Inside> {
        let folder = self.folder(program.pid);
        let is_outside = ["user", "mnt", "pid"].iter().all(|space| {
            let of = |process: &str| {
                let space = Path::new(process).join("ns").join(space);
                fs::read_link(self.proc.join(space)).ok()
            };
            // The first process of the computer is in no container. Only root may look at it.
            of(&program.pid.to_string()) == of("1").or_else(|| of("self"))
        });
        if !is_outside || program.is_elsewhere || is_watched(&folder) {
            return None;
        }
        let environment = read::complete(&folder.join("environ"), WHOLE)?;
        let environment = environment
            .split(|byte| *byte == 0)
            .filter(|line| !line.is_empty())
            .map(|line| String::from_utf8_lossy(line).into_owned())
            .collect();
        let code = read::text(&folder.join("maps")).ok()?;
        let code = code.lines().filter_map(code_of).collect();
        let number = |file: &Path| fs::metadata(file).ok().map(|file| (file.dev(), file.ino()));
        let running = number(&folder.join("exe"))?;
        let is_it = program.file.as_deref().and_then(number) == Some(running)
            && fs::read_link(folder.join("exe")).ok() == program.file
            && self.is_there(program.key());
        is_it.then_some(Inside { environment, code })
    }

    /// What is in the memory of a process there. Only root may know that about a program that nobody of its own has started.
    pub fn memory(&self, pid: i32, at: &Range<u64>) -> Option<Vec<u8>> {
        let long = usize::try_from(at.end.checked_sub(at.start)?).ok()?;
        let mut bytes = vec![0; long];
        let memory = fs::File::open(self.folder(pid).join("mem")).ok()?;
        memory.read_exact_at(&mut bytes, at.start).ok()?;
        Some(bytes)
    }
}

/// `7f86d84a3000-7f86d856a000 r-xp 00036000 00:21 2209    /tmp/#2209 (deleted)`. `None` for what can't run, and for what is from no file.
fn code_of(line: &str) -> Option<Code> {
    let (at, rest) = line.split_once(' ')?;
    let (rights, rest) = rest.split_once(' ')?;
    if !rights.contains('x') {
        return None;
    }
    let file = rest.splitn(4, ' ').nth(3).unwrap_or_default().trim_start();
    // `[vdso]` is from the kernel.
    if file.is_empty() || file.starts_with('[') {
        return None;
    }
    let (start, end) = at.split_once('-')?;
    let number = |text| u64::from_str_radix(text, 16).unwrap_or_default();
    let left = file.strip_suffix(" (deleted)");
    Some(Code {
        file: left.unwrap_or(file).into(),
        is_gone: left.is_some() || !file.starts_with('/'),
        at: number(start)..number(end),
    })
}

impl Chain {
    /// Whether something in it builds, installs or runs scripts of others, anywhere: what has started the program that asks, too.
    pub fn builds_somewhere(&self) -> bool {
        self.programs.iter().any(|program| {
            let file = program.file.as_deref().map(kind::file_name);
            let mut names = file.as_deref().into_iter().chain([&*program.name]);
            builds(program) || names.any(|name| RUNNERS.contains(&name))
        })
    }

    /// Nobody knows any more what has started this one: that has ended, or can't be read. A service of the owner is one that systemd has
    /// started, and what somebody has typed into tmux began there.
    pub fn has_lost_its_start(&self, unit: impl FnOnce(i32) -> String) -> bool {
        let last = &self.programs[self.programs.len() - 1];
        match self.end {
            End::Unknown => true,
            End::Background => {
                last.kind != Kind::KeepsShells && !unit(last.pid).ends_with(".service")
            }
            End::Desktop | End::Console | End::Ssh(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_code_from_files_is_named() {
        let of = |line| code_of(line).map(|code| (code.file, code.is_gone, code.at));
        let lib = "7f00-7f10 r-xp 00001000 00:1f 77                 /nix/store/x-y/lib/a b.so";
        assert_eq!(
            of(lib),
            Some(("/nix/store/x-y/lib/a b.so".into(), false, 0x7f00..0x7f10))
        );
        let gone = "7f00-7f10 r-xp 00036000 00:21 2209                       /tmp/#2209 (deleted)";
        assert_eq!(of(gone), Some(("/tmp/#2209".into(), true, 0x7f00..0x7f10)));
        for other in [
            "7f00-7f10 r--p 00000000 00:1f 77     /nix/store/x-y/lib/a.so",
            "7f00-7f10 rwxp 00000000 00:00 0 ",
            "7f00-7f10 r-xp 00000000 00:00 0      [vdso]",
        ] {
            assert_eq!(of(other), None, "{other}");
        }
    }
}
