//! The pre-push gate checks a committed inventory with read-only stand-ins.
//! Retired packing commands must never reach a compiler or a remote service.

use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::TempDir;

#[allow(dead_code)]
#[path = "../../../services/build-server/src/folder/recipe.rs"]
mod recipe;

const PIN: &str = "nix/archives.json";
const GH: &str = r#"#!/usr/bin/env bash
set -eu
echo "$*" >> "$HERE/calls"
case "$*" in
  "api --hostname github.com repos/darkcodi/doma-os/releases/tags/programs")
    echo '{"tag_name":"programs","id":7,"draft":false}' ;;
  "api --hostname github.com --paginate --slurp repos/darkcodi/doma-os/releases/7/assets?per_page=100")
    cat "$HERE/retained" ;;
  "api --hostname github.com repos/darkcodi/doma-os/releases/tags/programs-2")
    echo '{"tag_name":"programs-2","id":8,"draft":false}' ;;
  "api --hostname github.com --paginate --slurp repos/darkcodi/doma-os/releases/8/assets?per_page=100")
    cat "$HERE/changed" ;;
  *) exit 9 ;;
esac
"#;

const NIX: &str = r##"#!/usr/bin/env bash
set -eu
echo "nix $*" >> "$HERE/calls"
case "$*" in
  "eval --raw --option allow-import-from-derivation false "*".finished.text") cat "$HERE/needs" ;;
  "derivation show git+file://"*"#packages.x86_64-linux.build-server-tools") cat "$HERE/tool-list" ;;
  "derivation show /nix/store/"*) cat "$HERE/tool-parts" ;;
  *) exit 9 ;;
esac
"##;

const CURL: &str = r#"#!/usr/bin/env bash
set -eu
echo "curl $*" >> "$HERE/calls"
for word; do [ "${before:-}" != --output ] || to=$word; before=$word; done
case "$before" in
  https://github.com/darkcodi/doma-os/releases/download/programs-releases/*.narinfo)
    cat "$HERE/info" > "$to" ;;
  https://github.com/darkcodi/doma-os/releases/download/programs-releases/*.nar.zst)
    [[ "$*" = *"--head"* ]] && [ -e "$HERE/program" ] ;;
  */requests)
    [[ "$*" = *"--head"* ]]
    sed -n 's/^url = "\(.*\)"$/\1/p' "$before" | while read -r url; do
      if grep -q "^$(basename "$url" .narinfo)$" "$HERE/cached"; then echo "200 $url"; else echo "404 $url"; fi
    done ;;
  *) exit 9 ;;
esac
"#;

struct Computer(TempDir);

