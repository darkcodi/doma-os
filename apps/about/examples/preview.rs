//! The window of a preview with a stand-in for its machine, to look at in Doma without a virtual machine:
//!
//! ```sh
//! cargo run -p doma-about --features fake --example preview -- picture.png
//! ```
//!
//! What the machine hears goes to standard output.

use doma_about::app::{APP, AboutApp, Msg, look_at_the_machine};
use doma_about::offers::Offers;
use doma_about::screen::fake::FakeMachine;
use doma_share::fake::{Fake, MIRA, StandIn, file};
use doma_share::link::Link;
use std::os::unix::net::UnixListener;
use std::process::ExitCode;

fn main() -> ExitCode {
    if let Some(code) = doma_about::picture::run_as_decoder() {
        return code;
    }
    let Some(picture) = std::env::args_os().nth(1).and_then(|p| image::open(p).ok()) else {
        eprintln!("Name the picture that the machine shows.");
        return ExitCode::from(2);
    };
    let folder = std::env::temp_dir().join(format!("doma-preview-{}", std::process::id()));
    let socket = folder.join("display.sock");
    let door = std::fs::create_dir_all(&folder).and_then(|()| UnixListener::bind(&socket));
    let Ok(door) = door else {
        eprintln!("There is no room for a socket in {}.", folder.display());
        return ExitCode::FAILURE;
    };
    let service = StandIn::new(Fake {
        inside: vec![file("~/notes.txt", 100)],
        ..Fake::default()
    });
    let machine = std::thread::spawn({
        let service = service.clone();
        move || act_the_machine(door, picture.into_rgba8(), service, socket)
    });
    let code = doma_toolkit::run(APP, move |mut start, cx| {
        start.saved = None;
        start.args = vec![format!("doma:sources?open={MIRA}")];
        let link = Link::to_a_stand_in(service, cx, Msg::Back);
        AboutApp::with(
            link,
            Offers::Fake(Default::default()),
            look_at_the_machine,
            start,
            cx,
        )
    });
    let _ = std::fs::remove_dir_all(&folder);
    drop(machine);
    code
}

/// Runs from the moment **Try** is clicked.
fn act_the_machine(
    door: UnixListener,
    picture: image::RgbaImage,
    service: StandIn,
    socket: std::path::PathBuf,
) {
    let mut runtime = tokio::runtime::Builder::new_multi_thread();
    let Ok(runtime) = runtime.worker_threads(1).enable_all().build() else {
        return;
    };
    runtime.block_on(async move {
        while service.with(|fake| fake.jobs.is_empty()) {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        service.job(|job| {
            job.result = Some(serde_json::json!({ "display": socket }));
        });
        let Ok(mut machine) = FakeMachine::answer(door).await else {
            return;
        };
        let (width, height) = picture.dimensions();
        let _ = machine.show(width, height, picture.as_raw()).await;
        while let Some(heard) = machine.heard.recv().await {
            println!("{heard}");
        }
    });
}
