//! The real Cargo, held back by the settings that Doma gives it, with the launcher in front and a made-up registry.

mod registry;

use anyhow::{Context, Result, ensure};
use registry::{Registry, Version};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// What `nix/modules/packages.nix` writes to `/.cargo/config.toml`, which `nix/checks/settings.nix` compares with it.
const RULE: &str = "[registry]\nglobal-min-publish-age = \"7 days\"\n";

struct Computer {
    /// Stands for `/`, because Cargo looks into every folder above the project.
    root: tempfile::TempDir,
    _registry: Registry,
}

impl Computer {
    fn new(rule: &str) -> Result<Self> {
        let registry = Registry::new(&[
            Version("bar", "1.0.0", 100, &[]),
            Version("bar", "1.1.0", 1, &[]),
            Version("helper", "1.0.0", 100, &[]),
            Version("helper", "1.1.0", 1, &[("extra", "1")]),
            Version("extra", "1.0.0", 1, &[]),
            Version("web", "1.0.0", 100, &[]),
            Version(
                "web",
                "1.1.0",
                1,
                &[("web_macros", "=1.1.0"), ("helper", "1")],
            ),
            Version("web_macros", "1.1.0", 1, &[("web_core", "1.1")]),
            Version("web_core", "1.0.0", 100, &[]),
            Version("web_core", "1.1.0", 1, &[]),
        ])?;
        let root = tempfile::tempdir()?;
        fs::create_dir(root.path().join(".cargo"))?;
        fs::write(
            root.path().join(".cargo/config.toml"),
            format!(
                "{rule}[source.crates-io]\nreplace-with = \"made-up\"\n[source.made-up]\nregistry = \"{}\"\n",
                registry.index()
            ),
        )?;
        let computer = Self {
            root,
            _registry: registry,
        };
        fs::create_dir_all(computer.home().join(".config/doma"))?;
        computer.exceptions("")?;
        Ok(computer)
    }

    fn home(&self) -> PathBuf {
        self.root.path().join("home")
    }

    fn exceptions(&self, lines: &str) -> Result<()> {
        Ok(fs::write(
            self.home().join(".config/doma/doma.toml"),
            format!(
                "schema = 1\nname = \"Try\"\nbuild = \"1.0\"\n[account]\nname = \"amber\"\n[packages.exceptions]\n{lines}"
            ),
        )?)
    }

    fn project(&self, needs: &str) -> Result<PathBuf> {
        let project = self.home().join("shop");
        fs::create_dir_all(project.join("src"))?;
        fs::write(
            project.join("Cargo.toml"),
            format!(
                "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2024\"\n[dependencies]\n{needs}"
            ),
        )?;
        fs::write(project.join("src/lib.rs"), "")?;
        Ok(project)
    }

    /// What Cargo says, and whether it worked.
    fn cargo(&self, project: &Path, args: &str) -> Result<(bool, String)> {
        let output = Command::new(env!("CARGO_BIN_EXE_doma-cargo"))
            .args(args.split(' '))
            .current_dir(project)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env(
                "DOMA_LOCAL_CARGO",
                std::env::var_os("CARGO").context("Run this with Cargo")?,
            )
            .env("DOMA_BUILD_LOCAL", "1")
            .env("HOME", self.home())
            .env("CARGO_TARGET_DIR", self.root.path().join("target"))
            .output()?;
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        Ok((output.status.success(), said))
    }

    fn works(&self, project: &Path, args: &str) -> Result<String> {
        let (worked, said) = self.cargo(project, args)?;
        ensure!(worked, "cargo {args}: {said}");
        Ok(said)
    }
}

/// `bar 1.0.0, web 1.1.0`, without the project itself.
fn locked(project: &Path) -> Result<String> {
    let lock: toml::Value = toml::from_str(&fs::read_to_string(project.join("Cargo.lock"))?)?;
    let packages = lock["package"].as_array().context("No packages")?.iter();
    Ok(packages
        .filter(|package| package.get("source").is_some())
        .filter_map(|p| {
            Some(format!(
                "{} {}",
                p["name"].as_str()?,
                p["version"].as_str()?
            ))
        })
        .collect::<Vec<_>>()
        .join(", "))
}

#[test]
fn a_young_version_waits_until_the_profile_lets_it_in_and_then_builds() -> Result<()> {
    let computer = Computer::new(RULE)?;
    let project = computer.project("bar = \"1\"\n")?;
    computer.works(&project, "generate-lockfile")?;
    assert_eq!(locked(&project)?, "bar 1.0.0");

    let update = "update bar --precise 1.1.0";
    let (worked, said) = computer.cargo(&project, update)?;
    assert!(!worked && said.contains("too new"), "{said}");
    assert_eq!(locked(&project)?, "bar 1.0.0");

    computer.exceptions("\"bar@1.1.0\" = \"Fixes a known hole\"\n")?;
    // It lets in this version, and nothing chooses it by itself.
    computer.works(&project, "update")?;
    assert_eq!(locked(&project)?, "bar 1.0.0");
    computer.works(&project, update)?;
    assert_eq!(locked(&project)?, "bar 1.1.0");

    // From here on, the lock file is enough.
    computer.exceptions("")?;
    for command in ["build --locked", "build", "update --workspace"] {
        computer.works(&project, command)?;
        assert_eq!(locked(&project)?, "bar 1.1.0", "{command}");
    }
    Ok(())
}

