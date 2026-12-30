//! PAM runs it with a password on its standard input: `pam_exec.so expose_authtok quiet`. It hands that to Doma Keys, and says
//! nothing itself.
//!
//! **Nobody may be locked out by this.** PAM waits for it, so it ends after three seconds whatever happens. The rule is `optional`, so
//! nobody asks how it ended.

use doma_keys_service::{LONGEST, SIGN_IN};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::process::ExitCode;
use std::time::Duration;
use zeroize::Zeroizing;

const PATIENCE: Duration = Duration::from_secs(3);

fn main() -> ExitCode {
    let _ = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable);
    // Also if it hangs in the kernel, waiting for a service that takes no connections.
    std::thread::spawn(|| {
        std::thread::sleep(PATIENCE);
        std::process::exit(1);
    });
    let what = match std::env::var("PAM_TYPE").as_deref() {
        Ok("auth") => "signed-in",
        Ok("password") => "changed",
        _ => return ExitCode::FAILURE,
    };
    let Ok(user) = std::env::var("PAM_USER") else {
        return ExitCode::FAILURE;
    };
    let hand_over = || -> std::io::Result<()> {
        let mut password = Zeroizing::new(Vec::with_capacity(LONGEST));
        std::io::stdin()
            .lock()
            .take(LONGEST as u64)
            .read_to_end(&mut password)?;
        let mut stream = UnixStream::connect(SIGN_IN)?;
        stream.write_all(format!("{what} {user}\n").as_bytes())?;
        stream.write_all(&password)?;
        stream.shutdown(std::net::Shutdown::Write)?;
        let mut answer = String::new();
        stream.take(64).read_to_string(&mut answer)?;
        Ok(())
    };
    match hand_over() {
        Ok(()) => ExitCode::SUCCESS,
        // Not on the terminal of whoever signs in. The service writes down what it gets.
        Err(_) => ExitCode::FAILURE,
    }
}
