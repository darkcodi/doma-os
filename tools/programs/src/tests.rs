use super::*;
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{
    env,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
};
use tempfile::{TempDir, tempdir};

const CALC: &str = "doma-calculator";
const MAIL: &str = "doma-mail";
const SHA: &str = "abcdef1234567890abcdef1234567890abcdef12";
const NAR: &str = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";

// Get a small, real dynamic ELF for both versions. An extra marker after the
// base's last section distinguishes the bytes without needing a second build.
fn fixture() -> Result<TempDir> {
    let root = tempdir()?;
    let path = root.path();
    let source = env::split_paths(&env::var_os("PATH").unwrap())
        .map(|p| p.join("true"))
        .find(|p| p.is_file())
        .unwrap();
    fs::create_dir(path.join("base"))?;
    for name in [CALC, MAIL] {
        fs::copy(&source, path.join(name))?;
        fs::set_permissions(path.join(name), fs::Permissions::from_mode(0o755))?;
        let base = path.join("base").join(name);
        fs::copy(&source, &base)?;
        fs::set_permissions(&base, fs::Permissions::from_mode(0o755))?;
        fs::OpenOptions::new()
            .append(true)
            .open(base)?
            .write_all(b"old")?;
    }
    Ok(root)
}

fn stage(path: &Path, out: &str, prev: Option<&Path>, binaries: &[&str]) -> Result<Manifest> {
    pack(Pack {
        version: if prev.is_some() { "0.2.8" } else { "0.2.7" },
        base: SHA,
        base_nar_hash: NAR,
        source: SHA,
        bucket: if prev.is_some() {
            "programs-2"
        } else {
            "programs"
        },
        base_bin: &path.join("base"),
        previous: prev,
        out: &path.join(out),
        binaries: &binaries.iter().map(|s| path.join(s)).collect::<Vec<_>>(),
    })
}

#[test]
fn deterministic_archives_carry_across_buckets_and_return_to_base() -> Result<()> {
    let root = fixture()?;
    let dir = root.path();
    let original = fs::read(dir.join(CALC))?;
    let first = stage(dir, "one", None, &[CALC])?;
    assert_eq!(fs::read(dir.join(CALC))?, original);
    let pin = dir.join("one/programs.json");
    verify(&pin, None, &dir.join("one"))?;
    stage(dir, "again", None, &[CALC])?;
    verify(&pin, None, &dir.join("again"))?;
    assert!(stage(dir, "again", None, &[CALC]).is_err());

    let same = stage(dir, "same", Some(&pin), &[CALC])?;
    assert_eq!(same.programs, first.programs);
    assert_eq!(fs::read_dir(dir.join("same"))?.count(), 1);
    verify(
        &dir.join("same/programs.json"),
        Some(&pin),
        &dir.join("same"),
    )?;

    let next = stage(dir, "two", Some(&pin), &[MAIL])?;
    assert_eq!(next.programs[CALC], first.programs[CALC]);
    assert_eq!(next.programs[MAIL].bucket, "programs-2");
    assert_eq!(fs::read_dir(dir.join("two"))?.count(), 2);
    let second = dir.join("two/programs.json");
    verify(&second, Some(&pin), &dir.join("two"))?;
    let docs = stage(dir, "docs", Some(&second), &[])?;
    assert_eq!(docs.programs, next.programs);
    verify(&second, Some(&second), &dir.join("docs"))?;

    fs::copy(dir.join("base").join(CALC), dir.join(CALC))?;
    let back = stage(dir, "back", Some(&second), &[CALC])?;
    assert_eq!(back.programs.len(), 1);
    assert_eq!(back.programs[MAIL], next.programs[MAIL]);
    verify(
        &dir.join("back/programs.json"),
        Some(&second),
        &dir.join("back"),
    )?;
    let mut wrong = first;
    wrong.base = "1".repeat(40);
    fs::write(&pin, serde_json::to_vec(&wrong)?)?;
    assert!(stage(dir, "wrong", Some(&pin), &[]).is_err());
    Ok(())
}

