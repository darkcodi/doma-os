//! Settings, page by page.

use doma_look::LookPlace;
use doma_settings::app::{APP, Settings};
use doma_settings::bus::Bus;
use doma_settings::folders::Folders;
use doma_settings::gallery;
use doma_settings::page::AnyPage;
use doma_settings::pages::{devices, of_the_profile, tailscale, time};
use doma_settings::words::Clock;
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    doma_toolkit::run_once(APP, |start, cx| {
        let system: Arc<dyn devices::system::System> = Arc::new(devices::live::Live::new());
        let gallery = Arc::new(gallery::Look(LookPlace::find()));
        let mut pages: Vec<Box<dyn AnyPage>> = vec![
            Box::new(devices::wifi_page::WifiPage::new(system.clone())),
            Box::new(devices::bluetooth_page::BluetoothPage::new(system.clone())),
            Box::new(tailscale::Tailscale::new(system.clone())),
            Box::new(devices::displays_page::DisplaysPage::new(system.clone())),
            Box::new(time::DateAndTime::new(system)),
        ];
        pages.extend(of_the_profile(&Folders::from_env(), gallery));
        Settings::new(Arc::new(Bus::new()), Clock::from_env(), pages, start, cx)
    })
}
