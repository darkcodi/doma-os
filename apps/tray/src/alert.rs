//! Short questions and bad news, and the way to a restart. Your changes and History share them.

use crate::service::{Ask, Call, Code, Failure, Reply, Service};
use crate::words::{and, plain, slug};

/// A small window with a sentence and buttons.
#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub icon: &'static str,
    /// On the window's tab.
    pub title: String,
    /// What it is about, in bold.
    pub text: String,
    /// What it means and what to do about it.
    pub more: String,
    /// From left to right.
    pub buttons: Vec<Button>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    pub label: String,
    pub choice: Choice,
    /// What `Return` does. Never something that can't be taken back.
    pub main: bool,
}

/// What a button in an [`Alert`] leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// Only closes the window. So does `Esc`.
    Nothing,
    GetChanges,
    PushAnyway,
    Return,
    /// Restarts, once it is clear which files would be gone.
    Restart,
    /// The owner has seen the list.
    RestartKnowing,
    /// Whichever program wants to wait.
    RestartAnyway,
    ShowInFiles,
    GitSettings,
}

impl Alert {
    pub fn new(
        icon: &'static str,
        title: &str,
        text: impl Into<String>,
        more: impl Into<String>,
    ) -> Alert {
        Alert {
            icon,
            title: title.into(),
            text: text.into(),
            more: more.into(),
            buttons: Vec::new(),
        }
    }

    pub fn button(mut self, label: &str, choice: Choice) -> Alert {
        self.buttons.push(Button {
            label: label.into(),
            choice,
            main: false,
        });
        self
    }

    /// The button that `Return` presses.
    pub fn main(mut self, label: &str, choice: Choice) -> Alert {
        self = self.button(label, choice);
        if let Some(last) = self.buttons.last_mut() {
            last.main = true;
        }
        self
    }

    /// Something the owner asked for didn't work.
    pub fn failed(title: &str, failure: &Failure) -> Alert {
        // The first line says what happened. A broken profile has a line for each problem.
        let mut lines = failure
            .text
            .lines()
            .map(plain)
            .filter(|line| !line.is_empty());
        let text = lines.next().unwrap_or_else(|| "That didn't work.".into());
        let more: Vec<String> = lines.collect();
        Alert::new("warn", title, text, more.join("\n")).main("OK", Choice::Nothing)
    }

    /// A version waits for a restart.
    pub fn restart(text: impl Into<String>) -> Alert {
        Alert::new("restart", "Restart", text, "Nothing changes until then.")
            .button("Later", Choice::Nothing)
            .main("Restart now", Choice::Restart)
    }

    /// The control ID of a button: `alert.restart-now`.
    pub fn id(&self, button: &Button) -> String {
        format!("alert.{}", slug(&button.label.to_lowercase()))
    }

    pub fn choice(&self, id: &str) -> Option<Choice> {
        let button = self.buttons.iter().find(|button| self.id(button) == id)?;
        Some(button.choice.clone())
    }
}

/// Begins a restart: first find out what would be lost.
pub fn begin_restart(service: &mut Service, asks: &mut Vec<Ask>) {
    if !service.busy(|call| matches!(call, Call::AtRisk | Call::Restart { .. })) {
        asks.push(service.call(Call::AtRisk));
    }
}

