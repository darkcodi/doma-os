//! What the computer was started with, compared with what the running system would start it with.
//!
//! A switch replaces everything but the initrd: the small system that shows the unlock screen, opens the disk and has done
//! its work once the computer is up. A new one only shows at the next start, and the owner should know that.
//!
//! Its place in the store says little, because it also changes when something else was built again with the same result.
//! So this looks inside, and leaves out the hashes in the names of the store.

use crate::error::{Error, Result};
use crate::machine::resolved;
use crate::places::Places;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

/// What an initrd is for, as far as the owner can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    /// What shows until the desktop is there, with the question for the passphrase if the disk is encrypted.
    Screen {
        asks: bool,
    },
    Microcode,
    /// Everything else, such as the programs that open the disk.
    Start,
}

impl Part {
    /// For the bus.
    pub fn name(self) -> &'static str {
        match self {
            Part::Screen { .. } => "screen",
            Part::Microcode => "microcode",
            Part::Start => "initrd",
        }
    }

    /// For the list of what isn't active yet.
    pub fn text(self) -> &'static str {
        match self {
            Part::Screen { asks: true } => "The unlock screen",
            Part::Screen { asks: false } => "The start screen",
            Part::Microcode => "Microcode of the processor",
            Part::Start => "What starts the computer",
        }
    }
}

/// The initrd that the computer was started with, and the one of the running system. `None` if it is the same file.
pub fn two(places: &Places) -> Option<(PathBuf, PathBuf)> {
    let booted = resolved(&places.booted.join("initrd"))?;
    let running = resolved(&places.running.join("initrd"))?;
    (booted != running).then_some((booted, running))
}

/// In which parts two initrds differ. Takes about a second, because both have to be unpacked.
pub fn differing(old: &Path, new: &Path) -> Result<BTreeSet<Part>> {
    let (old, new) = std::thread::scope(|scope| {
        let old = scope.spawn(|| contents(old));
        let new = contents(new);
        let old = old
            .join()
            .unwrap_or_else(|_| Err(Error::failed("The initrd can't be read.")));
        (old, new)
    });
    let (old, new) = (old?, new?);
    let asks = new.contains_key("etc/crypttab");
    let names: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    let changed = names
        .into_iter()
        .filter(|name| old.get(*name) != new.get(*name));
    Ok(changed.filter_map(|name| part_of(name, asks)).collect())
}

fn part_of(name: &str, asks: bool) -> Option<Part> {
    // It names the version of the system, and nobody sees it.
    if name.ends_with("-initrd-release") {
        return None;
    }
    // The last two are the keyboard that the passphrase is typed on.
    let screen = ["plymouth", "doma-splash", "IBMPlexSans", "vconsole", "xkb"];
    Some(if name.starts_with("kernel/x86/microcode/") {
        Part::Microcode
    } else if screen.iter().any(|part| name.contains(part)) {
        Part::Screen { asks }
    } else {
        Part::Start
    })
}

/// The files in an initrd by their names, with the hash of what each one is and holds.
type Contents = BTreeMap<String, [u8; 32]>;

/// An initrd is one or more cpio archives in a row. Microcode comes first and isn't compressed, and the rest is.
fn contents(path: &Path) -> Result<Contents> {
    let file = File::open(path).map_err(|error| Error::io(path, error))?;
    let mut file = BufReader::with_capacity(1 << 20, file);
    let unknown = |why: &str| Error::failed(format!("{}: {why}", path.display()));
    let mut found = Contents::new();
    loop {
        skip_zeros(&mut file).map_err(|error| Error::io(path, error))?;
        let next = file.fill_buf().map_err(|error| Error::io(path, error))?;
        if next.is_empty() {
            return Ok(found);
        }
        if next.starts_with(MAGIC) {
            archive(&mut file, &mut found).map_err(|error| Error::io(path, error))?;
        } else if next.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
            let unpacked = ruzstd::decoding::StreamingDecoder::new(&mut file)
                .map_err(|error| unknown(&error.to_string()))?;
            let mut unpacked = BufReader::with_capacity(1 << 20, unpacked);
            archive(&mut unpacked, &mut found).map_err(|error| Error::io(path, error))?;
            // Whatever is behind the end of the archive is padding.
            std::io::copy(&mut unpacked, &mut std::io::sink())
                .map_err(|error| Error::io(path, error))?;
        } else {
            return Err(unknown("This isn't an initrd that Doma can read."));
        }
    }
}

