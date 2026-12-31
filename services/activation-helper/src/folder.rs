//! Only the installed profile service may supply Cargo programs. The installed
//! recipe chooses every name. The peer supplies bytes, never paths in the
//! store, commands, URLs or the firmware that runs before the system.

use crate::error::{Error, Result};
use crate::files;
use crate::places::Places;
use ring::digest::{Context as Hash, SHA256};
use serde::Deserialize;
use std::fs;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

#[allow(dead_code)]
#[path = "../../build-server/src/folder/recipe.rs"]
mod recipe;
pub(crate) use recipe::PROGRAMS;
pub use recipe::is_name;

pub const PROGRAM_DIR: &str = "folder-programs";
pub const BOOT_INPUTS: &str = "boot-inputs";
pub const EFI: &str = "doma-boot-menu.efi";
const PLATFORM: &str = "x86_64-linux";
const MAX_LIST: u64 = 1024 * 1024;
const MAX_FILE: u64 = 512 * 1024 * 1024;
const MAX_TOTAL: u64 = 16 * 1024 * 1024 * 1024;
const STAGED: &str = "partial-programs";

fn invalid() -> Error {
    Error::build(
        "The programs from the build server are incomplete or don't match this Doma folder.",
    )
}

fn failed(why: impl std::fmt::Display) -> Error {
    Error::build(format!(
        "Doma couldn't get the programs from the build server.\n\n{why}"
    ))
}

fn need_server() -> Error {
    Error::build(
        "To build this Doma folder, enable Build server and select a local or paired computer.",
    )
}

