//! Step 3: what the disk will look like, as data. It is shown first, and exactly this is handed to disko afterwards.
//!
//! ```text
//! GPT
//! ├─ Start   1 GiB   FAT     /boot
//! └─ Doma    rest    LUKS2 "doma" (or nothing, if the owner turned that off)
//!                    └─ Btrfs
//!                       ├─ root         /             replaced at every boot
//!                       ├─ nix          /nix
//!                       ├─ persistent   /persistent
//!                       └─ old-roots                  the roots of earlier boots
//! ```
//!
//! **The IDs are part of the plan.** disko would draw random ones, and the system names its disk by them. Because they are
//! known before the disk exists, the whole system can be built while the disk is still untouched.

use crate::disks::{Disk, Part};
use crate::error::{Error, Result};
use crate::words::size;
use serde_json::{Value, json};

/// The partition with the kernels and the boot menu.
pub const BOOT_BYTES: u64 = 1 << 30;
/// The name of the opened disk: `/dev/mapper/doma`.
pub const MAPPER: &str = "doma";

/// One subvolume of the file system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subvolume {
    pub name: &'static str,
    /// Where it is mounted during the installation, and later.
    pub at: Option<&'static str>,
}

pub const SUBVOLUMES: [Subvolume; 4] = [
    Subvolume {
        name: "root",
        at: Some("/"),
    },
    Subvolume {
        name: "nix",
        at: Some("/nix"),
    },
    Subvolume {
        name: "persistent",
        at: Some("/persistent"),
    },
    // A subvolume and not a folder, because Btrfs mounts nothing else by name. Only the installed system mounts it.
    Subvolume {
        name: "old-roots",
        at: None,
    },
];

const MOUNT_OPTIONS: [&str; 2] = ["noatime", "compress=zstd:1"];

/// Names for everything on the new disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ids {
    boot_partition: String,
    main_partition: String,
    /// FAT has room for eight digits only.
    boot: String,
    encryption: String,
    btrfs: String,
}

impl Ids {
    /// New ones, which no other disk has.
    pub fn draw() -> Result<Ids> {
        let boot = random::<4>()?;
        Ok(Ids {
            boot_partition: uuid()?,
            main_partition: uuid()?,
            boot: hex::encode_upper(boot),
            encryption: uuid()?,
            btrfs: uuid()?,
        })
    }
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    let mut filled = 0;
    while filled < N {
        filled +=
            rustix::rand::getrandom(&mut bytes[filled..], rustix::rand::GetRandomFlags::empty())
                .map_err(|error| {
                    Error::other(format!("The kernel gives no random numbers: {error}."))
                })?;
    }
    Ok(bytes)
}

/// A random UUID, version 4.
fn uuid() -> Result<String> {
    let mut bytes = random::<16>()?;
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let text = hex::encode(bytes);
    Ok([
        &text[..8],
        &text[8..12],
        &text[12..16],
        &text[16..20],
        &text[20..],
    ]
    .join("-"))
}

/// What will be on the disk. Making one changes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The disk as it was shown. If it isn't that one any more, nothing is written.
    pub disk: Disk,
    pub encrypted: bool,
    ids: Ids,
}

impl Plan {
    /// `needed` is what has to fit: the system and the files that come along.
    pub fn new(disk: &Disk, encrypted: bool, needed: u64, ids: Ids) -> Result<Plan> {
        if let Some(why) = &disk.refused {
            return Err(Error::refused(
                format!("Doma can't go to {}. {why}.", disk.model),
                "Choose another disk.",
            ));
        }
        // Btrfs keeps some room for itself, and a full disk is no fun to begin with.
        let wanted = needed
            .saturating_add(needed / 10)
            .saturating_add(BOOT_BYTES + 5_000_000_000);
        if disk.bytes < wanted {
            return Err(Error::refused(
                format!(
                    "{} is too small. The system and your files need {}, and it has {}.",
                    disk.model,
                    size(wanted),
                    size(disk.bytes)
                ),
                "Choose a larger disk, or leave files out.",
            ));
        }
        Ok(Plan {
            disk: disk.clone(),
            encrypted,
            ids,
        })
    }

