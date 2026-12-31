//! Saves a picture of one window, without a desktop:
//!
//! `cargo run -p doma-question --example picture -- push apps/question/tests/questions/push.json /tmp/push.png`

use doma_question::app::{APP, Window};
use doma_question::kinds;
use doma_toolkit::Harness;

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let [kind, question, picture] = &words[..] else {
        eprintln!("picture KIND QUESTION.json PICTURE.png");
        std::process::exit(2);
    };
    let text = std::fs::read_to_string(question).expect("a question");
    let kind = kind.clone();
    let nothing = serde_json::Value::Null;
    let mut app = Harness::with(APP, 2.0, nothing, Vec::new(), move |_, cx| {
        Window::telling(kinds::read(&kind, &text).expect("a question"), cx, |_| {})
    });
    app.pass(doma_ask::guard::LOOK_FIRST);
    app.save_picture(picture).expect("a picture");
}
