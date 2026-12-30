//! Programs that work with the groups of the kernel, through systemd: one person who has signed in, and the user manager that
//! belongs to them.

use std::path::PathBuf;

use clap::Args;

use crate::machine::{Machine, Shared};
use crate::services::a_person;
use crate::{Common, Result};

#[derive(Debug, Args)]
pub struct Groups {
    /// The program with the tests
    tests: PathBuf,
    #[command(flatten)]
    common: Common,
    /// Another program that the tests start. They find it in $DOMA_TEST_PROGRAMS
    #[arg(long)]
    with: Vec<PathBuf>,
}

impl Groups {
    pub fn run(self) -> Result<bool> {
        let shared = Shared::new(self.common.keep.as_deref())?;
        a_person(&shared, &self.common.name)?;
        shared.write("setup", "#!/usr/bin/bash\n")?;
        shared.write("last", include_str!("groups/last.sh"))?;
        // As nix/modules/session.nix allows it to a session, and to nothing that systemd starts.
        shared.write(
            "etc/pam.d/doma-test",
            "account required pam_permit.so\nsession required pam_limits.so conf=/etc/limits\nsession required pam_systemd.so class=user\n",
        )?;
        shared.write("etc/limits", "amber - rtprio 1\n")?;
        // Here, systemd's manager for the person has to run, and their bus.
        shared.write(
            "etc/pam.d/systemd-user",
            "account required pam_permit.so\nsession required pam_systemd.so\n",
        )?;
        for (name, target) in [
            ("sockets.target.wants/dbus.socket", "dbus.socket"),
            ("dbus.service", "dbus-broker.service"),
        ] {
            let target = format!("/usr/lib/systemd/user/{target}");
            shared.link(format!("etc/systemd/user/{name}"), &target)?;
        }
        shared.write("tests", include_str!("groups/tests.sh"))?;
        shared.copy(&self.tests, "program")?;
        for program in &self.with {
            let name = program.file_name().ok_or("A program needs a name.")?;
            shared.copy(program, PathBuf::from("programs").join(name))?;
        }
        let mut machine = Machine::new("systemd.unit=doma-test.target")?;
        machine.share(&shared)?;
        machine.run(shared, self.common.time, false)
    }
}
