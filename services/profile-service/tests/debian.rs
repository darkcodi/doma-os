//! The real profile service on a private bus. No requests leave the test.

mod common;

use common::{Computer, Network, PROFILE, error, sha256};
use doma_bus::types::JobState;
use serde_json::json;

#[tokio::test]
async fn software_checks_the_sources_and_only_accepts_an_app_from_the_selected_catalog() {
    let computer = Computer::with(PROFILE).await;
    let proxy = computer.proxy().await;
    let (target, before) = proxy.preferences("software").await.unwrap();
    let bad = json!({"extra": ["https://name:password@example.org stable main https://example.org/key.asc 00"]});
    let request = proxy
        .apply_preferences("software", &target, &before, &bad.to_string())
        .await;
    assert_eq!(error(request).0, "Refused");
    assert!(!computer.doma_toml().contains("password"));

    let extra = format!(
        "https://apps.example.org/ stable main https://apps.example.org/key.asc {}",
        "12".repeat(32)
    );
    let chosen = json!({"extrepo": false, "extra": [extra]});
    proxy
        .apply_preferences("software", &target, &before, &chosen.to_string())
        .await
        .unwrap();
    assert_eq!(computer.setup().await.preferences("software"), chosen);

    // An app that was visible in extrepo before the setting changed is still on disk.
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "amd64"
    };
    let cache = format!(".cache/doma/debian/{arch}");
    let hash = "34".repeat(32);
    let publisher = "https://publisher.example.org/";
    let directory = format!(
        "publisher:
  gpg-key-checksum:
    sha256: {hash}
  gpg-key-file: publisher.asc
  source:
    Components: main
    Suites: stable
    Types: deb
    URIs: {publisher}
"
    );
    computer.write(&format!("{cache}/index.yaml"), directory);
    let repo = sha256(format!("{publisher}\nstable\nmain\n{hash}").as_bytes());
    let digits = sha256(format!("{repo}\nconverter").as_bytes());
    let id = format!("download.debian.{}", &digits[..32]);
    let app = doma_debian::App {
        id: id.clone(),
        package: "converter".into(),
        ..Default::default()
    };
    computer.write(
        &format!("{cache}/{repo}/apps.json"),
        serde_json::to_vec(&[app]).unwrap(),
    );
    let listed = doma_debian::apps(&computer.home(""), &doma_debian::Sources::default());
    assert_eq!(listed.first().map(|app| &app.id), Some(&id));
    for id in [
        "https://elsewhere.org/app.deb",
        "download.debian.0123456789abcdef0123456789abcdef",
        &id,
    ] {
        assert_eq!(error(proxy.install_from_debian(id).await).0, "NotFound");
    }
    assert_eq!(proxy.downloads().await.unwrap(), "[]");
}

#[tokio::test]
async fn a_search_waits_for_a_free_connection_before_getting_debian_lists() {
    let computer = Computer::with(PROFILE).await;
    let network = Network::on(&computer).await;
    network.costs(true);
    let mut listener = computer.listen().await;
    let proxy = computer.proxy().await;
    let job = proxy.read_debian("converter").await.unwrap();
    let done = listener.end_of(&job).await;
    assert_eq!(done.state, JobState::Failed, "{done:?}");
    assert_eq!(done.about.as_deref(), Some("debian:converter"));
    assert!(
        done.error
            .as_deref()
            .unwrap_or_default()
            .contains("costs money"),
        "{done:?}"
    );
    assert!(!computer.home(".cache/doma/debian").exists());
}
