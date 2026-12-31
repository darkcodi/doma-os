//! Saves a picture of the window for a passkey, without a desktop: `passkey sign-in|several|make|has|unlock PICTURE.png`

use doma_keys::firefox::{Choice, Offer, Place, What};
use doma_keys_desk::passkey::alone::{APP, Alone};
use doma_toolkit::Harness;

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let [what, picture] = &words[..] else {
        eprintln!("passkey WHAT PICTURE.png");
        std::process::exit(2);
    };
    let (what, names) = match what.as_str() {
        "several" => (What::Passkey, vec!["sam@example.org", "sam-bot"]),
        "make" => (What::NewPasskey, vec!["sam@example.org"]),
        "has" => (What::HasPasskey, vec!["sam@example.org"]),
        "unlock" => (What::Unlock, vec![""]),
        _ => (What::Passkey, vec!["sam@example.org"]),
    };
    let mut choices: Vec<Choice> = names
        .into_iter()
        .map(|name| Choice::of(what, name))
        .collect();
    choices.push(Choice::new(What::AnotherWay));
    let nothing = serde_json::Value::Null;
    let mut app = Harness::with(APP, 2.0, nothing, Vec::new(), move |_, cx| {
        let offer = Offer::new(Place::Window, 0, "shop.example", choices.clone());
        Alone::new(offer, cx, |_| {})
    });
    app.pass(doma_ask::guard::LOOK_FIRST);
    app.save_picture(picture).expect("a picture");
}
