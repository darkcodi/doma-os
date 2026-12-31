//! Short questions and bad news, and the way to a restart. Your changes and History share them.

use crate::service::{Ask, Call, Code, Failure, Reply, Service};
use crate::words::{and, plain, slug};

/// A small window with a sentence and buttons.
#[derive(Debug, Clone, PartialEq)]
pub struct Alert {
    pub icon: &'static str,
    pub title: String,
    /// What it is about.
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
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    /// Only closes the window. So does `Esc`.
    Nothing,
    GetChanges,
    PushAnyway,
    /// The changes as they were when the question opened.
    Discard(Vec<doma_bus::types::Uncommitted>),
    Return,
    /// The owner knows which files would be gone.
    Restart,
    /// Whichever program wants to wait.
    RestartAnyway,
    ShowInFiles,
    /// Storage in Control Panel has the same list, and a button to keep something or to hear no more about it.
    ShowStorage,
    GitSettings,
    /// The window of Doma Keys that writes everything into the files that it came from.
    PutKeysBack,
    /// Goes on without that.
    WithoutKeys,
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
        Alert::new("warning", title, text, more.join("\n")).main("OK", Choice::Nothing)
    }

    /// Something waits for a restart, and nothing of it is there yet. Ask with [`begin_restart`], which adds what is
    /// temporary and will be erased.
    pub fn restart(text: impl Into<String>) -> Alert {
        Alert::restart_with(text, NOTHING_YET)
    }

    /// The end of a visit has put the profile back, but the system follows only with a restart.
    pub fn back_after_restart() -> Alert {
        Alert::restart_with(
            "You are back after a restart.",
            "Your settings are back already. Your apps and the system follow with the restart.",
        )
    }

    /// Doma Keys isn't there afterwards. `text` says why, and `anyway` is the button that goes on.
    pub fn without_keys(text: &str, anyway: &str) -> Alert {
        Alert::new(
            "key",
            "Doma Keys",
            text,
            "SSH, Git, gh, Cargo and your projects then look for their keys in the files where they had them before. Put everything back first, \
             and they find them there. Passkeys have no such file: at those websites you need your password until Doma Keys is back.",
        )
        .main("Put everything back…", Choice::PutKeysBack)
        .button(anyway, Choice::WithoutKeys)
        .button("Cancel", Choice::Nothing)
    }

    /// Waits for a restart, with something else to know than that nothing changes until then.
    pub fn restart_with(text: impl Into<String>, more: impl Into<String>) -> Alert {
        Alert::new("warning", "Restart", text, more)
            .button("Restart now", Choice::Restart)
            .main("Later", Choice::Nothing)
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

const NOTHING_YET: &str = "Nothing changes until then.";

/// Opens **Put everything back…** in Doma Keys.
pub fn put_keys_back() -> Call {
    Call::OpenApp("keys", vec!["--page=put-back".into()])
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

/// `Builds, Scratch and shopping.txt are temporary and will be erased.`
fn erased(paths: &[String]) -> String {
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
    if names.len() > LISTED {
        let more = format!("{} more", names.len() - LISTED);
        names.truncate(LISTED);
        names.push(more);
    }
    let are = if names.len() == 1 && !loose {
        "is"
    } else {
        "are"
    };
    format!("{} {are} temporary and will be erased.", and(&names))
}

/// The question before files are gone. `paths` are the temporary folders with new files in them.
fn at_risk(paths: &[String]) -> Alert {
    let loose = paths.iter().any(|path| path == LOOSE);
    let folders = paths.iter().filter(|path| *path != LOOSE).count();
    let keep = match (loose, folders) {
        (true, 0) => "To keep them, move them into a folder that is kept.",
        (true, _) => {
            "Storage in Control Panel can keep a folder, or stop this warning. \
             To keep a file that lies right in Home, move it into a folder that is kept."
        }
        (false, _) => "Storage in Control Panel can keep one, or stop this warning.",
    };
    Alert::new("warning", "Restart", erased(paths), keep)
        .button("Restart", Choice::Restart)
        .button("Show in Control Panel", Choice::ShowStorage)
        .main("Cancel", Choice::Nothing)
}

/// Adds to a question about a restart what would be lost. Without one, the owner has asked for the restart, and only has
/// to answer if something would be.
fn with_losses(question: Option<Alert>, paths: &[String]) -> Option<Alert> {
    let Some(mut question) = question else {
        return (!paths.is_empty()).then(|| at_risk(paths));
    };
    if !paths.is_empty() {
        if question.more == NOTHING_YET {
            question.more = erased(paths);
        } else {
            question.more = format!("{}\n\n{}", question.more, erased(paths));
        }
        let show = Button {
            label: "Show in Control Panel".into(),
            choice: Choice::ShowStorage,
            main: false,
        };
        question.buttons.insert(1, show);
    }
    Some(question)
}

/// Begins a restart: first find out what would be lost.
pub fn begin_restart(service: &mut Service, asks: &mut Vec<Ask>) {
    if !service.busy(|call| matches!(call, Call::AtRisk | Call::Restart { .. })) {
        asks.push(service.call(Call::AtRisk));
    }
}

/// Takes the next step of a restart, if this was one. `question` is asked before it, if the owner didn't ask for it.
pub fn go_on_restarting(
    call: &Call,
    result: &Result<Reply, Failure>,
    question: &mut Option<Alert>,
) -> Option<Next> {
    let ask = match (call, result) {
        (Call::AtRisk, Ok(Reply::Paths(paths))) => match with_losses(question.take(), paths) {
            Some(alert) => alert,
            None => return Some(Next::Restart),
        },
        (Call::AtRisk, Err(_)) => {
            *question = None;
            Alert::new(
                "warning",
                "Restart",
                "Doma can't tell which temporary folders have new files in them.",
                "They will be erased by the restart.",
            )
            .button("Restart", Choice::Restart)
            .button("Show in Explorer", Choice::ShowInFiles)
            .main("Cancel", Choice::Nothing)
        }
        // Somebody asked it to wait, such as a program that is writing a disc.
        (Call::Restart { anyway: false }, Err(failure))
            if matches!(failure.code, Code::Busy | Code::Refused | Code::Denied) =>
        {
            Alert::new(
                "warning",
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
        match go_on_restarting(&call, &result, &mut None) {
            Some(Next::Ask(alert)) => alert,
            other => panic!("{other:?} instead of a question"),
        }
    }

    fn paths(paths: &[&str]) -> Result<Reply, Failure> {
        Ok(Reply::Paths(
            paths.iter().map(|path| path.to_string()).collect(),
        ))
    }

    #[test]
    fn whoever_goes_without_doma_keys_hears_of_what_cant_come_along() {
        let alert = Alert::without_keys("Doma Keys is off then.", "Go anyway");
        assert!(alert.more.contains("Passkeys have no such file"));
    }

    #[test]
    fn return_never_loses_files() {
        let alert = asked(Call::AtRisk, paths(&["~/Scratch", "~/Builds"]));
        assert_eq!(
            alert.text,
            "Scratch and Builds are temporary and will be erased."
        );
        let main: Vec<&Button> = alert.buttons.iter().filter(|b| b.main).collect();
        assert_eq!(main.len(), 1);
        assert_eq!(main[0].choice, Choice::Nothing);
        assert_eq!(
            alert.choice("alert.show-in-control-panel"),
            Some(Choice::ShowStorage)
        );
        assert_eq!(alert.choice("alert.restart"), Some(Choice::Restart));
        assert_eq!(alert.choice("alert.nothing-like-this"), None);
    }

    #[test]
    fn one_question_is_enough() {
        let question = |found: &[&str]| {
            let mut question = Some(Alert::restart("The new kernel starts after a restart."));
            let next = go_on_restarting(&Call::AtRisk, &paths(found), &mut question);
            assert_eq!(question, None, "it was asked");
            match next {
                Some(Next::Ask(alert)) => alert,
                other => panic!("{other:?} instead of a question"),
            }
        };
        let labels = |alert: &Alert| {
            let labels = alert.buttons.iter().map(|button| button.label.clone());
            labels.collect::<Vec<_>>()
        };
        let alert = question(&["~/Builds", "~/Renders", "~/Scratch"]);
        assert_eq!(alert.text, "The new kernel starts after a restart.");
        assert_eq!(
            alert.more,
            "Builds, Renders and Scratch are temporary and will be erased."
        );
        assert_eq!(
            labels(&alert),
            ["Restart now", "Show in Control Panel", "Later"]
        );
        assert!(alert.buttons[2].main);
        let alert = question(&[]);
        assert_eq!(alert.more, "Nothing changes until then.");
        assert_eq!(labels(&alert), ["Restart now", "Later"]);
    }

    #[test]
    fn files_right_in_home_have_a_name_and_a_way_to_keep_them() {
        // What the folder helper answers for ~/thesis.txt.
        let alert = asked(Call::AtRisk, paths(&["~/", "~/.config", "~/Scratch"]));
        assert_eq!(
            alert.text,
            "Files right in Home, .config and Scratch are temporary and will be erased."
        );
        assert_eq!(
            alert.more,
            "Storage in Control Panel can keep a folder, or stop this warning. \
             To keep a file that lies right in Home, move it into a folder that is kept."
        );
        let alert = asked(Call::AtRisk, paths(&["~/"]));
        assert_eq!(
            (alert.text.as_str(), alert.more.as_str()),
            (
                "Files right in Home are temporary and will be erased.",
                "To keep them, move them into a folder that is kept."
            )
        );
        // They are named even when there is no room for everything.
        let many: Vec<String> = (0..30).map(|at| format!("~/f{at:02}")).collect();
        let mut many: Vec<&str> = many.iter().map(String::as_str).collect();
        many.push("~/");
        let text = asked(Call::AtRisk, paths(&many)).text;
        assert!(text.starts_with("Files right in Home, f00, "));
        assert!(text.contains("f10 and 19 more are temporary"), "{text}");
    }

    #[test]
    fn with_nothing_to_lose_it_just_restarts() {
        let none = Ok(Reply::Paths(Vec::new()));
        assert_eq!(
            go_on_restarting(&Call::AtRisk, &none, &mut None),
            Some(Next::Restart)
        );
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
