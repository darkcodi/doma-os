//! Somebody else's desktop on the Doma build that runs here, when that build is a folder on this computer.

mod common;

use common::{Activation, Computer, Prompt, error, in_time};
use doma_bus::types::{JobState, Opened, PendingState, Sources};

const MINE: &str = "schema = 1\nname = \"Mine\"\nbuild = \"1.0\"\n";
const THEIRS: &str = "schema = 1\nname = \"Theirs\"\nbuild = \"0.9\"\n";

fn a_doma_folder(computer: &Computer) {
    computer.write("src/doma/flake.nix", "{ outputs = _: { }; }");
    computer.write(
        "src/doma/flake.lock",
        r#"{"nodes":{"root":{}},"root":"root","version":7}"#,
    );
}

/// **Change…** beside "Doma build" in About Doma, with a folder.
#[tokio::test]
async fn a_build_from_a_folder_is_built_and_activated() {
    let computer = Computer::with(MINE).await;
    a_doma_folder(&computer);
    let helper = Activation::default();
    let _served = helper.on(&computer).await;
    let _prompt = Prompt::on(&computer, "yes").await;
    let profile = computer.proxy().await;
    let mut jobs = computer.listen().await;
    let folder = computer.home("src/doma").display().to_string();
    // Twice, because the source in there may have changed.
    for round in 1..=2 {
        let opened = profile.open_on("", "", &folder).await.unwrap();
        let opened: Opened = serde_json::from_str(&opened).unwrap();
        let job = in_time(profile.use_here(&opened.snapshot, &[]))
            .await
            .unwrap();
        let job = jobs.end_of(&job).await;
        assert_eq!(job.state, JobState::Done, "{job:?}");
        let switched = helper
            .calls()
            .iter()
            .filter(|call| call.starts_with("switch"))
            .count();
        assert_eq!(switched, round, "{:?}", helper.calls());
        let pending = computer.status().await.pending;
        assert!(
            !pending.iter().any(|p| p.state == PendingState::Waiting),
            "{pending:?}"
        );
    }
}

#[tokio::test]
async fn the_name_of_the_running_build_leads_to_its_folder() {
    let mut computer = Computer::empty().await;
    computer.write(".config/doma/doma.toml", MINE);
    computer.write("theirs/doma.toml", THEIRS);
    a_doma_folder(&computer);
    let recorded = computer.outside("system/doma/snapshot.json");
    std::fs::create_dir_all(recorded.parent().unwrap()).unwrap();
    let running = r#"{"id":"","format":1,"schema":1,"entry":"doma.toml","build":{"from":"folder"},"files":{}}"#;
    std::fs::write(recorded, running).unwrap();
    computer.start().await;
    let profile = computer.proxy().await;
    let sources: Sources = serde_json::from_str(&profile.sources().await.unwrap()).unwrap();
    let mine = sources.build;
    assert_eq!(mine, "A folder on this computer");

    let theirs = computer.home("theirs").display().to_string();
    let (code, _) = error(profile.open_on(&theirs, "", &mine).await);
    assert_eq!(code, "NotFound");

    let folder = computer.home("src/doma").display().to_string();
    computer.write(
        ".local/state/doma/local.toml",
        format!("computer = \"desktop\"\nbuild = {folder:?}\n"),
    );
    let opened = profile.open_on(&theirs, "", &mine).await.unwrap();
    let opened: Opened = serde_json::from_str(&opened).unwrap();
    assert_eq!(opened.name, "Theirs");
    assert_eq!(opened.build, "a folder on this computer");
}
