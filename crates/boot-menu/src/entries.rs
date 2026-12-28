//! The versions that can be started: the files in `loader/entries`, as systemd-boot reads them.
//!
//! <https://uapi-group.org/specifications/specs/boot_loader_specification/>

use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;

/// One file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The name of the file without the tries. systemd-boot calls the entry this.
    pub id: String,
    /// How often it may still be started before it counts as broken. A version that has proved itself has no such number.
    pub left: Option<u32>,
    /// How often it was started without getting anywhere.
    pub done: u32,
    pub title: String,
    pub version: String,
    /// The day when it was built, if NixOS has written it down.
    pub built: Option<String>,
    /// What starts it: a file, or nothing if it comes from the network.
    pub loader: Option<String>,
    /// The first program of the system that it starts, as the kernel gets to know it: `init=/nix/store/…/init`. Entries with the
    /// same one lead to the same system.
    init: Option<String>,
    sort_key: String,
    machine: String,
}

impl Entry {
    /// Nothing if systemd-boot would skip the file, too.
    pub fn read(file: &str, content: &str) -> Option<Entry> {
        let lower = file.to_ascii_lowercase();
        if lower.starts_with('.') || lower.starts_with("auto-") || !lower.ends_with(".conf") {
            return None;
        }
        let (name, left, done) = tries(&file[..file.len() - 5]);
        let mut entry = Entry {
            id: name.to_owned() + ".conf",
            left,
            done,
            title: String::new(),
            version: String::new(),
            built: None,
            loader: None,
            init: None,
            sort_key: String::new(),
            machine: String::new(),
        };
        // The sentence of NixOS stays in the file as a comment.
        entry.built = content.lines().find_map(|line| {
            let line = line.trim_start_matches('#').trim_start();
            let (_, day) = line.strip_prefix("version ")?.rsplit_once("built on ")?;
            Some(day.trim().to_owned())
        });
        let mut network = false;
        for (key, value) in lines(content) {
            match key {
                "title" => entry.title = value.into(),
                "version" => entry.version = value.into(),
                "sort-key" => entry.sort_key = value.into(),
                "machine-id" => entry.machine = value.into(),
                "linux" | "efi" | "uki" => entry.loader = Some(value.replace('/', "\\")),
                "uki-url" => network = true,
                // The last one counts, as for the kernel.
                "options" => {
                    let mut words = value.split_whitespace();
                    let init = words.rfind(|word| word.starts_with("init="));
                    entry.init = init.map(String::from).or(entry.init);
                }
                _ => {}
            }
        }
        (network || entry.loader.is_some()).then_some(entry)
    }

    /// The number that NixOS has given it, as in "Generation 12 26.11, built on 2026-12-26", or in "Generation12-26.11", which
    /// `nix/boot-menu/install.sh` makes of it.
    pub fn number(&self) -> Option<u32> {
        let mut rest = self.version.strip_prefix("Generation")?.trim_start();
        part(&mut rest, true).parse().ok()
    }

    /// Whether both start the same system. NixOS writes an entry for each time that a system became the current one.
    pub fn same_system(&self, other: &Entry) -> bool {
        self.id == other.id || (self.init.is_some() && self.init == other.init)
    }

    /// systemd-boot doesn't take it by itself any more.
    pub fn failed(&self) -> bool {
        self.left == Some(0)
    }
}

/// Splits `name+3-1` into the name and its tries: three left, one done.
fn tries(name: &str) -> (&str, Option<u32>, u32) {
    let split = || {
        let (name, counter) = name.rsplit_once('+')?;
        let (left, done) = counter.split_once('-').unwrap_or((counter, "0"));
        Some((name, Some(left.parse().ok()?), done.parse().ok()?))
    };
    split().unwrap_or((name, None, 0))
}

/// Each line with something in it: its first word, and the rest.
pub(crate) fn lines(content: &str) -> impl Iterator<Item = (&str, &str)> {
    content
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once([' ', '\t']))
        .map(|(key, value)| (key, value.trim()))
}

/// The newest first, also those that don't start any more.
pub fn sort(entries: &mut [Entry]) {
    entries.sort_by(|a, b| {
        (a.sort_key.is_empty(), &a.sort_key, &a.machine)
            .cmp(&(b.sort_key.is_empty(), &b.sort_key, &b.machine))
            .then_with(|| by_version(&b.version, &a.version))
            .then_with(|| by_version(&b.id, &a.id))
    });
}

