//! `nix/programs.sh`: what goes to GitHub, and what is deleted there. Nix, cache.nixos.org and GitHub are stand-ins.

use serde_json::{Value, json};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

/// Every entry is a list of what GitHub knows about its files, and a folder with them. Only the list counts.
const GH: &str = r#"#!/usr/bin/env bash
set -euo pipefail
if [ "$1" = api ]; then
  case "$*" in
    "api --hostname github.com repos/darkcodi/doma-os/releases/tags/programs")
      echo '{"tag_name":"programs","id":7,"draft":false}' ;;
    "api --hostname github.com --paginate --slurp repos/darkcodi/doma-os/releases/7/assets?per_page=100")
      cat "$HERE/assets" ;;
    "api --hostname github.com repos/darkcodi/doma-os/releases/tags/programs-2")
      echo '{"tag_name":"programs-2","id":8,"draft":false}' ;;
    "api --hostname github.com --paginate --slurp repos/darkcodi/doma-os/releases/8/assets?per_page=100")
      cat "$HERE/mail" ;;
    *) exit 9 ;;
  esac
  exit
fi
[ "$1 $4 $5" = "release --repo amber/doma" ] || { echo "odd: $*" >&2; exit 9; }
what=$2 entry=$HERE/github/$3
[ "$what" = view ] || echo "$what $3 ${*:6}" >> "$HERE/calls"
shift 5
[ "$what" = create ] || [ -d "$entry" ] || { echo "release not found" >&2; exit 1; }
change() { jq "$@" "$entry.json" > "$entry.new"; mv "$entry.new" "$entry.json"; }
case $what in
  create) mkdir -p "$entry"; echo '{"assets":[]}' > "$entry.json" ;;
  view) cat "$entry.json" ;;
  upload)
    [ "$1" = --clobber ]; shift
    for file; do
      cp "$file" "$entry/"
      change --arg name "$file" '.assets |= map(select(.name != $name))
        + [{name: $name, state: "uploaded", createdAt: (now | todate), size: 1}]'
    done ;;
  download)
    [ "$1 $2 $3" = "--pattern *.narinfo --dir" ]
    mkdir -p "$4"
    jq --raw-output '.assets[] | select(.name | endswith(".narinfo")) | "\(.state) \(.name)"' "$entry.json" |
      while read -r state name; do
        [ "$state" = uploaded ] || { echo "HTTP 404: $name" >&2; exit 1; }
        cp "$entry/$name" "$4/"
      done ;;
  delete-asset)
    [ "$2" = --yes ]
    change --arg name "$1" '.assets |= map(select(.name != $name))' ;;
esac
"#;

const NIX: &str = r#"#!/usr/bin/env bash
case "$1 $2" in
  "eval --raw") case "$*" in *#packages.*-linux.finished.text) cat "$HERE/needs" ;; *) printf amber/doma ;; esac ;;
  "build --no-link") echo "/nix/store/$(printf 'f%.0s' {1..32})-doma-finished" ;;
  "path-info --recursive") cat "$HERE/paths.json" ;;
  "store dump-path") echo "$3" ;;
esac
"#;

