//! The engine that really installs: `crates/installer`, in the types of this window.

use crate::engine::*;
use crate::words;
use doma_installer as real;
use std::sync::{Mutex, MutexGuard, PoisonError};

pub struct Real {
    installer: real::Installer,
    /// The disks and the plan as they were shown. An order can only be about these.
    shown: Mutex<Shown>,
}

#[derive(Default)]
struct Shown {
    disks: Vec<real::disks::Disk>,
    plan: Option<real::plan::Plan>,
}

impl Real {
    /// Needs all rights.
    pub fn new(places: real::Places) -> Result<Real, Trouble> {
        let installer = real::Installer::new(places).map_err(trouble)?;
        Ok(Real {
            installer,
            shown: Mutex::default(),
        })
    }

    fn shown(&self) -> MutexGuard<'_, Shown> {
        self.shown.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run<T>(
        &self,
        job: &Job,
        work: impl FnOnce(&real::Installer, &real::Job) -> real::Result<T>,
    ) -> Result<T, Trouble> {
        let own = job.clone();
        let inner = real::Job::new(move |report| {
            own.report(match report {
                real::Report::Progress(progress) => Report::Progress(Progress {
                    text: progress.text,
                    percent: progress.percent,
                }),
                real::Report::DiskChanged => Report::DiskChanged,
                real::Report::Step(step) => {
                    let step = match step {
                        real::Step::SetUp => Step::SetUp,
                        real::Step::Install => Step::Install,
                        _ => Step::Partition,
                    };
                    Report::Step(step, Progress::default())
                }
            });
        });
        let stop = inner.clone();
        job.on_stop(move || stop.stop());
        work(&self.installer, &inner).map_err(trouble)
    }
}

fn trouble(error: real::Error) -> Trouble {
    // For the log of the live system. Under **Show details**, the same is gone with the window.
    if !error.details.is_empty() {
        eprintln!("doma-installer: {}\n{}", error.message, error.details);
    }
    Trouble {
        kind: match error.kind {
            real::Kind::Network => TroubleKind::Network,
            real::Kind::UnknownKey => TroubleKind::UnknownKey,
            real::Kind::WrongSecret => TroubleKind::WrongSecret,
            real::Kind::Gone => TroubleKind::Gone,
            real::Kind::Cancelled => TroubleKind::Cancelled,
            real::Kind::Other | real::Kind::Busy | real::Kind::Refused => TroubleKind::Other,
        },
        message: error.message,
        fix: error.fix,
        details: error.details,
    }
}

fn moment(time: &str) -> String {
    words::moment(time, &jiff::ZonedDateTime::now())
}

fn offer(offer: real::Offer) -> Offer {
    let apps = |apps: Vec<real::App>| {
        apps.into_iter()
            .map(|app| App {
                name: app.name,
                title: app.title,
            })
            .collect::<Vec<_>>()
    };
    let computers = offer.computers.into_iter().map(|computer| Computer {
        title: computer.title,
        login: computer.login,
        full_name: computer.full_name,
        locked_secrets: computer.locked_secrets,
        name: computer.name,
        apps: apps(computer.apps),
        layouts: computer.layouts,
        time_zone: computer.time_zone,
        detail: computer
            .changed
            .map(|time| format!("Last change {}", in_a_sentence(&moment(&time))))
            .unwrap_or_default(),
    });
    Offer {
        independent: offer.independent,
        name: offer.name,
        build: offer.build,
        own: offer.own,
        computers: computers.collect(),
        login: offer.login,
        full_name: offer.full_name,
        layouts: offer.layouts,
        time_zone: offer.time_zone,
        locked_secrets: offer.locked_secrets,
        apps: apps(offer.apps),
    }
}

/// `Today 09:12` in the middle of a sentence is `today 09:12`. The days of the week keep their capital.
fn in_a_sentence(moment: &str) -> String {
    moment
        .replacen("Today", "today", 1)
        .replacen("Yesterday", "yesterday", 1)
}

fn wanted(wanted: &Wanted) -> real::Wanted {
    real::Wanted {
        desktop: match &wanted.desktop {
            Desktop::Drive => real::Desktop::Drive,
            Desktop::Repository { address, version } => real::Desktop::Repository {
                address: address.clone(),
                version: version.clone(),
            },
        },
        which: match &wanted.which {
            Which::New { name, without } => real::Which::New {
                name: name.clone(),
                without: without.clone(),
            },
            Which::Known { name } => real::Which::Known { name: name.clone() },
        },
        keyboard: wanted.keyboard.clone(),
        time_zone: wanted.time_zone.clone(),
    }
}

fn secret(secret: &Secret) -> real::Secret {
    real::Secret::new(secret.expose())
}

fn part(part: &real::disks::Part) -> Part {
    Part {
        name: part.name.clone(),
        bytes: part.bytes,
        detail: part.detail.clone(),
        free: part.free,
    }
}

