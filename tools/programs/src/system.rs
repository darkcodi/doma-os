//! A complete system pin. The installer launcher belongs only to releases
//! that actually ship an installer. The boot menu targets firmware separately.
use crate::{Manifest, archive, finish, manifest, recipe};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::Command,
};

pub const EFI: &str = "doma-boot-menu.efi";

pub fn linux(version: &str) -> BTreeSet<&'static str> {
    let mut names: BTreeSet<_> = recipe::PROGRAMS.iter().copied().collect();
    if version.ends_with(".0") {
        names.insert("doma-try");
    }
    names
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Firmware {
    source: String,
    sha256: String,
}

pub struct System<'a> {
    pub version: &'a str,
    pub source: &'a str,
    pub bucket: &'a str,
    pub previous: Option<&'a Path>,
    pub firmware: Option<&'a Path>,
    pub bin: &'a Path,
    pub out: &'a Path,
}

impl System<'_> {
    fn pin(&self) -> Result<Manifest> {
        manifest::check_bucket(self.bucket)?;
        let pin = Manifest {
            format: 2,
            system: "x86_64-linux".into(),
            version: self.version.into(),
            source: self.source.into(),
            base: String::new(),
            base_nar_hash: String::new(),
            programs: BTreeMap::new(),
        };
        pin.check_identity()?;
        Ok(pin)
    }

    // The SHA of a supplied PE file comes from the firmware job. A carried
    // entry must instead be traceable to the exact same firmware inputs.
    fn firmware_hash(&self) -> Result<Option<String>> {
        if let Some(dir) = self.firmware {
            let bytes = manifest::bytes(&dir.join("firmware.json"))?;
            let firmware: Firmware = serde_json::from_slice(&bytes)?;
            ensure!(
                firmware.source == self.source,
                "firmware belongs to another source"
            );
            return Ok(Some(firmware.sha256));
        }
        let previous = Manifest::history(self.previous.context("the first build needs firmware")?)?;
        ensure!(
            previous.format == 2,
            "the first complete pin needs firmware"
        );
        ensure!(
            Command::new("git")
                .args(["merge-base", "--is-ancestor", &previous.source, self.source])
                .status()?
                .success()
                && Command::new("git")
                    .args([
                        "diff",
                        "--quiet",
                        "--no-ext-diff",
                        &previous.source,
                        self.source,
                        "--",
                        "Cargo.toml",
                        "Cargo.lock",
                        "rust-toolchain.toml",
                        "crates/boot-menu",
                        "crates/splash",
                        "crates/look/assets"
                    ])
                    .status()?
                    .success(),
            "firmware inputs changed or history is missing. Supply a fresh firmware build."
        );
        Ok(None)
    }

    pub fn preflight(&self) -> Result<()> {
        self.pin()?.previous(self.previous)?;
        if let (Some(dir), Some(hash)) = (self.firmware, self.firmware_hash()?) {
            archive::check_firmware(&dir.join(EFI), &hash)?;
        }
        Ok(())
    }
}

pub fn pack_system(args: &System<'_>) -> Result<Manifest> {
    let mut pin = args.pin()?;
    let before = pin.previous(args.previous)?;
    ensure!(!args.out.try_exists()?, "output already exists");
    let stage = tempfile::tempdir_in(args.out.parent().context("missing output parent")?)?;
    let firmware_hash = args.firmware_hash()?;
    for name in [EFI].into_iter().chain(linux(args.version)) {
        let old = before.get(name);
        let record = if name == EFI && args.firmware.is_none() {
            old.context("missing firmware in previous list")?.clone()
        } else {
            let dir = if name == EFI {
                args.firmware.unwrap()
            } else {
                args.bin
            };
            archive::system(
                name,
                &dir.join(name),
                firmware_hash.as_deref(),
                old,
                args.bucket,
                stage.path(),
            )
            .with_context(|| format!("packing {name}"))?
        };
        pin.programs.insert(name.to_owned(), record);
    }
    pin.validate()?;
    finish(stage, args.out, &pin)?;
    Ok(pin)
}
