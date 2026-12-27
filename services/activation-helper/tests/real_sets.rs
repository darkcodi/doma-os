//! Sets of apps with the real Nix, and a maker without nixpkgs. Run it as `real_nix.rs` says.

use doma_activation_helper::nix::Nix;
use doma_activation_helper::places::{Places, Units};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Has the shape of the real one: a function that takes a list of names as text.
const MAKER: &str = r#"{ apps ? "[]" }:
if builtins.elem "blendr" (builtins.fromJSON apps) then
  throw "software.apps: nixpkgs has no package named \"blendr\"."
else
  derivation {
    name = "doma-apps";
    system = "x86_64-linux";
    builder = "/bin/sh";
    args = [ "-c" "printf %s \"$list\" > $out" ];
    list = apps;
    salt = "SALT";
  }
"#;

#[tokio::test]
#[ignore = "needs Nix"]
async fn a_set_is_made_kept_and_made_again() {
    let programs = PathBuf::from(std::env::var_os("DOMA_TEST_NIX").unwrap());
    let folder = tempfile::tempdir().unwrap();
    let ask = |arguments: &[&str]| {
        let output = Command::new(programs.join("nix"))
            .args(["--extra-experimental-features", "nix-command"])
            .args(arguments)
            .env("NIX_REMOTE", "daemon")
            .output()
            .unwrap();
        assert!(output.status.success(), "{arguments:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let text = folder.path().join("make-apps.nix");
    let salt = folder.path().file_name().unwrap().to_str().unwrap();
    fs::write(&text, MAKER.replace("SALT", salt)).unwrap();
    let maker = PathBuf::from(ask(&["store", "add", text.to_str().unwrap()]));
    let nix = Nix::new(Places {
        nix: programs.clone(),
        units: Units::None,
        ..Places::default()
    });
    let apps = |names: &[&str]| -> Vec<String> { names.iter().map(|n| n.to_string()).collect() };

    // Nothing of a name is code or a word for a shell.
    let odd = r#"a"; ${builtins.abort "x"} $(reboot) 'b"#;
    let wanted = apps(&["krita", odd, "blender"]);
    let plan = nix.work_out_set(&maker, &wanted, None).await.unwrap();
    let link = folder.path().join("root");
    let set = nix.build_set(&plan, Some(&link), |_| {}).await.unwrap();
    assert_eq!(fs::canonicalize(&link).unwrap(), set);
    let made = fs::read_to_string(&set).unwrap();
    let made: Vec<String> = serde_json::from_str(&made).unwrap();
    assert_eq!(made, [odd, "blender", "krita"]);

    // Nothing keeps a plan. One that is gone is worked out once more.
    let plan_of = ask(&["path-info", "--derivation", set.to_str().unwrap()]);
    fs::remove_file(&link).unwrap();
    ask(&["store", "delete", set.to_str().unwrap(), &plan_of]);
    assert!(!Path::new(&plan_of).exists() && !set.exists());
    let again = nix.build_set(&plan, Some(&link), |_| {}).await.unwrap();
    assert_eq!(again, set);
    assert!(set.exists());

    // This maker doesn't know what to do with a set that is there.
    let same = nix.work_out_set(&maker, &wanted, Some(&set)).await;
    assert_eq!(same.unwrap(), plan);
    let wrong = apps(&["krita", "blendr"]);
    let error = nix.work_out_set(&maker, &wrong, None).await;
    assert_eq!(
        error.unwrap_err().text,
        "software.apps: nixpkgs has no package named \"blendr\"."
    );
}
