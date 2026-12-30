//! Another password for somebody who has signed in, with the real `passwd`, PAM and the service that stores it for the next
//! start.

use std::path::PathBuf;

use clap::Args;

use crate::machine::{Machine, Shared};
use crate::services::a_person;
use crate::{Common, Result};

#[derive(Debug, Args)]
pub struct Passwords {
    /// The program with the tests
    tests: PathBuf,
    /// doma-check-password
    check: PathBuf,
    #[command(flatten)]
    common: Common,
}

/// `amber`, which signs in nowhere else.
const SHADOW: &str = "root:!:20000::::::\n\
amber:$6$onlyfortesting$Ve8l6uO/xGL3vhWUxqiSR69bzoTmMh3PeyoNgwrlevKKEaz9z4TTipJqZB4qyjV6PHdxuyCgraKcJln0IcEcN1:20000::::::\n";

/// As in `nix/modules/session.nix`, without the module for the passwords of apps: nobody has any here.
const RULES: [(&str, &str); 2] = [
    (
        "passwd",
        "password requisite pam_unix.so nullok yescrypt minlen=1\n",
    ),
    (
        "doma-lock",
        "auth required pam_unix.so\naccount required pam_permit.so\n",
    ),
];

const KEEP: &str = "[Unit]
StartLimitIntervalSec=0
[Service]
Type=oneshot
UMask=0077
Environment=DOMA_OWNER=amber DOMA_FILE=/persistent/doma/accounts/amber.hash
ExecStart=/usr/bin/bash /work/keep-password.sh
";

impl Passwords {
    pub fn run(self) -> Result<bool> {
        let shared = Shared::new(self.common.keep.as_deref())?;
        a_person(&shared, &self.common.name)?;
        shared.write("setup", "#!/usr/bin/bash\nchmod 000 /etc/shadow\n")?;
        shared.write("etc/shadow", SHADOW)?;
        shared.write("etc/login.defs", "ENCRYPT_METHOD YESCRYPT\n")?;
        for (service, rules) in RULES {
            shared.write(format!("etc/pam.d/{service}"), rules)?;
        }
        shared.write(
            "keep-password.sh",
            include_str!("../../../nix/modules/keep-password.sh"),
        )?;
        shared.write("etc/systemd/system/doma-keep-password.service", KEEP)?;
        shared.write(
            "etc/systemd/system/doma-keep-password.path",
            "[Path]\nPathChanged=/etc/shadow\n",
        )?;
        shared.link(
            "etc/systemd/system/doma-test.target.wants/doma-keep-password.path",
            "../doma-keep-password.path",
        )?;
        shared.write("tests", include_str!("groups/tests.sh"))?;
        shared.copy(&self.tests, "program")?;
        shared.copy(&self.check, "programs/doma-check-password")?;
        let mut machine = Machine::new("systemd.unit=doma-test.target")?;
        machine.share(&shared)?;
        machine.run(shared, self.common.time, false)
    }
}
