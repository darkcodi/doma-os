//! One privileged permission check per boot, with no installed session, disks or network adapter.

mod claude;

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};

use crate::Result;
use crate::machine::{Machine, Shared, output};

#[derive(Debug, Args)]
pub struct Proof {
    /// Where Cargo put the built examples
    examples: PathBuf,
    #[command(subcommand)]
    check: Check,
}

#[derive(Debug, Subcommand)]
enum Check {
    /// Two different installed Electron apps, using the same runtime
    Identity {
        electron: PathBuf,
        first_asar: PathBuf,
        second_asar: PathBuf,
    },
    /// Access to projects and permission to open an unexpected file
    Files,
    /// Two clients sharing the network and a DNS cache, and then a revocation
    Network { nft: PathBuf },
    /// A protected launch, private display, project selection and network revocation
    Managed {
        nft: PathBuf,
        /// Only the signed Claude Desktop identity check, with this Doma runtime
        #[arg(long, value_name = "USUAL_LINUX")]
        claude: Option<PathBuf>,
        /// Also build the selected example with a disposable local Doma Build server.
        #[arg(long, value_name = "DOMA_BUILD_ENV", conflicts_with = "claude")]
        build_env: Option<PathBuf>,
        /// Push the outside edit to a disposable SSH server in the same guest.
        #[arg(long, requires = "build_env")]
        push: bool,
        /// Only check the private capture listener against synthetic PipeWire sources.
        #[arg(long, conflicts_with_all = ["claude", "build_env", "push"])]
        capture: bool,
        /// Only the two offline returns through a real headless Firefox.
        #[arg(long, num_args = 2, value_names = ["FIREFOX", "OPENSSL"], conflicts_with_all = ["capture", "claude", "build_env", "push"])]
        firefox: Option<Vec<PathBuf>>,
        /// Only check the privileged launcher's client on an unprivileged private bus.
        #[arg(long, conflicts_with_all = ["capture", "claude", "build_env", "push", "firefox"])]
        owner_bus: bool,
        /// Only the private display and XDG profile of an installed galculator.
        #[arg(long, conflicts_with_all = ["capture", "claude", "build_env", "push", "firefox", "owner_bus"])]
        galculator: Option<PathBuf>,
    },
}

fn digest(file: &Path) -> Result<String> {
    let line = output("sha256sum", [file.canonicalize()?])?;
    let (sum, _) = line.split_once(' ').ok_or("missing digest")?;
    Ok(sum.to_owned())
}

fn installed(path: &Path, package: &str, program: &str) -> Result<PathBuf> {
    let file = path.canonicalize()?;
    let store = file.strip_prefix("/nix/store")?;
    let name = store
        .iter()
        .next()
        .and_then(|s| s.to_str())
        .ok_or("invalid store path")?;
    if !file.is_file()
        || !name.get(32..).is_some_and(|tail| tail.starts_with(package))
        || name.contains(['\n', '\\'])
        || store.strip_prefix(name)? != Path::new(program)
    {
        return Err(format!("expected an installed {program}").into());
    }
    Ok(file)
}

