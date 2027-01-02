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

// Several local pins may be waiting for one push. Check each original
// differential stage, then make one private stage relative to published main.
fn chain(repo: &Path, mode: Mode, base: &str, stages: &[String], run: &mut Run<'_>) -> Result<()> {
    let git = |args: &[&str]| -> Result<String> {
        Ok(String::from_utf8(output(
            Command::new("git").current_dir(repo).args(args),
        )?)?)
    };
    let head = git(&["rev-parse", "HEAD"])?;
    let head = head.trim();
    let base = git(&[
        "rev-parse",
        "--verify",
        "--end-of-options",
        &format!("{base}^{{commit}}"),
    ])?;
    let base = base.trim();
    let clean = || -> Result<()> {
        ensure!(
            git(&["status", "--porcelain=v1", "-uall"])?.is_empty()
                && git(&["rev-parse", "HEAD"])?.trim() == head
                && git(&["rev-parse", "refs/remotes/origin/main"])?.trim() == base,
            "expected a clean checkout at {head} with origin/main at {base}"
        );
        Ok(())
    };
    clean()?;
    let pins = git(&[
        "rev-list",
        "--reverse",
        "--full-history",
        &format!("{base}..{head}"),
        "--",
        "nix/archives.json",
    ])?;
    ensure!(
        !stages.is_empty() && pins.lines().count() == stages.len(),
        "supply one stage for each pin since {base}, oldest first:\n{pins}"
    );
    let work = tempfile::tempdir()?;
    let pin = |commit: &str| -> Result<std::path::PathBuf> {
        let file = work.path().join(commit);
        fs::write(
            &file,
            git(&["cat-file", "blob", &format!("{commit}:nix/archives.json")])?,
        )?;
        Ok(file)
    };
    let base_pin = pin(base)?;
    // It can be from before a program came or went.
    let published = Manifest::history(&base_pin)?;
    published.check_source(repo, base)?;
    ensure!(
        published.programs.values().all(|p| p.bucket == "programs"),
        "expected only the programs bucket"
    );
    let tip_pin = pin(head)?;
    let tip = Manifest::read(&tip_pin)?;
    tip.check_source(repo, head)?;
    ensure!(
        fs::read(repo.join("nix/archives.json"))? == fs::read(&tip_pin)?,
        "nix/archives.json differs from HEAD"
    );
    let out = work.path().join("upload");
    fs::create_dir(&out)?;
    fs::copy(&tip_pin, out.join("programs.json"))?;

    let mut prior = base;
    let mut before = published.clone();
    for (commit, stage) in pins.lines().zip(stages) {
        let stage = Path::new(stage);
        let pinned = pin(commit)?;
        let previous = work.path().join(prior);
        let next = verify(&pinned, Some(&previous), stage)
            .with_context(|| format!("checking {} for {commit}", stage.display()))?;
        ensure!(
            next.programs.values().all(|p| p.bucket == "programs"),
            "expected only the programs bucket at {commit}"
        );
        next.check_source(repo, commit)?;
        git(&["merge-base", "--is-ancestor", prior, &next.source])?;
        let source_pin = format!("{}:nix/archives.json", next.source);
        ensure!(
            git(&["cat-file", "blob", &source_pin])? == fs::read_to_string(previous)?,
            "the source for {commit} did not use the pin at {prior}"
        );
        for (name, program) in &next.programs {
            if before.programs.get(name) != Some(program)
                && tip.programs.get(name) == Some(program)
                && published.programs.get(name) != Some(program)
            {
                fs::copy(stage.join(&program.archive), out.join(&program.archive))?;
            }
        }
        prior = commit;
        before = next;
    }
    ensure!(
        fs::read(work.path().join(prior))? == fs::read(&tip_pin)?,
        "the last pin differs from HEAD"
    );
    // Even a published file superseded locally must still be intact. Never
    // treat a copy in a later stage as permission to restore it.
    missing(&published, None, run)?;
    deliver(mode, &tip_pin, Some(&base_pin), &out, &mut |cmd| {
        if cmd.get_args().next() == Some("release".as_ref()) {
            clean()?;
        }
        run(cmd)
    })?;
    clean()
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (mode, args) = match args.as_slice() {
        [flag, rest @ ..] if flag == "--check" => (Mode::Check, rest),
        [flag, rest @ ..] if flag == "--upload" => (Mode::Upload, rest),
        args => (Mode::Plan, args),
    };
    let root = Path::new(".");
    let (previous, out) = match args {
        [flag, base, stages @ ..] if flag == "--chain" => {
            return chain(root, mode, base, stages, &mut output);
        }
        [previous, out] => (previous, out),
        _ => bail!(
            "usage: deliver [--check | --upload] PREVIOUS OUT\n       deliver [--check | --upload] --chain BASE OUT...\nRun from the repository root. Use - for PREVIOUS on the first patch of a base."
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

    fn commit(repo: &Path) -> Result<String> {
        let git = |args: &[&str]| output(Command::new("git").current_dir(repo).args(args));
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
    }

    #[test]
    fn pins_the_previous_manifest_and_refuses_stale_app_sources() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut manifest = stage(root)?;
        let repo = root.join("repo");
        fs::create_dir_all(repo.join("apps/mail/src"))?;
        let git = |args: &[&str]| output(Command::new("git").current_dir(&repo).args(args));
        let commit = || commit(&repo);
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

    // The first local pin changes Mail and adds Calculator. The next removes
    // Mail. Only Calculator should be taken from the first upload folder.
    #[test]
    fn chains_only_the_final_archives_and_requires_the_whole_published_pin() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut m = stage(root)?;
        let repo = root.join("repo");
        fs::create_dir_all(repo.join("nix"))?;
        let git = |args: &[&str]| output(Command::new("git").current_dir(&repo).args(args));
        git(&["init", "-q"])?;
        let pin = repo.join("nix/archives.json");
        fs::write(repo.join("app.rs"), "first")?;
        let mut old = m.clone();
        old.source = commit(&repo)?;
        old.programs.remove("doma-calculator");
        let prior = old.programs.get_mut("doma-mail").unwrap();
        prior.bucket = "programs".into();
        prior.sha256 = "c".repeat(64);
        prior.archive = format!("doma-mail-{}.tar.zst", prior.sha256);
        prior.binary_sha256 = "d".repeat(64);
        let published = asset(prior);
        fs::write(&pin, serde_json::to_vec(&old)?)?;
        let base = commit(&repo)?;
        git(&["update-ref", "refs/remotes/origin/main", &base])?;

        let first = root.join("first");
        let next = root.join("next");
        let mail = m.programs.get_mut("doma-mail").unwrap();
        mail.bucket = "programs".into();
        let superseded = first.join(&mail.archive);
        fs::rename(next.join(&mail.archive), &superseded)?;
        m.source = base.clone();
        fs::write(&pin, serde_json::to_vec(&m)?)?;
        fs::copy(&pin, first.join("programs.json"))?;
        m.source = commit(&repo)?;
        m.programs.remove("doma-mail");
        fs::write(&pin, serde_json::to_vec(&m)?)?;
        fs::copy(&pin, next.join("programs.json"))?;
        commit(&repo)?;
        fs::write(repo.join("README.md"), "Notes")?;
        commit(&repo)?;
        let stages = [first.display().to_string(), next.display().to_string()];
        let calc = &m.programs["doma-calculator"];
        let mut uploads = 0;
        let mut run = |mode, assets: Vec<Value>| {
            let mut assets = assets;
            chain(&repo, mode, &base, &stages, &mut |cmd| {
                let args: Vec<_> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
                let answer = match args.as_slice() {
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
                        "--paginate",
                        "--slurp",
                        "repos/darkcodi/doma-os/releases/7/assets?per_page=100",
                    ] => json!([assets]),
                    [
                        "release",
                        "upload",
                        "--repo",
                        "github.com/darkcodi/doma-os",
                        "programs",
                        name,
                    ] => {
                        assert_eq!(*name, calc.archive);
                        let dir = cmd.get_current_dir().unwrap();
                        assert_ne!(dir, first);
                        assert_eq!(fs::read(dir.join(name))?, fs::read(first.join(name))?);
                        uploads += 1;
                        assets.push(asset(calc));
                        return Ok(vec![]);
                    }
                    _ => panic!("unexpected command {cmd:?}"),
                };
                Ok(serde_json::to_vec(&answer)?)
            })
        };
        run(Mode::Plan, vec![published.clone()])?;
        assert!(run(Mode::Check, vec![published.clone()]).is_err());
        assert!(run(Mode::Upload, vec![]).is_err());
        let mut broken = published.clone();
        broken["digest"] = Value::Null;
        assert!(run(Mode::Upload, vec![broken]).is_err());
        run(Mode::Upload, vec![published.clone()])?;
        run(Mode::Upload, vec![published.clone(), asset(calc)])?;
        run(Mode::Check, vec![published, asset(calc)])?;
        assert_eq!(uploads, 1);

        let refuse = |dirs: &[String]| {
            assert!(
                chain(&repo, Mode::Upload, &base, dirs, &mut |_| panic!(
                    "contacted GitHub"
                ))
                .is_err()
            );
        };
        refuse(&stages[..1]);
        refuse(&[stages[1].clone(), stages[0].clone()]);
        let bytes = fs::read(&superseded)?;
        fs::write(&superseded, "tampered")?;
        refuse(&stages);
        fs::write(&superseded, bytes)?;
        fs::write(repo.join("app.rs"), "changed")?;
        refuse(&stages);
        commit(&repo)?;
        refuse(&stages);
        Ok(())
    }

    // Otherwise the first new program after a push could never be delivered.
    #[test]
    fn a_chain_can_begin_before_a_program_was_there() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut m = stage(root)?;
        let repo = root.join("repo");
        fs::create_dir_all(repo.join("nix"))?;
        let git = |args: &[&str]| output(Command::new("git").current_dir(&repo).args(args));
        git(&["init", "-q"])?;
        let pin = repo.join("nix/archives.json");
        fs::write(repo.join("app.rs"), "first")?;
        let mut old = m.clone();
        old.source = commit(&repo)?;
        old.format = 2;
        (old.base, old.base_nar_hash) = Default::default();
        let mut menu = old.programs["doma-calculator"].clone();
        menu.archive = format!("{}-{}.tar.zst", doma_programs::EFI, menu.sha256);
        old.programs = [(doma_programs::EFI.to_owned(), menu)].into();
        fs::write(&pin, serde_json::to_vec(&old)?)?;
        let base = commit(&repo)?;
        git(&["update-ref", "refs/remotes/origin/main", &base])?;
        m.source = base.clone();
        for program in m.programs.values_mut() {
            program.bucket = "programs".into();
        }
        fs::write(&pin, serde_json::to_vec(&m)?)?;
        commit(&repo)?;
        // The old list is fine, so what it stops at is the empty upload folder.
        let empty = root.join("empty").display().to_string();
        let stopped = chain(&repo, Mode::Plan, &base, &[empty], &mut |_| {
            panic!("contacted GitHub")
        });
        let why = stopped.unwrap_err().to_string();
        assert!(why.starts_with("checking "), "{why}");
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
