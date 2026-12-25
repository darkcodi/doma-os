//! Makes the dangerous calls for real, on disks that exist only in a virtual machine. `tests/vm/disks.nix` runs it there.
//!
//! It takes no other disk than one with the serial number `doma-test-target` or `doma-test-usb`. No disk that anybody can
//! buy has one of these, so running this by mistake does nothing.

use doma_installer::danger::{self, Claim, Consent};
use doma_installer::disks::{self, Disk};
use doma_installer::plan::{Ids, Plan};
use doma_installer::{Error, Job, Kind, Places, Report, Result, Secret};
use std::path::Path;

/// Everything that a shell or `echo` could trip over.
const PASSPHRASE: &str = "-n correct horse $(id) \"battery\" \\n";

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let job = Job::new(|report| match report {
        Report::Progress(progress) => eprintln!("{} {:?}", progress.text, progress.percent),
        other => eprintln!("{other:?}"),
    });
    let places = Places::default();
    let done = std::fs::create_dir_all(&places.work)
        .map_err(|error| Error::new(Kind::Other, error.to_string(), ""))
        .and_then(|()| match words[..] {
            ["write-image", image] => write_image(&places, Path::new(image), &job),
            ["make-room", bytes] => make_room(&places, bytes, &job),
            ["install", kind] => install(&places, kind == "encrypted", true, &job),
            ["break-off"] => install(&places, true, false, &job),
            _ => Err(Error::new(Kind::Refused, "See tests/vm/disks.nix.", "")),
        });
    if let Err(error) = done {
        eprintln!("{error}\n{}", error.details);
        std::process::exit(1);
    }
}

fn find(places: &Places, serial: &str) -> Result<Disk> {
    let disks = disks::list(places)?.into_iter();
    let mut found = disks.filter(|disk| disk.identity.serial.as_deref() == Some(serial));
    found
        .next()
        .ok_or_else(|| Error::new(Kind::Gone, format!("There is no disk {serial}."), ""))
}

fn write_image(places: &Places, image: &Path, job: &Job) -> Result<()> {
    let consent = Consent::to_write_image(&find(places, "doma-test-usb")?);
    danger::write_image(Claim::new(places, &consent)?, image, None, job)
}

fn make_room(places: &Places, bytes: &str, job: &Job) -> Result<()> {
    let needed = bytes.parse().unwrap_or(u64::MAX);
    println!("{}", danger::make_room(places, needed, job)?.display());
    Ok(())
}

fn install(places: &Places, encrypted: bool, finish: bool, job: &Job) -> Result<()> {
    let disk = find(places, "doma-test-target")?;
    let plan = Plan::new(&disk, encrypted, 0, Ids::draw()?)?;
    let passphrase = encrypted.then(|| Secret::new(PASSPHRASE));
    let consent = Consent::to_install(&disk);
    danger::partition(places, &consent, &plan, passphrase.as_ref(), job)?;
    let write = |path: &Path| {
        std::fs::write(path, "written by the test\n")
            .map_err(|error| Error::new(Kind::Other, format!("{}: {error}", path.display()), ""))
    };
    write(&places.target.join("leftover"))?;
    write(&places.target.join("persistent/kept"))?;
    write(&places.target.join("nix/system"))?;
    write(&places.target.join("boot/kernel"))?;
    if finish {
        danger::fresh_root(places, &plan, job, |root| write(&root.join("cleared")))?;
    }
    let hardware = plan.hardware();
    println!("{} {}", hardware.device, hardware.boot.unwrap_or_default());
    Ok(())
}
