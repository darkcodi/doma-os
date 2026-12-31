use super::*;
use crate::ToolProject;
use serde_json::json;
use std::os::unix::fs::symlink;

fn project(state: &Path) -> Result<Job> {
    cache::prepare(state, 1)?;
    let workspace = state.join("source");
    let target = state.join("private");
    fs::create_dir_all(workspace.join("src"))?;
    fs::create_dir(&target)?;
    fs::write(
        workspace.join("Cargo.toml"),
        "[package]\nname='app'\nversion='1.0.0'",
    )?;
    fs::write(workspace.join("src/lib.rs"), "private edits")?;
    fs::write(
        workspace.join("Cargo.lock"),
        format!(
            "version=4\n[[package]]\nname='app'\nversion='1.0.0'\n[[package]]\nname='dep'\nversion='1.0.0'\nsource='{PUBLIC}'\nchecksum='{}'",
            "a".repeat(64)
        ),
    )?;
    Ok(Job {
        project_key: "client/project".into(),
        args: vec!["test".into(), "--lib".into()],
        workspace,
        target,
        ..Job::default()
    })
}

fn seed(state: &Path, job: &Job, plan: u8, tool: &str) -> Seed {
    after_fetch(state, job, plan, tool, &[]).unwrap()
}

fn after_fetch(state: &Path, job: &Job, plan: u8, tool: &str, locks: &[Lockfile]) -> Option<Seed> {
    let engine = Engine::new(state.to_owned(), crate::Config::default()).unwrap();
    let request = Request::parse(job).unwrap();
    let selection = Selection::new(job, &request, &ToolProject::default(), false).unwrap();
    let plan = Plan {
        key: Some([plan; 32]),
        host: "x86_64-unknown-linux-gnu".into(),
        ready: false,
        copied: 0,
    };
    let report = Report {
        toolchain: "rustc 1.100.1".into(),
        linker: tool.into(),
        ..Report::default()
    };
    Seed::new(
        &engine,
        job,
        &request,
        Some(&plan),
        locks,
        &selection,
        &report,
    )
}

#[test]
fn a_local_lock_update_borrows_units_without_using_the_old_command_index() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let job = project(root)?;
    let first = seed(root, &job, 1, "mold");
    let unit = Path::new("dep/0123456789abcdef");
    let origin = first.scope.join("units").join(unit);
    fs::create_dir_all(origin.join("out"))?;
    fs::create_dir(origin.join("fingerprint"))?;
    fs::write(origin.join("fingerprint/lib.json"), "{}")?;
    fs::write(origin.join("out/item"), "original")?;
    // A stale index would suppress the import and signal a successful warm-up.
    let index = first.command.as_ref().unwrap();
    fs::create_dir_all(index.parent().unwrap())?;
    fs::write(index, "[]")?;
    let updated = fs::read_to_string(job.workspace.join("Cargo.lock"))?.replace(
        "\n[[package]]\nname='dep'",
        "\ndependencies=['dep']\n[[package]]\nname='dep'",
    );
    let import = |text: &str| {
        let lock = Lockfile {
            relative: "Cargo.lock".into(),
            contents: text.as_bytes().to_vec(),
        };
        after_fetch(root, &job, 1, "mold", &[lock])
    };
    let matched = import(&updated).unwrap();
    let stop = Cancellation::default();
    assert!(!matched.ready());
    assert!(matched.job(&job, &stop).is_none());
    assert!(matched.restore(&job.target, &stop));
    let file = job.target.join(&matched.build).join(unit).join("out/item");
    assert_eq!(fs::read_to_string(file)?, "original");
    assert!(import(&updated.replace("1.0.0", "1.1.0")).is_none());
    assert!(import("broken").is_none());
    Ok(())
}

#[test]
fn project_permissions_manifest_graph_and_resolved_tools_partition_the_cache() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let mut job = project(root)?;
    let scope = |j: &Job| seed(root, j, 1, "mold").scope;
    let first = scope(&job);
    job.args.extend(["--".into(), "a_different_test".into()]);
    job.target = temp.path().join("other");
    assert_eq!(scope(&job), first);
    assert_eq!(seed(root, &job, 2, "mold").scope, first);
    assert_ne!(
        seed(root, &job, 1, "mold").command,
        seed(root, &job, 2, "mold").command
    );
    assert_ne!(seed(root, &job, 1, "wild").scope, first);
    job.permissions.network = true;
    assert_ne!(scope(&job), first);
    job.permissions.network = false;
    job.project_key = "other-client/project".into();
    assert_ne!(scope(&job), first);
    Ok(())
}

