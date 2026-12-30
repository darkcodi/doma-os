//! What it costs. The numbers are only worth something with `--release`, and are close to those of a real computer with
//! `--words idle=poll`.

use std::fs;
use std::path::Path;
use std::time::Instant;

use doma_protected::{Protection, with_other_names};

use crate::common::{AMBER, Home, SECRET, drives, opens, program, sort};

#[test]
#[ignore = "runs only in doma-small-vm"]
fn an_opening() {
    for drive in drives() {
        let home = Home::new(&drive, "opening");
        let deep = home.beside.join("a/b/c/d/e/f/g/h/i/j");
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("other"), SECRET).unwrap();
        let often = |file: &Path| {
            let nanoseconds = |_| {
                let said = opens(AMBER, "often", file, &[Path::new("300000")]).unwrap();
                said.split(' ').next().unwrap().parse::<u64>().unwrap()
            };
            (0..5).map(nanoseconds).min().unwrap()
        };
        println!(
            "\n{}, nanoseconds for opening and closing, the best of five",
            sort(&drive)
        );
        println!(
            "  another file, 14 folders deep, before: {}",
            often(&deep.join("other"))
        );
        let start = Instant::now();
        let mut protection = Protection::start().unwrap();
        println!("  (ready after {:?})", start.elapsed());
        protection.protect(&home.ssh, 1, false).unwrap();
        println!(
            "  the same file now:                     {}",
            often(&deep.join("other"))
        );
        println!(
            "  a protected file, refused:             {}",
            often(&home.ssh.join("id"))
        );
        println!(
            "  notes that were kept of 1,500,000: {}",
            protection.refusals().unwrap().read().len()
        );
        protection.allow(&program("opens"), 1, None, false).unwrap();
        println!(
            "  a protected file, allowed:             {}",
            often(&home.ssh.join("id"))
        );
    }
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_folder_with_twenty_thousand_files() {
    for drive in drives() {
        let home = Home::new(&drive, "many");
        for folder in 0..1000 {
            let folder = home.kept.join(format!("{}/{folder}", folder % 10));
            fs::create_dir_all(&folder).unwrap();
            for file in 0..20 {
                fs::write(folder.join(format!("a letter {file}.txt")), "Dear Amber").unwrap();
            }
        }
        let mut protection = Protection::start().unwrap();
        let start = Instant::now();
        protection.protect(&home.ssh, 1, false).unwrap();
        println!(
            "\n{}: 20,000 files protected after {:?}",
            sort(&drive),
            start.elapsed()
        );
        fs::write("/proc/sys/vm/drop_caches", "3").unwrap();
        let start = Instant::now();
        assert!(with_other_names(&home.ssh).unwrap().is_empty());
        println!(
            "  looking for other names of them, read from the disk: {:?}",
            start.elapsed()
        );
        assert!(opens(AMBER, "plain", &home.ssh.join("7/777/a letter 7.txt"), &[]).is_err());
    }
}
