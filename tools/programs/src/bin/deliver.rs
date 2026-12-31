//! Add only the new archives of the checked commit to existing GitHub releases.
//! This command never creates a release or tag, deletes a file or uploads the manifest.
use anyhow::{Context, Result, bail, ensure};
use doma_programs::{Manifest, Program, verify};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::{Command, Stdio},
};

const REPO: &str = "darkcodi/doma-os";
const MAX_ASSETS: usize = 1000;

#[derive(Debug, PartialEq)]
enum Mode {
    Plan,
    Check,
    Upload,
}

#[derive(Deserialize)]
struct Release {
    id: u64,
    tag_name: String,
    draft: bool,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

fn output(cmd: &mut Command) -> Result<Vec<u8>> {
    let result = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("running {cmd:?}"))?;
    ensure!(result.status.success(), "{cmd:?} failed");
    Ok(result.stdout)
}

type Run<'a> = dyn FnMut(&mut Command) -> Result<Vec<u8>> + 'a;

fn inventory(bucket: &str, run: &mut Run<'_>) -> Result<BTreeMap<String, Asset>> {
    let endpoint = format!("repos/{REPO}/releases");
    let api = || {
        let mut gh = Command::new("gh");
        gh.args(["api", "--hostname", "github.com"]);
        gh
    };
    let release: Release =
        serde_json::from_slice(&run(api().arg(format!("{endpoint}/tags/{bucket}")))?)?;
    ensure!(
        release.tag_name == bucket && !release.draft,
        "expected a published bucket {bucket}"
    );
    let pages: Vec<Vec<Asset>> = serde_json::from_slice(&run(api()
        .args(["--paginate", "--slurp"])
        .arg(format!("{endpoint}/{}/assets?per_page=100", release.id)))?)?;
    ensure!(!pages.is_empty(), "no inventory for {bucket}");
    let mut assets = BTreeMap::new();
    for asset in pages.into_iter().flatten() {
        ensure!(
            assets.insert(asset.name.clone(), asset).is_none(),
            "duplicate asset in {bucket}"
        );
    }
    Ok(assets)
}

// Inspect every bucket before adding anything. Only files that passed the
// differential stage check may be absent, and none may be absent after upload.
fn missing<'a>(
    manifest: &'a Manifest,
    stage: Option<&Path>,
    run: &mut Run<'_>,
) -> Result<Vec<&'a Program>> {
    let programs = manifest.programs.values();
    let buckets: BTreeSet<_> = programs.clone().map(|p| &p.bucket).collect();
    let mut pending = vec![];
    for bucket in buckets {
        let assets = inventory(bucket, run).with_context(|| format!("reading {bucket}"))?;
        let mut count = assets.len();
        for program in programs.clone().filter(|p| &p.bucket == bucket) {
            let name = &program.archive;
            if let Some(asset) = assets.get(name) {
                ensure!(
                    asset.state == "uploaded"
                        && asset.size == program.file_size
                        && asset.digest.as_deref() == Some(&format!("sha256:{}", program.sha256)),
                    "{bucket}/{name} is incomplete or has a different size or SHA-256"
                );
            } else {
                ensure!(
                    stage.is_some_and(|dir| dir.join(name).is_file()),
                    "missing {bucket}/{name}"
                );
                count += 1;
                pending.push(program);
            }
        }
        ensure!(
            count <= MAX_ASSETS,
            "{bucket} would have {count} files, over the limit of {MAX_ASSETS}"
        );
    }
    Ok(pending)
}

fn deliver(
    mode: Mode,
    pinned: &Path,
    previous: Option<&Path>,
    out: &Path,
    run: &mut Run<'_>,
) -> Result<()> {
    let manifest = verify(pinned, previous, out)?;
    let stage = (mode != Mode::Check).then_some(out);
    let pending = missing(&manifest, stage, run)?;
    if pending.is_empty() {
        println!(
            "All archives for {} are present and checked.",
            manifest.version
        );
        return Ok(());
    }
    for p in &pending {
        println!("Missing {}/{} ({} bytes)", p.bucket, p.archive, p.file_size);
    }
    if mode == Mode::Plan {
        return Ok(());
    }

    // Upload a private, verified copy. A later change to OUT must never put
    // different bytes under a permanent name while a request is in flight.
    let copy = tempfile::tempdir()?;
    let dir = copy.path();
    fs::copy(out.join("programs.json"), dir.join("programs.json"))?;
    for p in manifest.programs.values() {
        let path = out.join(&p.archive);
        if path.is_file() {
            fs::copy(path, dir.join(&p.archive))?;
        }
    }
    verify(pinned, previous, dir)?;
    upload(dir, pending, run)?;
    missing(&manifest, None, run)?;
    println!(
        "Checked all archives for {} after upload.",
        manifest.version
    );
    Ok(())
}

