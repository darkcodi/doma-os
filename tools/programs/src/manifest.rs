use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Deserializer, Serialize, de};
use std::{collections::BTreeMap, fmt, fs::File, io::Read, path::Path, process::Command};

pub(crate) const LIMIT: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    pub version: String,
    pub system: String,
    #[serde(
        default,
        skip_serializing_if = "String::is_empty",
        deserialize_with = "nonempty"
    )]
    pub base: String,
    #[serde(
        default,
        skip_serializing_if = "String::is_empty",
        deserialize_with = "nonempty"
    )]
    pub base_nar_hash: String,
    pub source: String,
    #[serde(deserialize_with = "unique")]
    pub programs: BTreeMap<String, Program>,
}

fn nonempty<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let value = String::deserialize(deserializer)?;
    if value.is_empty() {
        return Err(de::Error::custom("empty base field"));
    }
    Ok(value)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Program {
    pub bucket: String,
    pub archive: String,
    pub sha256: String,
    pub file_size: u64,
    pub binary_sha256: String,
    pub unpacked_size: u64,
}

// serde checks duplicate fields on structs but would silently overwrite entries in a map.
fn unique<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, Program>, D::Error> {
    struct Names;
    impl<'de> de::Visitor<'de> for Names {
        type Value = BTreeMap<String, Program>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a map of programs")
        }
        fn visit_map<M: de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut programs = BTreeMap::new();
            while let Some((name, program)) = map.next_entry()? {
                if programs.insert(name, program).is_some() {
                    return Err(de::Error::custom("duplicate program"));
                }
            }
            Ok(programs)
        }
    }
    deserializer.deserialize_map(Names)
}

fn decimal(s: &str) -> bool {
    !s.is_empty() && (s == "0" || !s.starts_with('0')) && s.bytes().all(|b| b.is_ascii_digit())
}

fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(crate) fn check_bucket(s: &str) -> Result<()> {
    ensure!(
        s == "programs"
            || s.strip_prefix("programs-")
                .is_some_and(|n| decimal(n) && n != "0" && n != "1"),
        "invalid bucket {s}"
    );
    Ok(())
}

pub(crate) fn check_name(name: &str) -> Result<()> {
    ensure!(
        matches!(name, "doma-calculator" | "doma-mail"),
        "unsupported program {name}"
    );
    Ok(())
}

pub(crate) fn bytes(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(65537).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "manifest too large");
    Ok(bytes)
}

impl Manifest {
    pub fn read(path: &Path) -> Result<Self> {
        Self::parse(&bytes(path)?)
    }

