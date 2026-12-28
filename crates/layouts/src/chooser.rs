//! Choosing a layout: a search, the list, and the picture of the keys. It is the same in Control Panel and in the installer.

use crate::{Keys, Layout, List, picture};
use doma_toolkit::{
    Event, List as Rows, Part, Selection, Value, View, ViewCx, What, row, search_field, text,
};

/// The IDs of its parts begin with this and go on with `.words` and `.list`.
#[derive(Debug, Clone, Default)]
pub struct Chooser {
    id: String,
    list: List,
    words: String,
    /// The places in the list that fit the words.
    found: Vec<usize>,
    chosen: Option<Layout>,
    keys: Option<Keys>,
    /// What the yellow keys are different from.
    from: Option<(String, Keys)>,
}

impl Chooser {
    /// `from` is the layout that the person knows.
    pub fn new(id: &str, list: List, from: &Layout) -> Chooser {
        let name = list.name(from);
        let mut chooser = Chooser {
            id: id.to_owned(),
            from: Keys::of(from).map(|keys| (name, keys)),
            list,
            ..Chooser::default()
        };
        chooser.look("");
        chooser
    }

    pub fn list(&self) -> &List {
        &self.list
    }

    pub fn words_id(&self) -> String {
        format!("{}.words", self.id)
    }

    pub fn list_id(&self) -> String {
        format!("{}.list", self.id)
    }

    pub fn words(&self) -> &str {
        &self.words
    }

    pub fn chosen(&self) -> Option<&Layout> {
        self.chosen.as_ref()
    }

    /// Such as `German`.
    pub fn name(&self) -> Option<String> {
        Some(self.list.name(self.chosen.as_ref()?))
    }

    /// The one that is chosen has no Latin letters.
    pub fn lacks_latin(&self) -> bool {
        self.keys.as_ref().is_some_and(|keys| !keys.has_latin())
    }

    pub fn choose(&mut self, layout: Layout) {
        if self.chosen.as_ref() != Some(&layout) {
            self.keys = Keys::of(&layout);
            self.chosen = Some(layout);
        }
    }

    /// Where the one that is chosen is among those that show.
    pub fn row(&self) -> Option<usize> {
        let at = self.list.position(self.chosen.as_ref()?)?;
        self.found.iter().position(|one| *one == at)
    }

    /// The row with this name, for tests.
    pub fn row_named(&self, name: &str) -> Option<usize> {
        let named = |at: &usize| self.list.entries()[*at].name == name;
        self.found.iter().position(named)
    }

    /// Shows only those with these words.
    pub fn look(&mut self, words: &str) {
        self.words = words.to_owned();
        self.found = self.list.find(words);
    }

    /// Takes an event of its parts. Returns whether another layout is chosen now.
    pub fn event(&mut self, event: &Event) -> bool {
        let before = self.chosen.clone();
        match &event.what {
            What::Change(Value::Text(words)) if event.id == self.words_id() => {
                self.look(words);
                // What is looked for is what is wanted, and the picture shows it at once.
                if !words.trim().is_empty() && self.row().is_none() {
                    self.choose_row(0);
                }
            }
            What::Select(rows) if event.id == self.list_id() => {
                if let Some(at) = rows.lead.or(rows.single()) {
                    self.choose_row(at);
                }
            }
            _ => {}
        }
        self.chosen != before
    }

    fn choose_row(&mut self, row: usize) {
        if let Some(at) = self.found.get(row) {
            self.choose(self.list.entries()[*at].layout.clone());
        }
    }

    pub fn search(&self) -> View {
        let field = search_field(self.words_id(), self.words.as_str())
            .hint("A language or a country")
            .name("Look for")
            // Whoever lets a choice count at once waits until the search is over.
            .tells_leave()
            .grow();
        row([text("Look for:").rigid(), field]).gap(8.0)
    }

    pub fn rows(&self, height: f32, cx: &ViewCx) -> View {
        let id = self.list_id();
        Rows::new(id.as_str(), self.found.len())
            .name("Keyboard layouts")
            .selection(&Selection::maybe(self.row()))
            .rows_like(Part::Row)
            .show(cx, |at| {
                let entry = &self.list.entries()[self.found[at]];
                row([text(entry.name.as_str())])
                    .paddings(0.0, 6.0, 0.0, 6.0)
                    .id(format!("{id}.{}", entry.layout))
                    .name(entry.name.as_str())
            })
            .surface(Part::Sunk)
            .bar_when_needed()
            .height(height)
            .rigid()
    }

    /// The picture of the keys, as wide as this. Before one is chosen, it shows the one that the person knows.
    pub fn picture(&self, width: f32) -> Option<View> {
        let from = self.from.as_ref().map(|(_, keys)| keys.clone());
        let keys = self.keys.clone().or_else(|| from.clone())?;
        Some(picture(keys, from, width))
    }

    /// What the colors of the picture mean.
    pub fn legend(&self) -> String {
        let has_blue = |keys: &Keys| keys.keys.iter().any(|key| key.alt_gr.is_some());
        let yellow = self.yellow();
        match self.keys.as_ref().is_some_and(has_blue) {
            true => format!("{yellow} Blue is what AltGr writes.")
                .trim()
                .to_owned(),
            false => yellow,
        }
    }

    /// What the yellow keys are, or that there are none.
    pub fn yellow(&self) -> String {
        let (Some((name, from)), Some(keys)) = (&self.from, &self.keys) else {
            return String::new();
        };
        match keys.keys.iter().any(|key| keys.differs(key, from)) {
            true => format!("Yellow keys are different from {name}."),
            false => format!("Every key writes the same as with {name}."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_toolkit::Mods;

    fn chooser() -> Chooser {
        Chooser::new("x", List::read(), &Layout::new("us", ""))
    }

    fn sent(chooser: &mut Chooser, id: &str, what: What) -> bool {
        chooser.event(&Event {
            window: String::new(),
            id: id.into(),
            target: String::new(),
            mods: Mods::NONE,
            what,
        })
    }

    fn typed(chooser: &mut Chooser, words: &str) -> bool {
        sent(chooser, "x.words", What::Change(Value::Text(words.into())))
    }

    #[test]
    fn what_is_looked_for_is_chosen() {
        let mut chooser = chooser();
        assert_eq!(chooser.name(), None);
        assert!(typed(&mut chooser, "germa"));
        assert_eq!(chooser.name().as_deref(), Some("German"));
        assert_eq!(chooser.row(), Some(0));
        assert!(
            chooser
                .legend()
                .starts_with("Yellow keys are different from English (US). Blue")
        );
        // It stays while it fits, and also when nothing does.
        assert!(!typed(&mut chooser, "german"));
        assert!(!typed(&mut chooser, "nothing like this"));
        assert_eq!(
            (chooser.name().as_deref(), chooser.row()),
            (Some("German"), None)
        );
        assert!(typed(&mut chooser, "greece"));
        assert!(chooser.lacks_latin());
        let select = What::Select(Selection::one(1));
        assert!(sent(&mut chooser, "x.list", select));
        assert_ne!(chooser.name().as_deref(), Some("Greek"));
        assert!(chooser.name().unwrap().starts_with("Greek"));
    }

    #[test]
    fn a_layout_that_is_nowhere_has_no_picture_and_breaks_nothing() {
        let mut chooser = chooser();
        chooser.choose(Layout::new("own", ""));
        assert_eq!(chooser.name().as_deref(), Some("own"));
        assert!(chooser.picture(300.0).is_some());
        assert_eq!(chooser.legend(), "");
    }
}