impl Proof {
    pub fn run(self) -> Result<bool> {
        let shared = Shared::new(None)?;
        shared.write("start", include_str!("proof.sh"))?;
        let program = match self.check {
            Check::Identity {
                electron,
                first_asar,
                second_asar,
            } => {
                shared.copy(self.examples.join("libfirst_access.so"), "probe")?;
                // Hash on the host. The launcher opens the installed files in the
                // read-only store and checks their bytes independently in the guest.
                let mut packages = String::new();
                for file in [electron, first_asar, second_asar] {
                    let file = file.canonicalize()?;
                    let name = file.to_str().ok_or("expected a store path")?;
                    if !file.starts_with(Path::new("/nix/store"))
                        || name.contains(['\n', '\\'])
                        || !file.is_file()
                    {
                        return Err(format!("not an installed file: {name}").into());
                    }
                    let sum = digest(&file)?;
                    packages.push_str(&format!("{name}\n{sum}\n"));
                }
                shared.write("packages", &packages)?;
                "before"
            }
            Check::Files => "project_files",
            Check::Network { nft } => {
                shared.copy(nft, "nft")?;
                "shared_net"
            }
            Check::Managed {
                nft,
                claude,
                build_env,
                push,
                capture,
                firefox,
                owner_bus,
                galculator,
            } => {
                if let Some(path) = galculator {
                    let image = installed(&path, "-galculator-", "bin/galculator")?;
                    shared.write(
                        "galculator",
                        &format!("{}\n{}", image.display(), digest(&image)?),
                    )?;
                }
                if let Some(programs) = firefox {
                    let image =
                        installed(&programs[0], "-firefox-unwrapped-", "lib/firefox/firefox")?;
                    let openssl = installed(&programs[1], "-openssl-", "bin/openssl")?;
                    shared.write(
                        "firefox",
                        &format!(
                            "{}\n{}\n{}",
                            image.display(),
                            digest(&image)?,
                            openssl.display()
                        ),
                    )?;
                }
                if capture {
                    shared.write("capture", "yes")?;
                }
                if let Some(tools) = build_env {
                    let tools = tools.canonicalize()?;
                    if !tools.starts_with("/nix/store")
                        || !tools.ends_with("bin/doma-build-env")
                        || !tools.is_file()
                    {
                        return Err("Expected an installed Doma Build environment.".into());
                    }
                    shared.write("build-env", tools.to_str().ok_or("expected a store path")?)?;
                    let cargo = self.examples.join("../doma-cargo");
                    shared.write("cargo.sha256", &digest(&cargo)?)?;
                    shared.copy(cargo, "cargo")?;
                }
                if let Some(runtime) = claude {
                    claude::stage(&shared, &runtime)?;
                }
                if owner_bus {
                    for name in ["doma-portal", "doma-permission-service"] {
                        shared.copy(self.examples.join("..").join(name), name)?;
                    }
                    shared.write("owner-bus", "yes")?;
                } else {
                    // The installed compositor can be newer than the running kernel.
                    let system = Path::new("/run/current-system").canonicalize()?;
                    if !system.starts_with("/nix/store")
                        || !system.join("sw/bin/doma-compositor").is_file()
                    {
                        return Err("The managed check needs the installed Doma compositor.".into());
                    }
                    shared.write(
                        "current-system",
                        system.to_str().ok_or("expected a store path")?,
                    )?;
                    shared.copy(nft, "nft")?;
                }
                shared.write("digest", &digest(&self.examples.join("managed"))?)?;
                shared.write("etc/machine-id", "0123456789abcdef0123456789abcdef\n")?;
                let accounts = if owner_bus {
                    "root:x:0:0:root:/root:/bin/sh\nfixture:x:65534:65534::/home/fixture:/bin/sh\n"
                } else if push {
                    shared.write("push", "yes")?;
                    include_str!("../../protected/src/projects/guest-passwd")
                } else {
                    "root:x:0:0:root:/root:/bin/sh\n"
                };
                shared.write("etc/passwd", accounts)?;
                shared.write(
                    "etc/group",
                    if owner_bus {
                        "root:x:0:\nfixture:x:65534:\n"
                    } else {
                        "root:x:0:\n"
                    },
                )?;
                "managed"
            }
        };
        shared.copy(self.examples.join(program), program)?;
        shared.write("proof", program)?;
        let mut machine = Machine::new("lsm=landlock,yama,bpf")?;
        machine.share(&shared)?;
        machine.run(shared, 50, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn owner_bus_is_a_separate_managed_check() {
        let parse = |extra: &[&str]| {
            crate::Arguments::try_parse_from(
                ["vm", "proof", "examples", "managed", "nft"]
                    .into_iter()
                    .chain(extra.iter().copied()),
            )
        };
        for (extra, expected) in [(&[][..], false), (&["--owner-bus"][..], true)] {
            let crate::Tests::Proof(Proof {
                check: Check::Managed { owner_bus, .. },
                ..
            }) = parse(extra).unwrap().tests
            else {
                panic!("expected the managed check")
            };
            assert_eq!(owner_bus, expected);
        }
        for other in [
            &["--capture"][..],
            &["--claude", "runtime"],
            &["--build-env", "tools"],
            &["--firefox", "browser", "openssl"],
            &["--galculator", "calculator"],
        ] {
            let mut flags = vec!["--owner-bus"];
            flags.extend_from_slice(other);
            assert_eq!(
                parse(&flags).unwrap_err().kind(),
                clap::error::ErrorKind::ArgumentConflict
            );
        }
    }
}
