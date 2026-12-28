//! Everything that can be in the way, on a computer that is made up in a folder.

use doma_try::computer::*;
use doma_try::fake;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const SECURE_BOOT: &str =
    "sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c";

/// The folder goes with it.
struct Made(#[expect(dead_code)] TempDir, Places);

impl Made {
    /// A laptop with 16 GB that has nothing in the way.
    fn laptop() -> Made {
        let folder = tempfile::tempdir().unwrap();
        let places = Places {
            root: folder.path().join("root"),
            downloads: folder.path().join("home/.cache/doma-try"),
            work: folder.path().to_owned(),
        };
        let made = Made(folder, places);
        made.write("proc/cpuinfo", "vendor_id\t: GenuineIntel\n");
        made.write("proc/sys/kernel/arch", "x86_64\n");
        made.memory(16_000_000, 9_000_000);
        made.write(SECURE_BOOT, [6, 0, 0, 0, 0]);
        made.write("proc/sys/kernel/kexec_load_disabled", "0\n");
        made.write("proc/sys/kernel/kexec_load_limit_reboot", "-1\n");
        made.write("sys/kernel/kexec_loaded", "0\n");
        made.write(
            "sys/kernel/security/lockdown",
            "[none] integrity confidentiality\n",
        );
        made.write("usr/bin/pkexec", "");
        made.write("usr/sbin/kexec", "");
        made
    }

    fn write(&self, path: &str, content: impl AsRef<[u8]>) {
        let file = self.1.root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }

    fn remove(&self, path: &str) {
        fs::remove_file(self.1.root.join(path)).unwrap();
    }

    /// In kilobytes, as the kernel counts.
    fn memory(&self, all: u64, free: u64) {
        let text = format!("MemTotal: {all} kB\nMemFree: 1 kB\nMemAvailable: {free} kB\n");
        self.write("proc/meminfo", text);
    }

    fn read(&self) -> Computer {
        // The disk of whoever tests this isn't what counts here.
        Computer {
            room: 118_000_000_000,
            ..Computer::read(&self.1, &fake::image())
        }
    }

    /// The names and values of what is in the way, and what is said about them.
    fn wrong(&self) -> (Vec<String>, Vec<Obstacle>) {
        let (computer, image) = (self.read(), fake::image());
        let checks = checks(&computer, &image);
        assert_eq!(checks.len(), 5);
        let wrong = checks.iter().filter(|check| !check.is_fine);
        (
            wrong.map(|c| format!("{}: {}", c.name, c.value)).collect(),
            obstacles(&computer, &image),
        )
    }

    #[track_caller]
    fn is_stopped_by(&self, line: &str, help: Option<Help>) {
        let (wrong, obstacles) = self.wrong();
        assert_eq!(wrong, [line]);
        assert_eq!(obstacles.len(), 1);
        assert_eq!(obstacles[0].help, help);
    }
}

#[test]
fn a_usual_laptop_has_nothing_in_the_way() {
    let made = Made::laptop();
    assert_eq!(made.wrong(), (vec![], vec![]));
    let values: Vec<String> = checks(&made.read(), &fake::image())
        .into_iter()
        .map(|check| check.value)
        .collect();
    assert_eq!(
        values,
        ["Intel, 64 bits", "16 GB", "Off", "Allowed", "118 GB"]
    );
    // Older kernels have fewer of these files.
    for file in [
        "proc/sys/kernel/arch",
        "proc/sys/kernel/kexec_load_limit_reboot",
        "sys/kernel/security/lockdown",
        SECURE_BOOT,
    ] {
        made.remove(file);
    }
    assert_eq!(made.wrong(), (vec![], vec![]));
}

#[test]
fn each_thing_that_is_in_the_way_is_named() {
    let made = Made::laptop();
    made.write(SECURE_BOOT, [6, 0, 0, 0, 1]);
    made.is_stopped_by(
        "Secure Boot: On, and Doma can't start with it",
        Some(Help::Settings),
    );

    let made = Made::laptop();
    fs::remove_dir_all(made.1.root.join("sys/firmware")).unwrap();
    made.is_stopped_by("UEFI: Off, and Doma can't start without it", None);

    let made = Made::laptop();
    made.memory(3_900_000, 3_800_000);
    made.is_stopped_by("Memory: 4 GB, and Doma needs 4.5 GB", Some(Help::UsbDrive));

    let made = Made::laptop();
    made.memory(8_000_000, 1_000_000);
    made.is_stopped_by(
        "Memory: Only 1 GB are free, and Doma needs 2.4 GB",
        Some(Help::LookAgain),
    );

    let made = Made::laptop();
    made.write("proc/sys/kernel/arch", "aarch64\n");
    made.is_stopped_by("Processor: Not from Intel or AMD", None);

    let made = Made::laptop();
    made.remove("usr/sbin/kexec");
    made.is_stopped_by(
        "Start from this Linux: The program kexec is missing",
        Some(Help::LookAgain),
    );

    let made = Made::laptop();
    made.remove("usr/bin/pkexec");
    made.is_stopped_by(
        "Start from this Linux: The program pkexec is missing",
        Some(Help::LookAgain),
    );
}

#[test]
fn every_way_to_turn_it_off_is_known() {
    for (file, content) in [
        ("proc/sys/kernel/kexec_load_disabled", "1\n"),
        ("proc/sys/kernel/kexec_load_limit_reboot", "0\n"),
        (
            "sys/kernel/security/lockdown",
            "none [integrity] confidentiality\n",
        ),
    ] {
        let made = Made::laptop();
        made.write(file, content);
        made.is_stopped_by("Start from this Linux: Not allowed", Some(Help::UsbDrive));
    }
    let made = Made::laptop();
    made.remove("sys/kernel/kexec_loaded");
    made.is_stopped_by("Start from this Linux: Not allowed", Some(Help::UsbDrive));
}

#[test]
fn a_full_disk_is_named_and_a_part_of_the_download_counts() {
    let made = Made::laptop();
    let image = fake::image();
    let whole = Computer::read(&made.1, &image);
    assert_eq!(whole.needs_room, image.size + image.room());
    // One and a half gigabytes are there, without taking any room in this test.
    fs::create_dir_all(&made.1.downloads).unwrap();
    let part = made.1.downloads.join(format!("{}.part", image.name()));
    fs::File::create(part)
        .unwrap()
        .set_len(1_500_000_000)
        .unwrap();
    let rest = Computer::read(&made.1, &image);
    assert_eq!(rest.needs_room, whole.needs_room - 1_500_000_000);
    assert!(rest.room > 0);

    let full = Computer {
        room: 1_000_000_000,
        needs_room: 4_300_000_000,
        ..made.read()
    };
    let wrong = checks(&full, &image).pop().unwrap();
    assert!(!wrong.is_fine);
    assert_eq!(wrong.value, "1 GB, and Doma needs 4.3 GB");
}

#[test]
fn only_a_sound_note_about_the_image_counts() {
    use doma_try::image::{FILE, Image};
    let folder = tempfile::tempdir().unwrap();
    let read = |text: &str| {
        fs::write(folder.path().join(FILE), text).unwrap();
        Image::read(Path::new(folder.path()))
    };
    let good = toml::to_string(&fake::image()).unwrap();
    assert_eq!(read(&good), Ok(fake::image()));
    assert!(read(&good.replace("0000", "000")).is_err());
    assert!(read(&good.replace("1900000000", "4294967295")).is_err());
    assert!(read(&good.replace("version = \"", "version = \"../../")).is_err());
    assert!(read("").is_err());
}