/// Takes the next step of a restart. Returns the question to show, if there is one.
pub fn go_on_restarting(
    service: &mut Service,
    asks: &mut Vec<Ask>,
    call: &Call,
    result: &Result<Reply, Failure>,
) -> Option<Alert> {
    const LISTED: usize = 12;
    match (call, result) {
        (Call::AtRisk, Ok(Reply::Paths(paths))) if paths.is_empty() => {
            asks.push(service.call(Call::Restart { anyway: false }));
            None
        }
        (Call::AtRisk, Ok(Reply::Paths(paths))) => {
            let mut names: Vec<String> = paths
                .iter()
                .take(LISTED)
                .map(|path| plain(path.strip_prefix("~/").unwrap_or(path)))
                .collect();
            if paths.len() > LISTED {
                names.push(format!("{} more", paths.len() - LISTED));
            }
            let text = "These have new files and will be gone:";
            let more = format!(
                "{}\n\nTo keep one, right-click it in Files and choose Keep after reboot.",
                if paths.len() > LISTED {
                    and(&names)
                } else {
                    names.join(", ")
                }
            );
            Some(
                Alert::new("warn", "Restart", text, more)
                    .button("Show in Files", Choice::ShowInFiles)
                    .button("Restart", Choice::RestartKnowing)
                    .main("Cancel", Choice::Nothing),
            )
        }
        (Call::AtRisk, Err(_)) => Some(
            Alert::new(
                "warn",
                "Restart",
                "Doma can't tell which temporary folders have new files in them.",
                "They will be gone after the restart.",
            )
            .button("Show in Files", Choice::ShowInFiles)
            .button("Restart", Choice::RestartKnowing)
            .main("Cancel", Choice::Nothing),
        ),
        // Somebody asked it to wait, such as a program that is writing a disc.
        (Call::Restart { anyway: false }, Err(failure))
            if matches!(failure.code, Code::Busy | Code::Refused | Code::Denied) =>
        {
            Some(
                Alert::new(
                    "warn",
                    "Restart",
                    plain(&failure.text),
                    "What it is doing may be lost.",
                )
                .button("Restart anyway", Choice::RestartAnyway)
                .main("Cancel", Choice::Nothing),
            )
        }
        (Call::Restart { .. }, Err(failure)) => Some(Alert::failed("Restart", failure)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_never_loses_files() {
        let mut service = Service::default();
        let mut asks = Vec::new();
        let paths = Ok(Reply::Paths(vec!["~/Scratch".into(), "~/Builds".into()]));
        let alert = go_on_restarting(&mut service, &mut asks, &Call::AtRisk, &paths).unwrap();
        assert!(
            asks.is_empty(),
            "nothing restarts before the owner has seen the list"
        );
        assert!(alert.more.starts_with("Scratch, Builds\n"));
        let main: Vec<&Button> = alert.buttons.iter().filter(|b| b.main).collect();
        assert_eq!(main.len(), 1);
        assert_eq!(main[0].choice, Choice::Nothing);
        assert_eq!(
            alert.choice("alert.show-in-files"),
            Some(Choice::ShowInFiles)
        );
        assert_eq!(alert.choice("alert.restart"), Some(Choice::RestartKnowing));
        assert_eq!(alert.choice("alert.nothing-like-this"), None);
    }

    #[test]
    fn with_nothing_to_lose_it_just_restarts() {
        let (mut service, mut asks) = (Service::default(), Vec::new());
        let none = Ok(Reply::Paths(Vec::new()));
        assert_eq!(
            go_on_restarting(&mut service, &mut asks, &Call::AtRisk, &none),
            None
        );
        assert!(matches!(
            asks[..],
            [Ask::Call(_, Call::Restart { anyway: false })]
        ));
    }

    #[test]
    fn a_program_that_wants_to_wait_is_named() {
        let (mut service, mut asks) = (Service::default(), Vec::new());
        let waits = Err(Failure::new(Code::Busy, "Disc Burner is writing a disc."));
        let call = Call::Restart { anyway: false };
        let alert = go_on_restarting(&mut service, &mut asks, &call, &waits).unwrap();
        assert_eq!(alert.text, "Disc Burner is writing a disc.");
        assert_eq!(
            alert.choice("alert.restart-anyway"),
            Some(Choice::RestartAnyway)
        );
        let call = Call::Restart { anyway: true };
        let alert = go_on_restarting(&mut service, &mut asks, &call, &waits).unwrap();
        assert_eq!(
            alert.choice("alert.restart-anyway"),
            None,
            "it was already told not to wait"
        );
    }

    #[test]
    fn a_long_error_keeps_its_first_line_apart() {
        let failure = Failure::new(
            Code::InvalidProfile,
            "doma.toml:7: unknown key\ndoma.toml:9: bad value\n",
        );
        let alert = Alert::failed("Commit", &failure);
        assert_eq!(alert.text, "doma.toml:7: unknown key");
        assert_eq!(alert.more, "doma.toml:9: bad value");
    }
}
