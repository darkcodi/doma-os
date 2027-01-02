//! Only verified Release fields are used, whether the signature is separate or inline.
//! Verify the hash of an index *before* decompressing it, even when cached.
//! A cached search result is never a source of addresses, keys, hashes or versions to install.

use crate::digest;
use crate::sources::{ARCH, DIRECTORY, Key, Repo, directory, sha};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use flate2::read::GzDecoder;
use lzma_rust2::XzReader;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};
use tempfile::NamedTempFile;
use ureq::Agent;

const LIST: u64 = 128 << 20;
const NOTES: u64 = 4 << 20;
const DAY: Duration = Duration::from_secs(86400);

pub(crate) fn cache(home: &Path) -> PathBuf {
    home.join(".cache/doma/debian").join(ARCH)
}

pub(crate) fn fresh(file: &Path) -> bool {
    fs::metadata(file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < DAY)
}

fn limited(input: impl Read, max: u64) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    input.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "The file is too large.");
    Ok(bytes)
}

pub(crate) fn read(file: &Path, max: u64) -> Result<Vec<u8>> {
    limited(File::open(file)?, max)
}

pub(crate) fn save(file: &Path, bytes: &[u8]) -> Result<()> {
    let folder = file.parent().context("Missing cache folder")?;
    fs::create_dir_all(folder)?;
    let mut temp = NamedTempFile::new_in(folder)?;
    temp.write_all(bytes)?;
    temp.persist(file)?;
    Ok(())
}

fn get(agent: &Agent, url: &str, max: u64) -> Result<Vec<u8>> {
    let response = agent
        .get(url)
        .config()
        .http_status_as_error(true)
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(120)))
        .build()
        .call()
        .with_context(|| format!("Couldn't get {url}."))?;
    limited(response.into_body().into_reader(), max)
}

/// The key file has already matched the expected SHA-256. gpgv needs the packet bytes.
fn dearmor(key: &[u8]) -> Result<Vec<u8>> {
    if key.first().is_some_and(|b| b & 0x80 != 0) {
        return Ok(key.to_vec());
    }
    let mut bytes = vec![];
    for block in std::str::from_utf8(key)?
        .split("-----BEGIN PGP PUBLIC KEY BLOCK-----")
        .skip(1)
    {
        let (body, _) = block
            .split_once("-----END PGP PUBLIC KEY BLOCK-----")
            .context("Incomplete signing key")?;
        let encoded = body
            .trim_start_matches(['\r', '\n'])
            .lines()
            .filter(|line| !line.contains(':') && !line.starts_with('='))
            .map(str::trim)
            .collect::<String>();
        base64::engine::general_purpose::STANDARD.decode_vec(encoded, &mut bytes)?;
    }
    ensure!(!bytes.is_empty(), "Missing signing key");
    Ok(bytes)
}

pub(crate) fn verify(key: &[u8], data: &[u8], detached: Option<&[u8]>) -> Result<Vec<u8>> {
    let tmp = tempfile::tempdir()?;
    let folder = tmp.path().canonicalize()?;
    fs::write(folder.join("trusted.gpg"), key)?;
    fs::write(folder.join("data"), data)?;
    let gpgv = "/run/current-system/sw/bin/gpgv";
    #[cfg(test)]
    let gpgv = std::env::var("DOMA_TEST_GPGV").unwrap_or_else(|_| gpgv.into());
    let mut cmd = Command::new(gpgv);
    cmd.env_clear()
        .current_dir(&folder)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .arg("--homedir")
        .arg(&folder)
        .arg("--keyring")
        .arg(folder.join("trusted.gpg"))
        .args(["--weak-digest", "SHA1", "--status-fd", "1"]);
    if let Some(sig) = detached {
        fs::write(folder.join("signature"), sig)?;
        cmd.args(["signature", "data"]);
    } else {
        // Do not let a detached signature or a binary OpenPGP message stand for an InRelease.
        ensure!(
            data.starts_with(b"-----BEGIN PGP SIGNED MESSAGE-----"),
            "Missing signed release"
        );
        cmd.args(["--output", "plain", "data"]);
    }
    let output = cmd
        .output()
        .context("Couldn't start gpgv to check the package list.")?;
    let status = String::from_utf8_lossy(&output.stdout);
    ensure!(
        output.status.success()
            && status.lines().any(|l| l.starts_with("[GNUPG:] VALIDSIG "))
            && !status.lines().any(|l| matches!(
                l.split_whitespace().nth(1),
                Some("EXPKEYSIG" | "EXPSIG" | "REVKEYSIG" | "BADSIG" | "ERRSIG")
            )),
        "The signature on the package list couldn't be verified."
    );
    if detached.is_some() {
        Ok(data.to_vec())
    } else {
        read(&folder.join("plain"), NOTES)
    }
}

