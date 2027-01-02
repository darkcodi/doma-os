//! One window with one question. Another question is another process, so a click on this one can't reach the next.

use crate::sheet::{Kind, Reply};
use crate::view::{self, CLOSE};
use doma_ask::guard::{AFTER_KEYS, Guard, LOOK_FIRST, Wait};
use doma_ask::view::Icon;
use doma_toolkit::*;
use serde_json::Value;
use std::io::Write;

pub const APP: AppInfo = AppInfo {
    // The compositor finds what is in the window by it.
    id: "question",
    name: "Doma",
};

/// The ordinary window, after [`Kind::is_beside`].
const BESIDE: &str = "beside";

pub enum Msg {
    /// The window has been there for a moment.
    Looked(Wait),
}

type Tell = Box<dyn FnMut(&Value)>;

pub struct Window {
    kind: Box<dyn Kind>,
    picture: Icon,
    chosen: usize,
    guard: Guard,
    tell: Tell,
    is_over: bool,
}

impl Window {
    pub fn new(kind: Box<dyn Kind>, cx: &mut Cx<Msg>) -> Window {
        Window::telling(kind, cx, |answer| {
            // Whoever started this may have gone.
            let _ = writeln!(std::io::stdout(), "{answer}");
        })
    }

    /// Says it to somebody else than the standard output. For tests.
    pub fn telling(
        kind: Box<dyn Kind>,
        cx: &mut Cx<Msg>,
        tell: impl FnMut(&Value) + 'static,
    ) -> Window {
        let mut guard = Guard::default();
        cx.after(LOOK_FIRST, Msg::Looked(guard.begin()));
        Window {
            picture: kind.picture(),
            kind,
            chosen: 0,
            guard,
            tell: Box::new(tell),
            is_over: false,
        }
    }

    fn answer(&mut self, answer: &Value, cx: &mut Cx<Msg>) {
        if !self.is_over {
            self.is_over = true;
            (self.tell)(answer);
            cx.quit();
        }
    }

    fn close(&mut self, cx: &mut Cx<Msg>) {
        let answer = self.kind.closed();
        self.answer(&answer, cx);
    }
}

impl App for Window {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        if self.is_over || !self.kind.is_beside() {
            return vec![doma_ask::view::window("question")];
        }
        let sheet = self.kind.sheet();
        vec![WindowSpec::dialog(BESIDE, sheet.title, "", doma_ask::view::WIDTH).icon(sheet.icon)]
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let (sheet, ready) = (self.kind.sheet(), self.guard.is_ready());
        let below = self.kind.below();
        view::sheet(
            &sheet,
            &self.picture,
            &below,
            self.chosen,
            ready,
            window == BESIDE,
            cx,
        )
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match event.what {
            // It got the keyboard, or came back from behind the lock screen: what is typed now began before that.
            What::Active(true) | What::Shown(true) => {
                return cx.after(LOOK_FIRST, Msg::Looked(self.guard.begin()));
            }
            What::Active(false) | What::Shown(false) | What::Resized { .. } => return,
            // Not a click: the window itself is over.
            What::Close => return self.close(cx),
            _ if !self.guard.is_ready() => return self.guard.typed(),
            _ => {}
        }
        match event.what {
            What::Cancel => self.close(cx),
            What::Activate if event.id == CLOSE => self.close(cx),
            What::Activate => {
                let sheet = self.kind.sheet();
                let id = event.id.strip_prefix("question.").unwrap_or_default();
                let Some(button) = sheet.buttons.iter().find(|button| button.id == id) else {
                    return;
                };
                match self.kind.click(button.id, self.chosen) {
                    Reply::Answer(answer) => self.answer(&answer, cx),
                    Reply::Tell(news) => (self.tell)(&news),
                    Reply::Stay => {}
                }
            }
            What::Select(rows) if event.id == view::LIST => {
                // A click below the last row chooses nothing, and then the last one stays.
                self.chosen = rows.single().unwrap_or(self.chosen);
            }
            What::Change(doma_toolkit::Value::Bool(on))
                if event.id.starts_with("question.box.") =>
            {
                let at = event.id.strip_prefix("question.box.");
                if let Some(at) = at.and_then(|at| at.parse().ok()) {
                    self.kind.tick(at, on);
                }
            }
            What::Change(doma_toolkit::Value::Bool(true)) => {
                let at = event.id.strip_prefix("question.choice.");
                if let Some(at) = at.and_then(|at| at.parse().ok()) {
                    self.chosen = at;
                }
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
mod tests;