#[test]
fn an_exception_lets_in_nothing_else_that_is_young() -> Result<()> {
    let computer = Computer::new(RULE)?;
    let project = computer.project("web = \"1\"\n")?;
    computer.works(&project, "generate-lockfile")?;
    let before = fs::read(project.join("Cargo.lock"))?;
    let update = "update web --precise 1.1.0";

    computer.exceptions("\"web@1.1.0\" = \"Fixes a known hole\"\n")?;
    let (worked, said) = computer.cargo(&project, update)?;
    assert!(!worked, "{said}");
    assert_eq!(fs::read(project.join("Cargo.lock"))?, before);
    // The agent learns all that are missing at once. `helper` can stay old, and then nothing needs `extra`.
    let commands: Vec<_> = said
        .lines()
        .filter_map(|l| l.strip_prefix("    "))
        .collect();
    let commands: Vec<_> = commands
        .into_iter()
        .filter(|line| line.starts_with("doma ") || line.starts_with("cargo "))
        .collect();
    assert_eq!(
        commands,
        [
            "doma profile set packages.exceptions.web_core@1.1.0 'web 1.1.0 needs it'",
            "doma profile set packages.exceptions.web_macros@1.1.0 'web 1.1.0 needs it'",
            "cargo update web --precise 1.1.0",
        ],
        "{said}"
    );

    let needs = "= \"web 1.1.0 needs it\"\n";
    computer.exceptions(&format!(
        "\"web@1.1.0\" = \"Fixes a known hole\"\n\"web_core@1.1.0\" {needs}\"web_macros@1.1.0\" {needs}"
    ))?;
    computer.works(&project, update)?;
    assert_eq!(
        locked(&project)?,
        "helper 1.0.0, web 1.1.0, web_core 1.1.0, web_macros 1.1.0"
    );
    // Cargo alone would go back to the version with the hole here.
    computer.works(&project, "update")?;
    assert_eq!(
        locked(&project)?,
        "helper 1.0.0, web 1.1.0, web_core 1.1.0, web_macros 1.1.0"
    );
    Ok(())
}

#[test]
fn a_profile_with_a_mistake_lets_in_nothing_and_says_so() -> Result<()> {
    let computer = Computer::new(RULE)?;
    let project = computer.project("bar = \"1\"\n")?;
    computer.works(&project, "generate-lockfile")?;
    computer.exceptions("\"bar@1.1.0\" = 5\n")?;
    let (worked, said) = computer.cargo(&project, "update bar --precise 1.1.0")?;
    assert!(
        !worked && said.contains("exceptions in your profile"),
        "{said}"
    );
    // Nobody who only builds hears about it.
    let said = computer.works(&project, "build")?;
    assert!(!said.contains("profile lets"), "{said}");
    Ok(())
}

#[test]
fn the_owner_goes_first_and_can_turn_it_off() -> Result<()> {
    let off = Computer::new("# Turned off in the profile: packages.minimum-days\n")?;
    let project = off.project("bar = \"1\"\n")?;
    off.works(&project, "generate-lockfile")?;
    assert_eq!(locked(&project)?, "bar 1.1.0");

    let own = Computer::new(RULE)?;
    fs::create_dir(own.home().join(".cargo"))?;
    fs::write(
        own.home().join(".cargo/config.toml"),
        "[registry]\nglobal-min-publish-age = \"0\"\n",
    )?;
    let project = own.project("bar = \"1\"\n")?;
    own.works(&project, "generate-lockfile")?;
    assert_eq!(locked(&project)?, "bar 1.1.0");
    Ok(())
}

/// The docs say so. If this fails, Cargo has learned it, and the docs should say that instead.
#[test]
fn cargo_install_still_takes_the_newest() -> Result<()> {
    let computer = Computer::new(RULE)?;
    let project = computer.project("")?;
    // Whether it can link a program here makes no difference.
    let (_, said) = computer.cargo(&project, "install bar")?;
    assert!(said.contains("Installing bar v1.1.0"), "{said}");
    Ok(())
}

/// The build server hands the rule over like this, because its sandbox has none of the owner's files.
#[test]
fn the_same_rule_counts_from_the_environment() -> Result<()> {
    let computer = Computer::new("")?;
    let project = computer.project("bar = \"1\"\n")?;
    let fetch = |rule: &[(&str, &str)]| -> Result<String> {
        let output = Command::new(std::env::var_os("CARGO").context("Run this with Cargo")?)
            .arg("fetch")
            .current_dir(&project)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", computer.home())
            .envs(rule.iter().copied())
            .output()?;
        ensure!(output.status.success(), "{output:?}");
        locked(&project)
    };
    let age = ("CARGO_REGISTRY_GLOBAL_MIN_PUBLISH_AGE", "7 days");
    let allow = ("CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE", "allow");
    assert_eq!(fetch(&[age])?, "bar 1.0.0");
    fs::remove_file(project.join("Cargo.lock"))?;
    assert_eq!(fetch(&[age, allow])?, "bar 1.1.0");
    // What is locked stays, so no build fails because of its age.
    assert_eq!(fetch(&[age])?, "bar 1.1.0");
    Ok(())
}
