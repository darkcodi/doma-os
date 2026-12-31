//! The only member is a plain executable. Check the exact header and padding we
//! wrote, so verification never has to interpret archive paths or links.
use crate::{EFI, Program, guard, manifest::LIMIT, recipe::LIBRARY};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Command,
};
use tar::{Builder, EntryType, Header};
use zstd::stream::{Decoder, Encoder};

fn digest(mut input: impl Read) -> Result<String> {
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            return Ok(hex::encode(hash.finalize()));
        }
        hash.update(&buffer[..n]);
    }
}

fn size(path: &Path, max: u64) -> Result<u64> {
    let info = fs::metadata(path).with_context(|| format!("cannot read {}", path.display()))?;
    ensure!(
        info.is_file() && (1..=max).contains(&info.len()),
        "invalid file or size for {}",
        path.display()
    );
    Ok(info.len())
}

// Only a library has nowhere to begin.
fn elf(name: &str, input: &mut impl Read) -> Result<[u8; 64]> {
    let mut h = [0; 64];
    input.read_exact(&mut h)?;
    ensure!(
        &h[..7] == b"\x7fELF\x02\x01\x01"
            && matches!(u16::from_le_bytes([h[16], h[17]]), 2 | 3)
            && h[18..20] == [62, 0]
            && (h[24..32] != [0; 8] || name == LIBRARY),
        "expected an x86-64 ELF executable"
    );
    Ok(h)
}

// The one cross-target executable is PE32+ for x86-64, subsystem EFI
// application. Bound the DOS stub before using its offset to read the header.
fn firmware(input: &mut impl Read) -> Result<Vec<u8>> {
    let mut bytes = vec![0; 64];
    input.read_exact(&mut bytes)?;
    let offset = u32::from_le_bytes(bytes[60..64].try_into()?) as usize;
    ensure!(
        &bytes[..2] == b"MZ" && (64..=65536).contains(&offset),
        "bad DOS header"
    );
    bytes.resize(offset + 94, 0);
    input.read_exact(&mut bytes[64..])?;
    let pe = &bytes[offset..];
    ensure!(
        &pe[..6] == b"PE\0\0\x64\x86" && pe[24..26] == [11, 2] && pe[92..94] == [10, 0],
        "expected an x86-64 EFI application"
    );
    Ok(bytes)
}

pub fn check_firmware(path: &Path, expected: &str) -> Result<String> {
    ensure!(
        path.symlink_metadata()?.is_file(),
        "expected a firmware file"
    );
    size(path, LIMIT)?;
    firmware(&mut File::open(path)?)?;
    let hash = digest(File::open(path)?)?;
    ensure!(hash == expected, "firmware does not match its pin");
    Ok(hash)
}

// Inspect the loader, search paths and shared libraries without running any code
// in the candidate. The Nix builder checks this again on the receiving end.
fn runtime(name: &str, path: &Path) -> Result<Vec<String>> {
    elf(name, &mut File::open(path)?)?;
    let result = Command::new("readelf")
        .env("LC_ALL", "C")
        .args(["-Wld", "--"])
        .arg(path)
        .output()
        .context("could not run readelf")?;
    ensure!(
        result.status.success() && result.stderr.is_empty(),
        "readelf rejected {}",
        path.display()
    );
    let text = String::from_utf8(result.stdout)?;
    let lines: Vec<_> = text
        .lines()
        .filter(|l| {
            [
                "Requesting program interpreter",
                "(NEEDED)",
                "(RUNPATH)",
                "(RPATH)",
            ]
            .iter()
            .any(|word| l.contains(word))
        })
        .map(str::to_owned)
        .collect();
    let has = |word| lines.iter().any(|l| l.contains(word));
    ensure!(
        has("Requesting program interpreter") != (name == LIBRARY) && has("(NEEDED)"),
        "wrong dynamic loader or missing libraries"
    );
    Ok(lines)
}

fn header(name: &str, len: u64) -> Result<Header> {
    let mut h = Header::new_ustar();
    h.set_entry_type(EntryType::Regular);
    h.set_path(format!("bin/{name}"))?;
    h.set_size(len);
    h.set_mode(0o555);
    h.set_mtime(0);
    h.set_uid(0);
    h.set_gid(0);
    h.set_cksum();
    Ok(h)
}