/// Computers download without an account. Only finished uploads are there.
const CURL: &str = r#"#!/usr/bin/env bash
for word; do [ "${before:-}" != --output ] || to=$word; before=$word; done
file=${before#https://github.com/amber/doma/releases/download/}
if jq --exit-status --arg name "${file#*/}" 'any(.assets[]; .name == $name and .state == "uploaded")' \
  "$HERE/github/${file%%/*}.json" > /dev/null 2>&1
then cat "$HERE/github/$file" > "$to"; printf 200
else printf 404
fi
"#;

const MAIN: &str = "programs-main";
const RELEASES: &str = "programs-releases";
/// Years in which files were uploaded.
const LONG_AGO: u16 = 2020;
const LATELY: u16 = 2999;

/// Nix has 32 letters at the start of a name.
fn path(letter: char) -> String {
    format!("{}-{letter}", letter.to_string().repeat(32))
}

fn info(letter: char) -> String {
    format!("{}.narinfo", letter.to_string().repeat(32))
}

struct Computer(TempDir);

impl Computer {
    /// Has a commit whose programs are `d`, and `c`, which `d` needs.
    fn new() -> Self {
        let computer = Self(TempDir::new().unwrap());
        for (name, text) in [
            ("bin/gh", GH),
            ("bin/nix", NIX),
            ("bin/curl", CURL),
            ("bin/zstd", "#!/bin/sh\nfor to; do :; done\ncat > \"$to\"\n"),
        ] {
            computer.write(name, text);
            let mode = fs::Permissions::from_mode(0o755);
            fs::set_permissions(computer.0.path().join(name), mode).unwrap();
        }
        let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for script in [
            "nix/programs.sh",
            "tests/nix.sh",
            "tests/hooks/pre-push",
            "tools/programs/metadata.txt",
        ] {
            let copy = computer.0.path().join("doma").join(script);
            fs::create_dir_all(copy.parent().unwrap()).unwrap();
            fs::copy(own.join(script), copy).unwrap();
        }
        // `tests/nix.sh` is only a way to the real Nix, and this one is on the way before it.
        computer.git("init --quiet");
        computer.commit();
        let known = |needs: &[char]| {
            let needs = needs
                .iter()
                .map(|letter| format!("/nix/store/{}", path(*letter)));
            json!({"narHash": "sha256:0", "narSize": 1, "references": needs.collect::<Vec<_>>(), "signatures": []})
        };
        let paths = json!({
            format!("/nix/store/{}", path('c')): known(&[]),
            format!("/nix/store/{}", path('d')): known(&['c', 'd']),
            format!("/nix/store/{}-doma-finished", "f".repeat(32)): known(&['d']),
        });
        computer.write("paths.json", &paths.to_string());
        computer.write("needs", &format!("/nix/store/{}", path('d')));
        // Packed for the first time, and its file is committed.
        assert!(computer.run("").0.status.success());
        computer.commit();
        computer
    }

    fn git(&self, arguments: &str) {
        let git = Command::new("git")
            .args(arguments.split(' '))
            .current_dir(self.0.path().join("doma"))
            .status();
        assert!(git.unwrap().success());
    }

    fn commit(&self) {
        self.git("add .");
        self.git("-c user.name=Amber -c user.email=amber@example.com commit --quiet -m Change");
    }

    /// Puts something else in its place in a file.
    fn change(&self, name: &str, from: &str, to: &str) {
        let text = self.read(name);
        assert!(text.contains(from), "{from} in {text}");
        self.write(name, &text.replace(from, to));
    }

    /// What `--check` says, and whether that is good.
    fn check(&self) -> (bool, String) {
        let (output, calls) = self.run("--check");
        assert!(calls.is_empty(), "{calls:?}");
        (
            output.status.success(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    fn write(&self, name: &str, text: &str) {
        let path: PathBuf = self.0.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.path().join(name)).unwrap()
    }

    /// Runs the script. Returns what it said, and what it asked GitHub to change.
    fn run(&self, options: &str) -> (Output, Vec<String>) {
        self.write("calls", "");
        let system = std::env::var("PATH").unwrap();
        let programs = self.0.path().join("bin");
        let output = Command::new("bash")
            .arg(self.0.path().join("doma/nix/programs.sh"))
            .args(options.split_whitespace())
            .args((!options.contains("--check")).then(|| self.0.path().join("pack")))
            .env("HERE", self.0.path())
            .env("PATH", format!("{}:{system}", programs.display()))
            .output()
            .expect("this test needs bash");
        let calls = self.read("calls");
        let calls = calls.lines().filter(|call| !call.starts_with("download "));
        (output, calls.map(str::to_owned).collect())
    }

    fn upload(&self, options: &str) -> Vec<String> {
        let (output, calls) = self.run(options);
        assert!(output.status.success(), "{output:?}");
        calls
    }

    fn files(&self, entry: &str) -> Vec<Value> {
        let known = self.read(&format!("github/{entry}.json"));
        let known: Value = serde_json::from_str(&known).unwrap();
        known["assets"].as_array().unwrap().clone()
    }

    fn names(&self, entry: &str) -> Vec<String> {
        let files = self.files(entry);
        let names = files.iter().map(|file| file["name"].as_str().unwrap());
        let mut names: Vec<String> = names.map(str::to_owned).collect();
        names.sort();
        names
    }

    /// Puts files into both entries, or says something else about those that are there, if there is no text.
    fn put(&self, files: &[(String, String)], year: u16, state: &str) {
        for entry in [MAIN, RELEASES] {
            let mut known = self.files(entry);
            for (name, text) in files {
                if !text.is_empty() {
                    self.write(&format!("github/{entry}/{name}"), text);
                }
                known.retain(|file| file["name"] != **name);
                let time = format!("{year}-01-01T00:00:00Z");
                known.push(json!({"name": name, "state": state, "size": 1, "createdAt": time}));
            }
            let known = json!({"assets": known}).to_string();
            self.write(&format!("github/{entry}.json"), &known);
        }
    }

    /// Both files of a path of this commit.
    fn pack(&self, letter: char) -> [String; 2] {
        let text = self.read(&format!("pack/{}", info(letter)));
        let program = text.lines().find_map(|line| line.strip_prefix("URL: "));
        [info(letter), program.unwrap().to_owned()]
    }
}

/// Both files of a path of another commit.
fn other(letter: char, needs: &[char], program: &str) -> [(String, String); 2] {
    let needs: Vec<String> = needs.iter().map(|letter| path(*letter)).collect();
    let text = format!(
        "StorePath: /nix/store/{}\nURL: {program}.nar.zst\nReferences: {}\n",
        path(letter),
        needs.join(" ")
    );
    [
        (info(letter), text),
        (format!("{program}.nar.zst"), "program".into()),
    ]
}

#[test]
fn an_entry_gets_what_it_does_not_have() {
    let computer = Computer::new();
    let calls = computer.upload("--upload");
    let [[c_info, c], [d_info, d]] = ['c', 'd'].map(|letter| computer.pack(letter));
    // Nobody takes it for a version of Doma, and the programs go before what names them.
    let create = "create programs-main --prerelease --latest=false --title Finished programs";
    assert!(calls[0].starts_with(create), "{calls:?}");
    let last = &calls[calls.len() - 2..];
    let programs = format!("upload programs-main --clobber {c} {d}");
    let infos = format!("upload programs-main --clobber {c_info} {d_info} nix-cache-info");
    assert_eq!(last, [programs, infos]);
    assert!(computer.upload("--upload").is_empty(), "it is all there");

    // The same programs, for good.
    let calls = computer.upload("--upload --release");
    let create = "create programs-releases --prerelease --latest=false --title Finished programs";
    assert!(calls[0].starts_with(create), "{calls:?}");
    assert_eq!(computer.names(RELEASES), computer.names(MAIN));
    assert!(computer.upload("--upload --release").is_empty());
    assert_eq!(computer.run("--release").0.status.code(), Some(2));

    let broken = [(d.clone(), String::new()), (d_info.clone(), String::new())];
    computer.put(&broken, LATELY, "starter");
    for (options, entry) in [("--upload", MAIN), ("--upload --release", RELEASES)] {
        let again = [&d, &d_info].map(|file| format!("upload {entry} --clobber {file}"));
        assert_eq!(computer.upload(options), again);
        assert_eq!(computer.names(entry).len(), 5);
    }
}

#[test]
fn old_programs_of_main_are_deleted_and_those_of_releases_stay() {
    let computer = Computer::new();
    computer.upload("--upload");
    computer.upload("--upload --release");
    let mut left = computer.names(MAIN);

    // This commit still needs something that was there years ago.
    let c = computer.pack('c').map(|name| (name, String::new()));
    computer.put(&c, LONG_AGO, "uploaded");
    computer.put(&other('0', &[], "gone"), LONG_AGO, "uploaded");
    // A younger commit needs this one through another one.
    computer.put(&other('1', &[], "one"), LONG_AGO, "uploaded");
    computer.put(&other('2', &['1', '2'], "two"), LONG_AGO, "uploaded");
    computer.put(&other('3', &['2'], "three"), LATELY, "uploaded");
    // Only its program stays, because a younger one has the same.
    computer.put(&other('4', &[], "three")[..1], LONG_AGO, "uploaded");
    // Nobody finishes this upload any more.
    computer.put(&other('5', &[], "half"), LATELY, "starter");
    let releases = computer.names(RELEASES);

    let (output, calls) = computer.run("--upload");
    assert!(output.status.success(), "{output:?}");
    for (letter, program) in [('1', "one"), ('2', "two"), ('3', "three")] {
        left.extend([info(letter), format!("{program}.nar.zst")]);
    }
    left.sort();
    assert_eq!(computer.names(MAIN), left);
    // It says what it deletes, and nobody can read about a program that is gone.
    let said = String::from_utf8(output.stderr).unwrap();
    let old = format!(
        "deletes {}, /nix/store/{}, uploaded 2020-01-01T00:00:00Z",
        info('0'),
        path('0')
    );
    assert!(said.contains(&old), "{said}");
    let at = |name: &str| {
        let call = format!("delete-asset programs-main {name} --yes");
        calls.iter().position(|one| *one == call).unwrap()
    };
    assert!(at(&info('0')) < at("gone.nar.zst"));

    assert!(computer.upload("--upload --release").is_empty());
    assert_eq!(computer.names(RELEASES), releases);
}

#[test]
fn only_the_entry_of_main_makes_room() {
    let computer = Computer::new();
    computer.upload("--upload");
    computer.upload("--upload --release");
    // Too young to be deleted for its age, but nothing names it.
    let many = (0..993).map(|number| (format!("{number}.nar.zst"), "program".into()));
    computer.put(&many.collect::<Vec<_>>(), LATELY, "uploaded");
    let (output, calls) = computer.run("--upload --release");
    assert_eq!(output.status.code(), Some(1));
    assert!(calls.is_empty());
    let said = String::from_utf8(output.stderr).unwrap();
    assert!(said.contains("programs-releases is full"), "{said}");
    computer.upload("--upload");
    assert_eq!(computer.names(MAIN).len(), 5);
}

const FILE: &str = "doma/nix/programs.json";

/// What the packed `d` says about its own size.
fn known_size(folder: &Path) -> u64 {
    let hash = path('d')[..32].to_owned();
    let info = fs::read_to_string(folder.join(format!("{hash}.narinfo"))).unwrap();
    let size = info
        .lines()
        .find_map(|line| line.strip_prefix("FileSize: "));
    size.unwrap().parse().unwrap()
}

#[test]
fn a_hash_in_the_repository_stays() {
    let computer = Computer::new();
    let first = computer.read(FILE);
    let known: Value = serde_json::from_str(&first).unwrap();
    let system = format!("{}-linux", std::env::consts::ARCH);
    let known = known[&system].as_object().unwrap();
    assert_eq!(known.len(), 2);
    let of_d = &known[&format!("/nix/store/{}", path('d'))];
    let packed = known_size(&computer.0.path().join("pack"));
    assert_eq!(
        *of_d,
        json!({"narHash": "sha256:0", "narSize": 1, "fileSize": packed}),
        "Doma Update says how much there is to download"
    );
    computer.upload("--upload");

    // Another computer has made something else of the same source.
    computer.change("paths.json", "sha256:0", "sha256:1");
    let elsewhere = computer.0.path().join("pack");
    fs::rename(&elsewhere, computer.0.path().join("packed before")).unwrap();
    assert!(computer.upload("--upload").is_empty(), "it takes the first");
    assert_eq!(computer.read(FILE), first);
    let info = computer.read(&format!("pack/{}", info('d')));
    assert!(info.contains("NarHash: sha256:0"), "{info}");

    // If nobody has the first one, a person has to say that another one counts now.
    fs::remove_dir_all(&elsewhere).unwrap();
    fs::remove_file(computer.0.path().join("github/programs-main.json")).unwrap();
    let (output, calls) = computer.run("--upload");
    assert_eq!((output.status.code(), calls), (Some(1), vec![]));
    let said = String::from_utf8(output.stderr).unwrap();
    assert!(said.contains("Nothing was written"), "{said}");
    assert_eq!(computer.read(FILE), first);
}

#[test]
fn a_check_says_what_is_missing_before_a_push() {
    let computer = Computer::new();
    let (good, said) = computer.check();
    assert!(!good && said.contains("isn't on GitHub"), "{said}");
    computer.upload("--upload");
    let (good, said) = computer.check();
    assert!(good, "{said}");
    computer.upload("--upload --release");

    // Somebody has put another program there.
    let there = format!("github/programs-releases/{}", info('d'));
    computer.change(&there, "NarHash: sha256:0", "NarHash: sha256:9");
    let (good, said) = computer.check();
    let other = format!("programs-releases has another /nix/store/{}", path('d'));
    assert!(!good && said.contains(&other), "{said}");
    computer.change(&there, "NarHash: sha256:9", "NarHash: sha256:0");
    // An upload broke off.
    let [_, program] = computer.pack('d');
    computer.put(&[(program.clone(), String::new())], LATELY, "starter");
    let (good, said) = computer.check();
    assert!(!good && said.contains("isn't there"), "{said}");
    computer.put(&[(program, String::new())], LATELY, "uploaded");

    // The code has changed, and nobody has packed it.
    computer.write("needs", &format!("/nix/store/{}", path('b')));
    let (good, said) = computer.check();
    let new = format!("doesn't name /nix/store/{}", path('b'));
    assert!(!good && said.contains(&new), "{said}");
    // It is the file of the commit that counts, not what lies here.
    fs::remove_file(computer.0.path().join(FILE)).unwrap();
    computer.commit();
    computer.write(FILE, "{}");
    let (good, said) = computer.check();
    assert!(!good && said.contains("has no nix/programs.json"), "{said}");
}

/// Only a real push asks `tests/hooks/pre-push`, and only about main.
#[test]
fn main_is_not_pushed_without_its_programs() {
    let computer = Computer::new();
    computer.git("config core.hooksPath tests/hooks");
    computer.git("init --quiet --bare ../there");
    let push = |branch: &str| {
        let system = std::env::var("PATH").unwrap();
        let programs = computer.0.path().join("bin");
        let git = Command::new("git")
            .args([
                "push",
                "--quiet",
                "../there",
                &format!("HEAD:refs/heads/{branch}"),
            ])
            .current_dir(computer.0.path().join("doma"))
            .env("HERE", computer.0.path())
            .env("PATH", format!("{}:{system}", programs.display()))
            .output();
        git.unwrap()
    };
    assert!(push("next").status.success());
    let refused = push("main");
    let said = String::from_utf8(refused.stderr).unwrap();
    assert!(
        !refused.status.success() && said.contains("Don't push yet"),
        "{said}"
    );
    computer.upload("--upload");
    assert!(push("main").status.success());
}

#[test]
fn archives_are_checked_at_the_pushed_commit_even_after_another_app_edit() {
    let computer = Computer::new();
    computer.upload("--upload");
    let head = || {
        let result = Command::new("git")
            .current_dir(computer.0.path().join("doma"))
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap();
        assert!(result.status.success());
        String::from_utf8(result.stdout).unwrap().trim().to_string()
    };
    let base = head();
    computer.write("doma/apps/calculator/src/main.rs", "first");
    computer.write("doma/crates/mail/src/lib.rs", "mail");
    computer.commit();
    let sha = "a".repeat(64);
    let name = format!("doma-calculator-{sha}.tar.zst");
    let mail = format!("doma-mail-{sha}.tar.zst");
    let pin = json!({
        "format":1, "system":"x86_64-linux", "version":"0.2.7",
        "base":base, "baseNarHash":"sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=", "source":head(),
        "programs":{
            "doma-calculator":{"bucket":"programs", "archive":name, "sha256":sha,
                "fileSize":123, "binarySha256":sha, "unpackedSize":456},
            "doma-mail":{"bucket":"programs-2", "archive":mail, "sha256":sha,
                "fileSize":123, "binarySha256":sha, "unpackedSize":456}
        }
    });
    computer.write("doma/nix/archives.json", &pin.to_string());
    computer.commit();
    let packed = head();
    let asset =
        json!({"name":name, "size":123, "digest":format!("sha256:{sha}"), "state":"uploaded"});
    let inventory = json!([[], [asset]]);
    computer.write("assets", &inventory.to_string());
    computer.write("mail", "[[]]");
    let (good, said) = computer.check();
    assert!(
        !good && said.contains("incorrect archive in programs-2"),
        "{said}"
    );
    let mut second = inventory.clone();
    second[1][0]["name"] = json!(mail);
    computer.write("mail", &second.to_string());
    let (good, said) = computer.check();
    assert!(good, "{said}");
    for (field, value) in [
        ("name", json!("missing")),
        ("size", json!(122)),
        ("digest", Value::Null),
        ("digest", json!("sha256:wrong")),
        ("state", json!("starter")),
    ] {
        let mut bad = inventory.clone();
        bad[1][0][field] = value;
        computer.write("assets", &bad.to_string());
        let (good, said) = computer.check();
        assert!(
            !good && said.contains("incorrect archive"),
            "{field}: {said}"
        );
    }
    computer.write("assets", &inventory.to_string());
    computer.write("doma/docs/readme.md", "updated");
    computer.commit();
    assert!(computer.check().0);
    computer.write("doma/apps/calculator/src/main.rs", "second");
    computer.commit();
    let (good, said) = computer.check();
    assert!(!good && said.contains("sources changed"), "{said}");
    let (result, calls) = computer.run(&format!("--check --commit {packed}"));
    assert!(result.status.success() && calls.is_empty(), "{result:?}");
}
