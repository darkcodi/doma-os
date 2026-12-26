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

    /// Something waits for a restart, and nothing of it is there yet.
    pub fn restart(text: impl Into<String>) -> Alert {
        Alert::restart_with(text, "Nothing changes until then.")
    }

    /// The end of a visit has put the profile back, but the system follows only with a restart.
    pub fn back_after_restart() -> Alert {
        Alert::restart_with(
            "You are back after a restart.",
            "Your settings are back already. Your apps and the system follow with the restart.",
        )
    }

    /// Waits for a restart, with something else to know than that nothing changes until then.
    pub fn restart_with(text: impl Into<String>, more: impl Into<String>) -> Alert {
        Alert::new("restart", "Restart", text, more)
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

/// What a restart needs next.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    /// The owner has to answer first.
    Ask(Alert),
    /// Nothing is in the way: [`Call::Restart`].
    Restart,
}

/// How the folder helper names the files that lie right in the home folder.
const LOOSE: &str = "~/";

/// The question before files are gone. `paths` are the temporary folders with new files in them.
fn at_risk(paths: &[String]) -> Alert {
    const LISTED: usize = 12;
    let loose = paths.iter().any(|path| path == LOOSE);
    let mut names: Vec<String> = Vec::new();
    names.extend(loose.then(|| "Files right in Home".to_owned()));
    names.extend(
        paths
            .iter()
            .filter(|path| *path != LOOSE)
            .map(|path| plain(path.strip_prefix("~/").unwrap_or(path))),
    );
    let folders = names.len() - usize::from(loose);
    let names = if names.len() > LISTED {
        let more = format!("{} more", names.len() - LISTED);
        names.truncate(LISTED);
        names.push(more);
        and(&names)
    } else {
        names.join(", ")
    };
    let keep = match (loose, folders) {
        (true, 0) => "To keep them, move them into a folder that is kept.",
        (true, _) => {
            "To keep a folder, right-click it in Explorer and choose Keep after restart. \
             To keep a file that lies right in Home, move it into a folder that is kept."
        }
        (false, _) => "To keep one, right-click it in Explorer and choose Keep after restart.",
    };
    let text = "These have new files and will be gone:";
    Alert::new("warn", "Restart", text, format!("{names}\n\n{keep}"))
        .button("Show in Explorer", Choice::ShowInFiles)
        .button("Restart", Choice::RestartKnowing)
        .main("Cancel", Choice::Nothing)
}

/// Begins a restart: first find out what would be lost.
pub fn begin_restart(service: &mut Service, asks: &mut Vec<Ask>) {
    if !service.busy(|call| matches!(call, Call::AtRisk | Call::Restart { .. })) {
        asks.push(service.call(Call::AtRisk));
    }
}

/// Takes the next step of a restart, if this was one.
pub fn go_on_restarting(call: &Call, result: &Result<Reply, Failure>) -> Option<Next> {
    let ask = match (call, result) {
        (Call::AtRisk, Ok(Reply::Paths(paths))) if paths.is_empty() => return Some(Next::Restart),
        (Call::AtRisk, Ok(Reply::Paths(paths))) => at_risk(paths),
        (Call::AtRisk, Err(_)) => Alert::new(
            "warn",
            "Restart",
            "Doma can't tell which temporary folders have new files in them.",
            "They will be gone after the restart.",
        )
        .button("Show in Explorer", Choice::ShowInFiles)
        .button("Restart", Choice::RestartKnowing)
        .main("Cancel", Choice::Nothing),
        // Somebody asked it to wait, such as a program that is writing a disc.
        (Call::Restart { anyway: false }, Err(failure))
            if matches!(failure.code, Code::Busy | Code::Refused | Code::Denied) =>
        {
            Alert::new(
                "warn",
                "Restart",
                plain(&failure.text),
                "What it is doing may be lost.",
            )
            .button("Restart anyway", Choice::RestartAnyway)
            .main("Cancel", Choice::Nothing)
        }
        (Call::Restart { .. }, Err(failure)) => Alert::failed("Restart", failure),
        _ => return None,
    };
    Some(Next::Ask(ask))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(call: Call, result: Result<Reply, Failure>) -> Alert {
        match go_on_restarting(&call, &result) {
            Some(Next::Ask(alert)) => alert,
            other => panic!("{other:?} instead of a question"),
        }
    }

    fn at_risk(paths: &[&str]) -> Alert {
        let paths = paths.iter().map(|path| path.to_string()).collect();
        asked(Call::AtRisk, Ok(Reply::Paths(paths)))
    }

    #[test]
    fn return_never_loses_files() {
        let alert = at_risk(&["~/Scratch", "~/Builds"]);
        assert!(alert.more.starts_with("Scratch, Builds\n"));
        let main: Vec<&Button> = alert.buttons.iter().filter(|b| b.main).collect();
        assert_eq!(main.len(), 1);
        assert_eq!(main[0].choice, Choice::Nothing);
        assert_eq!(
            alert.choice("alert.show-in-explorer"),
            Some(Choice::ShowInFiles)
        );
        assert_eq!(alert.choice("alert.restart"), Some(Choice::RestartKnowing));
        assert_eq!(alert.choice("alert.nothing-like-this"), None);
    }

    #[test]
    fn files_right_in_home_have_a_name_and_a_way_to_keep_them() {
        // What the folder helper answers for ~/thesis.txt.
        let alert = at_risk(&["~/", "~/.config", "~/Scratch"]);
        assert_eq!(
            alert.more,
            "Files right in Home, .config, Scratch\n\n\
             To keep a folder, right-click it in Explorer and choose Keep after restart. \
             To keep a file that lies right in Home, move it into a folder that is kept."
        );
        let alert = at_risk(&["~/"]);
        assert_eq!(
            alert.more,
            "Files right in Home\n\nTo keep them, move them into a folder that is kept."
        );
        // They are named even when there is no room for everything.
        let many: Vec<String> = (0..30).map(|at| format!("~/f{at:02}")).collect();
        let mut many: Vec<&str> = many.iter().map(String::as_str).collect();
        many.push("~/");
        let alert = at_risk(&many);
        assert!(alert.more.starts_with("Files right in Home, f00, "));
        assert!(alert.more.contains("f10 and 19 more\n"), "{}", alert.more);
    }

    #[test]
    fn with_nothing_to_lose_it_just_restarts() {
        let none = Ok(Reply::Paths(Vec::new()));
        assert_eq!(go_on_restarting(&Call::AtRisk, &none), Some(Next::Restart));
    }

    #[test]
    fn a_program_that_wants_to_wait_is_named() {
        let waits = || Err(Failure::new(Code::Busy, "Disc Burner is writing a disc."));
        let alert = asked(Call::Restart { anyway: false }, waits());
        assert_eq!(alert.text, "Disc Burner is writing a disc.");
        assert_eq!(
            alert.choice("alert.restart-anyway"),
            Some(Choice::RestartAnyway)
        );
        let alert = asked(Call::Restart { anyway: true }, waits());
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