    /// The new disk, for the screen.
    pub fn parts(&self) -> Vec<Part> {
        let detail = match self.encrypted {
            true => "Encrypted. Doma, your apps and your files",
            false => "Doma, your apps and your files",
        };
        vec![
            Part {
                name: "Start".into(),
                bytes: BOOT_BYTES,
                detail: "Kernels and the boot menu".into(),
                free: false,
            },
            Part {
                name: "Doma".into(),
                bytes: self.disk.bytes.saturating_sub(BOOT_BYTES),
                detail: detail.into(),
                free: false,
            },
        ]
    }

    /// The layout as disko reads it, below `disko.devices`. `key` is the file with the passphrase. It has to agree with
    /// what the system mounts, in `nix/disk.nix`.
    ///
    /// The passphrase is a key file and not a `passwordFile`. disko would send that one through `echo`, which swallows a
    /// passphrase such as `-n`.
    pub(crate) fn layout(&self, key: Option<&str>) -> Value {
        let subvolumes: serde_json::Map<String, Value> = SUBVOLUMES
            .iter()
            .map(|subvolume| {
                let settings = match subvolume.at {
                    Some(at) => json!({"mountpoint": at, "mountOptions": MOUNT_OPTIONS}),
                    None => json!({}),
                };
                (subvolume.name.to_owned(), settings)
            })
            .collect();
        let btrfs = json!({
            "type": "btrfs",
            "extraArgs": ["--force", "--label", "doma", "--uuid", self.ids.btrfs],
            "subvolumes": subvolumes,
        });
        let main = match (self.encrypted, key) {
            (true, key) => json!({
                "type": "luks",
                "name": MAPPER,
                "extraFormatArgs": ["--type", "luks2", "--uuid", self.ids.encryption],
                // An SSD may know which parts of the disk are empty. It lives longer that way.
                "settings": {"keyFile": key, "allowDiscards": true},
                "content": btrfs,
            }),
            (false, _) => btrfs,
        };
        json!({"disk": {"doma": {
            "type": "disk",
            "device": self.disk.identity.exact_path(),
            "content": {"type": "gpt", "partitions": {
                "boot": {
                    "priority": 1,
                    "size": format!("{}M", BOOT_BYTES >> 20),
                    "type": "EF00",
                    "uuid": self.ids.boot_partition,
                    "content": {
                        "type": "filesystem",
                        "format": "vfat",
                        "extraArgs": ["-F", "32", "-n", "DOMA", "-i", self.ids.boot],
                        "mountpoint": "/boot",
                        "mountOptions": ["umask=0077"],
                    },
                },
                "main": {
                    "priority": 2,
                    "size": "100%",
                    "uuid": self.ids.main_partition,
                    "content": main,
                },
            }},
        }}})
    }

    /// The disk for `hardware.toml`.
    pub fn hardware(&self) -> doma_profile::Disk {
        let main = if self.encrypted {
            &self.ids.encryption
        } else {
            &self.ids.btrfs
        };
        let (first, second) = self.ids.boot.split_at(4);
        doma_profile::Disk {
            device: format!("/dev/disk/by-uuid/{main}"),
            encrypted: self.encrypted,
            boot: Some(format!("/dev/disk/by-uuid/{first}-{second}")),
        }
    }