fn skip_zeros(file: &mut impl BufRead) -> std::io::Result<()> {
    loop {
        let next = file.fill_buf()?;
        let zeros = next.iter().take_while(|byte| **byte == 0).count();
        if zeros == 0 {
            return Ok(());
        }
        file.consume(zeros);
    }
}

/// The start of every entry in the only format that Linux takes.
const MAGIC: &[u8] = b"070701";
/// No file in an initrd comes near that.
const MOST: usize = 512 << 20;

/// Reads one cpio archive up to its end.
fn archive(from: &mut impl Read, found: &mut Contents) -> std::io::Result<()> {
    let wrong = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, why.to_owned());
    let mut content = Vec::new();
    loop {
        let mut head = [0; 110];
        from.read_exact(&mut head)?;
        let field = |number: usize| {
            let digits = &head[6 + 8 * number..14 + 8 * number];
            let digits = std::str::from_utf8(digits).ok();
            digits.and_then(|digits| usize::from_str_radix(digits, 16).ok())
        };
        let (Some(mode), Some(size), Some(name)) = (field(1), field(6), field(11)) else {
            return Err(wrong("An entry has no size."));
        };
        if !head.starts_with(MAGIC) || size > MOST || name > 1 << 16 {
            return Err(wrong("This isn't an entry of an initrd."));
        }
        // The name and the content each end at a multiple of four.
        content.resize(name + (4 - (110 + name) % 4) % 4, 0);
        from.read_exact(&mut content)?;
        content.truncate(name.saturating_sub(1));
        without_hashes(&mut content);
        let name = String::from_utf8_lossy(&content).into_owned();
        content.resize(size + (4 - size % 4) % 4, 0);
        from.read_exact(&mut content)?;
        content.truncate(size);
        if name == "TRAILER!!!" {
            return Ok(());
        }
        without_hashes(&mut content);
        let mut hash = Sha256::new();
        hash.update(mode.to_le_bytes());
        hash.update(&content);
        found.insert(name, hash.finalize().into());
    }
}

