//! Somebody else's desktop on the Doma build that runs here, when that build is a folder on this computer.

mod common;

use common::{Computer, error};
use doma_bus::types::{Opened, Sources};

const MINE: &str = "schema = 1\nname = \"Mine\"\nbuild = \"1.0\"\n";
const THEIRS: &str = "schema = 1\nname = \"Theirs\"\nbuild = \"0.9\"\n";

#[tokio::test]
async fn the_name_of_the_running_build_leads_to_its_folder() {
    let mut computer = Computer::empty().await;
    computer.write(".config/doma/doma.toml", MINE);
    computer.write("theirs/doma.toml", THEIRS);
    computer.write("src/doma/flake.nix", "{ outputs = _: { }; }");
    computer.write(
        "src/doma/flake.lock",
        r#"{"nodes":{"root":{}},"root":"root","version":7}"#,
    );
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
