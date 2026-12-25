//! `os.doma.Confirm1` without anybody to ask: it says what the fixture wants said.

use crate::calls::Calls;
use crate::screen::Screen;
use crate::wishes::{Confirm, Wishes};
use doma_bus::{Error, types};
use serde_json::{Value, json};
use std::os::unix::process::CommandExt;
use std::process::Command;

pub struct Prompt {
    screen: Screen,
    calls: Calls,
}

impl Prompt {
    pub fn new(screen: Screen) -> Prompt {
        Prompt {
            calls: Calls::new("confirm", &screen.state),
            screen,
        }
    }

    fn answer(&self, ask: &str) -> Result<String, Error> {
        // What the real prompt couldn't show is a mistake here, too.
        serde_json::from_str::<types::Ask>(ask)
            .map_err(|e| Error::Refused(format!("This can't be asked: {e}.")))?;
        let confirm = Wishes::read(&self.screen.state).and_then(|wishes| wishes.confirm());
        match confirm.map_err(Error::Failed)? {
            Confirm::Yes => Ok("yes".into()),
            Confirm::No => Ok("no".into()),
            Confirm::Ask => Err(Error::Unavailable(
                "The real prompt has to be chosen before the first question.".into(),
            )),
        }
    }
}

/// With `ask`, this program turns into the real prompt, which then takes the name on the bus. Returns only if that isn't
/// wanted or doesn't work.
pub fn become_the_real_one(screen: &Screen) -> Result<(), String> {
    if Wishes::read(&screen.state)?.confirm()? != Confirm::Ask {
        return Ok(());
    }
    let program = std::env::current_exe()
        .map_err(|e| format!("doma-fake can't find itself: {e}."))?
        .with_file_name("doma-confirm");
    let error = Command::new(&program).exec();
    Err(format!("{} can't be started: {error}.", program.display()))
}

#[zbus::interface(name = "os.doma.Confirm1")]
impl Prompt {
    async fn ask(&self, ask: String) -> Result<String, Error> {
        let arguments = serde_json::from_str(&ask).unwrap_or(Value::String(ask.clone()));
        self.calls
            .note("Ask", json!([arguments]), self.answer(&ask))
    }
}