#[test]
fn rejects_wrong_binaries_and_leaves_no_partial_output() -> Result<()> {
    let root = fixture()?;
    let dir = root.path();
    let path = dir.join(CALC);
    let mut bytes = fs::read(&path)?;
    let libc = bytes.windows(8).position(|s| s == b"libc.so.").unwrap();
    bytes[libc + 3] = b'd';
    fs::write(&path, &bytes)?;
    assert!(stage(dir, "out", None, &[CALC]).is_err());
    fs::write(&path, b"not ELF")?;
    for inputs in [
        &[MAIL, CALC][..],
        &[MAIL, MAIL],
        &["doma-radio-keeper"],
        &[CALC],
    ] {
        assert!(stage(dir, "out", None, inputs).is_err());
        assert!(!dir.join("out").exists());
    }
    fs::remove_file(&path)?;
    symlink(dir.join(MAIL), &path)?;
    assert!(stage(dir, "out", None, &[CALC]).is_err());
    Ok(())
}

#[test]
fn refuses_tampered_and_unlisted_files_and_extra_members() -> Result<()> {
    let root = fixture()?;
    let dir = root.path();
    let out = dir.join("out");
    let mut manifest = stage(dir, "out", None, &[CALC])?;
    let pin = dir.join("pin");
    let json = out.join("programs.json");
    fs::copy(&json, &pin)?;
    fs::write(out.join("other"), b"")?;
    assert!(verify(&pin, None, &out).is_err());
    fs::remove_file(out.join("other"))?;
    fs::write(&json, serde_json::to_vec(&manifest)?)?;
    assert!(verify(&pin, None, &out).is_err());
    fs::copy(&pin, &json)?;
    let blob = out.join(&manifest.programs[CALC].archive);
    let archive = fs::read(&blob)?;
    fs::remove_file(&blob)?;
    assert!(verify(&pin, None, &out).is_err());
    symlink(&pin, &blob)?;
    assert!(verify(&pin, None, &out).is_err());
    fs::remove_file(&blob)?;
    fs::write(&blob, vec![0; archive.len()])?;
    assert!(verify(&pin, None, &out).is_err());
    fs::write(&blob, &archive)?;

    let mut wrong = manifest.clone();
    wrong.programs.get_mut(CALC).unwrap().binary_sha256 = "a".repeat(64);
    fs::write(&json, serde_json::to_vec(&wrong)?)?;
    assert!(verify(&json, None, &out).is_err());

    // Even if the enclosing hash and size agree, do not accept a second member.
    let mut raw = zstd::decode_all(&archive[..])?;
    raw.truncate(raw.len() - 1024);
    raw.extend(zstd::decode_all(&archive[..])?);
    let extra = zstd::encode_all(&raw[..], 3)?;
    let record = manifest.programs.get_mut(CALC).unwrap();
    record.sha256 = hex::encode(Sha256::digest(&extra));
    record.archive = format!("{CALC}-{}.tar.zst", record.sha256);
    record.file_size = extra.len() as u64;
    fs::remove_file(blob)?;
    fs::write(out.join(&record.archive), extra)?;
    fs::write(&json, serde_json::to_vec(&manifest)?)?;
    assert!(verify(&json, None, &out).is_err());
    Ok(())
}