    /// The device with the Btrfs file system.
    pub(crate) fn file_system(&self) -> String {
        match self.encrypted {
            true => format!("/dev/mapper/{MAPPER}"),
            false => format!("/dev/disk/by-uuid/{}", self.ids.btrfs),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disks::{Identity, Refusal};

    fn disk(bytes: u64) -> Disk {
        let model = "Samsung SSD 980".to_owned();
        Disk {
            id: "/dev/disk/by-id/nvme-Samsung_SSD_980_S1".into(),
            model: model.clone(),
            bytes,
            parts: Vec::new(),
            refused: None,
            removable: false,
            identity: Identity {
                name: "nvme0n1".into(),
                number: (259, 0),
                sequence: 7,
                bytes,
                model,
                serial: Some("S1".into()),
            },
        }
    }

    const TB: u64 = 1_000_204_886_016;

    #[test]
    fn what_is_shown_is_what_disko_gets() {
        let plan = Plan::new(&disk(TB), true, 20_000_000_000, Ids::draw().unwrap()).unwrap();
        let parts = plan.parts();
        assert_eq!(parts.iter().map(|part| part.bytes).sum::<u64>(), TB);
        assert_eq!(parts[1].detail, "Encrypted. Doma, your apps and your files");

        let layout = plan.layout(Some("/run/x/passphrase"));
        let disk = &layout["disk"]["doma"];
        // Never a name that could belong to another disk a moment later.
        assert_eq!(disk["device"], "/dev/disk/by-diskseq/7");
        let partitions = &disk["content"]["partitions"];
        assert_eq!(partitions.as_object().unwrap().len(), parts.len());
        assert_eq!(partitions["boot"]["size"], "1024M");
        assert_eq!(partitions["boot"]["content"]["mountpoint"], "/boot");
        let luks = &partitions["main"]["content"];
        assert_eq!(
            (&luks["type"], &luks["name"]),
            (&json!("luks"), &json!("doma"))
        );
        assert_eq!(luks["settings"]["keyFile"], "/run/x/passphrase");
        let subvolumes = &luks["content"]["subvolumes"];
        assert_eq!(subvolumes["root"]["mountpoint"], "/");
        assert_eq!(subvolumes["nix"]["mountpoint"], "/nix");
        assert_eq!(subvolumes["persistent"]["mountpoint"], "/persistent");
        assert_eq!(subvolumes["old-roots"], json!({}));

        // The system finds the disk by the IDs that disko writes.
        let hardware = plan.hardware();
        let args = luks["extraFormatArgs"].as_array().unwrap();
        assert_eq!(
            hardware.device,
            format!(
                "/dev/disk/by-uuid/{}",
                args.last().unwrap().as_str().unwrap()
            )
        );
        let fat = partitions["boot"]["content"]["extraArgs"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        assert_eq!(
            hardware.boot.unwrap().replace('-', ""),
            format!("/dev/disk/by-uuid/{}", fat.as_str().unwrap()).replace('-', "")
        );
    }

    #[test]
    fn without_encryption_there_is_no_key_anywhere() {
        let plan = Plan::new(&disk(TB), false, 0, Ids::draw().unwrap()).unwrap();
        let layout = plan.layout(None);
        assert_eq!(
            layout["disk"]["doma"]["content"]["partitions"]["main"]["content"]["type"],
            "btrfs"
        );
        assert!(!layout.to_string().contains("luks"));
        assert!(!plan.hardware().encrypted);
        assert_eq!(plan.file_system(), plan.hardware().device);
    }

    #[test]
    fn a_disk_that_was_refused_or_is_too_small_gets_no_plan() {
        let refused = Disk {
            refused: Some(Refusal::StartedFromIt),
            ..disk(TB)
        };
        let error = Plan::new(&refused, true, 0, Ids::draw().unwrap()).unwrap_err();
        assert_eq!(
            error.message,
            "Doma can't go to Samsung SSD 980. Doma runs from this drive."
        );
        let error = Plan::new(
            &disk(64_000_000_000),
            true,
            60_000_000_000,
            Ids::draw().unwrap(),
        )
        .unwrap_err();
        assert!(
            error.message.contains("need 72 GB, and it has 64 GB"),
            "{error}"
        );
        assert!(Plan::new(&disk(TB), true, u64::MAX, Ids::draw().unwrap()).is_err());
    }

    #[test]
    fn ids_have_the_form_that_the_tools_expect() {
        let (one, two) = (Ids::draw().unwrap(), Ids::draw().unwrap());
        assert_ne!(one, two);
        assert_eq!(one.boot.len(), 8);
        for id in [&one.btrfs, &one.encryption, &one.main_partition] {
            let lengths: Vec<usize> = id.split('-').map(str::len).collect();
            assert_eq!(lengths, [8, 4, 4, 4, 12], "{id}");
            assert_eq!(id.as_bytes()[14], b'4');
        }
    }
}
