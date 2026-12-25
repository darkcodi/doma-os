//! A computer that exists only in a temporary folder: a made-up `/sys`, files instead of disks, and small scripts instead
//! of the programs that write to them. The scripts note every call in `calls`.
#![allow(dead_code)]

use doma_installer::disks::{self, Disk};
use doma_installer::{Job, Places, Report};
use std::cell::Cell;
use std::fs;
use std::os::unix::fs::{FileExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

pub struct Computer {
    folder: tempfile::TempDir,
    pub places: Places,
    disks: Cell<u32>,
}

/// What every disk is full of, so that a single changed byte shows.
pub const PATTERN: u8 = 0xa5;

impl Computer {
    pub fn new() -> Computer {
        let folder = tempfile::tempdir().unwrap();
        // As the kernel writes paths, without links on the way.
        let root = folder.path().canonicalize().unwrap();
        let computer = Computer {
            places: Places::inside(&root),
            folder,
            disks: Cell::new(1),
        };
        for (path, text) in [
            (
                "sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c",
                "\x06\0\0\0\0",
            ),
            ("sys/class/dmi/id/sys_vendor", "LENOVO\n"),
            ("sys/class/dmi/id/product_name", "20F9CTO1WW\n"),
            ("sys/class/dmi/id/product_version", "ThinkPad T460s\n"),
            ("sys/class/block/.keep", ""),
            ("sys/block/.keep", ""),
            ("sys/dev/block/.keep", ""),
            (
                "proc/cpuinfo",
                "processor\t: 0\nvendor_id\t: GenuineIntel\nmodel name\t: Intel(R) Core(TM) i5-6300U CPU @ 2.40GHz\nflags\t\t: fpu vmx lm\n",
            ),
            (
                "proc/meminfo",
                "MemTotal:       12083180 kB\nMemFree: 1 kB\nMemAvailable:    9000000 kB\n",
            ),
            ("proc/swaps", "Filename Type Size Used Priority\n"),
            (
                "proc/self/mountinfo",
                "22 1 0:5 / /proc rw - proc proc rw\n",
            ),
            ("dev/disk/by-uuid/.keep", ""),
            ("dev/disk/by-diskseq/.keep", ""),
            ("dev/disk/by-id/.keep", ""),
            ("udev/.keep", ""),
            ("iso/.keep", ""),
            ("calls", ""),
        ] {
            computer.write(path, text);
        }
        computer.pci(
            "0000:00:02.0",
            "0x030000",
            "0x8086",
            "Skylake GT2 [HD Graphics 520]",
            Some("i915"),
        );
        computer.pci(
            "0000:00:14.0",
            "0x0c0330",
            "0x8086",
            "USB controller",
            Some("xhci_pci"),
        );
        computer.programs();
        computer
    }

    pub fn path(&self, inside: &str) -> PathBuf {
        self.root().join(inside)
    }

    pub fn root(&self) -> PathBuf {
        self.folder.path().canonicalize().unwrap()
    }

    pub fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        let path = self.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    pub fn calls(&self) -> Vec<String> {
        self.read("calls").lines().map(Into::into).collect()
    }

    pub fn pci(&self, slot: &str, class: &str, vendor: &str, name: &str, module: Option<&str>) {
        let folder = format!("sys/bus/pci/devices/{slot}");
        self.write(&format!("{folder}/class"), format!("{class}\n"));
        self.write(&format!("{folder}/vendor"), format!("{vendor}\n"));
        self.write(
            &format!("udev/+pci:{slot}"),
            format!("E:ID_MODEL_FROM_DATABASE={name}\n"),
        );
        if let Some(module) = module {
            fs::create_dir_all(self.path(&format!("sys/module/{module}"))).unwrap();
            fs::create_dir_all(self.path(&format!("{folder}/driver"))).unwrap();
            symlink(
                self.path(&format!("sys/module/{module}")),
                self.path(&format!("{folder}/driver/module")),
            )
            .unwrap();
        }
    }

    /// The file that stands for a disk.
    pub fn device(&self, name: &str) -> PathBuf {
        self.path("dev").join(name)
    }

    /// Connects a disk. The file is sparse, except for its first and last megabyte.
    pub fn disk(&self, name: &str, model: &str, bytes: u64) -> Disk {
        let number = self.disks.get();
        self.disks.set(number + 1);
        let file = fs::File::create(self.device(name)).unwrap();
        file.set_len(bytes).unwrap();
        let some = vec![PATTERN; (1 << 20).min(bytes as usize)];
        file.write_all_at(&some, 0).unwrap();
        file.write_all_at(&some, bytes - some.len() as u64).unwrap();

        let folder = format!("sys/block/{name}");
        let serial = format!("S{number}");
        self.write(&format!("{folder}/size"), format!("{}\n", bytes / 512));
        self.write(&format!("{folder}/dev"), format!("8:{}\n", number * 16));
        self.write(&format!("{folder}/diskseq"), format!("{number}\n"));
        self.write(&format!("{folder}/ro"), "0\n");
        self.write(&format!("{folder}/removable"), "0\n");
        self.write(&format!("{folder}/device/model"), format!("{model:<20}\n"));
        self.write(&format!("{folder}/device/serial"), format!("{serial}\n"));
        let id = format!("disk/by-id/ata-{}_{serial}", model.replace(' ', "_"));
        self.write(
            &format!("udev/b8:{}", number * 16),
            format!("S:disk/by-id/wwn-0x{number}\nS:{id}\n"),
        );
        symlink(self.device(name), self.path("dev").join(&id)).unwrap();
        symlink(
            self.device(name),
            self.path(&format!("dev/disk/by-diskseq/{number}")),
        )
        .unwrap();
        self.register(name, &folder, number * 16);
        self.find(name)
    }

    fn register(&self, name: &str, folder: &str, minor: u32) {
        symlink(
            self.path(folder),
            self.path(&format!("sys/class/block/{name}")),
        )
        .unwrap();
        symlink(
            self.path(folder),
            self.path(&format!("sys/dev/block/8:{minor}")),
        )
        .unwrap();
    }

    /// Adds a partition that was there before.
    pub fn partition(&self, disk: &str, at: u32, start: u64, bytes: u64, udev: &str) {
        let name = format!("{disk}{at}");
        let folder = format!("sys/block/{disk}/{name}");
        let minor = self.read(&format!("sys/block/{disk}/dev")).trim()[2..]
            .parse::<u32>()
            .unwrap()
            + at;
        self.write(&format!("{folder}/partition"), format!("{at}\n"));
        self.write(&format!("{folder}/start"), format!("{}\n", start / 512));
        self.write(&format!("{folder}/size"), format!("{}\n", bytes / 512));
        self.write(&format!("{folder}/dev"), format!("8:{minor}\n"));
        self.write(&format!("udev/b8:{minor}"), udev);
        self.write(&format!("dev/{name}"), "");
        self.register(&name, &folder, minor);
    }

    /// Something that the live system has opened on another device, such as a volume of a storage pool.
    pub fn open(&self, at: u32, name: &str, below: &[&str]) {
        let device = format!("dm-{at}");
        let folder = format!("sys/devices/{device}");
        self.write(&format!("{folder}/dm/name"), format!("{name}\n"));
        self.write(&format!("{folder}/dev"), format!("253:{at}\n"));
        for list in ["slaves", "holders"] {
            fs::create_dir_all(self.path(&folder).join(list)).unwrap();
        }
        for below in below {
            let real = self.path("sys/class/block").join(below).canonicalize();
            let real = real.unwrap();
            symlink(&real, self.path(&folder).join("slaves").join(below)).unwrap();
            fs::create_dir_all(real.join("holders")).unwrap();
            symlink(self.path(&folder), real.join("holders").join(&device)).unwrap();
        }
        for place in [
            format!("class/block/{device}"),
            format!("dev/block/253:{at}"),
        ] {
            symlink(self.path(&folder), self.path("sys").join(place)).unwrap();
        }
    }

    pub fn mount(&self, device: &str, at: &Path, kind: &str) {
        let number = match kind {
            "btrfs" => "0:45".to_owned(),
            _ => self
                .read(&format!("sys/class/block/{device}/dev"))
                .trim()
                .to_owned(),
        };
        let mut mounts = self.read("proc/self/mountinfo");
        mounts.push_str(&format!(
            "30 1 {number} / {} rw shared:1 - {kind} /dev/{device} rw\n",
            at.display()
        ));
        self.write("proc/self/mountinfo", mounts);
    }

    /// The USB drive that Doma was started from. `image` is what is at its beginning.
    pub fn started_from(&self, name: &str, image_bytes: u64, bytes: u64) -> Disk {
        self.disk(name, "SanDisk Extreme", bytes);
        self.write(&format!("sys/block/{name}/removable"), "1\n");
        let device = fs::File::options()
            .write(true)
            .open(self.device(name))
            .unwrap();
        let mut head = vec![0; 34 * 1024];
        head[32768..32774].copy_from_slice(b"\x01CD001");
        head[32768 + 80..32768 + 84].copy_from_slice(&((image_bytes / 2048) as u32).to_le_bytes());
        head[32768 + 128..32768 + 130].copy_from_slice(&2048u16.to_le_bytes());
        device.write_all_at(&head, 0).unwrap();
        self.mount(name, &self.places.drive.clone(), "iso9660");
        self.find(name)
    }

    pub fn find(&self, name: &str) -> Disk {
        disks::list(&self.places)
            .unwrap()
            .into_iter()
            .find(|disk| disk.identity.name == name)
            .unwrap()
    }

    /// A hash of the parts of a disk that were filled, its size, and the time of its last change.
    pub fn fingerprint(&self, name: &str) -> (Vec<u8>, u64, std::time::SystemTime) {
        let file = fs::File::open(self.device(name)).unwrap();
        let about = file.metadata().unwrap();
        let mut both = vec![0; 2 << 20];
        file.read_exact_at(&mut both[..1 << 20], 0).unwrap();
        file.read_exact_at(&mut both[1 << 20..], about.len() - (1 << 20))
            .unwrap();
        (both, about.len(), about.modified().unwrap())
    }

    fn program(&self, name: &str, script: &str) {
        let path = self.path("bin").join(name);
        let root = self.root();
        let head = format!(
            "#!/bin/sh\nroot='{}'\necho \"{name} $*\" >> \"$root/calls\"\n",
            root.display()
        );
        self.write(&format!("bin/{name}"), head + SHARED + script);
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn programs(&self) {
        for (name, script) in PROGRAMS {
            self.program(name, script);
        }
        // The real one, from wherever it is.
        for name in ["git", "ssh"] {
            let path = std::env::var_os("PATH").unwrap_or_default();
            if let Some(found) = std::env::split_paths(&path)
                .map(|folder| folder.join(name))
                .find(|p| p.is_file())
            {
                symlink(found, self.path("bin").join(name)).unwrap();
            }
        }
    }

    /// Lets a program fail from now on, with this message.
    pub fn fail(&self, name: &str, message: &str) {
        self.program(name, &format!("echo '{message}' >&2; exit 1\n"));
    }

    /// Brings a program back that failed.
    pub fn repair(&self, name: &str) {
        let (_, script) = PROGRAMS
            .iter()
            .find(|(program, _)| *program == name)
            .unwrap();
        self.program(name, script);
    }

    /// The new disk after the installation: `fs/root`, `fs/persistent` and so on.
    pub fn new_disk(&self, inside: &str) -> PathBuf {
        self.path("fs").join(inside)
    }
}

/// Stops itself as soon as it reports something like this.
pub fn stop_when(this: impl Fn(&Report) -> bool + Send + Sync + 'static) -> Job {
    let itself: Arc<OnceLock<Job>> = Arc::default();
    let known = itself.clone();
    let job = Job::new(move |report| {
        if this(&report)
            && let Some(job) = known.get()
        {
            job.stop();
        }
    });
    let _ = itself.set(job.clone());
    job
}

const SHARED: &str = r#"
unmounted() { # forgets a mount
  grep -vF " $1 " "$root/proc/self/mountinfo" > "$root/mounts.new"; cat "$root/mounts.new" > "$root/proc/self/mountinfo"
}
mounted() { echo "40 1 0:46 / $1 rw - $2 /dev/mapper/doma rw" >> "$root/proc/self/mountinfo"; }
for last; do :; done
"#;

/// Each does what the real one does, as far as the installer can tell.
const PROGRAMS: &[(&str, &str)] = &[
    (
        "disko",
        r#"
case "$*" in *--dry-run*) echo /nix/store/disko; exit 0;; esac
layout="${last%.nix}.json"
cp "$layout" "$root/layout.json"
seq=$(sed 's|.*by-diskseq/\([0-9]*\)".*|\1|' "$layout")
disk=$(readlink -f "$root/dev/disk/by-diskseq/$seq"); name=$(basename "$disk")
key=$(sed -n 's|.*"keyFile":"\([^"]*\)".*|\1|p' "$layout")
[ -n "$key" ] && cp "$key" "$root/used-key"
printf 'a new partition table' | dd of="$disk" conv=notrunc 2>/dev/null
major=$(cut -d: -f1 "$root/sys/block/$name/dev"); minor=$(cut -d: -f2 "$root/sys/block/$name/dev")
for n in 1 2; do
  part="$root/sys/block/$name/$name$n"; mkdir -p "$part"; echo $n > "$part/partition"
  echo "$major:$((minor + n))" > "$part/dev"; : > "$root/dev/$name$n"
  ln -sfn "$part" "$root/sys/class/block/$name$n"; ln -sfn "$part" "$root/sys/dev/block/$major:$((minor + n))"
done
echo "+ sgdisk --clear" >&2; echo "+ mkfs.btrfs /dev/mapper/doma" >&2
fat=$(sed 's|.*"-i","\(....\)\(....\)".*|\1-\2|' "$layout")
main=$(grep -o '"--uuid","[^"]*"' "$layout" | head -1 | cut -d'"' -f4)
ln -sfn "$root/dev/${name}1" "$root/dev/disk/by-uuid/$fat"; ln -sfn "$root/dev/${name}2" "$root/dev/disk/by-uuid/$main"
if [ -n "$key" ]; then
  dm="$root/sys/devices/dm-0"; mkdir -p "$dm/dm" "$dm/slaves"; echo doma > "$dm/dm/name"; echo 253:0 > "$dm/dev"
  ln -sfn "$root/sys/block/$name/${name}2" "$dm/slaves/${name}2"
  ln -sfn "$dm" "$root/sys/class/block/dm-0"; ln -sfn "$dm" "$root/sys/dev/block/253:0"
fi
rm -rf "$root/fs"; mkdir -p "$root/fs/root" "$root/fs/nix" "$root/fs/persistent" "$root/fs/old-roots"
ln -s ../persistent "$root/fs/root/persistent"; ln -s ../nix "$root/fs/root/nix"
rmdir "$root/target" && ln -s "$root/fs/root" "$root/target"; mounted "$root/target" btrfs
"#,
    ),
    (
        "cryptsetup",
        r#"rm -f "$root/sys/class/block/dm-0" "$root/sys/dev/block/253:0"; exit 0"#,
    ),
    (
        "umount",
        r#"rm "$last" && mkdir "$last" && unmounted "$last""#,
    ),
    (
        "mount",
        r#"
rmdir "$last" || exit 1
case "$*" in *btrfs*) from="$root/fs";; *) from="$root/room";; esac
ln -s "$from" "$last"; mounted "$last" x
"#,
    ),
    (
        "btrfs",
        r#"
case "$last" in "$root"/work/top/root) ;; *) echo "not a subvolume: $last" >&2; exit 1;; esac
case "$2" in delete) rm -rf "$last";; create) mkdir "$last";; esac
"#,
    ),
    ("losetup", r#"case "$1" in --find) echo /dev/loop7;; esac"#),
    ("unshare", ""),
    ("blkid", r#"[ -e "$root/room/.made" ] && echo doma-room"#),
    (
        "mkfs.ext4",
        r#"rm -rf "$root/room"; mkdir "$root/room"; : > "$root/room/.made""#,
    ),
    (
        "ssh-keygen",
        r#"echo "a private key, not a real one $$" > "$last"; chmod 600 "$last"; echo "ssh-ed25519 AAAAC3Nz$$ $7" > "$last.pub""#,
    ),
    (
        "nix",
        r#"
hash=00000000000000000000000000000000
case "$1" in
  build)
    folder=${last#path:}; folder=${folder%%#*}
    cp "$folder/setup.json" "$root/built-setup.json"; cp "$folder/hardware.json" "$root/built-hardware.json"
    rm -rf "$root/built-passwords"; [ -d "$folder/secrets" ] && cp -r "$folder/secrets" "$root/built-passwords"
    echo "building '/nix/store/$hash-initrd.drv'..." >&2
    echo "[{\"drvPath\":\"/nix/store/$hash-s.drv\",\"outputs\":{\"out\":\"/nix/store/$hash-nixos-system-doma\"}}]";;
  path-info) printf '/nix/store/%s-firefox-162\n/nix/store/%s-nixos-system-doma\n' $hash $hash;;
esac
"#,
    ),
    (
        "nix-store",
        r#"echo "$2:secret" > "$3"; echo "$2:public" > "$4""#,
    ),
    (
        "nixos-install",
        r#"
echo "copying path '/nix/store/00000000000000000000000000000000-firefox-162' from 'auto'..." >&2
echo "copying path '/nix/store/00000000000000000000000000000000-nixos-system-doma' from 'auto'..." >&2
mkdir -p "$root/target/nix/store" "$root/target/etc"; echo installed > "$root/target/nix/store/system"
echo leftover > "$root/target/etc/NIXOS"
# Accounts are made here, so the password has to be there by now.
ls "$root/target/persistent/doma/accounts/" > "$root/accounts-at-install"
cp "$root/target/etc/machine-id" "$root/machine-id-at-install"
echo "installing the boot loader..." >&2
"#,
    ),
    ("systemctl", ""),
    (
        "dmsetup",
        r#"
for dm in "$root"/sys/devices/dm-*; do
  [ "$(cat "$dm/dm/name")" = "$last" ] || continue
  [ -z "$(ls "$dm/holders")" ] || { echo "Device or resource busy" >&2; exit 1; }
  number=$(basename "$dm"); find "$root/sys" -name "$number" -type l -delete; rm -r "$dm"; exit 0
done
exit 1
"#,
    ),
];