impl Computer {
    fn new() -> Self {
        let pc = Self(TempDir::new().unwrap());
        for (name, text) in [("bin/gh", GH), ("bin/curl", CURL), ("tests/nix.sh", NIX)] {
            pc.write(name, text);
            fs::set_permissions(pc.0.path().join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for name in [
            "nix/build-tools.sh",
            "nix/programs.sh",
            "tests/hooks/pre-push",
            "tools/programs/metadata.txt",
            "services/build-server/src/folder/recipe.rs",
        ] {
            let dest = pc.0.path().join(name);
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            fs::copy(root.join(name), dest).unwrap();
        }
        pc.git("init -q");
        pc.commit();
        pc
    }

    fn git(&self, arguments: &str) -> String {
        let result = Command::new("git")
            .args(arguments.split_whitespace())
            .current_dir(self.0.path())
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    }

    fn commit(&self) -> String {
        self.git("add nix tests services tools");
        self.git("-c user.name=Amber -c user.email=amber@example.com commit -qm Change");
        self.git("rev-parse HEAD")
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.0.path().join("calls")).unwrap()
    }

    fn run(&self, command: &str, input: &str) -> Output {
        self.write("calls", "");
        let path = std::env::var("PATH").unwrap();
        let root = self.0.path();
        let mut child = Command::new("bash")
            .args(command.split_whitespace())
            .current_dir(root)
            .env("HERE", root)
            .env("PATH", format!("{}/bin:{path}", root.display()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn check(&self, args: &str, good: bool) {
        let result = self.run(&format!("nix/programs.sh --check {args}"), "");
        assert_eq!(result.status.success(), good, "{result:?}");
    }

    fn prepare(&self, version: &str) -> Value {
        self.write("nix/archives/artifacts.nix", "marker");
        let source = self.commit();
        let mut pin = json!({
            "format": 2, "version": version, "source": source,
            "system": "x86_64-linux", "programs": {}
        });
        let mut retained = vec![];
        let mut changed = vec![];
        let names = recipe::PROGRAMS
            .iter()
            .copied()
            .chain(["doma-boot-menu.efi"])
            .chain(version.ends_with(".0").then_some("doma-try"));
        for (index, name) in names.enumerate() {
            let sha = format!("{index:064x}");
            let archive = format!("{name}-{sha}.tar.zst");
            let (bucket, inventory) = if name == "doma-activation-helper" {
                ("programs-2", &mut changed)
            } else {
                ("programs", &mut retained)
            };
            pin["programs"][name] = json!({
                "bucket": bucket, "archive": archive, "sha256": sha, "fileSize": 123,
                "binarySha256": "b".repeat(64), "unpackedSize": 456
            });
            inventory.push(json!({
                "name": archive, "size": 123, "digest": format!("sha256:{sha}"), "state": "uploaded"
            }));
        }
        self.write(PIN, &pin.to_string());
        self.commit();
        self.write("retained", &json!([[], retained]).to_string());
        self.write("changed", &json!([changed]).to_string());
        pin
    }
}

#[test]
fn retired_commands_and_missing_pins_never_start_a_build() {
    let pc = Computer::new();
    for args in [
        "out",
        "--upload out",
        "--upload --release out",
        "--commit HEAD out",
    ] {
        let result = pc.run(&format!("nix/programs.sh {args}"), "");
        assert_eq!(result.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&result.stderr).contains("prepare-programs --all"));
        assert!(pc.calls().is_empty());
    }
    pc.write("nix/archives/artifacts.nix", "marker");
    pc.write("nix/programs.json", "{}");
    pc.commit();
    pc.git("tag v1.2.3");
    for args in ["", "--commit v1.2.3"] {
        pc.check(args, false);
        assert!(pc.calls().is_empty());
    }
}

#[test]
fn the_first_complete_pin_must_remove_the_legacy_list() {
    let pc = Computer::new();
    pc.write("nix/programs.json", "{}");
    pc.prepare("1.2.3");
    pc.check("", false);
    assert!(pc.calls().is_empty());
    pc.git("rm -q nix/programs.json");
    pc.commit();
    pc.check("", true);
    pc.write("nix/programs.json", "other");
    pc.commit();
    pc.check("", false);
    assert!(pc.calls().is_empty());
}

#[test]
fn push_checks_each_archive_at_the_pushed_commit_without_nix() {
    let pc = Computer::new();
    let pin = pc.prepare("1.2.3");
    pc.check("", true);
    assert_eq!(pc.calls().lines().count(), 4);
    assert!(pc.calls().lines().all(|line| line.starts_with("api ")));
    pc.write("nix/released.nix", "new tag");
    let packed = pc.commit();
    pc.check("", true);
    pc.write("services/helper/src/main.rs", "new code");
    let stale = pc.commit();
    let pre_push = |sha: &str, branch: &str| {
        let line = format!("HEAD {sha} refs/heads/{branch} {}\n", "0".repeat(40));
        pc.run("tests/hooks/pre-push", &line)
    };
    assert!(pre_push(&stale, "next").status.success());
    let refused = pre_push(&stale, "main");
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("sources changed"));
    assert!(pc.calls().is_empty());
    pc.write(PIN, "uncommitted changes");
    assert!(pre_push(&packed, "main").status.success());
    // The first one in each list.
    for (file, name) in [
        ("retained", recipe::PROGRAMS[0]),
        ("changed", "doma-activation-helper"),
    ] {
        let path = pc.0.path().join(file);
        let original = fs::read_to_string(path).unwrap();
        for (field, bad) in [
            ("state", json!("starter")),
            ("digest", Value::Null),
            ("digest", json!("sha256:wrong")),
            ("size", json!(122)),
            ("name", json!("missing")),
        ] {
            let mut pages: Value = serde_json::from_str(&original).unwrap();
            let page = pages.as_array_mut().unwrap().last_mut().unwrap();
            assert_eq!(page[0]["name"], pin["programs"][name]["archive"]);
            page[0][field] = bad;
            pc.write(file, &pages.to_string());
            assert!(
                !pre_push(&packed, "main").status.success(),
                "{file}: {field}"
            );
        }
        pc.write(file, &original);
    }
}

/// The first start of a build server gets its tools, and compiles what cache.nixos.org does not have.
#[test]
fn a_push_waits_until_the_cache_has_every_build_tool() {
    let pc = Computer::new();
    pc.write("nix/build-tools.nix", "marker");
    pc.prepare("1.2.3");
    let (rust, clippy) = ("a".repeat(32), "b".repeat(32));
    let needs =
        json!({"rust.drv": {"outputs": ["dev", "out"]}, "clippy.drv": {"outputs": ["out"]}});
    let tools = json!({"derivations": {"tools.drv": {"inputs": {"drvs": needs}}}}).to_string();
    let parts = json!({"derivations": {
        "rust.drv": {"outputs": {
            "dev": {"path": format!("{}-rust-dev", "c".repeat(32))},
            "out": {"path": format!("{rust}-rust-1.2")},
            "doc": {"path": format!("{}-rust-doc", "d".repeat(32))},
        }},
        "clippy.drv": {"outputs": {"out": {"path": format!("{clippy}-clippy-1.2")}}},
    }});
    pc.write("tool-list", &tools);
    pc.write("tool-parts", &parts.to_string());
    // Nobody needs the documentation, so nobody asks for it.
    pc.write("cached", &format!("{rust}\n{clippy}\n{}\n", "c".repeat(32)));
    pc.check("", true);
    let refused = |why: &str| {
        let result = pc.run("nix/programs.sh --check", "");
        assert!(!result.status.success());
        let said = String::from_utf8_lossy(&result.stderr);
        assert!(said.contains(why), "{said}");
    };
    pc.write("cached", &format!("{rust}\n{}\n", "c".repeat(32)));
    refused("would compile clippy-1.2.");
    for list in [
        "{}",
        r#"{"derivations":{"tools.drv":{"inputs":{"drvs":{}}}}}"#,
    ] {
        pc.write("tool-list", list);
        refused("what the tools are made of");
    }
    pc.write("tool-list", &tools);
    pc.write("tool-parts", r#"{"derivations":{}}"#);
    refused("where the parts of the tools are");
}

#[test]
fn an_installer_pin_requires_try_and_a_patch_excludes_it() {
    let pc = Computer::new();
    let pin = pc.prepare("1.3.0");
    pc.check("", true);
    for field in ["doma-try", "doma-boot-menu.efi", "doma-activation-helper"] {
        let mut missing = pin.clone();
        missing["programs"].as_object_mut().unwrap().remove(field);
        pc.write(PIN, &missing.to_string());
        pc.commit();
        pc.check("", false);
        assert!(pc.calls().is_empty());
    }
    let mut patch = pin;
    patch["version"] = json!("1.3.1");
    pc.write(PIN, &patch.to_string());
    pc.commit();
    pc.check("", false);
    assert!(pc.calls().is_empty());
}

#[test]
fn only_an_explicit_legacy_tag_checks_the_permanent_nix_cache() {
    let pc = Computer::new();
    let system = format!("{}-linux", std::env::consts::ARCH);
    let path = format!("/nix/store/{}-doma", "c".repeat(32));
    let list = json!({system: {&path: {"narHash": "sha256:good"}}});
    pc.write("nix/programs.json", &list.to_string());
    pc.write("needs", &path);
    pc.write(
        "info",
        &format!("NarHash: sha256:good\nURL: {}.nar.zst\n", "a".repeat(64)),
    );
    pc.write("program", "");
    let rev = pc.commit();
    pc.git("tag v0.1.0");
    pc.check(&format!("--commit {rev}"), false);
    assert!(pc.calls().is_empty());
    pc.check("--commit v0.1.0", true);
    fs::remove_file(pc.0.path().join("program")).unwrap();
    pc.check("--commit v0.1.0", false);
    pc.write("program", "");
    pc.write(
        "info",
        &format!("NarHash: sha256:bad\nURL: {}.nar.zst\n", "a".repeat(64)),
    );
    pc.check("--commit v0.1.0", false);
}

/// `nix/package.nix` makes a program of each file in `src/bin`, named as the file, and of what is on the list in `Cargo.toml`. Cargo goes by that
/// list, and by `src/main.rs`.
#[test]
fn a_file_in_src_bin_has_the_name_of_its_program() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut seen = 0;
    for folder in ["apps", "crates", "services"] {
        for package in fs::read_dir(root.join(folder)).unwrap() {
            let folder = package.unwrap().path();
            let file = folder.join("Cargo.toml");
            let text = fs::read_to_string(&file).unwrap();
            let manifest: toml::Table = text.parse().unwrap();
            let programs = manifest.get("bin").and_then(toml::Value::as_array);
            // Cargo adds `src/main.rs` to a list that doesn't have it, and the package would go without.
            if let Some(programs) = programs.filter(|_| folder.join("src/main.rs").exists()) {
                let own = &manifest["package"]["name"];
                let has_main = programs.iter().any(|program| match program.get("path") {
                    Some(path) => path.as_str() == Some("src/main.rs"),
                    None => program.get("name") == Some(own),
                });
                assert!(has_main, "{}", file.display());
            }
            for program in programs.into_iter().flatten() {
                let Some(path) = program.get("path").and_then(toml::Value::as_str) else {
                    continue;
                };
                if let Some(own) = path.strip_prefix("src/bin/") {
                    let name = own.trim_end_matches("/main.rs").trim_end_matches(".rs");
                    assert_eq!(Some(name), program["name"].as_str(), "{}", file.display());
                    seen += 1;
                }
            }
        }
    }
    assert!(seen > 0);
}