/// Compares versions as systemd does (`strverscmp_improved`), so that 9 comes before 10, and "Generation 9" before
/// "Generation10": whatever isn't part of a version only stands between two parts.
fn by_version(mut a: &str, mut b: &str) -> Ordering {
    let other = |c: char| !c.is_ascii_alphanumeric() && !"~-^.".contains(c);
    loop {
        (a, b) = (a.trim_start_matches(other), b.trim_start_matches(other));
        // Only `~` is older than the end.
        for sign in ['~', ' ', '-', '^', '.'] {
            if sign == ' ' && (a.is_empty() || b.is_empty()) {
                return b.is_empty().cmp(&a.is_empty());
            }
            match (a.strip_prefix(sign), b.strip_prefix(sign)) {
                (Some(one), Some(two)) => (a, b) = (one, two),
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                (None, None) => {}
            }
        }
        let number = |text: &str| text.starts_with(|c: char| c.is_ascii_digit());
        let same = if number(a) || number(b) {
            let (one, two) = (part(&mut a, true), part(&mut b, true));
            let (short, brief) = (one.trim_start_matches('0'), two.trim_start_matches('0'));
            // Any number is newer than a letter.
            (!one.is_empty(), short.len(), short).cmp(&(!two.is_empty(), brief.len(), brief))
        } else {
            part(&mut a, false).cmp(part(&mut b, false))
        };
        if same != Ordering::Equal {
            return same;
        }
    }
}

/// Takes the digits or the letters at the beginning.
fn part<'a>(text: &mut &'a str, digits: bool) -> &'a str {
    let fits = |c: char| {
        if digits {
            c.is_ascii_digit()
        } else {
            c.is_ascii_alphabetic()
        }
    };
    let (part, rest) = text.split_at(text.find(|c| !fits(c)).unwrap_or(text.len()));
    *text = rest;
    part
}

/// What systemd-boot has been told about which one to start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wishes {
    /// `LoaderEntryOneShot`: for this one time.
    pub once: Option<String>,
    /// `LoaderEntryPreferred` and `LoaderEntryDefault`.
    pub preferred: Option<String>,
    pub default: Option<String>,
}

/// Which one systemd-boot starts if nobody chooses (`config_select_default_entry` in its source, version 262). It decides
/// that itself, and here it is only for the mark in the list.
pub fn default(entries: &[Entry], wishes: &Wishes, loader_conf: &str) -> usize {
    let said = |wanted: &str| {
        let found = lines(loader_conf).filter(|(key, _)| *key == wanted).last();
        found.map(|(_, value)| value.to_owned())
    };
    // It has those without tries at the end of its list.
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by_key(|i| entries[*i].failed());
    let find = |wanted: &Option<String>, only_good: bool| {
        let wanted = wanted.as_ref()?.to_ascii_lowercase();
        order.iter().copied().find(|i| {
            fits(&wanted, &entries[*i].id.to_ascii_lowercase())
                && !(only_good && entries[*i].failed())
        })
    };
    find(&wishes.once, false)
        .or_else(|| find(&wishes.preferred, true))
        .or_else(|| find(&said("preferred"), true))
        .or_else(|| find(&wishes.default, false))
        .or_else(|| find(&said("default"), false))
        .or_else(|| order.first().copied())
        .unwrap_or(0)
}

