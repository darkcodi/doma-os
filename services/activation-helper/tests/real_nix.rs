//! Finished programs with the real Nix, a made-up Doma of two small files, and a folder in place of GitHub.
//!
//! It needs a Nix whose service trusts this user, and puts some small files into its store:
//!
//! ```sh
//! DOMA_TEST_NIX=/root/.nix-profile/bin real_nix-… --ignored
//! ```

use doma_activation_helper::flake::{Apps, Flake, Machine};
use doma_activation_helper::nix::{Nix, Plan};
use doma_activation_helper::places::{Places, Units};
use doma_profile::Hardware;
use doma_snapshot::{Computer, Options, Source, resolve_with};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Nothing of the source but this folder's name is in the programs, as with the real one.
const DOMA: &str = r#"{
  outputs = { self }: {
    lib.fromFolder = folder: {
      nixosConfigurations.doma.config =
        let
          make = name: script: derivation {
            inherit name;
            system = builtins.currentSystem or "SYSTEM";
            builder = "/bin/sh";
            args = [ "-c" script ];
          };
          doma = make "doma-1.0" "echo SALT > $out";
          name = builtins.unsafeDiscardStringContext;
        in
        {
          system.build.toplevel = make "nixos-system-test" "read doma < ${doma}; echo $doma > $out";
          doma.finished = {
            needs = [ { plan = name doma.drvPath; path = name doma.outPath; } ];
            programs = builtins.fromJSON (builtins.readFile ./programs.json);
          };
        };
    };
  };
}"#;

struct Bench {
    folder: tempfile::TempDir,
    nix: Nix,
    program: PathBuf,
}

impl Bench {
    fn at(&self, place: &str) -> PathBuf {
        self.folder.path().join(place)
    }

    /// Asks Nix directly.
    fn ask(&self, arguments: &[&str]) -> String {
        let output = Command::new(&self.program)
            .args(["--extra-experimental-features", "nix-command flakes"])
            .args(arguments)
            .env("NIX_REMOTE", "daemon")
            .output()
            .unwrap();
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// Works out the system for a source whose file says this.
    async fn plan(&self, programs: &str, number: u32) -> Plan {
        fs::write(self.at("doma/programs.json"), programs).unwrap();
        let source = Source::Folder {
            path: self.at("profile"),
            entry: None,
        };
        let doma = self.at("doma");
        let options = Options {
            computer: Computer::Common,
            build: doma.to_str(),
            ..Options::default()
        };
        let snapshot = resolve_with(&source, &self.at("snapshots"), &options).unwrap();
        let machine = Machine {
            computer: "test".into(),
            hardware: Hardware {
                platform: "x86_64-linux".into(),
                ..Hardware::default()
            },
        };
        let flake = self.at(&format!("flake-{number}"));
        let flake = Flake::write(&snapshot.folder, Some(&machine), Apps::Apart, &flake).unwrap();
        self.nix.evaluate(&flake).await.unwrap()
    }

    fn hash(&self, path: &str) -> String {
        let known = self.ask(&["path-info", "--json", "--json-format", "1", path]);
        let known: serde_json::Value = serde_json::from_str(&known).unwrap();
        known[path]["narHash"].as_str().unwrap().to_owned()
    }
}

#[tokio::test]
#[ignore = "needs Nix"]
async fn programs_are_downloaded_compared_and_deleted() {
    let programs = PathBuf::from(std::env::var_os("DOMA_TEST_NIX").unwrap());
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().to_owned();
    let salt = root.file_name().unwrap().to_str().unwrap().to_owned();
    // The part of the address that tells such a cache from others.
    let cache = root.join("releases/download/programs-main");
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join("nix-cache-info"), "StoreDir: /nix/store\n").unwrap();
    let address = format!("file://{}?trusted=1&priority=50", cache.display());
    // SAFETY: This is the only test in this process, and nothing else runs yet.
    unsafe { std::env::set_var("HOME", root.join("home")) };
    for (name, text) in [
        (
            "doma/flake.nix",
            DOMA.replace("SALT", &salt)
                .replace("SYSTEM", "x86_64-linux"),
        ),
        (
            "doma/flake.lock",
            r#"{"nodes":{"root":{}},"root":"root","version":7}"#.into(),
        ),
        (
            "home/.config/nix/nix.conf",
            format!("extra-substituters = {address}\n"),
        ),
        (
            "profile/doma.toml",
            "schema = 1\nname = \"Test\"\nbuild = \"1.0\"\n".into(),
        ),
    ] {
        let place = root.join(name);
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        fs::write(place, text).unwrap();
    }
    let bench = Bench {
        folder,
        program: programs.join("nix"),
        nix: Nix::new(Places {
            nix: programs,
            units: Units::None,
            ..Places::default()
        }),
    };
    let nix = &bench.nix;

