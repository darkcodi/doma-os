//! A `.deb`: an `ar` with a few notes, then a tar with what the package is about, then one with its files. Its scripts are in the
//! first tar, and nobody runs them.

use crate::{Error, Found};
use doma_archives::place::Place;
use doma_archives::stream::{self, Packing};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Take};

/// More than any real file `control` has.
const NOTES: u64 = 256 << 10;

/// One file of the `ar`: its name, where it begins and how long it is.
struct Member {
    name: String,
    at: u64,
    size: u64,
}

fn members(file: &mut File) -> Result<Vec<Member>, Error> {
    let end = file.metadata()?.len();
    let (mut at, mut members) = (8, Vec::new());
    // Real ones have three.
    while at + 60 <= end && members.len() < 20 {
        file.seek(SeekFrom::Start(at))?;
        let mut head = [0; 60];
        file.read_exact(&mut head)?;
        let text = |from, to| String::from_utf8_lossy(&head[from..to]).trim().to_owned();
        let size: u64 = text(48, 58).parse().map_err(|_| Error::Damaged)?;
        if &head[58..] != b"`\n" || size > end - at - 60 {
            return Err(Error::Damaged);
        }
        members.push(Member {
            name: text(0, 16).trim_end_matches('/').to_owned(),
            at: at + 60,
            size,
        });
        at += 60 + size + size % 2;
    }
    Ok(members)
}

fn open(
    file: &File,
    members: &[Member],
    name: &str,
) -> Result<(BufReader<Take<File>>, Packing, u64), Error> {
    let is_it = |member: &&Member| member.name.starts_with(name);
    let member = members.iter().find(is_it).ok_or(Error::Damaged)?;
    let mut file = file.try_clone()?;
    file.seek(SeekFrom::Start(member.at))?;
    let mut content = BufReader::new(file.take(member.size));
    let packing = Packing::of(content.fill_buf()?).ok_or(Error::Old)?;
    Ok((content, packing, member.size))
}

pub fn unpack(mut file: File, place: &mut Place) -> Result<Found, Error> {
    let members = members(&mut file)?;
    // One handle has one place, so the notes are read before the files.
    let (control, packing, _) = open(&file, &members, "control.tar")?;
    let mut notes = String::new();
    let mut tar = tar::Archive::new(stream::plain(control, packing).take(NOTES));
    for entry in tar.entries()? {
        let Ok(entry) = entry else { break };
        let name = entry.path_bytes().into_owned();
        if matches!(&name[..], b"./control" | b"control") {
            let mut bytes = Vec::new();
            entry.take(NOTES).read_to_end(&mut bytes)?;
            notes = String::from_utf8_lossy(&bytes).into_owned();
            break;
        }
    }
    let said = |key: &str| {
        let mut lines = notes.lines();
        let value = lines.find_map(|line| line.strip_prefix(key)?.strip_prefix(": "));
        value.unwrap_or_default().trim().to_owned()
    };
    let here = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "amd64",
    };
    if !matches!(&*said("Architecture"), "all" | "") && said("Architecture") != here {
        return Err(Error::OtherComputer);
    }
    let (data, packing, size) = open(&file, &members, "data.tar")?;
    stream::unpack(data, size, packing, "data", place)?;
    Ok(Found {
        package: said("Package"),
        version: said("Version"),
        ..Found::default()
    })
}
