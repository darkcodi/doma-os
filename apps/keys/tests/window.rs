//! What somebody sees and does in the main window. `DOMA_PICTURES=folder cargo test -p doma-keys-app --test window` writes pictures.

mod common;

use common::{World, picture};
use doma_keys_app::view::MAIN;

/// `docs/images/security-options/doma-keys.png`
#[test]
fn it_is_the_picture_of_the_entries() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    world.choose(&mut app, "GitHub");
    app.wait_until("the code is there", |app| app.has("keys.field.code"));
    picture(&mut app, MAIN, "doma-keys");
    println!("{}", common::all_of(&app, MAIN));
}

/// `docs/images/security-options/doma-keys-log.png`
#[test]
fn it_is_the_picture_of_the_log() {
    let world = World::of_the_pictures();
    let mut app = world.open();
    app.click("keys.place.log");
    app.wait();
    app.resize(MAIN, 752.0, 373.0);
    picture(&mut app, MAIN, "doma-keys-log");
    println!("{}", common::all_of(&app, MAIN));
}