#[test]
fn only_successful_isolated_units_fill_missing_slots_in_partial_targets() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let mut job = project(root)?;
    let first = seed(root, &job, 1, "mold");
    let stop = Cancellation::default();
    let warm = first.job(&job, &stop).unwrap();
    assert!(seed(root, &job, 1, "mold").job(&job, &stop).is_none());
    let mut output = Output::default();
    let build = &first.build;
    let unit = Path::new("dep/0123456789abcdef");
    let script = Path::new("dep/fedcba9876543210");
    for name in [unit, script, Path::new("app/5555555555555555")] {
        let dir = warm.target.join(build).join(name);
        fs::create_dir_all(dir.join("out"))?;
        fs::create_dir(dir.join("fingerprint"))?;
        fs::write(dir.join("fingerprint/lib.json"), "{}")?;
        fs::write(dir.join("out/item"), "original")?;
        let pkg = name.parent().unwrap().display();
        let path = Path::new("/target").join(build).join(name).join("out");
        output.registry.message(&json!({
            "reason": if name == script { "build-script-executed" } else { "compiler-artifact" },
            "package_id": format!("{PUBLIC}#{pkg}@1.0.0"),
            "filenames": [path.join("item")], "out_dir": path
        }));
    }
    assert!(!first.publish(&warm.target, &output, &stop));
    output.finished = true;
    output.report.status = 101;
    assert!(!first.publish(&warm.target, &output, &stop));
    output.report.status = 0;
    assert!(!first.publish(&job.target, &output, &stop));
    assert!(first.publish(&warm.target, &output, &stop));
    assert!(first.ready());
    assert!(first.restore(&job.target, &stop));
    let file = build.join(unit).join("out/item");
    let private = job.target.join(&file);
    assert_eq!(
        fs::metadata(&private)?.modified()?,
        fs::metadata(warm.target.join(&file))?.modified()?
    );
    fs::write(&private, "private")?;
    assert!(first.restore(&job.target, &stop));
    assert_eq!(fs::read_to_string(private)?, "private");
    assert!(!job.target.join(build).join("app").exists());

    // A sibling with a new local package has to prepare its own command.
    // Its private dependency build gets the unchanged external units.
    let lock = job.workspace.join("Cargo.lock");
    fs::write(
        &lock,
        format!(
            "{}\n[[package]]\nname='other'\nversion='1.1.0'\ndependencies=['dep']",
            fs::read_to_string(&lock)?
        ),
    )?;
    job.target = root.join("sibling");
    fs::create_dir(&job.target)?;
    let variant = seed(root, &job, 2, "mold");
    assert!(!variant.ready());
    let prepared = variant.job(&job, &stop).unwrap();
    assert_eq!(fs::read_to_string(prepared.target.join(&file))?, "original");

    // A different command can borrow matching units, even when its existing
    // target is already warm. It must never overwrite what is there.
    job.args = vec!["check".into()];
    job.target = root.join("another");
    let existing = job.target.join(build).join(script);
    fs::create_dir_all(&existing)?;
    fs::write(existing.join("keep"), "yes")?;
    let second = seed(root, &job, 2, "mold");
    assert!(second.job(&job, &stop).is_none());
    assert!(second.restore(&job.target, &stop));
    assert_eq!(fs::read_to_string(job.target.join(file))?, "original");
    assert_eq!(fs::read_to_string(existing.join("keep"))?, "yes");
    assert!(!existing.join("out/item").exists());
    Ok(())
}

#[test]
fn links_special_files_and_hostile_paths_never_export_a_partial_unit() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let job = project(root)?;
    let source = job.workspace.join("dep");
    let outside = root.join("outside");
    fs::create_dir(&source)?;
    fs::create_dir(&outside)?;
    fs::write(source.join("first"), "already copied")?;
    fs::write(outside.join("secret"), "secret")?;
    let target = Path::new("nested/dep");
    let copy = || {
        let mut budget = 4096;
        transfer(
            root,
            &job.workspace,
            Path::new("dep"),
            &job.target,
            target,
            &mut budget,
            &Cancellation::default(),
        )
    };
    symlink(outside.join("secret"), source.join("last"))?;
    assert!(copy().is_err());
    assert!(!job.target.join(target).exists());
    fs::remove_file(source.join("last"))?;
    rustix::fs::mkfifoat(CWD, source.join("last"), Mode::RWXU)?;
    assert!(copy().is_err());
    assert!(!job.target.join(target).exists());
    fs::remove_file(source.join("last"))?;
    fs::remove_dir(job.target.join("nested"))?;
    symlink(&outside, job.target.join("nested"))?;
    assert!(copy().is_err());
    assert!(!outside.join("dep").exists());
    let mut units = Units::default();
    for name in ["..", "dep/../app", "app", "/etc"] {
        units.message(&json!({
            "reason":"compiler-artifact", "package_id": format!("{PUBLIC}#dep@1.0"),
            "filenames":[format!("/target/.doma/{}/debug/build/{name}/0123456789abcdef/out/foo", "a".repeat(64))]
        }));
    }
    assert!(units.0.is_empty());
    Ok(())
}

/// One complete unit is available, but this command hasn't finished yet.
pub(crate) fn partial(state: &Path) -> Result<(Seed, PathBuf, PathBuf)> {
    let job = project(state)?;
    let seed = seed(state, &job, 1, "mold");
    let unit = Path::new("dep/0123456789abcdef");
    let origin = seed.scope.join("units").join(unit);
    fs::create_dir_all(origin.join("out"))?;
    fs::create_dir(origin.join("fingerprint"))?;
    fs::write(origin.join("fingerprint/lib.json"), "{}")?;
    fs::write(origin.join("out/item"), "original")?;
    let file = job.target.join(&seed.build).join(unit).join("out/item");
    let warm = seed.job(&job, &Cancellation::default()).unwrap();
    assert!(warm.target.join(&seed.build).join(unit).is_dir());
    Ok((seed, job.target, file))
}

#[test]
fn a_cancelled_import_leaves_no_partial_directory_or_index() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (seed, target, file) = partial(temp.path())?;
    let stop = Cancellation::default();
    stop.cancel();
    assert!(!seed.restore(&target, &stop));
    assert!(!target.join(&seed.build).exists());
    assert!(!seed.ready());
    assert!(seed.restore(&target, &Cancellation::default()));
    assert_eq!(fs::read_to_string(file)?, "original");
    Ok(())
}
