//! A made-up app of 1Password that listens until it is ended: `doma-fake-1password NAME`. The account is called *Sam’s family*, and it says yes to
//! everybody. For a virtual screen, where `DOMA_1PASSWORD=NAME` leads `doma-keys-link` to it.

use doma_one_password::app::fake::{ACCOUNT, MadeUp, SHARED, World};
use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(name) = std::env::args().nth(1) else {
        eprintln!("doma-fake-1password NAME");
        return ExitCode::FAILURE;
    };
    let app = MadeUp::at(name);
    {
        let mut world = app.world();
        world.login("GitHub", "https://github.com", "sam", "from-the-phone");
        world.login("Shop", "https://shop.example", "sam@example.org", "amber");
        world.login("Doma test", "https://webauthn.io", "sam", "beryl");
        let note = vec![World::field("door", "Concealed", "4711")];
        world.add(SHARED, "SecureNote", "Holiday home", note);
    }
    app.opens();
    println!("{ACCOUNT}");
    loop {
        std::thread::park();
    }
}