pub(crate) fn repos(agent: &Agent, folder: &Path) -> Result<Vec<Repo>> {
    let path = folder.join("index.yaml");
    let signature = folder.join("index.yaml.asc");
    let checked = |body: &[u8], sig: &[u8]| -> Result<Vec<Repo>> {
        verify(include_bytes!("../data/extrepo.gpg"), body, Some(sig))?;
        Ok(directory(std::str::from_utf8(body)?))
    };
    if fresh(&path)
        && let (Ok(list), Ok(sig)) = (read(&path, NOTES), read(&signature, NOTES))
        && let Ok(entries) = checked(&list, &sig)
    {
        return Ok(entries);
    }
    let body = get(agent, &format!("{DIRECTORY}index.yaml"), NOTES)?;
    let sig = get(agent, &format!("{DIRECTORY}index.yaml.asc"), NOTES)?;
    let entries = checked(&body, &sig)?;
    save(&signature, &sig)?;
    save(&path, &body)?;
    Ok(entries)
}

/// Read the public directory only for displaying search results already on disk.
pub(crate) fn listed(folder: &Path) -> Vec<Repo> {
    read(&folder.join("index.yaml"), NOTES)
        .ok()
        .and_then(|s| String::from_utf8(s).ok())
        .map(|text| directory(&text))
        .unwrap_or_default()
}

fn public_key(agent: &Agent, repo: &Repo, folder: &Path) -> Result<Vec<u8>> {
    match &repo.key {
        Key::Debian => Ok(include_bytes!("../data/debian.gpg").to_vec()),
        Key::Security => Ok(include_bytes!("../data/security.gpg").to_vec()),
        Key::Publisher { url, hash } => {
            let path = folder.join("key");
            if let Ok(key) = read(&path, NOTES)
                && sha(&key) == *hash
            {
                return dearmor(&key);
            }
            let key = get(agent, url, NOTES)?;
            ensure!(
                sha(&key) == *hash,
                "The signing key for {} has changed.",
                repo.label
            );
            let decoded = dearmor(&key)?;
            save(&path, &key)?;
            Ok(decoded)
        }
    }
}

fn date(value: &str) -> Result<SystemTime> {
    let (date, zone) = value.trim().rsplit_once(' ').context("Missing time zone")?;
    ensure!(matches!(zone, "UTC" | "GMT" | "+0000"), "Missing UTC date");
    httpdate::parse_http_date(&format!("{date} GMT")).context("Incorrect release date")
}

