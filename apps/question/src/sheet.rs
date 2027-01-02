//! What stands in a window, and what each of its buttons does.

use doma_ask::view::Icon;
use serde_json::Value;

/// One kind of question. It says what stands in the window, and what a click means.
pub trait Kind {
    /// Asked again after every click that leaves the window open.
    fn sheet(&self) -> Sheet;

    /// The icon of an app that the question is about, in place of [`Sheet::icon`]. Asked once.
    fn picture(&self) -> Icon {
        Icon::Look(self.sheet().icon)
    }

    /// What stands below the choices.
    fn below(&self) -> Vec<Part> {
        Vec::new()
    }

    /// One of its [`Part::Boxes`] has another tick. They are counted through all of them.
    fn tick(&mut self, _at: usize, _on: bool) {}

    /// A click on this button of the sheet. `choice` is the one of [`Sheet::choices`] that is chosen.
    fn click(&mut self, button: &str, choice: usize) -> Reply;

    /// The x, `Escape`, or the end of the session. It has to be the safe answer.
    fn closed(&self) -> Value;

    /// An ordinary window now, not one above all others: somebody wants to look at something else before they answer. Only for a
    /// question that nobody has to be kept away from.
    fn is_beside(&self) -> bool {
        false
    }
}

/// What comes after a click.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// The window closes, and this goes to whoever asked.
    Answer(Value),
    /// It stays, and may show something else now.
    Stay,
    /// It stays, and whoever asked hears this. Another line follows with the answer.
    Tell(Value),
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
    /// Small and gray, right below the last of the choices, because it is about that one.
    pub note: String,
    /// From left to right.
    pub buttons: Vec<Button>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// A paragraph.
    Text(String),
    /// Something exact, such as a command. A long one scrolls, and nothing of it is left out.
    Exactly(String),
    /// A whole file. It is always as high, so that the buttons stay in their place from file to file.
    File(String),
    /// `Folder:` and what it is, line by line.
    Facts(Vec<(String, String)>),
    /// Two columns with small heads.
    Table {
        heads: [String; 2],
        rows: Vec<[String; 2]>,
    },
    /// The same as a white list with several of a kind, of which one is chosen, instead of [`Sheet::choices`].
    List {
        /// What it is a list of. Read out, not shown.
        name: String,
        heads: [String; 2],
        rows: Vec<[String; 2]>,
    },
    /// Boxes to tick, of which any number can be. Only in [`Kind::below`]. `head` can be empty.
    Boxes {
        head: String,
        boxes: Vec<(String, bool)>,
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