#[test]
fn complete_system_reuses_every_unchanged_archive_and_pins_firmware() -> Result<()> {
    let root = fixture()?;
    let dir = root.path();
    let bin = dir.join("bin");
    fs::create_dir(&bin)?;
    for name in linux("1.0.0") {
        fs::copy(dir.join(CALC), bin.join(name))?;
    }
    // A real library, which every test has loaded.
    let maps = fs::read_to_string("/proc/self/maps")?;
    let library = maps
        .split_whitespace()
        .find(|word| word.contains("/libgcc_s.so"))
        .unwrap();
    let library = fs::read(library)?;
    let mut pe = vec![0; 256];
    pe[..2].copy_from_slice(b"MZ");
    pe[60] = 64;
    pe[64..70].copy_from_slice(b"PE\0\0\x64\x86");
    pe[88..90].copy_from_slice(&[11, 2]);
    pe[156] = 10;
    fs::write(dir.join(EFI), &pe)?;
    let firmware = |source: &str, bytes: &[u8]| {
        fs::write(
            dir.join("firmware.json"),
            serde_json::json!({
                "source":source, "sha256":hex::encode(Sha256::digest(bytes))
            })
            .to_string(),
        )
    };
    let first = dir.join("first");
    let full = System {
        version: "1.0.0",
        source: SHA,
        bucket: "programs",
        previous: None,
        firmware: Some(dir),
        bin: &bin,
        out: &first,
    };
    firmware(&"d".repeat(40), &pe)?;
    assert!(pack_system(&full).is_err());
    firmware(SHA, b"wrong")?;
    assert!(pack_system(&full).is_err());
    firmware(SHA, &pe)?;
    // `sudo` can't load a program.
    assert!(pack_system(&full).is_err());
    fs::write(bin.join(recipe::LIBRARY), &library)?;
    let pin = pack_system(&full)?;
    assert!(pin.programs.contains_key("doma-try"));
    let first_pin = first.join("programs.json");
    verify(&first_pin, None, &first)?;
    assert!(serde_json::to_value(&pin)?.get("base").is_none());

    let next = dir.join("next");
    let patch = System {
        version: "1.0.1",
        bucket: "programs-2",
        previous: Some(&first_pin),
        out: &next,
        ..full
    };
    fs::OpenOptions::new()
        .append(true)
        .open(bin.join("doma-compositor"))?
        .write_all(b"change")?;
    let changed = pack_system(&patch)?;
    assert_eq!(fs::read_dir(&next)?.count(), 2);
    assert_eq!(changed.programs["doma-compositor"].bucket, "programs-2");
    assert_eq!(
        changed.programs["doma-activation-helper"],
        pin.programs["doma-activation-helper"]
    );
    assert_eq!(changed.programs[EFI], pin.programs[EFI]);
    assert!(!changed.programs.contains_key("doma-try"));
    let next_pin = next.join("programs.json");
    verify(&next_pin, Some(&first_pin), &next)?;
    let mut damaged = changed.clone();
    damaged.programs.remove("doma-build-server");
    assert!(Manifest::parse(&serde_json::to_vec(&damaged)?).is_err());
    let unchanged = dir.join("unchanged");
    pack_system(&System {
        out: &unchanged,
        previous: Some(&next_pin),
        version: "1.0.2",
        ..patch
    })?;
    assert_eq!(fs::read_dir(&unchanged)?.count(), 1);
    verify(
        &unchanged.join("programs.json"),
        Some(&next_pin),
        &unchanged,
    )?;
    Ok(())
}

#[test]
fn reject_a_trap_split_across_reads_before_reusing_an_archive() -> Result<()> {
    let root = fixture()?;
    let path = root.path().join(CALC);
    let mut bytes = fs::read(&path)?;
    bytes.resize(bytes.len().next_multiple_of(65536) + 65536 - 2, 0);
    bytes.extend_from_slice(b"llvm.x86.avx2.psll.q is not yet supported.\n");
    fs::write(&path, &bytes)?;
    let previous = Program {
        binary_sha256: hex::encode(Sha256::digest(&bytes)),
        unpacked_size: bytes.len() as u64,
        bucket: "programs".into(),
        archive: "previous.tar.zst".into(),
        sha256: "a".repeat(64),
        file_size: 100,
    };
    let err = archive::system(CALC, &path, None, Some(&previous), "programs", root.path())
        .unwrap_err()
        .to_string();
    assert!(err.contains("llvm.x86.avx2.psll.q"), "{err}");
    Ok(())
}
