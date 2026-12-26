//! Updates over the bus: what was found is shown, taken into the profile once it has passed its test, and not before.
//! `crates/updates` tests how new versions are looked for and tried out.

mod common;

use common::{Computer, error, in_time};
use doma_bus::types::{JobState, Updates};
use sha2::{Digest, Sha256};

const REVISIONS: [&str; 2] = [
    "1111111111111111111111111111111111111111",
    "2222222222222222222222222222222222222222",
];

fn lock(revision: &str) -> String {
    let input = |owner: &str, repo: &str| {
        serde_json::json!({
            "original": {"type": "github", "owner": owner, "repo": repo},
            "locked": {
                "type": "github", "owner": owner, "repo": repo, "rev": revision,
                "narHash": "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            },
        })
    };
    let mut doma = input("darkcodi", "doma-os");
    doma["inputs"] = serde_json::json!({"nixpkgs": "nixpkgs"});
    serde_json::json!({
        "nodes": {
            "doma": doma,
            "nixpkgs": input("NixOS", "nixpkgs"),
            "root": {"inputs": {"doma": "doma"}},
        },
        "root": "root",
        "version": 7,
    })
    .to_string()
}

/// What a look has left in Doma's state.
fn found(old: &str, tested: bool) -> String {
    serde_json::json!({
        "checked": "2026-12-24T14:05:00Z",
        "base": hex::encode(Sha256::digest(old)),
        "base-build": "1.0",
        "build": "1.1",
        "lock": lock(REVISIONS[1]),
        "tested": tested,
        "list": [{
            "name": "firefox", "title": "Firefox", "from": "146.0", "to": "146.0.1",
            "security": true, "tested": tested,
        }],
    })
    .to_string()
}

async fn shown(computer: &Computer) -> Updates {
    let updates = in_time(computer.proxy().await.updates()).await.unwrap();
    serde_json::from_str(&updates).unwrap()
}

#[tokio::test]
async fn only_tested_versions_are_taken() {
    let mut computer = Computer::empty().await;
    computer.write(".config/doma/doma.toml", common::PROFILE);
    let old = lock(REVISIONS[0]);
    computer.write(".config/doma/flake.lock", &old);
    computer.start().await;
    let service = computer.proxy().await;
    let mut listener = computer.listen().await;
    assert_eq!(
        shown(&computer).await,
        Updates::default(),
        "nobody has looked"
    );
    let job = in_time(service.update()).await.unwrap();
    assert_eq!(listener.end_of(&job).await.code.as_deref(), Some("refused"));

    let state = ".local/state/doma/updates.json";
    computer.write(state, found(&old, false));
    let updates = shown(&computer).await;
    assert_eq!(updates.checked.as_deref(), Some("2026-12-24T14:05:00Z"));
    assert!(updates.list[0].security && !updates.list[0].tested);
    let job = in_time(service.update()).await.unwrap();
    let failed = listener.end_of(&job).await;
    assert!(failed.error.unwrap().contains("tested"));
    assert_eq!(computer.read(".config/doma/flake.lock"), old);

    computer.write(state, found(&old, true));
    let job = in_time(service.update()).await.unwrap();
    let done = listener.end_of(&job).await;
    assert_eq!(done.state, JobState::Done, "{done:?}");
    assert_eq!(computer.read(".config/doma/flake.lock"), lock(REVISIONS[1]));
    let wanted = common::PROFILE.replace("build = \"1.0\"", "build = \"1.1\"");
    assert_eq!(computer.doma_toml(), wanted, "one line, and nothing else");
    assert!(shown(&computer).await.list.is_empty(), "up to date");
    // It waits for a build and for a commit, like any other change.
    let status = computer
        .status_until(|status| status.pending.iter().any(|p| p.difference.key == "lock"))
        .await;
    assert!(
        status
            .uncommitted
            .iter()
            .any(|change| change.difference.key == "lock")
    );

    // Found for other versions than those that are here now.
    computer.write(state, found(&old, true));
    computer.write(
        ".config/doma/flake.lock",
        lock(REVISIONS[0]).replace("AAAA=", "AAAB="),
    );
    assert_eq!(shown(&computer).await, Updates::default());
    let job = in_time(service.update()).await.unwrap();
    assert_eq!(listener.end_of(&job).await.code.as_deref(), Some("changed"));
}

#[tokio::test]
async fn without_a_profile_there_is_nothing_to_update() {
    let mut computer = Computer::empty().await;
    computer.start().await;
    let service = computer.proxy().await;
    assert_eq!(shown(&computer).await, Updates::default());
    assert_eq!(error(service.look_for_updates().await).0, "NotFound");
    assert_eq!(error(service.update().await).0, "NotFound");
}

/// `crates/updates` tests what a repository offers.
#[tokio::test]
async fn nobody_waits_for_a_repository_that_doesnt_answer() {
    let mut computer = Computer::empty().await;
    computer.start().await;
    let service = computer.proxy().await;
    let refused = in_time(service.builds_at("file:///etc", "")).await;
    assert_eq!(error(refused).0, "Refused");

    // It takes the call, and says nothing.
    let host = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("https://{}/mira/doma", host.local_addr().unwrap());
    let asking = {
        let service = service.clone();
        tokio::spawn(async move { service.builds_at(&address, "").await })
    };
    let (line, _) = in_time(host.accept()).await.unwrap();
    assert_eq!(shown(&computer).await, Updates::default());
    assert!(!asking.is_finished());
    drop((line, host));
    let (_, text) = error(in_time(asking).await.unwrap());
    assert!(text.contains("127.0.0.1"), "{text}");
}
