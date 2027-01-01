//! Exercise the property sheet against the server's actual per-project files.

mod lists;

use super::{catalog, local, open, private, screenshot};
use doma_build_server::{Backend, Linker, ToolPackage, ToolProject};

fn project() -> ToolProject {
    let mut p = ToolProject {
        key: "a".repeat(64),
        name: "doma-os".into(),
        tools: "a".repeat(64),
        root: Some(env!("CARGO_MANIFEST_DIR").into()),
        config_linker: Some(Linker::Mold),
        config_path: Some(".cargo/config.toml".into()),
        config_key: Some("target.x86_64-unknown-linux-gnu.rustflags".into()),
        metadata_scope: "workspace".into(),
        ..Default::default()
    };
    for name in ["doma-builds", "doma-compositor", "doma-mail"] {
        p.packages.push(ToolPackage {
            name: name.to_string(),
            id: name.to_string(),
            version: "0.2.6".into(),
            ..Default::default()
        });
    }
    p.native
        .packages
        .insert("doma-compositor".into(), Backend::Llvm);
    let source = "registry+https://github.com/rust-lang/crates.io-index";
    for (name, version) in [
        ("curve25519-dalek", "5.1.0"),
        ("vello_common", "0.5.0"),
        ("vello_cpu", "0.5.0"),
        ("vello_cpu", "0.6.0"),
    ] {
        p.packages.push(ToolPackage {
            name: name.to_string(),
            id: format!("{source}#{name}@{version}"),
            version: version.to_string(),
            source: source.into(),
            used_by: vec!["doma-toolkit".into(), "doma-pages".into()],
        });
    }
    p
}

#[test]
fn pick_a_dependency_by_version_change_it_and_remove_the_override() {
    let (_dir, state) = private();
    let p = project();
    catalog(&state, &p);
    let mut saved = state.tool_settings().unwrap();
    let choices = saved.projects.entry(p.key.clone()).or_default();
    choices.backend = Some(Backend::Cranelift);
    choices
        .packages
        .insert(p.packages[3].id.clone(), Backend::Llvm);
    state.save_tool_settings(&saved).unwrap();
    local(&state);
    let mut app = open(&state, &["--settings"]);
    app.click("builds.properties.1");
    assert!(app.node("tools.add").disabled);
    app.click("tools.row.1");
    assert_eq!(
        app.node("tools.backend").value.as_deref(),
        Some("Cranelift")
    );
    assert_eq!(app.node("tools.row.6").name, "curve25519-dalek 5.1.0");
    assert!(
        app.node("tools.config.key")
            .name
            .ends_with("target.x86_64-unknown-linux-gnu.rustflags")
    );
    assert!(app.has("tools.open.config"));
    assert!(!app.has("tools.linker"));
    screenshot(&mut app, "before");
    app.click("tools.add");
    app.type_text("vello");
    assert!(app.node("tools.accept").disabled);
    app.click("tools.result.1");
    assert!(
        app.node("tools.used")
            .name
            .contains("doma-toolkit and doma-pages")
    );
    screenshot(&mut app, "picker");
    app.click("tools.accept");
    app.wait();
    assert_eq!(app.node("tools.row.7").name, "vello_cpu 0.5.0");
    assert_eq!(app.node("tools.saved").value.as_deref(), Some("LLVM"));
    screenshot(&mut app, "after");
    let current = state.tool_settings().unwrap();
    let deps = &current.projects[&p.key].packages;
    assert_eq!(deps.get(&p.packages[5].id), Some(&Backend::Llvm));
    assert!(!deps.contains_key(&p.packages[6].id));
    app.click("tools.saved");
    app.click("tools.saved.1");
    app.wait();
    assert_eq!(
        state.tool_settings().unwrap().projects[&p.key].packages[&p.packages[5].id],
        Backend::Cranelift
    );
    app.click("tools.row.3");
    assert_eq!(
        app.node("tools.key").name,
        "profile.dev.package.doma-compositor.codegen-backend"
    );
    assert!(app.has("tools.open"));
    assert!(!app.has("tools.package.backend"));
    screenshot(&mut app, "manifest");
    app.click("tools.row.7");
    app.click("tools.remove");
    app.wait();
    assert_eq!(state.tool_settings().unwrap(), saved);
    assert!(!app.has("tools.row.7"));
    assert_eq!(
        app.node("tools.backend").value.as_deref(),
        Some("Cranelift")
    );
}

#[test]
fn changing_a_project_and_package_preserves_the_other_scopes_and_manifest() {
    let (dir, state) = private();
    let mut p = project();
    p.root = Some(dir.path().into());
    p.config_linker = None;
    p.manifest.backend = Some(Backend::Cranelift);
    p.manifest
        .packages
        .insert(p.packages[5].id.clone(), Backend::Llvm);
    catalog(&state, &p);
    let file = dir.path().join("Cargo.toml");
    std::fs::write(&file, "[workspace]").unwrap();
    local(&state);
    let mut app = open(&state, &["--settings"]);
    app.click("builds.properties.1");
    app.click("tools.linker");
    app.click("tools.linker.1");
    app.wait();
    assert_eq!(
        state.tool_settings().unwrap().defaults.linker,
        Some(Linker::Wild)
    );
    app.click("tools.row.1");
    assert_eq!(
        app.node("tools.key").name,
        "workspace.metadata.doma.backend"
    );
    assert_eq!(
        app.node("tools.linker").value.as_deref(),
        Some("Use default (Wild)")
    );
    app.click("tools.backend");
    app.click("tools.backend.1");
    app.wait();
    app.click("tools.row.2");
    app.click("tools.package.backend");
    app.click("tools.package.backend.2");
    app.wait();
    let now = state.tool_settings().unwrap();
    let choices = &now.projects[&p.key];
    assert_eq!(choices.backend, Some(Backend::Llvm));
    assert_eq!(choices.linker, None);
    assert_eq!(choices.packages["doma-builds"], Backend::Cranelift);
    app.click("tools.row.6");
    assert!(app.node("tools.remove").disabled);
    assert!(app.node("tools.key").name.contains("#vello_cpu@0.5.0"));
    app.click("tools.search");
    app.type_text("mail");
    assert_eq!(app.node("tools.row.2").name, "doma-mail");
    app.click("tools.only");
    assert!(!app.has("tools.row.2"));
    assert_eq!(std::fs::read_to_string(file).unwrap(), "[workspace]");
}
