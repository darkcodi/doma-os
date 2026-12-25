//! Which parts of a system the package caches have. A lightweight image names those, and brings the others along.

use crate::download;
use crate::drive::Missing;
use crate::error::{Error, Result, at};
use crate::job::Job;
use crate::places::Places;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The folder on the drive that is a part of a Nix cache: what isn't in any other, and the notes about what is.
pub(crate) const FOLDER: &str = "cache";
/// Questions at the same time.
const AT_ONCE: usize = 16;

/// A path in the store, as Nix registers it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Registered {
    path: String,
    /// SHA-256 of the path as an archive.
    hash: [u8; 32],
    size: u64,
    references: Vec<String>,
}

impl Registered {
    fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// What a cache calls it.
    fn short(&self) -> &str {
        self.name().split('-').next().unwrap_or_default()
    }
}

/// Reads the list that `nix-store --load-db` reads: for each path a line with the path, its hash, its size, what made it, how
/// many others it needs, and those.
fn registered(text: &str) -> Option<Vec<Registered>> {
    let mut lines = text.lines();
    let mut all = Vec::new();
    while let Some(path) = lines.next() {
        let hash = sha256(lines.next()?)?;
        let size = lines.next()?.parse().ok()?;
        lines.next()?;
        let count: usize = lines.next()?.parse().ok()?;
        let references: Vec<String> = lines.by_ref().take(count).map(Into::into).collect();
        if references.len() != count || !path.starts_with("/nix/store/") {
            return None;
        }
        all.push(Registered {
            path: path.into(),
            hash,
            size,
            references,
        });
    }
    Some(all)
}

/// `sha256:` and the digits, in the alphabet of Nix or as hexadecimal ones. Newer versions also write `sha256-` and Base64,
/// but not in these files.
fn sha256(text: &str) -> Option<[u8; 32]> {
    const ALPHABET: &[u8] = b"0123456789abcdfghijklmnpqrsvwxyz";
    let digits = text.trim().strip_prefix("sha256:").unwrap_or(text.trim());
    let mut hash = [0u8; 32];
    match digits.len() {
        64 => hex::decode_to_slice(digits, &mut hash).ok()?,
        52 => {
            // The last digit holds the first bits.
            for (number, digit) in digits.bytes().rev().enumerate() {
                let value = ALPHABET.iter().position(|&known| known == digit)? as u16;
                let (byte, bit) = (number * 5 / 8, number * 5 % 8);
                let bits = value << bit;
                hash[byte] |= bits as u8;
                match hash.get_mut(byte + 1) {
                    Some(next) => *next |= (bits >> 8) as u8,
                    None if bits >> 8 != 0 => return None,
                    None => {}
                }
            }
        }
        _ => return None,
    }
    Some(hash)
}

/// What a cache says about a path, if it has exactly the same one.
fn offered(note: &str, wanted: &Registered) -> Option<Missing> {
    let line = |name: &str| {
        note.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
    };
    if line("StorePath")? != wanted.path || sha256(line("NarHash")?)? != wanted.hash {
        return None;
    }
    let path = line("URL")?;
    crate::drive::stays_inside(path).then_some(())?;
    Some(Missing {
        path: path.into(),
        size: line("FileSize")?.parse().ok()?,
        sha256: hex::encode(sha256(line("FileHash")?)?),
    })
}

/// Looks for everything in `target` that `live` doesn't have. Returns what can be downloaded, and puts the rest into the
/// folder of the drive, with the notes about all of it.
pub(crate) fn split(
    places: &Places,
    target: &Path,
    live: &Path,
    caches: &[String],
    drive: &Path,
    job: &Job,
) -> Result<Vec<Missing>> {
    let read = |path: &Path| std::fs::read_to_string(path).map_err(at(path));
    let there = read(live)?;
    let there: HashSet<&str> = there.lines().collect();
    let mut wanted = registered(&read(target)?)
        .ok_or_else(|| Error::other("The list of what the system needs can't be read."))?;
    wanted.retain(|path| !there.contains(path.path.as_str()));

    let folder = drive.join(FOLDER);
    std::fs::create_dir_all(folder.join("nar")).map_err(at(&folder))?;
    let agent = download::agent();
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let found = Mutex::new((BTreeMap::new(), Vec::new()));
    let ask = |wanted: &Registered| -> Result<Option<(Missing, String)>> {
        for cache in caches {
            let address = format!("{}/{}.narinfo", cache.trim_end_matches('/'), wanted.short());
            if let Some(note) = download::text(&agent, &address, job)?
                && let Some(missing) = offered(&note, wanted)
            {
                return Ok(Some((missing, note)));
            }
        }
        Ok(None)
    };
    let work = || -> Result<()> {
        while let Some(one) = wanted.get(next.fetch_add(1, Ordering::Relaxed)) {
            job.check()?;
            let answer = ask(one)?;
            let percent = (done.fetch_add(1, Ordering::Relaxed) * 100 / wanted.len()) as u8;
            job.at("Looking for what can be downloaded", Some(percent));
            let mut found = found
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match answer {
                Some((missing, note)) => {
                    let place = folder.join(format!("{}.narinfo", one.short()));
                    std::fs::write(&place, note).map_err(at(&place))?;
                    found.0.insert(missing.path.clone(), missing);
                }
                None => found.1.push(one),
            }
        }
        Ok(())
    };
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..AT_ONCE).map(|_| scope.spawn(work)).collect();
        workers
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|_| Err(Error::other("Looking for packages broke off.")))
            })
            .collect::<Result<Vec<()>>>()
    })?;
    let (missing, rest) = found
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (number, one) in rest.iter().enumerate() {
        job.at(
            "Packing what only this computer has",
            Some((number * 100 / rest.len()) as u8),
        );
        pack(places, one, &folder, job)?;
    }
    let about = folder.join("nix-cache-info");
    std::fs::write(&about, "StoreDir: /nix/store\n").map_err(at(&about))?;
    Ok(missing.into_values().collect())
}