fn validate(plain: &[u8], repo: &Repo, now: SystemTime) -> Result<String> {
    let text = std::str::from_utf8(plain)?;
    let field = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key))
            .map(str::trim)
    };
    ensure!(
        field("Suite:") == Some(&repo.suite) || field("Codename:") == Some(&repo.suite),
        "The signed list is for another release."
    );
    if let Some(until) = field("Valid-Until:") {
        ensure!(date(until)? >= now, "The signed package list has expired.");
    }
    let issued = date(field("Date:").context("Missing release date")?)?;
    ensure!(
        issued <= now + Duration::from_secs(600),
        "The package list is from the future."
    );
    Ok(text.to_owned())
}
fn release(agent: &Agent, repo: &Repo, folder: &Path) -> Result<String> {
    let key = public_key(agent, repo, folder)?;
    let check = |data: &[u8], sig: Option<&[u8]>| {
        validate(&verify(&key, data, sig)?, repo, SystemTime::now())
    };
    let path = folder.join("InRelease");
    let release = folder.join("Release");
    let signature = folder.join("Release.gpg");
    if fresh(&path)
        && let Ok(bytes) = read(&path, NOTES)
        && let Ok(text) = check(&bytes, None)
    {
        return Ok(text);
    }
    if fresh(&release)
        && let (Ok(data), Ok(sig)) = (read(&release, NOTES), read(&signature, NOTES))
        && let Ok(text) = check(&data, Some(&sig))
    {
        return Ok(text);
    }
    // Some publishers, including Anthropic, sign the binary Release file and
    // publish that signature separately. Never use their unsigned Release directly.
    if matches!(repo.key, Key::Publisher { .. })
        && let Ok(sig) = get(agent, &format!("{}Release.gpg", repo.distribution()), NOTES)
    {
        let data = get(agent, &format!("{}Release", repo.distribution()), NOTES)?;
        let plain = check(&data, Some(&sig))?;
        save(&signature, &sig)?;
        save(&release, &data)?;
        return Ok(plain);
    }
    let data = get(agent, &format!("{}InRelease", repo.distribution()), NOTES)?;
    let plain = check(&data, None)?;
    save(&path, &data)?;
    Ok(plain)
}

fn entry<'a>(release: &'a str, name: &str) -> Option<(&'a str, u64)> {
    release
        .lines()
        .skip_while(|l| *l != "SHA256:")
        .skip(1)
        .take_while(|l| l.starts_with([' ', '\t']))
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            let hash = fields.next()?;
            let size = fields.next()?.parse::<u64>().ok()?;
            (fields.next()? == name && fields.next().is_none() && digest(hash) && size <= LIST)
                .then_some((hash, size))
        })
}

fn contents(packed: &[u8], suffix: &str, hash: &str, size: u64) -> Result<String> {
    ensure!(
        packed.len() as u64 == size && sha(packed) == hash,
        "The package list failed its checksum."
    );
    let bytes = match suffix {
        ".gz" => limited(GzDecoder::new(packed), LIST)?,
        ".xz" => limited(XzReader::new_mem_limit(packed, true, 128 << 10), LIST)?,
        _ => packed.to_vec(),
    };
    Ok(String::from_utf8(bytes)?)
}

pub(crate) fn index(agent: &Agent, root: &Path, repo: &Repo, desktop: bool) -> Result<String> {
    let folder = root.join(repo.identity());
    let release = release(agent, repo, &folder)?;
    let (name, cache) = if desktop {
        (
            format!("{}/dep11/Components-{ARCH}.yml", repo.component),
            "desktop",
        )
    } else {
        (
            format!("{}/binary-{ARCH}/Packages", repo.component),
            "packages",
        )
    };
    let path = folder.join(cache);
    for suffix in [".gz", ".xz", ""] {
        let filename = format!("{name}{suffix}");
        let Some((hash, size)) = entry(&release, &filename) else {
            continue;
        };
        if let Ok(bytes) = read(&path, size)
            && let Ok(text) = contents(&bytes, suffix, hash, size)
        {
            return Ok(text);
        }
        let bytes = get(agent, &format!("{}{filename}", repo.distribution()), size)?;
        let text = contents(&bytes, suffix, hash, size)?;
        save(&path, &bytes)?;
        return Ok(text);
    }
    bail!("{} doesn't have a signed list of {name}.", repo.label)
}

