//! System Properties of a made-up laptop, to look at on a virtual screen.
//!
//! ```sh
//! cargo run -p doma-about --features fake --example system -- doma:system/hardware
//! ```

use doma_about::app::{APP, AboutApp, Msg};
use doma_about::fake::{Fake, StandIn};
use doma_about::link::Link;
use doma_hardware::Machine;
use doma_profile::Account;
use std::process::ExitCode;

fn laptop() -> Machine {
    let folder = std::env::temp_dir().join(format!("doma-laptop-{}", std::process::id()));
    let machine = doma_hardware::fake::machine(&folder).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&folder);
    machine
}

fn main() -> ExitCode {
    let mut service = Fake::default();
    service.setup.account = Some(Account {
        name: "ana".into(),
        full_name: Some("Ana Moreau".into()),
        picture: None,
    });
    service.status.computer = Some("thinkpad".into());
    let service = StandIn::new(service);
    doma_toolkit::run(APP, move |mut start, cx| {
        start.saved = None;
        let link = Link::to_a_stand_in(service, cx, Msg::Back);
        AboutApp::with(link, laptop, start, cx)
    })
}
