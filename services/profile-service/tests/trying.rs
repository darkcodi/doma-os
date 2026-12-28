//! **Try** in Software, with a stand-in for Nix and an app that does what apps do: write settings, save files.
//!
//! One test for one process, because these places are named by variables.

use doma_bus::types::{Job, JobState};
use doma_profile_service::others;
use doma_profile_service::places::Places;
use doma_profile_service::service::{News, Service};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

const DEADLINE: Duration = Duration::from_secs(300);
const HASH: &str = "0123456789abcdfghijklmnpqrsvwxyz";

fn write(path: impl AsRef<Path>, text: &str, mode: u32) {
    let path = path.as_ref();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
}

/// Waits for the next word of a job in one of these states.
async fn until(news: &mut UnboundedReceiver<News>, id: &str, states: &[JobState]) -> Job {
    let wait = async {
        loop {
            match news.recv().await.expect("the service is there") {
                News::Job(job) if job.id == id && states.contains(&job.state) => return *job,
                _ => {}
            }
        }
    };
    tokio::time::timeout(DEADLINE, wait).await.expect("in time")
}

#[test]
fn an_app_can_open_files_and_leaves_no_settings() {
    let folder = tempfile::tempdir().unwrap();
    let at = |path: &str| folder.path().join(path);
    // SAFETY: This is the only test in this process, and nothing else runs yet.
    unsafe {
        std::env::set_var("DOMA_SCREEN", "test");
        std::env::set_var("DOMA_STORE", at("store"));
        std::env::set_var("DOMA_NIX", at("nix/nix"));
    }
    write(
        at("home/.config/doma/doma.toml"),
        "schema = 1\nname = \"Mine\"\nbuild = \"1.0\"\n",
        0o644,
    );
    write(
        at("home/.config/doma/flake.lock"),
        r#"{"nodes":{"doma":{"original":{"type":"github","owner":"darkcodi","repo":"doma-os"},"locked":{"type":"github","owner":"darkcodi","repo":"doma-os","rev":"1111111111111111111111111111111111111111","narHash":"sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}},"root":{"inputs":{"doma":"doma"}}},"root":"root","version":7}"#,
        0o644,
    );
    write(at("home/Documents/letter.txt"), "Dear reader", 0o644);
    write(at("home/.config/foot/foot.ini"), "my own settings", 0o644);
    write(at("home/notes.txt"), "mine", 0o644);
    let store = at("store");
    let store = store.display();
    write(
        at("nix/nix"),
        &format!(
            r#"#!/bin/sh
for word; do case "$word" in
  *pkgs.none.drvPath) echo "error: flake 'path:/x' does not provide attribute 'none'" >&2; exit 1;;
  *#nixosConfigurations.doma.pkgs.foot.drvPath) echo '"{store}/{HASH}-foot.drv"'; exit;;
  "{store}/{HASH}-foot.drv^out") echo '[{{"outputs":{{"out":"{store}/{HASH}-foot"}}}}]'; exit;;
esac; done
echo "error: not expected: $*" >&2; exit 1
"#
        ),
        0o755,
    );
    let door = at("door");
    write(
        at(&format!("store/{HASH}-foot/bin/foot")),
        &format!(
            r#"#!/bin/sh
set -e
test ! -e "$HOME/.config/foot/foot.ini"
mkdir -p "$HOME/.config/foot" "$HOME/.foot"
echo tried > "$HOME/.config/foot/foot.ini"
cat "$HOME/Documents/letter.txt" > "$HOME/Documents/answer.txt"
echo new > "$HOME/new.txt"
rm "$HOME/notes.txt"
echo other > "$HOME/notes.txt"
read word < '{}'
"#,
            door.display()
        ),
        0o755,
    );
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &door,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::from_raw_mode(0o600),
        0,
    )
    .unwrap();

    let places = Places {
        home: at("home"),
        profile: at("home/.config/doma"),
        state: at("home/.local/state/doma"),
        system: at("system"),
        about: at("system.json"),
        greeter: at("greeter"),
        apps: at("apps"),
        profiles: at("profiles"),
        firmware: at("efivars"),
        programs: at("build/bin"),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let (service, mut news) = Service::new(places);
        service.apart(|service| service.reload()).await.unwrap();

        let job = others::try_app(&service, "foot").await.unwrap();
        let waiting = until(&mut news, &job, &[JobState::Waiting, JobState::Failed]).await;
        assert_eq!(waiting.state, JobState::Waiting, "{waiting:?}");
        assert_eq!(
            others::try_app(&service, "foot").await.unwrap(),
            job,
            "it is open already"
        );
        // Closes the app. Opening the pipe waits until the app is there.
        let opened = service
            .apart(move |_| Ok(std::fs::File::options().write(true).open(&door).unwrap()))
            .await;
        writeln!(opened.unwrap(), "close").unwrap();
        let done = until(&mut news, &job, &[JobState::Done, JobState::Failed]).await;
        assert_eq!(done.state, JobState::Done, "{done:?}");
        let files = &done.result.unwrap()["new-files"];
        assert_eq!(
            *files,
            serde_json::json!(["~/new.txt", "~/notes (from Foot).txt"])
        );

        let read = |path: &str| std::fs::read_to_string(at(path)).unwrap();
        assert_eq!(read("home/.config/foot/foot.ini"), "my own settings");
        assert_eq!(read("home/Documents/answer.txt"), "Dear reader");
        assert_eq!(read("home/notes.txt"), "mine");
        assert!(!at("home/.foot").exists());
        let left = |place: &str| {
            let names = std::fs::read_dir(at(place)).unwrap().flatten();
            names
                .map(|entry| entry.file_name().into_string().unwrap())
                .collect::<Vec<_>>()
        };
        let state = left("home/.local/state/doma");
        assert!(!state.iter().any(|name| name.starts_with('.')), "{state:?}");

        // Stopping it closes the window.
        let job = others::try_app(&service, "foot").await.unwrap();
        until(&mut news, &job, &[JobState::Waiting]).await;
        service.jobs.cancel(&job).unwrap();
        let ended = [JobState::Done, JobState::Failed, JobState::Cancelled];
        assert_eq!(
            until(&mut news, &job, &ended).await.state,
            JobState::Cancelled
        );

        let job = others::try_app(&service, "none").await.unwrap();
        let failed = until(&mut news, &job, &ended).await;
        assert_eq!(failed.code.as_deref(), Some("not-found"), "{failed:?}");
        assert!(others::try_app(&service, "a;b").await.is_err());
    });
}