/// Recheck a publisher's installed main archive, entirely offline. The
/// launcher supplies the exact catalog identity and a new private folder.
/// Every byte that `open` returns may be under another program's control.
/// No saved search result or installer receipt can select a package.
pub fn installed(
    id: &str,
    package: &str,
    version: &str,
    into: &Path,
    mut open: impl FnMut(&Path) -> std::io::Result<File>,
) -> Result<crate::Deb> {
    ensure!(crate::part(package) && !package.starts_with('-'));
    let cache = cache(Path::new(""));
    let mut bytes = |path: &Path, max| limited(open(&cache.join(path))?, max);
    let directory_list = bytes(Path::new("index.yaml"), NOTES)?;
    let signature = bytes(Path::new("index.yaml.asc"), NOTES)?;
    verify(
        include_bytes!("../data/extrepo.gpg"),
        &directory_list,
        Some(&signature),
    )?;
    let repo = directory(std::str::from_utf8(&directory_list)?)
        .into_iter()
        .find(|repo| repo.app_id(package) == id)
        .context("No signed publisher for this app.")?;
    let Key::Publisher { hash, .. } = &repo.key else {
        bail!("Missing publisher key.");
    };
    let folder = PathBuf::from(repo.identity());
    let key = bytes(&folder.join("key"), NOTES)?;
    ensure!(sha(&key) == *hash, "The publisher key has changed.");
    // Only the detached, expiring lists used for this launch experiment.
    let release = bytes(&folder.join("Release"), NOTES)?;
    let signature = bytes(&folder.join("Release.gpg"), NOTES)?;
    let plain = verify(&dearmor(&key)?, &release, Some(&signature))?;
    let text = validate(&plain, &repo, SystemTime::now())?;
    ensure!(text.lines().any(|line| line.starts_with("Valid-Until:")));
    let name = format!("{}/binary-{ARCH}/Packages", repo.component);
    let (suffix, (hash, size)) = [".gz", ".xz", ""]
        .into_iter()
        .find_map(|suffix| entry(&text, &format!("{name}{suffix}")).map(|item| (suffix, item)))
        .context("Missing signed package list.")?;
    let packed = bytes(&folder.join("packages"), size)?;
    let mut list = crate::packages::Archive::new();
    crate::packages::include(&mut list, &repo, &contents(&packed, suffix, hash, size)?);
    let selected = list
        .get(package)
        .filter(|p| p.version == version)
        .context("This version is no longer listed.")?;
    let original = Path::new(".local/share/doma/downloads")
        .join(
            id.strip_prefix("download.")
                .context("Missing download ID.")?,
        )
        .join("original/0.deb");
    crate::fetch::stage(selected, into, open(&original)?, |_| Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_download_records_are_not_package_provenance() {
        let root = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        let cache = cache(root.path());
        fs::create_dir_all(&cache).unwrap();
        for name in ["apps.json", "index.yaml", "index.yaml.asc"] {
            fs::write(cache.join(name), b"owner-supplied").unwrap();
        }
        let id = "download.debian.0123456789abcdef0123456789abcdef";
        assert!(
            installed(id, "example", "1", out.path(), |name| {
                File::open(root.path().join(name))
            })
            .is_err()
        );
        assert_eq!(fs::read_dir(out.path()).unwrap().count(), 0);
    }

    #[test]
    fn release_binds_the_suite_expiry_and_exact_index_hash() {
        let data = b"Suite: stable\nCodename: trixie\nDate: Wed, 10 Dec 2025 12:00:00 UTC\nValid-Until: Fri, 12 Dec 2025 12:00:00 +0000\n";
        let now = date("Thu, 11 Dec 2025 12:00:00 GMT").unwrap();
        assert!(validate(data, &Repo::debian(), now).is_ok());
        assert!(validate(data, &Repo::security(), now).is_err());
        assert!(validate(data, &Repo::debian(), now + DAY * 2).is_err());
        let hash = sha(b"hi");
        let signed =
            format!("SHA256:\n {hash} 2 main/binary-amd64/Packages\nSHA512:\n {hash} 2 bad\n");
        assert_eq!(
            entry(&signed, "main/binary-amd64/Packages"),
            Some((hash.as_str(), 2))
        );
        assert_eq!(entry(&signed, "bad"), None);
        assert!(contents(b"no", "", &hash, 2).is_err());
        assert!(contents(b"hi", "", &hash, 1).is_err());
        assert_eq!(contents(b"hi", "", &hash, 2).unwrap(), "hi");
    }
}