/// Writes one path as a file of a cache.
fn pack(places: &Places, one: &Registered, folder: &Path, job: &Job) -> Result<()> {
    job.check()?;
    let program = |name: &str| {
        let programs = places.programs.clone().unwrap_or_default();
        Command::new(programs.join(name))
    };
    let inside = format!("nar/{}.nar.zst", one.short());
    let failed = || Error::other(format!("{} can't be packed.", one.path));
    let mut dump = program("nix-store")
        .args(["--dump", &one.path])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(at(&one.path))?;
    let archive = dump.stdout.take().ok_or_else(failed)?;
    let packed = program("zstd")
        .args(["-q", "-10", "-o"])
        .arg(folder.join(&inside))
        .stdin(archive)
        .status();
    let dumped = dump.wait().map_err(at(&one.path))?;
    if !(packed.map_err(at(&one.path))?.success() && dumped.success()) {
        return Err(failed());
    }
    let names: Vec<&str> = one
        .references
        .iter()
        .map(|path| path.rsplit('/').next().unwrap_or(path))
        .collect();
    let note = format!(
        "StorePath: {}\nURL: {inside}\nCompression: zstd\nNarHash: sha256:{}\nNarSize: {}\nReferences: {}\n",
        one.path,
        hex::encode(one.hash),
        one.size,
        names.join(" ")
    );
    let place = folder.join(format!("{}.narinfo", one.short()));
    std::fs::write(&place, note).map_err(at(&place))
}

/// Adds what is on the drive to the folder with the downloads, which then is a whole cache.
pub(crate) fn complete(places: &Places, cache: &Path, job: &Job) -> Result<()> {
    let from = places.drive.join("doma").join(FOLDER);
    if !from.is_dir() {
        return Ok(());
    }
    for entry in walkdir::WalkDir::new(&from).min_depth(1) {
        job.check()?;
        let entry = entry.map_err(|error| Error::other(error.to_string()))?;
        let Ok(inside) = entry.path().strip_prefix(&from) else {
            continue;
        };
        let to = cache.join(inside);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&to).map_err(at(&to))?;
        } else if entry.file_type().is_file() {
            std::fs::copy(entry.path(), &to).map_err(at(&to))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "/nix/store/2222222222222222222222222222222b-hello-2.12\n\
        sha256:0mdqa9w1p6cmli6976v4wi0sw9r4p5prkj7lzfd1877wk11c9c73\n226560\n\n2\n\
        /nix/store/2222222222222222222222222222222b-hello-2.12\n/nix/store/3333333333333333333333333333333b-glibc-2.42\n";

    #[test]
    fn the_empty_hash_reads_the_same_in_both_alphabets() {
        let hexadecimal = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let nix = "sha256:0mdqa9w1p6cmli6976v4wi0sw9r4p5prkj7lzfd1877wk11c9c73";
        assert_eq!(hex::encode(sha256(nix).unwrap()), hexadecimal);
        assert_eq!(sha256(hexadecimal), sha256(nix));
        assert_eq!(sha256("sha256:0"), None);
        // More bits than fit.
        assert_eq!(sha256(&"z".repeat(52)), None);
    }

    #[test]
    fn only_the_very_same_path_is_left_for_later() {
        let list = registered(LIST).unwrap();
        assert_eq!(list[0].short(), "2222222222222222222222222222222b");
        assert_eq!(list[0].references.len(), 2);
        assert_eq!(registered(&LIST[..LIST.len() - 60]), None);
        let hash = "sha256:0mdqa9w1p6cmli6976v4wi0sw9r4p5prkj7lzfd1877wk11c9c73";
        let note = |nar: &str, url: &str| {
            format!(
                "StorePath: {}\nURL: {url}\nCompression: xz\nFileHash: {hash}\nFileSize: 50184\nNarHash: {nar}\n",
                list[0].path
            )
        };
        let fine = offered(&note(hash, "nar/x.nar.xz"), &list[0]).unwrap();
        assert_eq!((fine.path.as_str(), fine.size), ("nar/x.nar.xz", 50184));
        assert!(fine.sha256.starts_with("e3b0c442"));
        // Built again, with another result.
        let other = format!("sha256:{}", "1".repeat(52));
        assert_eq!(offered(&note(&other, "nar/x.nar.xz"), &list[0]), None);
        assert_eq!(offered(&note(hash, "../x"), &list[0]), None);
    }
}