pub(crate) fn prepare(
    name: &str,
    input: &Path,
    base: &Path,
    old: Option<&Program>,
    bucket: &str,
    dir: &Path,
) -> Result<Option<Program>> {
    // The checked package uses links. The Build Server must return a real binary.
    let meta = fs::symlink_metadata(input)?;
    ensure!(
        meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        "expected an executable file"
    );
    let original_len = size(input, 2 * 1024 * 1024 * 1024)?;
    let base_len = size(base, LIMIT)?;
    let required = runtime(name, base)?;
    ensure!(
        runtime(name, input)? == required,
        "different loader or libraries in {name}"
    );
    let base_hash = digest(File::open(base)?)?;
    if original_len == base_len && digest(File::open(input)?)? == base_hash {
        return Ok(None);
    }

    let scratch = tempfile::tempdir_in(dir)?;
    let binary = scratch.path().join(name);
    ensure!(
        Command::new("strip")
            .args(["--strip-all", "-o"])
            .arg(&binary)
            .arg("--")
            .arg(input)
            .status()
            .context("could not run strip")?
            .success(),
        "strip failed for {name}"
    );
    let unpacked_size = size(&binary, LIMIT)?;
    ensure!(
        runtime(name, &binary)? == required,
        "strip changed the runtime of {name}"
    );
    let binary_sha256 = digest(guard::executable(name, File::open(&binary)?))?;
    if binary_sha256 == base_hash {
        return Ok(None);
    }
    Ok(Some(compress(
        name,
        &binary,
        unpacked_size,
        binary_sha256,
        old,
        bucket,
        dir,
    )?))
}

/// The server has already stripped these executables. Hash the exact bytes
/// it returned, and keep the old archive even when the upload bucket changes.
pub(crate) fn system(
    name: &str,
    binary: &Path,
    expected: Option<&str>,
    old: Option<&Program>,
    bucket: &str,
    dir: &Path,
) -> Result<Program> {
    let meta = binary.symlink_metadata()?;
    ensure!(
        meta.is_file() && (name == EFI || meta.permissions().mode() & 0o111 != 0),
        "expected a plain executable file"
    );
    let unpacked_size = size(binary, LIMIT)?;
    let binary_sha256 = if name == EFI {
        check_firmware(binary, expected.context("missing firmware hash")?)?
    } else {
        let hash = digest(guard::executable(name, File::open(binary)?))?;
        if old.is_none_or(|p| p.binary_sha256 != hash) {
            runtime(name, binary)?;
        }
        hash
    };
    compress(name, binary, unpacked_size, binary_sha256, old, bucket, dir)
}

fn compress(
    name: &str,
    binary: &Path,
    unpacked_size: u64,
    binary_sha256: String,
    old: Option<&Program>,
    bucket: &str,
    dir: &Path,
) -> Result<Program> {
    if let Some(previous) = old
        && previous.binary_sha256 == binary_sha256
    {
        ensure!(
            previous.unpacked_size == unpacked_size,
            "inconsistent previous size for {name}"
        );
        return Ok(previous.clone());
    }

    let scratch = tempfile::tempdir_in(dir)?;
    let packed = scratch.path().join("archive");
    let mut tar = Builder::new(Encoder::new(File::create(&packed)?, 3)?);
    tar.append(&header(name, unpacked_size)?, File::open(binary)?)?;
    tar.into_inner()?.finish()?.flush()?;
    let file_size = size(&packed, LIMIT)?;
    let sha256 = digest(File::open(&packed)?)?;
    let archive = format!("{name}-{sha256}.tar.zst");
    fs::rename(packed, dir.join(&archive))?;
    Ok(Program {
        bucket: bucket.to_owned(),
        archive,
        sha256,
        file_size,
        binary_sha256,
        unpacked_size,
    })
}

pub(crate) fn verify(name: &str, program: &Program, dir: &Path) -> Result<()> {
    let path = dir.join(&program.archive);
    ensure!(
        size(&path, LIMIT)? == program.file_size && digest(File::open(&path)?)? == program.sha256,
        "archive size or SHA-256 mismatch"
    );
    let mut input = Decoder::new(File::open(path)?)?;
    input.window_log_max(24)?;
    let length = program.unpacked_size;
    let mut block = [0; 512];
    input.read_exact(&mut block)?;
    ensure!(
        &block == header(name, length)?.as_bytes(),
        "wrong archive member or metadata"
    );

    let mut binary = input.by_ref().take(length);
    let h = if name == EFI {
        firmware(&mut binary)?
    } else {
        elf(name, &mut binary)?.to_vec()
    };
    ensure!(
        digest(guard::executable(name, h.as_slice().chain(&mut binary)))? == program.binary_sha256
            && binary.limit() == 0,
        "binary size or SHA-256 mismatch"
    );

    // Round the member up to a tar block, then allow exactly two end markers.
    let padding = (length.next_multiple_of(512) - length) as usize + 1024;
    let mut tail = [0; 1536];
    input.read_exact(&mut tail[..padding])?;
    ensure!(
        tail == [0; 1536] && input.read(&mut block)? == 0,
        "extra archive contents"
    );
    Ok(())
}
