//! The real machine, with its kernel, crosvm and a program in it.
//!
//! It needs /dev/kvm and what `nix/vm-guest` makes. On Doma both are there. Elsewhere:
//!
//! ```sh
//! DOMA_VM_GUEST=$(nix build --no-link --print-out-paths .#vm-guest) cargo test -p doma-vm-app --test machine
//! ```

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Much longer than it ever takes, for a computer that is busy.
const DEADLINE: Duration = Duration::from_secs(60);

struct Real {
    guest: PathBuf,
    bash: PathBuf,
}

/// `None` where no machine can run, which is said.
fn real() -> Option<Real> {
    let skip = |why: &str| {
        eprintln!("SKIPPED, nothing was tested: {why}.");
        None
    };
    let kvm = std::fs::File::options()
        .read(true)
        .write(true)
        .open("/dev/kvm");
    if let Err(e) = kvm {
        return skip(&format!("/dev/kvm: {e}"));
    }
    let named = std::env::var_os("DOMA_VM_GUEST").map(PathBuf::from);
    let guest = named.unwrap_or_else(|| "/run/current-system/doma/vm".into());
    if !guest.join("guest.json").exists() {
        return skip("DOMA_VM_GUEST doesn't lead to a machine");
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut found =
        std::env::split_paths(&path).filter_map(|folder| folder.join("bash").canonicalize().ok());
    match found.find(|bash| bash.starts_with("/nix/store")) {
        Some(bash) => Some(Real { guest, bash }),
        None => skip("bash isn't in the Nix store"),
    }
}

impl Real {
    /// Runs a script of bash in a machine, and returns what it has said and whether all went well.
    fn run(&self, options: &[&str], script: &str) -> (String, bool) {
        let runtime = tempfile::tempdir().unwrap();
        let mut machine = Command::new(env!("CARGO_BIN_EXE_doma-vm"))
            .args(["run", "--no-desktop"])
            .args(options)
            .arg("--")
            .args([self.bash.as_os_str(), "-c".as_ref(), script.as_ref()])
            .env("DOMA_VM_GUEST", &self.guest)
            .env("XDG_RUNTIME_DIR", runtime.path())
            .env("A_SECRET", "of the owner")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = machine.stderr.take().unwrap();
        let (tell, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = std::io::Read::read_to_end(&mut said, &mut text);
            let _ = tell.send(String::from_utf8_lossy(&text).into_owned());
        });
        let said = heard.recv_timeout(DEADLINE);
        if said.is_err() {
            let _ = machine.kill();
        }
        let ended = machine.wait().unwrap();
        let left = std::fs::read_dir(runtime.path().join("doma/vm"));
        let left = left.map(Iterator::count);
        assert_eq!(left.ok(), Some(0), "{said:?}");
        (
            said.expect("the machine went on for a minute"),
            ended.success(),
        )
    }
}

#[test]
fn a_program_runs_in_there_and_finds_nothing_of_the_owner() {
    let Some(real) = real() else { return };
    let script = r#"
        echo "user $UID"
        echo "secret ${A_SECRET-is not there}"
        for place in /home/* /root /persistent /shared/*; do [ -e "$place" ] && echo "place $place"; done
        store=(/nix/store/*); echo "store ${#store[@]}"
        (echo x > /nix/store/x) 2>/dev/null || echo "store is closed"
        (echo x > "$HOME/x") && echo "home is open"
        while read -r card rest; do case $card in *:*) echo "card $card";; esac; done < /proc/net/dev
        (echo x > /dev/tcp/192.0.0.1/53) 2>/dev/null || echo "no network"
        while read -r name rest; do case $name in CapEff:|NoNewPrivs:) echo "$name $rest";; esac; done < /proc/self/status
    "#;
    let (said, is_fine) = real.run(&[], script);
    assert!(is_fine, "{said}");
    let has = |line: &str| assert!(said.lines().any(|there| there == line), "{line} in\n{said}");
    has("user 1000");
    has("secret is not there");
    has("store is closed");
    has("home is open");
    has("card lo:");
    has("no network");
    has("CapEff: 0000000000000000");
    has("NoNewPrivs: 1");
    assert!(!said.contains("card eth0"), "{said}");
    let places: Vec<&str> = said
        .lines()
        .filter(|line| line.starts_with("place "))
        .collect();
    assert_eq!(places, ["place /home/user", "place /shared/nix"]);
    // Only what the machine is made of, and not everything that is on this computer.
    let count = said
        .lines()
        .find_map(|line| line.strip_prefix("store ")?.parse::<usize>().ok());
    let all = std::fs::read_dir("/nix/store").unwrap().count();
    assert!(
        count.unwrap() < 400 && count.unwrap() < all,
        "{count:?} of {all}"
    );
}

#[test]
fn with_internet_there_is_one_card_and_nothing_of_this_computer_behind_it() {
    let Some(real) = real() else { return };
    // Something that listens on this computer. Nobody may reach it from in there.
    let ours = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    ours.set_nonblocking(true).unwrap();
    let port = ours.local_addr().unwrap().port();
    let script = format!(
        r#"
        while read -r card rest; do case $card in *:*) echo "card $card";; esac; done < /proc/net/dev
        while read -r line; do echo "names $line"; done < /etc/resolv.conf
        for there in 127.0.0.1 192.0.0.1 192.168.1.1 10.0.0.1; do
          (echo x > /dev/tcp/$there/{port}) 2>/dev/null && echo "reached $there"
        done
        echo done
        "#
    );
    let (said, is_fine) = real.run(&["--internet"], &script);
    assert!(is_fine, "{said}");
    assert!(said.contains("card eth0:"), "{said}");
    assert!(said.contains("names nameserver 192.0.0.1"), "{said}");
    assert!(said.lines().any(|line| line == "done"), "{said}");
    assert!(!said.contains("reached"), "{said}");
    assert!(ours.accept().is_err());
}

#[test]
fn the_machine_goes_on_for_what_the_app_leaves_behind_and_not_for_long() {
    let Some(real) = real() else { return };
    // The app ends at once, and what it has started says something half a second later.
    let (said, is_fine) = real.run(&[], "(read -t 0.5 < <(read -t 5); echo later) & exit 3");
    assert!(is_fine, "{said}");
    assert!(said.contains("the app has ended with 3"), "{said}");
    assert!(said.lines().any(|line| line == "later"), "{said}");
}

#[test]
fn a_program_that_isnt_there_is_said() {
    let Some(real) = real() else { return };
    let missing = Real {
        guest: real.guest,
        bash: "/nowhere/bash".into(),
    };
    let (said, is_fine) = missing.run(&[], "");
    assert!(!is_fine);
    assert!(said.contains("the app: "), "{said}");
}

#[test]
fn a_machine_that_never_comes_up_is_ended() {
    let Some(real) = real() else { return };
    // The kernel waits this many seconds before it starts anything.
    let (said, is_fine) = real.run(&["--params", "rdinit=/nix rootdelay=600 panic=0"], "");
    assert!(!is_fine, "{said}");
    assert!(said.contains("The VM ended because of an error."), "{said}");
}