/// Whether a name fits a pattern with `*` and `?`.
fn fits(pattern: &str, name: &str) -> bool {
    match (pattern.chars().next(), name.chars().next()) {
        (None, None) => true,
        (Some('*'), _) => {
            fits(&pattern[1..], name)
                || name
                    .chars()
                    .next()
                    .is_some_and(|first| fits(pattern, &name[first.len_utf8()..]))
        }
        (Some(wanted), Some(there)) if wanted == there || wanted == '?' => {
            fits(&pattern[wanted.len_utf8()..], &name[there.len_utf8()..])
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As NixOS writes them, with the number and the tries of each.
    fn some(tries: &[(u32, &str)]) -> Vec<Entry> {
        let mut entries: Vec<Entry> = tries
            .iter()
            .map(|(number, tries)| {
                let content = format!(
                    "title Doma OS\nversion Generation {number} 26.11, built on 2026-12-26\n\
                     linux /EFI/nixos/kernel.efi\nsort-key nixos\n"
                );
                Entry::read(&format!("nixos-{number}abc{tries}.conf"), &content).unwrap()
            })
            .collect();
        sort(&mut entries);
        entries
    }

    fn chosen(entries: &[Entry], wishes: &Wishes, conf: &str) -> Option<u32> {
        entries[default(entries, wishes, conf)].number()
    }

    const CONF: &str = "timeout 3\npreferred nixos-10abc.conf\ndefault nixos-*\neditor 0\n";

    #[test]
    fn a_name_says_how_many_tries_there_are() {
        let of = |name: &str| {
            let entry = Entry::read(name, "linux /k\n").unwrap();
            (entry.id, entry.left, entry.done)
        };
        assert_eq!(of("nixos-a.conf"), ("nixos-a.conf".into(), None, 0));
        assert_eq!(of("nixos-a+3.conf"), ("nixos-a.conf".into(), Some(3), 0));
        assert_eq!(of("nixos-a+1-2.conf"), ("nixos-a.conf".into(), Some(1), 2));
        assert_eq!(of("a+b.conf"), ("a+b.conf".into(), None, 0));
        // What systemd-boot skips.
        for name in ["auto-a.conf", ".a.conf", "a.conf.tmp"] {
            assert_eq!(Entry::read(name, "linux /k\n"), None);
        }
        assert_eq!(Entry::read("a.conf", "title Nothing to start\n"), None);
    }

    #[test]
    fn two_entries_can_have_the_same_system() {
        let of =
            |name: &str, options: &str| Entry::read(name, &format!("linux /k\n{options}")).unwrap();
        let one = of("a.conf", "options init=/nix/store/1-x/init quiet\n");
        assert!(one.same_system(&of(
            "b+3.conf",
            "options quiet\noptions  a=b init=/nix/store/1-x/init\n"
        )));
        assert!(one.same_system(&of("a+0-3.conf", "")));
        for options in [
            "options init=/nix/store/2-x/init",
            "options rd.init=/nix/store/1-x/init",
            "options quiet",
            "",
        ] {
            assert!(!one.same_system(&of("b.conf", options)), "{options}");
        }
        // Whoever doesn't say what it is isn't the same as others that don't.
        assert!(!of("a.conf", "").same_system(&of("b.conf", "")));
    }

    #[test]
    fn the_newest_is_the_first() {
        let numbers: Vec<_> = some(&[(9, ""), (11, "+0-3"), (10, ""), (2, "")])
            .iter()
            .map(|entry| entry.number().unwrap())
            .collect();
        assert_eq!(numbers, [11, 10, 9, 2]);
    }

    /// As `nix/boot-menu/install.sh` leaves it, beside those that a Doma from before 0.2.3 has written.
    #[test]
    fn a_short_version_is_in_the_right_place_among_sentences() {
        let entry = |number: u32, short: bool| {
            let whole = format!(
                "version Generation {number} Doma OS Zokor 26.11.20261227.6aa7bc2 (Linux 6.18.71), built on 2026-12-27"
            );
            let version = if short {
                format!("version Generation{number}-26.11.20261227.6aa7bc2\n# {whole}")
            } else {
                whole
            };
            let content = format!("title Doma OS\n{version}\nlinux /k\nsort-key nixos");
            Entry::read(&format!("nixos-{}.conf", 200 - number), &content).unwrap()
        };
        for short in [0, 0b0101_0101, 0b1010_1010, 0b1111_1111] {
            let numbers = [10, 2, 19, 100, 9, 18, 1, 20];
            let some = |(at, number): (usize, &u32)| entry(*number, short >> at & 1 == 1);
            let mut entries: Vec<Entry> = numbers.iter().enumerate().map(some).collect();
            sort(&mut entries);
            let order: Vec<_> = entries.iter().filter_map(Entry::number).collect();
            assert_eq!(order, [100, 20, 19, 18, 10, 9, 2, 1], "{short:b}");
            let day = Some("2026-12-27");
            assert!(entries.iter().all(|entry| entry.built.as_deref() == day));
        }
    }

    /// From the rules at `strverscmp_improved` in systemd.
    #[test]
    fn versions_are_compared_as_systemd_does() {
        for [newer, older] in [
            ["124", "123"],
            ["123.a", "123"],
            ["123", "123~rc1"],
            ["123a", "123.a"],
            ["123^post1", "123"],
            ["123-3a", "123-a"],
            ["12.1", "9"],
            ["1", "a"],
        ] {
            assert_eq!(
                by_version(newer, older),
                Ordering::Greater,
                "{newer} {older}"
            );
            assert_eq!(by_version(older, newer), Ordering::Less, "{newer} {older}");
        }
        assert_eq!(by_version("a_1", "a 01"), Ordering::Equal);
    }

    #[test]
    fn the_same_one_is_marked_that_systemd_boot_starts() {
        let nothing = Wishes::default();
        assert_eq!(
            chosen(&some(&[(9, ""), (10, "+3")]), &nothing, CONF),
            Some(10)
        );
        // A version without tries is passed over, for the newest that isn't broken.
        let broken = some(&[(8, ""), (9, ""), (10, "+0-3")]);
        assert_eq!(chosen(&broken, &nothing, CONF), Some(9));
        assert_eq!(
            chosen(&some(&[(9, "+0-3"), (10, "+0-3")]), &nothing, CONF),
            Some(10)
        );
        let once = Wishes {
            once: Some("nixos-10ABC.conf".into()),
            ..Wishes::default()
        };
        assert_eq!(chosen(&broken, &once, CONF), Some(10));
        let set = Wishes {
            default: Some("nixos-8abc.conf".into()),
            ..Wishes::default()
        };
        assert_eq!(chosen(&broken, &set, CONF), Some(8));
        assert_eq!(chosen(&broken, &nothing, ""), Some(9));
    }
}