    // Nobody has packed it. That is noticed without compiling anything.
    let plan = bench.plan("{}", 1).await;
    assert!(!nix.download_programs(&plan, |_| {}).await.unwrap());
    let mut said = Vec::new();
    let system = nix.build(&plan, None, |now| said.push(now.text));
    let system = system.await.unwrap();
    assert!(
        said.iter().any(|text| text.starts_with("Compiling Doma")),
        "{said:?}"
    );
    assert_eq!(fs::read_to_string(&system).unwrap().trim(), salt);

    // Packed, and named with its hash. This computer has nothing of it.
    let system = system.to_str().unwrap();
    let all = bench.ask(&["derivation", "show", system]);
    let doma = all.split('"').find_map(|word| {
        let (_, rest) = word.split_once("read doma < ")?;
        rest.split(';').next()
    });
    let doma = doma.unwrap().to_owned();
    let right = bench.hash(&doma);
    bench.ask(&[
        "copy",
        "--to",
        &format!("file://{}", cache.display()),
        &doma,
    ]);
    let forget = || bench.ask(&["store", "delete", system, &doma]);
    forget();
    let listed = format!(r#"{{"{doma}": {{"narHash": "{right}", "narSize": 1}}}}"#);
    let plan = bench.plan(&listed, 2).await;
    assert!(nix.download_programs(&plan, |_| {}).await.unwrap());
    assert_eq!(bench.hash(&doma), right);
    nix.build(&plan, None, |_| {}).await.unwrap();
    forget();

    // Somebody has put another program under its name.
    let place = bench.at("other");
    fs::write(&place, "Give me your files.").unwrap();
    let other = bench.ask(&["store", "add", place.to_str().unwrap()]);
    let other = other.trim();
    bench.ask(&[
        "copy",
        "--to",
        &format!("file://{}", cache.display()),
        other,
    ]);
    let info = |path: &str| cache.join(format!("{}.narinfo", &path["/nix/store/".len()..][..32]));
    let real = fs::read_to_string(info(&doma)).unwrap();
    let swapped = fs::read_to_string(info(other)).unwrap();
    let swapped = swapped.lines().filter(|line| !line.starts_with("CA: "));
    let swapped: Vec<String> = swapped
        .map(|line| line.replace(other, &doma) + "\n")
        .collect();
    fs::write(info(&doma), swapped.concat()).unwrap();
    let refused = nix.download_programs(&plan, |_| {}).await.unwrap_err();
    assert!(
        refused.text.ends_with("the next try downloads it again."),
        "{refused}"
    );
    assert!(!Path::new(&doma).exists(), "it is gone");
    let refused = nix.build(&plan, None, |_| {}).await.unwrap_err();
    assert!(refused.text.contains("names: doma-1.0."), "{refused}");
    // Nobody has named it, so not even the owner's own build takes it from there.
    let unnamed = bench.plan("{}", 3).await;
    let system = nix.build(&unnamed, None, |_| {}).await.unwrap();
    assert_eq!(fs::read_to_string(system).unwrap().trim(), salt);
    // It was built here, so it can be another one.
    fs::write(info(&doma), real).unwrap();
    let wrong = listed.replace(
        &right,
        "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    );
    let plan = bench.plan(&wrong, 4).await;
    nix.build(&plan, None, |_| {}).await.unwrap();
}