// Give gh all the missing assets of each bucket in one invocation. A retry
// consults the inventory again, including uploads completed before a failure.
fn upload(dir: &Path, pending: Vec<&Program>, run: &mut Run<'_>) -> Result<()> {
    let mut buckets = BTreeMap::<_, Vec<_>>::new();
    for p in pending {
        buckets.entry(&p.bucket).or_default().push(&p.archive);
    }
    for (bucket, files) in buckets {
        run(Command::new("gh")
            .current_dir(dir)
            .args([
                "release",
                "upload",
                "--repo",
                &format!("github.com/{REPO}"),
                bucket,
            ])
            .args(files))?;
    }
    Ok(())
}

// PREVIOUS is a convenience for the caller. Only the pin in the original
// source commit determines which files count as retained.
fn previous_pin(
    repo: &Path,
    source: &str,
    supplied: &str,
) -> Result<Option<tempfile::NamedTempFile>> {
    let present = output(Command::new("git").current_dir(repo).args([
        "ls-tree",
        source,
        "--",
        "nix/archives.json",
    ]))?;
    if present.is_empty() {
        ensure!(
            supplied == "-",
            "this source had no previous pin. Use - for PREVIOUS."
        );
        return Ok(None);
    }
    ensure!(
        supplied != "-",
        "this source already had a pin. Supply PREVIOUS."
    );
    let bytes = output(Command::new("git").current_dir(repo).args([
        "cat-file",
        "blob",
        &format!("{source}:nix/archives.json"),
    ]))?;
    ensure!(
        fs::read(supplied)? == bytes,
        "PREVIOUS differs from the pin at {source}"
    );
    let previous = tempfile::NamedTempFile::new()?;
    fs::write(previous.path(), bytes)?;
    Ok(Some(previous))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (mode, previous, out) = match args.as_slice() {
        [previous, out] => (Mode::Plan, previous, out),
        [flag, previous, out] if flag == "--check" => (Mode::Check, previous, out),
        [flag, previous, out] if flag == "--upload" => (Mode::Upload, previous, out),
        _ => bail!(
            "usage: deliver [--check | --upload] PREVIOUS OUT\nRun from the repository root. Use - for PREVIOUS on the first patch of a base."
        ),
    };
    let head = String::from_utf8(output(Command::new("git").args(["rev-parse", "HEAD"]))?)?;
    let head = head.trim();
    let data = output(Command::new("git").args([
        "cat-file",
        "blob",
        &format!("{head}:nix/archives.json"),
    ]))?;
    ensure!(
        fs::read("nix/archives.json")? == data,
        "nix/archives.json differs from HEAD"
    );
    let pin = tempfile::NamedTempFile::new()?;
    fs::write(pin.path(), data)?;
    let manifest = Manifest::read(pin.path())?;
    let root = Path::new(".");
    manifest.check_source(root, head)?;
    let before = previous_pin(root, &manifest.source, previous)?;
    deliver(
        mode,
        pin.path(),
        before.as_ref().map(|file| file.path()),
        Path::new(out),
        &mut output,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_programs::{Pack, pack};
    use serde_json::{Value, json};
    use std::{env, os::unix::fs::PermissionsExt};

    // The first patch replaced Calculator. Only Mail is in the next upload.
    fn stage(root: &Path) -> Result<Manifest> {
        let exe = env::split_paths(&env::var_os("PATH").unwrap())
            .map(|dir| dir.join("true"))
            .find(|p| p.is_file())
            .unwrap();
        let base = root.join("base");
        fs::create_dir(&base)?;
        let mut old = fs::read(&exe)?;
        old.push(1);
        let first = root.join("first");
        let next = root.join("next");
        let build = |app: &str, bucket, previous, out: &Path| {
            let binary = root.join(app);
            fs::copy(&exe, &binary)?;
            fs::set_permissions(&binary, fs::Permissions::from_mode(0o755))?;
            fs::write(base.join(app), &old)?;
            pack(Pack {
                version: "0.2.7",
                base: &"a".repeat(40),
                base_nar_hash: "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                source: &"b".repeat(40),
                base_bin: &base,
                binaries: &[binary],
                bucket,
                previous,
                out,
            })
        };
        build("doma-calculator", "programs", None, &first)?;
        let manifest = build(
            "doma-mail",
            "programs-2",
            Some(&first.join("programs.json")),
            &next,
        )?;
        fs::copy(next.join("programs.json"), root.join("pin"))?;
        Ok(manifest)
    }

    fn asset(p: &Program) -> Value {
        json!({"name":p.archive,"state":"uploaded","size":p.file_size,"digest":format!("sha256:{}", p.sha256)})
    }

    #[test]
    fn pins_the_previous_manifest_and_refuses_stale_app_sources() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut manifest = stage(root)?;
        let repo = root.join("repo");
        fs::create_dir_all(repo.join("apps/mail/src"))?;
        let git = |args: &[&str]| output(Command::new("git").current_dir(&repo).args(args));
        let commit = || -> Result<String> {
            git(&["add", "."])?;
            git(&[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-qm",
                "Change",
            ])?;
            Ok(String::from_utf8(git(&["rev-parse", "HEAD"])?)?
                .trim()
                .to_owned())
        };
        git(&["init", "-q"])?;
        fs::write(repo.join("apps/mail/src/main.rs"), "first")?;
        let first = commit()?;
        assert!(previous_pin(&repo, &first, "-")?.is_none());
        fs::create_dir(repo.join("nix"))?;
        let legacy = repo.join("nix/programs.json");
        fs::write(&legacy, "{}")?;
        let previous = root.join("first/programs.json");
        fs::copy(&previous, repo.join("nix/archives.json"))?;
        manifest.source = commit()?;
        let provided = previous.to_str().unwrap();
        assert!(previous_pin(&repo, &manifest.source, provided)?.is_some());
        assert!(previous_pin(&repo, &manifest.source, "-").is_err());
        assert!(previous_pin(&repo, &first, provided).is_err());
        fs::write(&previous, "different")?;
        assert!(previous_pin(&repo, &manifest.source, provided).is_err());
        fs::write(
            repo.join("nix/archives.json"),
            serde_json::to_vec(&manifest)?,
        )?;
        fs::write(repo.join("README.md"), "Release notes")?;
        let pinned = commit()?;
        manifest.check_source(&repo, &pinned)?;
        fs::remove_file(&legacy)?;
        let removed = commit()?;
        assert!(manifest.check_source(&repo, &removed).is_err());
        let mut complete = manifest.clone();
        complete.format = 2;
        assert!(complete.check_source(&repo, &pinned).is_err());
        complete.check_source(&repo, &removed)?;
        fs::write(repo.join("apps/mail/src/main.rs"), "second")?;
        assert!(manifest.check_source(&repo, &commit()?).is_err());
        manifest.check_source(&repo, &pinned)?;
        assert!(manifest.check_source(&repo, &first).is_err());
        Ok(())
    }

    struct Fake {
        calculator: Value,
        mail: Value,
        uploads: usize,
        drop_upload: bool,
    }

    impl Fake {
        fn run(&mut self, root: &Path, mode: Mode, manifest: &Manifest) -> Result<()> {
            let mail = &manifest.programs["doma-mail"];
            let out = root.join("next");
            deliver(
                mode,
                &root.join("pin"),
                Some(&root.join("first/programs.json")),
                &out,
                &mut |cmd| {
                    assert_eq!(cmd.get_program(), "gh");
                    let args: Vec<_> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
                    let response = match args.as_slice() {
                        [
                            "api",
                            "--hostname",
                            "github.com",
                            "repos/darkcodi/doma-os/releases/tags/programs",
                        ] => json!({"tag_name":"programs","draft":false,"id":7}),
                        [
                            "api",
                            "--hostname",
                            "github.com",
                            "repos/darkcodi/doma-os/releases/tags/programs-2",
                        ] => json!({"tag_name":"programs-2","draft":false,"id":8}),
                        [
                            "api",
                            "--hostname",
                            "github.com",
                            "--paginate",
                            "--slurp",
                            "repos/darkcodi/doma-os/releases/7/assets?per_page=100",
                        ] => self.calculator.clone(),
                        [
                            "api",
                            "--hostname",
                            "github.com",
                            "--paginate",
                            "--slurp",
                            "repos/darkcodi/doma-os/releases/8/assets?per_page=100",
                        ] => self.mail.clone(),
                        [
                            "release",
                            "upload",
                            "--repo",
                            "github.com/darkcodi/doma-os",
                            "programs-2",
                            name,
                        ] => {
                            assert_eq!(*name, mail.archive);
                            let src = cmd.get_current_dir().unwrap();
                            assert_ne!(src, out);
                            assert_eq!(fs::read(src.join(name))?, fs::read(out.join(name))?);
                            self.uploads += 1;
                            if !self.drop_upload {
                                self.mail = json!([[asset(mail)]]);
                            }
                            return Ok(vec![]);
                        }
                        _ => panic!("unexpected gh command {cmd:?}"),
                    };
                    Ok(serde_json::to_vec(&response)?)
                },
            )
        }
    }

    #[test]
    fn groups_only_missing_system_files_by_permanent_bucket() -> Result<()> {
        let file = |name: &str, bucket: &str| Program {
            archive: format!("{name}-{}.tar.zst", "a".repeat(64)),
            bucket: bucket.into(),
            sha256: "a".repeat(64),
            file_size: 1,
            binary_sha256: "b".repeat(64),
            unpacked_size: 2,
        };
        let desktop = file("doma-compositor", "programs-2");
        let helper = file("doma-activation-helper", "programs-2");
        let generator = file("doma-splash", "programs");
        let mut calls = vec![];
        upload(
            Path::new("/verified"),
            vec![&desktop, &generator, &helper],
            &mut |cmd| {
                assert_eq!(cmd.get_current_dir(), Some(Path::new("/verified")));
                calls.push(
                    cmd.get_args()
                        .map(|a| a.to_str().unwrap().to_owned())
                        .collect::<Vec<_>>(),
                );
                Ok(Vec::new())
            },
        )?;
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0][4..], ["programs", &generator.archive]);
        assert_eq!(
            calls[1][4..],
            ["programs-2", &desktop.archive, &helper.archive]
        );
        assert!(calls.iter().flatten().all(|arg| arg != "--clobber"));
        Ok(())
    }

    #[test]
    fn plans_without_writes_and_retries_only_missing_archives() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let m = stage(dir)?;
        let retained = asset(&m.programs["doma-calculator"]);
        let mut gh = Fake {
            calculator: json!([[], [retained]]),
            mail: json!([[]]),
            uploads: 0,
            drop_upload: true,
        };
        gh.run(dir, Mode::Plan, &m)?;
        assert!(gh.run(dir, Mode::Check, &m).is_err());
        assert_eq!(gh.uploads, 0);
        assert!(gh.run(dir, Mode::Upload, &m).is_err());
        assert_eq!(gh.uploads, 1);
        gh.drop_upload = false;
        gh.run(dir, Mode::Upload, &m)?;
        gh.run(dir, Mode::Upload, &m)?;
        gh.run(dir, Mode::Check, &m)?;
        assert_eq!(gh.uploads, 2);
        Ok(())
    }

    #[test]
    fn refuses_bad_or_missing_assets_overflow_and_unpinned_stages() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let m = stage(dir)?;
        let retained = asset(&m.programs["doma-calculator"]);
        let mut gh = Fake {
            calculator: json!([[]]),
            mail: json!([[]]),
            uploads: 0,
            drop_upload: false,
        };
        assert!(gh.run(dir, Mode::Upload, &m).is_err());
        for (field, bad) in [
            ("state", json!("starter")),
            ("digest", Value::Null),
            ("digest", json!("sha256:incorrect")),
            ("size", json!(1)),
        ] {
            gh.calculator = json!([[retained]]);
            gh.calculator[0][0][field] = bad;
            assert!(gh.run(dir, Mode::Upload, &m).is_err());
        }
        gh.calculator = json!([[retained]]);
        gh.mail = json!([[asset(&m.programs["doma-mail"])]]);
        gh.mail[0][0]["digest"] = Value::Null;
        assert!(gh.run(dir, Mode::Upload, &m).is_err());
        let full: Vec<_> = (0..MAX_ASSETS)
            .map(|i| json!({"name":format!("old-{i}"),"state":"uploaded","size":2}))
            .collect();
        gh.mail = json!([full]);
        assert!(gh.run(dir, Mode::Upload, &m).is_err());
        gh.mail = json!([[]]);
        fs::write(dir.join("pin"), serde_json::to_vec(&m)?)?;
        assert!(gh.run(dir, Mode::Upload, &m).is_err());
        assert_eq!(gh.uploads, 0);
        Ok(())
    }
}
