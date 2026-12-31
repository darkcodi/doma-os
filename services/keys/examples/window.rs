//! What the window of Doma Keys does with 1Password, without a window: for the machine of `trial/one-password.nix`, where it has the name `doma-keys`
//! and the session starts it.
//!
//! ```sh
//! doma-keys NAME    # Chooses the app of 1Password with the account of this name, and says what comes of it
//! ```

use doma_keys::one_password::{AtApp, ByApp, Changes, Now, SignIn, Trouble, Wish};
use doma_keys::{Client, Refusal, Reply, Request};
use std::time::Duration;

fn asks(wish: Wish) -> Result<Now, Refusal> {
    match Client::connect()?.ask(&Request::OnePassword(wish))? {
        Reply::OnePassword(state) => Ok(state.now),
        _ => Err(Refusal::NotKnown),
    }
}

fn main() {
    let account = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let app = Some(ByApp {
        account,
        changes: Changes::Trial,
    });
    let sign_in = SignIn {
        app,
        ..SignIn::default()
    };
    let mut now = asks(Wish::SignIn {
        sign_in,
        keeps: false,
    });
    for _ in 0..100 {
        let goes_on = matches!(
            now,
            Ok(Now::Looks
                | Now::Begins { .. }
                | Now::Trouble(Trouble::App(AtApp::NotYet | AtApp::WaitsForClick)))
        );
        if !goes_on {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        now = asks(Wish::State);
    }
    match now {
        Ok(Now::Trouble(why)) => println!("{why}"),
        Ok(now) => println!("{now:?}"),
        Err(why) => println!("refused: {why}"),
    }
}