fn disk(disk: &real::disks::Disk) -> Disk {
    Disk {
        id: disk.id.clone(),
        model: disk.model.clone(),
        bytes: disk.bytes,
        parts: disk.parts.iter().map(part).collect(),
        refused: disk.refused.as_ref().map(ToString::to_string),
        removable: disk.removable,
    }
}

fn other_disk() -> Trouble {
    Trouble::new(
        TroubleKind::Gone,
        "This disk isn't the one that was shown any more.",
        "Look for disks again.",
    )
}

impl Engine for Real {
    fn check_hardware(&self, job: &Job) -> Result<Hardware, Trouble> {
        let computer = self.run(job, |installer, job| installer.check_hardware(job))?;
        let checks = computer.checks.into_iter().map(|check| Check {
            key: check.key,
            name: check.name,
            found: check.found,
            verdict: match check.verdict {
                real::hardware::Verdict::Fine => Verdict::Fine,
                real::hardware::Verdict::Careful => Verdict::Careful,
                real::hardware::Verdict::Stops => Verdict::Stops,
            },
            fix: check.fix,
        });
        Ok(Hardware {
            model: computer.model,
            checks: checks.collect(),
        })
    }

    fn read_drive(&self, job: &Job) -> Result<Drive, Trouble> {
        let drive = self.run(job, |installer, job| installer.read_drive(job))?;
        Ok(Drive {
            offer: offer(drive.offer),
            missing: drive.missing,
        })
    }

    fn git_key(&self, job: &Job) -> Result<String, Trouble> {
        self.run(job, |installer, job| installer.git_key(job))
    }

    fn versions(
        &self,
        address: &str,
        words: Option<&Secret>,
        job: &Job,
    ) -> Result<Vec<Version>, Trouble> {
        let words = words.map(secret);
        let versions = self.run(job, |installer, job| {
            installer.versions_with(address, words.as_ref(), job)
        })?;
        let versions = versions.into_iter().map(|version| Version {
            when: moment(&version.time),
            id: version.id,
            message: version.message,
            computer: version.computer,
        });
        Ok(versions.collect())
    }

    fn keys(&self, words: &Secret, job: &Job) -> Result<Option<KeysThere>, Trouble> {
        let words = secret(words);
        let there = self.run(job, |installer, job| installer.keys(&words, job))?;
        Ok(there.map(|there| KeysThere {
            entries: there.entries,
            by: there.by,
            when: there.at.map(|at| moment(&at)).unwrap_or_default(),
            computers: there.computers,
            is_vouched: there.is_vouched,
        }))
    }

    fn read_version(&self, address: &str, version: &str, job: &Job) -> Result<Offer, Trouble> {
        self.run(job, |installer, job| {
            installer.read_version(address, version, job)
        })
        .map(offer)
    }

    fn verify(&self, what: &Wanted, job: &Job) -> Result<(), Trouble> {
        self.run(job, |installer, job| installer.verify(&wanted(what), job))
    }

    fn try_recovery_key(&self, what: &Wanted, key: &Secret, job: &Job) -> Result<(), Trouble> {
        self.run(job, |installer, job| {
            installer.try_recovery_key(&wanted(what), &secret(key), job)
        })
    }

    fn disks(&self, job: &Job) -> Result<Vec<Disk>, Trouble> {
        let disks = self.run(job, |installer, job| installer.disks(job))?;
        let shown = disks.iter().map(disk).collect();
        self.shown().disks = disks;
        Ok(shown)
    }

    fn plan(&self, chosen: &Disk, encrypted: bool, job: &Job) -> Result<Plan, Trouble> {
        let known = self
            .shown()
            .disks
            .iter()
            .find(|known| disk(known) == *chosen)
            .cloned();
        let known = known.ok_or_else(other_disk)?;
        let plan = self.run(job, |installer, job| installer.plan(&known, encrypted, job))?;
        let parts = plan.parts().iter().map(part).collect();
        self.shown().plan = Some(plan);
        Ok(Plan { parts })
    }

    fn install(&self, order: &Order, job: &Job) -> Result<Installed, Trouble> {
        // The plan has to be the one that the owner has seen, for the disk that the question named.
        let plan = self.shown().plan.clone().filter(|plan| {
            disk(&plan.disk) == order.disk && plan.encrypted == order.passphrase.is_some()
        });
        let order = real::Order {
            wanted: wanted(&order.wanted),
            account: real::Account {
                full_name: order.account.full_name.clone(),
                login: order.account.login.clone(),
                password: secret(&order.account.password),
            },
            plan: plan.ok_or_else(other_disk)?,
            passphrase: order.passphrase.as_ref().map(secret),
            recovery_key: order.recovery_key.as_ref().map(secret),
            push: order.push,
            keys: order.keys.as_ref().map(secret),
        };
        let installed = self.run(job, |installer, job| {
            let confirmed = installer.confirm(order)?;
            installer.install(confirmed, job)
        })?;
        Ok(Installed {
            locked: installed.locked,
            skipped: installed.skipped,
            notes: installed.notes,
        })
    }

    fn restart(&self, job: &Job) -> Result<(), Trouble> {
        self.run(job, |installer, job| installer.restart(job))
    }
}