/// Blanks out the hash in every name of the store, in a file or in the name of one.
fn without_hashes(bytes: &mut [u8]) {
    const STORE: &[u8] = b"nix/store/";
    const HASH: usize = 32;
    let mut from = 0;
    while let Some(next) = bytes[from..].iter().position(|byte| *byte == STORE[0]) {
        let start = from + next;
        from = start + 1;
        if !bytes[start..].starts_with(STORE) {
            continue;
        }
        let hash = start + STORE.len();
        if let Some(hash) = bytes.get_mut(hash..hash + HASH)
            && hash.iter().all(u8::is_ascii_alphanumeric)
        {
            hash.fill(b'-');
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// A cpio archive, as Linux wants it.
    fn cpio(files: &[(&str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, content) in files.iter().chain(&[("TRAILER!!!", "")]) {
            let mut fields = [0; 13];
            (fields[1], fields[6], fields[11]) = (0o100_644, content.len(), name.len() + 1);
            out.extend(MAGIC);
            for field in fields {
                write!(out, "{field:08x}").unwrap();
            }
            out.extend(name.as_bytes());
            out.push(0);
            out.resize(out.len().next_multiple_of(4), 0);
            out.extend(content.as_bytes());
            out.resize(out.len().next_multiple_of(4), 0);
        }
        out
    }

    /// Microcode, and the rest compressed, as NixOS puts them together.
    pub(crate) fn initrd(microcode: &str, files: &[(&str, &str)]) -> Vec<u8> {
        let mut whole = cpio(&[("kernel/x86/microcode/GenuineIntel.bin", microcode)]);
        whole.resize(whole.len().next_multiple_of(512), 0);
        let rest = cpio(files);
        let level = ruzstd::encoding::CompressionLevel::Fastest;
        whole.extend(ruzstd::encoding::compress_to_vec(&rest[..], level));
        whole
    }

    const OLD: &str = "0123456789abcdfghijklmnpqrsvwxyz";
    const NEW: &str = "zyxwvsrqpnmlkjihgfdcba9876543210";

    fn compared(microcode: &str, files: &[(&str, &str)]) -> Vec<Part> {
        let folder = tempfile::tempdir().unwrap();
        let (old, new) = (folder.path().join("old"), folder.path().join("new"));
        let theme = format!("nix/store/{OLD}-doma-splash/night.png");
        let release = format!("nix/store/{OLD}-initrd-release");
        let bash = format!("nix/store/{OLD}-bash/bin/bash");
        let library = format!("needs /nix/store/{OLD}-glibc");
        let before = [
            ("etc/crypttab", "doma"),
            (theme.as_str(), "three houses"),
            (&release, "26.11.1"),
            (&bash, &library),
        ];
        std::fs::write(&old, initrd("fixes 1", &before)).unwrap();
        std::fs::write(&new, initrd(microcode, files)).unwrap();
        differing(&old, &new).unwrap().into_iter().collect()
    }

    #[test]
    fn built_again_with_the_same_result_is_no_change() {
        let theme = format!("nix/store/{NEW}-doma-splash/night.png");
        let release = format!("nix/store/{NEW}-initrd-release");
        let bash = format!("nix/store/{NEW}-bash/bin/bash");
        let library = format!("needs /nix/store/{NEW}-glibc");
        let same = [
            ("etc/crypttab", "doma"),
            (theme.as_str(), "three houses"),
            // The version of the system is in here, and changes with every update.
            (&release, "26.11.2"),
            (&bash, &library),
        ];
        assert_eq!(compared("fixes 1", &same), []);
        assert_eq!(compared("fixes 2", &same), [Part::Microcode]);

        let mut other = same;
        other[1].1 = "four houses";
        assert_eq!(compared("fixes 1", &other), [Part::Screen { asks: true }]);
        other[3].1 = "a newer one";
        let both = [Part::Screen { asks: true }, Part::Start];
        assert_eq!(compared("fixes 1", &other), both);
        // Something can be put behind it, too.
        let folder = tempfile::tempdir().unwrap();
        let (one, more) = (folder.path().join("one"), folder.path().join("more"));
        let whole = initrd("fixes 1", &same);
        std::fs::write(&one, &whole).unwrap();
        std::fs::write(&more, [whole, cpio(&[("etc/more", "")])].concat()).unwrap();
        assert_eq!(differing(&one, &more).unwrap(), [Part::Start].into());
        // A file that is gone counts as well.
        assert_eq!(compared("fixes 1", &same[..3]), [Part::Start]);
    }

    #[test]
    fn something_else_than_an_initrd_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let (one, other) = (folder.path().join("one"), folder.path().join("other"));
        std::fs::write(&one, "not an initrd").unwrap();
        let whole = initrd("", &[("init", "")]);
        std::fs::write(&other, &whole[..whole.len() - 20]).unwrap();
        assert!(contents(&one).is_err());
        assert!(contents(&other).is_err());
        assert!(contents(&folder.path().join("nowhere")).is_err());
    }

    /// `DOMA_INITRDS=old:new cargo test --release -p doma-activation-helper two_real -- --ignored --nocapture`
    #[test]
    #[ignore = "needs two real ones"]
    fn two_real_ones() {
        let both = std::env::var("DOMA_INITRDS").unwrap();
        let (old, new) = both.split_once(':').unwrap();
        let began = std::time::Instant::now();
        let parts = differing(Path::new(old), Path::new(new)).unwrap();
        println!("{parts:?} after {:?}", began.elapsed());
    }
}