    pub(crate) fn parse(bytes: &[u8]) -> Result<Self> {
        let manifest: Self = serde_json::from_slice(bytes)?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub(crate) fn check_identity(&self) -> Result<()> {
        ensure!(
            matches!(self.format, 1 | 2) && self.system == "x86_64-linux",
            "unknown archive format or system"
        );
        ensure!(
            self.version.split('.').count() == 3 && self.version.split('.').all(decimal),
            "invalid version"
        );
        ensure!(hex(&self.source, 40), "invalid source commit");
        Ok(())
    }

    pub(crate) fn validate(&self) -> Result<()> {
        self.check_records()?;
        if self.format == 2 {
            let mut expected = crate::linux(&self.version);
            expected.insert(crate::EFI);
            ensure!(
                expected
                    .into_iter()
                    .eq(self.programs.keys().map(String::as_str)),
                "the program list does not match this system"
            );
        }
        Ok(())
    }

    // An older system can have a different program list. Never ask an old
    // manifest which programs the current system should build or install.
    pub(crate) fn history(path: &Path) -> Result<Self> {
        let old: Self = serde_json::from_slice(&bytes(path)?)?;
        old.check_records()?;
        Ok(old)
    }

    fn check_records(&self) -> Result<()> {
        self.check_identity()?;
        if self.format == 1 {
            ensure!(hex(&self.base, 40), "invalid base commit");
            ensure!(
                self.base_nar_hash
                    .strip_prefix("sha256-")
                    .is_some_and(|text| STANDARD.decode(text).is_ok_and(|hash| hash.len() == 32)),
                "invalid base source hash"
            );
        } else {
            ensure!(
                self.base.is_empty() && self.base_nar_hash.is_empty(),
                "unexpected base"
            );
            ensure!(
                self.programs.contains_key(crate::EFI),
                "missing firmware pin"
            );
        }
        for (name, p) in &self.programs {
            if self.format == 1 {
                check_name(name)?;
            } else {
                ensure!(
                    // Docker, Git and `sudo` choose how some of them begin.
                    name == crate::EFI
                        || name == crate::recipe::LIBRARY
                        || name.split('-').any(|part| part == "doma")
                            && name.split('-').all(|part| {
                                !part.is_empty()
                                    && part
                                        .bytes()
                                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                            }),
                    "invalid program name"
                );
            }
            check_bucket(&p.bucket)?;
            ensure!(
                hex(&p.sha256, 64) && hex(&p.binary_sha256, 64),
                "invalid SHA-256 for {name}"
            );
            ensure!(
                p.archive == format!("{name}-{}.tar.zst", p.sha256),
                "wrong archive name for {name}"
            );
            ensure!(
                (1..=LIMIT).contains(&p.file_size) && (1..=LIMIT).contains(&p.unpacked_size),
                "invalid size for {name}"
            );
        }
        Ok(())
    }

    /// The checked commit may add the pin and release notes after packing.
    /// It must still contain the exact sources used for the binaries.
    pub fn check_source(&self, repo: &Path, target: &str) -> Result<()> {
        ensure!(hex(target, 40) && hex(&self.source, 40), "invalid commit");
        let git = || {
            let mut cmd = Command::new("git");
            cmd.current_dir(repo);
            cmd
        };
        ensure!(
            git()
                .args(["merge-base", "--is-ancestor", &self.source, target])
                .status()?
                .success(),
            "{} must be an ancestor of {target}. Fetch the full history if this copy is shallow.",
            self.source
        );
        // A complete pin retires the old cache list. Allow only its removal,
        // leaving the legacy app-patch rules unchanged.
        if self.format == 2 {
            let legacy = git()
                .args(["ls-tree", target, "--", "nix/programs.json"])
                .output()?;
            ensure!(
                legacy.status.success() && legacy.stdout.is_empty(),
                "remove nix/programs.json when committing the complete pin"
            );
        }
        ensure!(
            git()
                .args([
                    "diff",
                    "--quiet",
                    "--no-ext-diff",
                    &self.source,
                    target,
                    "--"
                ])
                .args((self.format == 2).then_some(":(top,exclude,literal)nix/programs.json"))
                .args(
                    crate::METADATA
                        .lines()
                        .map(|path| format!(":(top,exclude,literal){path}"))
                )
                .status()?
                .success(),
            "sources changed after packing. Prepare the archives again."
        );
        Ok(())
    }

    pub(crate) fn previous(&self, path: Option<&Path>) -> Result<BTreeMap<String, Program>> {
        let Some(path) = path else {
            return Ok(BTreeMap::new());
        };
        let previous = Self::history(path)?;
        ensure!(
            self.format == 2
                || self.base == previous.base && self.base_nar_hash == previous.base_nar_hash,
            "previous manifest belongs to a different base"
        );
        Ok(previous.programs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn checks_every_identifier_and_size() {
        let hash = "a".repeat(64);
        let program = json!({
            "bucket": "programs-10", "sha256": hash, "binarySha256": hash,
            "archive": format!("doma-calculator-{hash}.tar.zst"), "fileSize": 3, "unpackedSize": LIMIT
        });
        let manifest = json!({
            "format": 1, "base": "b".repeat(40), "source": "c".repeat(40), "baseNarHash": format!("sha256-{}", STANDARD.encode([1;32])),
            "version": "0.2.7", "system": "x86_64-linux", "programs": { "doma-calculator": program }
        });
        let check = |m: &serde_json::Value| Manifest::parse(m.to_string().as_bytes()).is_ok();
        assert!(check(&manifest));
        for (field, invalid) in [
            ("format", json!(2)),
            ("version", json!("0.02.7")),
            ("base", json!("x".repeat(40))),
            ("source", json!("A".repeat(40))),
            ("system", json!("aarch64-linux")),
            ("baseNarHash", json!("sha256-1234")),
            ("programs", json!({"doma-activation-helper": program})),
            ("extra", json!(1)),
        ] {
            let mut altered = manifest.clone();
            altered[field] = invalid;
            assert!(!check(&altered), "{field}");
        }
        for (field, invalid) in [
            ("bucket", json!("programs-1")),
            ("bucket", json!("programs-02")),
            ("bucket", json!("programs/..")),
            ("archive", json!("../x")),
            ("sha256", json!("A".repeat(64))),
            ("binarySha256", json!("x")),
            ("fileSize", json!(0)),
            ("unpackedSize", json!(LIMIT + 1)),
            ("url", json!("file:///x")),
        ] {
            let mut altered = manifest.clone();
            altered["programs"]["doma-calculator"][field] = invalid;
            assert!(!check(&altered), "{field}");
        }
        let twice = manifest.to_string().replace(
            "\"doma-calculator\":",
            &format!("\"doma-calculator\":{program},\"doma-calculator\":"),
        );
        assert!(Manifest::parse(twice.as_bytes()).is_err());
    }
}
