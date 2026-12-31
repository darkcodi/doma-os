//! Erases a disk for real and makes the encrypted one of an installation on it, on a disk that exists only in a virtual machine.
//! `tests/vm/disks.nix` runs it there.
//!
//! It takes no other disk than one with the serial number `doma-test-target`. No disk that anybody can
//! buy has one of these, so running this by mistake does nothing.

use doma_installer::danger::{self, Consent};
use doma_installer::disks;
use doma_installer::plan::{Ids, Plan};
use doma_installer::{Error, Job, Kind, Places, Report, Result, Secret};
use std::path::Path;

/// Everything that a shell or `echo` could trip over.
const PASSPHRASE: &str = "-n correct horse $(id) \"battery\" \\n";

fn main() {
    let job = Job::new(|report| match report {
        Report::Progress(progress) => eprintln!("{} {:?}", progress.text, progress.percent),
        other => eprintln!("{other:?}"),
    });
    let places = Places::default();
    let done = std::fs::create_dir_all(&places.work)
        .map_err(|error| Error::new(Kind::Other, error.to_string(), ""))
        .and_then(|()| install(&places, &job));
    if let Err(error) = done {
        eprintln!("{error}\n{}", error.details);
        std::process::exit(1);
    }
}

fn install(places: &Places, job: &Job) -> Result<()> {
    let serial = Some("doma-test-target");
    let disk = disks::list(places)?
        .into_iter()
        .find(|disk| disk.identity.serial.as_deref() == serial)
        .ok_or_else(|| Error::new(Kind::Gone, "The disk of the test isn't there.", ""))?;
    let plan = Plan::new(&disk, true, 0, Ids::draw()?)?;
    let passphrase = Secret::new(PASSPHRASE);
    let consent = Consent::to_install(&disk);
    danger::partition(places, &consent, &plan, Some(&passphrase), job)?;
    let write = |path: &Path| {
        std::fs::write(path, "written by the test\n")
            .map_err(|error| Error::new(Kind::Other, format!("{}: {error}", path.display()), ""))
    };
    write(&places.target.join("leftover"))?;
    write(&places.target.join("persistent/kept"))?;
    write(&places.target.join("nix/system"))?;
    write(&places.target.join("boot/kernel"))?;
    danger::fresh_root(places, &plan, job, |root| write(&root.join("cleared")))?;
    let hardware = plan.hardware();
    println!("{} {}", hardware.device, hardware.boot.unwrap_or_default());
    Ok(())
}
