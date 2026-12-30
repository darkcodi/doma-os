//! What stands in a window, and what each of its buttons does.

use serde_json::Value;

/// One kind of question. It says what stands in the window, and what a click means.
pub trait Kind {
    /// Asked again after every click that leaves the window open.
    fn sheet(&self) -> Sheet;

    /// A click on this button of the sheet. `choice` is the one of [`Sheet::choices`] that is chosen.
    fn click(&mut self, button: &str, choice: usize) -> Reply;

    /// The x, `Escape`, or the end of the session. It has to be the safe answer.
    fn closed(&self) -> Value;
}

/// What comes after a click.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// The window closes, and this goes to whoever asked.
    Answer(Value),
    /// It stays, and may show something else now.
    Stay,
}

/// Everything in a window. **The words come as they are shown,** so clean what strangers have written: `doma_ask::words` has `name`,
/// `path` and `command` for that.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sheet {
    pub title: String,
    /// The name of a drawing in `crates/look/assets/icons`.
    pub icon: String,
    /// The bold sentence.
    pub head: String,
    pub body: Vec<Part>,
    /// Round marks below the rest, of which one is chosen. The first one at the beginning.
    pub choices: Vec<String>,
    /// From left to right.
    pub buttons: Vec<Button>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// A paragraph.
    Text(String),
    /// Something exact, such as a command. A long one scrolls, and nothing of it is left out.
    Exactly(String),
    /// `Folder:` and what it is, line by line.
    Facts(Vec<(String, String)>),
    /// Two columns with small heads.
    Table {
        heads: [String; 2],
        rows: Vec<[String; 2]>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Button {
    /// In the tree it is `question.<id>`.
    pub id: &'static str,
    pub words: String,
    /// `Return` presses it.
    pub is_default: bool,
}

impl Button {
    pub fn new(id: &'static str, words: &str) -> Button {
        Button {
            id,
            words: words.into(),
            is_default: false,
        }
    }

    pub fn on_return(self) -> Button {
        Button {
            is_default: true,
            ..self
        }
    }
}
