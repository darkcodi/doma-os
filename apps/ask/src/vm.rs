//! `doma-ask open-in-vm FILE`: asks how a download should be opened, and prints the choice as one line of JSON, [`Choice`]. If
//! nothing is printed, nothing was chosen, and nothing should run.

use crate::guard::{AFTER_KEYS, Guard, LOOK_FIRST, Wait};
use crate::view::{self, CLOSE};
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use std::io::Write;

pub const APP: AppInfo = AppInfo {
    // The compositor finds what is in the window by it.
    id: "ask",
    name: "Doma",
};

/// `{"open":"in-vm","internet":false}`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "open")]
pub enum Choice {
    /// **Open in VM**
    InVm {
        /// **With internet**
        internet: bool,
    },
    /// **Open without VM**: as an isolated app on this computer.
    WithoutVm,
    /// **Cancel**, or the window was closed.
    Not,
}

pub enum Msg {
    Looked(Wait),
}

type Tell = Box<dyn FnMut(Choice)>;

pub struct Vm {
    file: String,
    internet: bool,
    guard: Guard,
    tell: Tell,
    is_over: bool,
}

impl Vm {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Vm {
        Vm::telling(start, cx, |choice| {
            let line = serde_json::to_string(&choice).unwrap_or_default();
            // Whoever started this may have gone.
            let _ = writeln!(std::io::stdout(), "{line}");
        })
    }

    /// Says it to somebody else than the standard output. For tests.
    pub fn telling(start: Start, cx: &mut Cx<Msg>, tell: impl FnMut(Choice) + 'static) -> Vm {
        // `open-in-vm`, then the file.
        let path = start.args.get(1).map(String::as_str).unwrap_or_default();
        let file = path.trim_end_matches('/').rsplit('/').next();
        let mut guard = Guard::default();
        cx.after(LOOK_FIRST, Msg::Looked(guard.begin()));
        Vm {
            file: file.unwrap_or(path).to_owned(),
            internet: false,
            guard,
            tell: Box::new(tell),
            is_over: false,
        }
    }

    fn choose(&mut self, choice: Choice, cx: &mut Cx<Msg>) {
        if !self.is_over {
            self.is_over = true;
            (self.tell)(choice);
            cx.quit();
        }
    }
}

impl App for Vm {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        vec![view::window("open-in-vm")]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        view::open_in_vm(&self.file, self.internet, self.guard.is_ready())
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), event.what) {
            (_, What::Active(true) | What::Shown(true)) => {
                cx.after(LOOK_FIRST, Msg::Looked(self.guard.begin()));
            }
            (_, What::Active(false) | What::Shown(false) | What::Resized { .. }) => {}
            (_, What::Close) => self.choose(Choice::Not, cx),
            _ if !self.guard.is_ready() => self.guard.typed(),
            ("vm.internet", What::Change(Value::Bool(on))) => self.internet = on,
            ("vm.open", What::Activate) => {
                let internet = self.internet;
                self.choose(Choice::InVm { internet }, cx);
            }
            ("vm.without", What::Activate) => self.choose(Choice::WithoutVm, cx),
            ("vm.cancel" | CLOSE, What::Activate) | (_, What::Cancel) => {
                self.choose(Choice::Not, cx);
            }
            _ => {}
        }
    }

    fn message(&mut self, Msg::Looked(wait): Msg, cx: &mut Cx<Msg>) {
        if let Some(again) = self.guard.over(wait) {
            cx.after(AFTER_KEYS, Msg::Looked(again));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    fn open(file: &str) -> (Harness<Vm>, Rc<RefCell<Vec<Choice>>>) {
        let said = Rc::new(RefCell::new(Vec::new()));
        let tell = said.clone();
        let args = vec!["open-in-vm".into(), file.into()];
        let app = Harness::with(APP, 1.0, serde_json::Value::Null, args, move |start, cx| {
            let tell = tell.clone();
            Vm::telling(start, cx, move |choice| tell.borrow_mut().push(choice))
        });
        (app, said)
    }

    #[test]
    fn each_button_says_one_line() {
        let buttons = [
            ("vm.open", Choice::InVm { internet: false }),
            ("vm.without", Choice::WithoutVm),
            ("vm.cancel", Choice::Not),
            (CLOSE, Choice::Not),
        ];
        for (button, choice) in buttons {
            let (mut app, said) = open("/home/ana/Downloads/free-converter.AppImage");
            assert_eq!(
                app.node("ask.text").name,
                "Open free-converter.AppImage in a VM?"
            );
            app.press("Return");
            app.press("Escape");
            assert!(said.borrow().is_empty(), "too early");
            app.pass(AFTER_KEYS * 2);
            app.click(button);
            assert_eq!(*said.borrow(), [choice]);
            assert!(app.has_quit());
        }
        let (mut app, said) = open("free-converter.AppImage");
        app.pass(LOOK_FIRST);
        app.click("vm.internet");
        app.press("Return");
        assert_eq!(*said.borrow(), [Choice::InVm { internet: true }]);
        let line = serde_json::to_string(&said.borrow()[0]).unwrap();
        assert_eq!(line, r#"{"open":"in-vm","internet":true}"#);
        assert_eq!(
            serde_json::to_string(&Choice::Not).unwrap(),
            r#"{"open":"not"}"#
        );
    }
}