fn digest(bytes: &[u8]) -> bool {
    bytes.len() == 64 && bytes.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn linux(name: &str, header: &[u8], length: u64) -> bool {
    // ELF64, little endian, Linux or System V, x86-64. Check the executable
    // header and the extent of its program headers without loading anything.
    // Only a library has nowhere to begin.
    let word = |i| u16::from_le_bytes([header[i], header[i + 1]]);
    let offset = u64::from_le_bytes(header[32..40].try_into().unwrap());
    let count = word(56);
    header.starts_with(b"\x7fELF\x02\x01\x01")
        && matches!(header[7], 0 | 3)
        && matches!(word(16), 2 | 3)
        && word(18) == 62
        && header[20..24] == 1u32.to_le_bytes()
        && (header[24..32] != [0; 8] || name == recipe::LIBRARY)
        && word(52) == 64
        && word(54) == 56
        && count > 0
        && offset >= 64
        && offset <= length.saturating_sub(56 * u64::from(count))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Program {
    name: String,
    size: u64,
    sha256: String,
}

async fn receive(mut wire: impl AsyncRead + Unpin, staged: &Path) -> Result<()> {
    let length = wire.read_u64().await.map_err(failed)?;
    if length > MAX_LIST {
        return Err(invalid());
    }
    let mut bytes = vec![0; length as usize];
    wire.read_exact(&mut bytes).await.map_err(failed)?;
    let programs: Vec<Program> = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if programs.len() != PROGRAMS.len() {
        return Err(invalid());
    }
    let mut left = MAX_TOTAL;
    for (entry, &name) in programs.iter().zip(PROGRAMS) {
        if entry.name != name
            || !digest(entry.sha256.as_bytes())
            || !(64..=MAX_FILE).contains(&entry.size)
        {
            return Err(invalid());
        }
        left = left.checked_sub(entry.size).ok_or_else(invalid)?;
    }
    let mut buffer = vec![0; 128 * 1024];
    for (entry, &name) in programs.iter().zip(PROGRAMS) {
        let mut left = wire.read_u64().await.map_err(failed)?;
        if left != entry.size {
            return Err(invalid());
        }
        let path = staged.join(name);
        let mut file = tokio::fs::File::create_new(&path).await.map_err(failed)?;
        let mut hash = Hash::new(&SHA256);
        while left > 0 {
            let count = left.min(buffer.len() as u64) as usize;
            let bytes = &mut buffer[..count];
            wire.read_exact(bytes).await.map_err(failed)?;
            if left == entry.size && !linux(name, bytes, left) {
                return Err(invalid());
            }
            hash.update(&*bytes);
            file.write_all(bytes).await.map_err(failed)?;
            left -= count as u64;
        }
        file.flush().await.map_err(failed)?;
        if hex::encode(hash.finish()) != entry.sha256 {
            return Err(invalid());
        }
        files::finish(&file.into_std().await, &path)?;
    }
    if wire.read(&mut [0]).await.map_err(failed)? != 0 {
        return Err(invalid());
    }
    Ok(())
}

/// Each recorded input is a link from the running system to a regular file
/// in the immutable store. Never follow a second link out of that store.
fn recorded(
    places: &Places,
    system: &Path,
    relative: &Path,
    name: &str,
    limit: u64,
) -> Result<PathBuf> {
    let path = fs::read_link(system.join(relative)).map_err(failed)?;
    let top = if name == EFI {
        path.parent()
            .filter(|_| path.file_name().is_some_and(|n| n == EFI))
            .ok_or_else(invalid)?
    } else {
        &path
    };
    let expected = if name == EFI {
        "doma-assemble-doma-boot-menu.efi"
    } else {
        name
    };
    let checked = places.in_store(top)?;
    if checked.as_os_str() != top.as_os_str()
        || checked
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.get(33..))
            != Some(expected)
        || (name == EFI && !fs::symlink_metadata(top).map_err(failed)?.is_dir())
    {
        return Err(invalid());
    }
    let meta = fs::symlink_metadata(&path).map_err(failed)?;
    if !meta.is_file() || !(1..=limit).contains(&meta.len()) {
        return Err(invalid());
    }
    Ok(path)
}

fn firmware(path: &Path) -> Result<()> {
    // PE32+ for x86-64, subsystem EFI application.
    let file = fs::File::open(path).map_err(failed)?;
    let mut dos = [0u8; 64];
    file.read_exact_at(&mut dos, 0).map_err(failed)?;
    let offset = u32::from_le_bytes(dos[60..].try_into().unwrap());
    let mut pe = [0u8; 94];
    file.read_exact_at(&mut pe, u64::from(offset))
        .map_err(failed)?;
    if !dos.starts_with(b"MZ")
        || offset < 64
        || !pe.starts_with(b"PE\0\0\x64\x86")
        || u16::from_le_bytes([pe[20], pe[21]]) < 70
        || pe[24..26] != 0x20bu16.to_le_bytes()
        || pe[92..94] != 10u16.to_le_bytes()
    {
        return Err(invalid());
    }
    Ok(())
}

/// Called while taking over the snapshot, in the helper's private work
/// directory. A settings change can reuse only this exact installed source.
pub fn installed(places: &Places, flake: &Path, platform: &str, server: bool) -> Result<()> {
    if platform != PLATFORM {
        return Err(Error::build(
            "This Doma folder needs an x86-64 Linux computer.",
        ));
    }
    let current = places.running.canonicalize().map_err(failed)?;
    let system = places.in_store(&current)?.join("doma");
    let staged = flake.with_file_name(STAGED);
    files::new_folder(&staged)?;
    if !server {
        let lock = recorded(
            places,
            &system,
            Path::new("flake.lock"),
            "flake.lock",
            files::MOST_LIST as u64,
        )
        .map_err(|_| need_server())?;
        if !crate::flake::same_frozen_source(
            &fs::read(lock).map_err(failed)?,
            &fs::read(flake.join("flake.lock")).map_err(failed)?,
        ) {
            return Err(need_server());
        }
        let mut left = MAX_TOTAL;
        for &name in PROGRAMS {
            let source = recorded(
                places,
                &system,
                &Path::new(PROGRAM_DIR).join(name),
                name,
                MAX_FILE,
            )
            .map_err(|_| need_server())?;
            let mut header = [0; 64];
            let file = fs::File::open(&source).map_err(failed)?;
            let size = file.metadata().map_err(failed)?.len();
            left = left.checked_sub(size).ok_or_else(invalid)?;
            file.read_exact_at(&mut header, 0).map_err(failed)?;
            if !linux(name, &header, size) {
                return Err(invalid());
            }
            files::copy_new(&source, &staged.join(name))?;
        }
    }
    let missing = |_| {
        Error::build(
            "Install a release with a matching boot menu before installing this Doma folder.",
        )
    };
    let boot =
        recorded(places, &system, Path::new("boot-menu.efi"), EFI, MAX_FILE).map_err(missing)?;
    let inputs = recorded(
        places,
        &system,
        Path::new(BOOT_INPUTS),
        "doma-boot-inputs",
        64,
    )
    .map_err(missing)?;
    let fingerprint = fs::read(inputs).map_err(failed)?;
    if !digest(&fingerprint) {
        return Err(invalid());
    }
    firmware(&boot)?;
    files::copy_new(&boot, &staged.join(EFI))?;
    files::write_new(&flake.join(BOOT_INPUTS), &fingerprint)
}

/// A failed or cancelled transfer leaves only private temporary files, which
/// the caller's work-folder guard removes. Evaluation sees the whole set at once.
pub async fn stage(flake: &Path, exchange: Option<OwnedFd>) -> Result<()> {
    let staged = flake.with_file_name(STAGED);
    if let Some(exchange) = exchange {
        let socket = std::os::unix::net::UnixStream::from(exchange);
        if !socket.local_addr().map_err(failed)?.is_unnamed()
            || !socket.peer_addr().map_err(failed)?.is_unnamed()
        {
            return Err(invalid());
        }
        socket.set_nonblocking(true).map_err(failed)?;
        let mut wire = UnixStream::from_std(socket).map_err(failed)?;
        let request = serde_json::to_vec(&serde_json::json!({
            "system": PLATFORM, "heic": true, "outputs": PROGRAMS,
        }))
        .map_err(failed)?;
        wire.write_u64(request.len() as u64).await.map_err(failed)?;
        wire.write_all(&request).await.map_err(failed)?;
        receive(wire, &staged).await?;
    }
    files::settle(&staged)?;
    fs::rename(&staged, flake.join(PROGRAM_DIR)).map_err(failed)?;
    files::settle(flake)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::Duration;

    fn elf() -> Vec<u8> {
        let mut bytes = vec![0; 120];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        for (index, value) in [
            (16, 3),
            (18, 62),
            (20, 1),
            (24, 1),
            (32, 64),
            (52, 64),
            (54, 56),
            (56, 1),
        ] {
            bytes[index] = value;
        }
        bytes
    }

    fn response(data: &[u8], edit: impl FnOnce(&mut Vec<Value>)) -> Vec<u8> {
        let hash = files::sha256(data);
        let mut list: Vec<_> = PROGRAMS
            .iter()
            .map(|name| json!({"name": name, "size": data.len(), "sha256": hash}))
            .collect();
        edit(&mut list);
        let json = serde_json::to_vec(&list).unwrap();
        let mut out = (json.len() as u64).to_be_bytes().to_vec();
        out.extend(json);
        for _ in list {
            out.extend((data.len() as u64).to_be_bytes());
            out.extend(data);
        }
        out
    }

    async fn exchange(flake: &Path, body: &[u8]) -> Result<()> {
        let (here, there) = std::os::unix::net::UnixStream::pair().unwrap();
        there.set_nonblocking(true).unwrap();
        let mut peer = UnixStream::from_std(there).unwrap();
        let answer = async {
            let size = peer.read_u64().await.unwrap();
            let mut bytes = vec![0; size as usize];
            peer.read_exact(&mut bytes).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&bytes).unwrap(),
                json!({"system": PLATFORM, "heic": true, "outputs": PROGRAMS})
            );
            let _ = peer.write_all(body).await;
            let _ = peer.shutdown().await;
        };
        let run = async { tokio::join!(stage(flake, Some(here.into())), answer).0 };
        tokio::time::timeout(Duration::from_secs(10), run)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn cargo_programs_are_inert_and_only_a_whole_transfer_reaches_the_flake() {
        let bytes = elf();
        let good = response(&bytes, |_| {});
        let mut different = good.clone();
        *different.last_mut().unwrap() ^= 1;
        let mut lengths = good.clone();
        let data = lengths.len() - bytes.len();
        lengths[data - 1] ^= 1;
        for bad in [
            (MAX_LIST + 1).to_be_bytes().to_vec(),
            response(&bytes, |list| {
                list.pop();
            }),
            response(&bytes, |list| list.swap(0, 1)),
            response(&bytes, |list| list[0]["name"] = json!("../escape")),
            response(&bytes, |list| list[0]["name"] = json!(EFI)),
            response(&bytes, |list| list[0]["url"] = json!("file:///etc/shadow")),
            response(&bytes, |list| list[0]["sha256"] = json!("A".repeat(64))),
            response(&bytes, |list| list[0]["size"] = json!(MAX_FILE + 1)),
            response(&bytes, |list| {
                for e in list {
                    e["size"] = json!(MAX_FILE);
                }
            }),
            response(&[0; 120], |_| {}),
            different,
            lengths,
            good[..good.len() - 1].to_vec(),
            [good.as_slice(), b"x"].concat(),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let flake = tmp.path().join("flake");
            fs::create_dir(&flake).unwrap();
            fs::create_dir(tmp.path().join(STAGED)).unwrap();
            assert!(exchange(&flake, &bad).await.is_err());
            assert!(!flake.join(PROGRAM_DIR).exists());
            assert!(!tmp.path().join("escape").exists());
        }
        for i in [4, 5, 6, 7, 16, 18, 20, 24, 32, 52, 54, 56] {
            let mut broken = bytes.clone();
            broken[i] = 255;
            if i == 24 {
                broken[i] = 0;
            }
            assert!(!linux("doma", &broken, broken.len() as u64), "{i}");
            assert_eq!(
                linux(recipe::LIBRARY, &broken, broken.len() as u64),
                i == 24
            );
        }
        let tmp = tempfile::tempdir().unwrap();
        let flake = tmp.path().join("flake");
        fs::create_dir(&flake).unwrap();
        fs::create_dir(tmp.path().join(STAGED)).unwrap();
        exchange(&flake, &good).await.unwrap();
        let files = flake.join(PROGRAM_DIR);
        assert_eq!(fs::read_dir(&files).unwrap().count(), PROGRAMS.len());
        for name in PROGRAMS {
            let path = files.join(name);
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert_eq!(
                fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777,
                0o644
            );
        }
    }

    #[tokio::test]
    async fn only_the_running_store_supplies_firmware_and_reusable_programs() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let places = crate::places::tests::inside(root);
        let named = |name: &str| places.store.join(format!("{:032}-{name}", 1));
        let system = named("nixos-system-here");
        let recorded = system.join("doma");
        fs::create_dir_all(recorded.join(PROGRAM_DIR)).unwrap();
        fs::create_dir_all(places.running.parent().unwrap()).unwrap();
        symlink(&system, &places.running).unwrap();
        let record = |name: &str, relative: &str, data: &[u8]| {
            let path = named(name);
            fs::write(&path, data).unwrap();
            symlink(path, recorded.join(relative)).unwrap();
        };
        let mut pe = [0u8; 160];
        pe[..2].copy_from_slice(b"MZ");
        pe[60] = 64;
        pe[64..70].copy_from_slice(b"PE\0\0\x64\x86");
        pe[84] = 70;
        pe[88..90].copy_from_slice(&0x20bu16.to_le_bytes());
        pe[156] = 10;
        let boot = named("doma-assemble-doma-boot-menu.efi").join(EFI);
        fs::create_dir(boot.parent().unwrap()).unwrap();
        fs::write(&boot, pe).unwrap();
        symlink(&boot, recorded.join("boot-menu.efi")).unwrap();
        record("doma-boot-inputs", BOOT_INPUTS, &[b'a'; 64]);
        let lock = serde_json::to_vec(&json!({
            "version": 7,
            "root": "root",
            "nodes": {
                "root": {"inputs": {"doma": "build"}},
                "build": {"locked": {
                    "type": "path", "path": "/doma-source",
                    "narHash": "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
                }}
            }
        }))
        .unwrap();
        record("flake.lock", "flake.lock", &lock);
        for name in PROGRAMS {
            record(name, &format!("{PROGRAM_DIR}/{name}"), &elf());
        }
        let prepare = |dir: &str, lock: &[u8], server| {
            let flake = root.join(dir).join("flake");
            fs::create_dir_all(&flake).unwrap();
            fs::write(flake.join("flake.lock"), lock).unwrap();
            installed(&places, &flake, PLATFORM, server).map(|()| flake)
        };
        assert!(
            prepare("changed", b"other", false)
                .unwrap_err()
                .text
                .contains("enable Build server")
        );
        let flake = prepare("current", &lock, false).unwrap();
        stage(&flake, None).await.unwrap();
        let files = flake.join(PROGRAM_DIR);
        assert_eq!(fs::read_dir(&files).unwrap().count(), PROGRAMS.len() + 1);
        assert_eq!(fs::read(files.join(EFI)).unwrap(), pe);
        assert_eq!(fs::read(flake.join(BOOT_INPUTS)).unwrap(), [b'a'; 64]);
        let first = named(PROGRAMS[0]);
        fs::remove_file(&first).unwrap();
        symlink(root.join("private"), first).unwrap();
        fs::write(root.join("private"), elf()).unwrap();
        assert!(prepare("link", &lock, false).is_err());
        let flake = prepare("fresh", b"other", true).unwrap();
        exchange(&flake, &response(&elf(), |_| {})).await.unwrap();
        assert_eq!(fs::read(flake.join(PROGRAM_DIR).join(EFI)).unwrap(), pe);
        pe[156] = 1;
        fs::write(&boot, pe).unwrap();
        assert!(prepare("wrong-subsystem", b"other", true).is_err());
        fs::remove_file(&boot).unwrap();
        symlink(root.join("private"), &boot).unwrap();
        assert!(prepare("bad-efi", b"other", true).is_err());
    }
}
