//! Control Panel.

use doma_lock::person::Person;
use doma_look::LookPlace;
use doma_settings::app::{APP, ControlPanel};
use doma_settings::bus::Bus;
use doma_settings::faces::Faces;
use doma_settings::folders::Folders;
use doma_settings::gallery;
use doma_settings::page::AnyPage;
use doma_settings::pages::{
    app, default_apps, devices, display, keyboard, mouse, of_the_profile, permissions, power,
    protected, security, sound, starts, tailscale, time, tray_icons, users,
};
use doma_settings::words::Clock;
use std::process::ExitCode;
use std::sync::Arc;

fn main() -> ExitCode {
    doma_toolkit::run_once(APP, |start, cx| {
        let system: Arc<dyn devices::system::System> = Arc::new(devices::live::Live::new());
        let gallery = Arc::new(gallery::Look(LookPlace::find()));
        let folders = Folders::from_env();
        let mut pages: Vec<Box<dyn AnyPage>> = vec![
            Box::new(devices::wifi_page::WifiPage::new(system.clone())),
            Box::new(devices::bluetooth_page::BluetoothPage::new(system.clone())),
            Box::new(tailscale::Tailscale::new(system.clone())),
            Box::new(tray_icons::TrayIcons::default()),
            Box::new(display::Display::new(
                folders.clone(),
                gallery,
                system.clone(),
            )),
            Box::new(keyboard::Keyboard::new(system.clone())),
            Box::new(mouse::Mouse::new(system.clone())),
            Box::new(power::Power::new(system.clone())),
            Box::new(sound::Sounds::new(folders.clone(), system.clone())),
            Box::new(sound::Sounds::volume_control(
                folders.clone(),
                system.clone(),
            )),
            Box::new(time::DateAndTime::new(system)),
            Box::new(users::Users::new(
                Person::me(),
                users::programs(),
                folders.clone(),
            )),
        ];
        let answers = doma_permission_windows::service::here();
        pages.push(Box::new(permissions::Permissions::new(
            answers.clone(),
            Faces::from_env(),
            folders.clone(),
        )));
        pages.push(Box::new(app::Properties::new(
            answers,
            Faces::from_env(),
            folders.clone(),
        )));
        pages.push(Box::new(protected::ProtectedFiles::new(
            Arc::new(doma_protected_windows::Guard::default()),
            protected::apps_here(),
            folders.clone(),
        )));
        let live = Arc::new(default_apps::live::Live::from_env());
        pages.push(Box::new(default_apps::DefaultApps::new(live)));
        pages.push(Box::new(starts::Starts::new(Arc::new(starts::Bus))));
        pages.extend(of_the_profile(&folders, Arc::new(security::Bus)));
        ControlPanel::new(Arc::new(Bus::new()), Clock::from_env(), pages, start, cx)
    })
}
