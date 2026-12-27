//! The address helps whoever types in it: folders that fit, and web pages for the browser.

use super::*;

/// Lines in the list. Whoever wants another one types one more letter.
const MOST_SHOWN: usize = 12;

/// What fits the address that is being typed.
#[derive(Debug, Clone, Default)]
pub(super) struct Guess {
    /// The folder that the address leads to so far, and how that was typed: `~/Projects/`. Empty for the folder that shows.
    folder: PathBuf,
    typed: String,
    /// The beginning of a name behind it.
    begins: String,
    /// What was asked for, and when. All folders that begin like this are in `names`, if they are all there.
    asked: String,
    turn: u64,
    waits: bool,
    whole: bool,
    names: Vec<OsString>,
}

/// Whether a name begins like this. A folder that hides stays hidden until somebody types its dot.
pub fn fits(name: &str, begins: &str) -> bool {
    let is_shown = begins.starts_with('.') || !name.starts_with('.');
    let mut name = name.chars().flat_map(char::to_lowercase);
    is_shown
        && begins
            .chars()
            .flat_map(char::to_lowercase)
            .all(|letter| name.next() == Some(letter))
}

/// The address of a web page, if this is one.
pub(super) fn web_page(typed: &str) -> Option<String> {
    let begins = |with: &str| {
        let start = typed.get(..with.len());
        start.is_some_and(|start| start.eq_ignore_ascii_case(with)) && typed.len() > with.len()
    };
    if typed.contains(char::is_whitespace) {
        return None;
    }
    if begins("https://") || begins("http://") {
        return Some(typed.to_owned());
    }
    begins("www.").then(|| format!("https://{typed}"))
}

impl Explorer {
    /// Somebody has typed in the address. What is known already shows at once, and the disk is asked for the rest.
    pub(super) fn guess(&mut self, key: &str) {
        let parts = self.address_in_parts(key);
        let turn = self.turn();
        let frame = self.frame_mut(key);
        let Some((folder, typed, begins)) = parts else {
            frame.guess = None;
            return;
        };
        let guess = frame.guess.get_or_insert_default();
        let is_same = guess.turn != 0 && guess.folder == folder;
        guess.typed = typed;
        guess.begins = begins;
        // One look at a time: a drive that doesn't answer isn't asked again for each letter.
        if is_same && (guess.waits || guess.is_enough()) {
            return;
        }
        if !is_same {
            guess.names.clear();
        }
        guess.folder = folder;
        self.look_for_guesses(key, turn);
    }

    fn look_for_guesses(&mut self, key: &str, turn: u64) {
        let Some(guess) = &mut self.frame_mut(key).guess else {
            return;
        };
        guess.asked.clone_from(&guess.begins);
        guess.turn = turn;
        guess.waits = true;
        let ask = Ask::Folders {
            folder: guess.folder.clone(),
            begins: guess.asked.clone(),
            turn,
        };
        self.ask(ask);
    }

    /// These folders begin as asked. `whole` means that there are no others.
    pub(super) fn has_folders(&mut self, turn: u64, names: Vec<OsString>, whole: bool) {
        let its = |frame: &&mut Frame| frame.guess.as_ref().is_some_and(|guess| guess.turn == turn);
        let Some(guess) = self
            .frames
            .values_mut()
            .find(its)
            .and_then(|f| f.guess.as_mut())
        else {
            return;
        };
        (guess.waits, guess.whole, guess.names) = (false, whole, names);
        if guess.is_enough() {
            return;
        }
        // Somebody has typed on meanwhile.
        let frames = self.frames.iter();
        let mut its = frames.filter(|(_, f)| f.guess.as_ref().is_some_and(|g| g.turn == turn));
        if let Some(key) = its.next().map(|(key, _)| key.clone()) {
            let turn = self.turn();
            self.look_for_guesses(&key, turn);
        }
    }

    /// The folder that was typed so far, the way it was typed, and the beginning of a name in it.
    fn address_in_parts(&self, key: &str) -> Option<(PathBuf, String, String)> {
        let typed = self.frame(key).address.as_deref()?.trim_start();
        if typed.is_empty() || typed.contains("://") {
            return None;
        }
        let here = || Some(self.folder(key)?.path.clone());
        let Some(slash) = typed.rfind('/') else {
            // Only `~` is a place already.
            let folder = here().filter(|_| typed != "~")?;
            return Some((folder, String::new(), typed.to_owned()));
        };
        let (way, begins) = typed.split_at(slash + 1);
        let folder = match self.home.long(way) {
            Some(folder) => folder,
            None if way.split('/').any(|part| part == "..") || way.starts_with('~') => return None,
            None => here()?.join(way.trim_end_matches('/')),
        };
        Some((folder, way.to_owned(), begins.to_owned()))
    }

    /// The list below the address while somebody types.
    pub fn guesses(&self, key: &str) -> Vec<Item> {
        let Some((_, way, begins)) = self.address_in_parts(key) else {
            // In the computer or the Trash, only a place has a name without a slash.
            let typed = self.frame(key).address.as_deref().unwrap_or_default();
            return self.places_that_fit(typed.trim_start());
        };
        let mut items = match way.is_empty() {
            true => self.places_that_fit(&begins),
            false => Vec::new(),
        };
        if let Some(guess) = &self.frame(key).guess {
            let names = guess
                .names
                .iter()
                .filter(|name| fits(&name.to_string_lossy(), &begins));
            items.extend(names.map(|name| {
                let place = Place::Folder(guess.folder.join(name));
                let text = format!("{way}{}", crate::home::shown(name));
                self.guess_item(&place, text)
            }));
        }
        items.truncate(MOST_SHOWN);
        items
    }

    fn places_that_fit(&self, begins: &str) -> Vec<Item> {
        if begins.is_empty() || begins.contains('/') {
            return Vec::new();
        }
        let home = Place::Folder(self.home.path().to_owned());
        let places = [Place::Computer, home, Place::Trash, Place::Cleared].into_iter();
        let named = places.map(|place| (self.name_of_place(&place), place));
        let fitting = named.filter(|(name, _)| fits(name, begins));
        fitting
            .map(|(name, place)| self.guess_item(&place, name))
            .collect()
    }

    fn guess_item(&self, place: &Place, text: String) -> Item {
        let id = format!("explorer.to.{}", self.key_of_place(place));
        Item::new(id, text, "").with_icon(self.icon_of_place(place))
    }

    /// `Tab` puts a line of the list into the address, and what is in that folder shows next.
    pub fn complete_address(&mut self, key: &str, id: &str) {
        let Some(item) = self.guesses(key).into_iter().find(|item| item.id == id) else {
            return;
        };
        let is_way = item.text.contains('/') || self.is_in_guess(key, &item);
        let slash = if is_way { "/" } else { "" };
        self.frame_mut(key).address = Some(format!("{}{slash}", item.text));
        self.guess(key);
    }

    /// Whether this is a folder in the one that shows, and no place with a name of its own.
    fn is_in_guess(&self, key: &str, item: &Item) -> bool {
        let guess = self.frame(key).guess.as_ref();
        guess.is_some_and(|guess| guess.names.iter().any(|name| *name == *item.text))
    }
}

impl Guess {
    /// Whether what was read says all about what is typed now.
    fn is_enough(&self) -> bool {
        let goes_on = fits(&self.begins, &self.asked) || self.asked.is_empty();
        let same = self.begins == self.asked;
        // Without a dot, nobody was told about folders that hide.
        let hides = self.begins.starts_with('.') && !self.asked.starts_with('.');
        same || self.whole && goes_on && !hides
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_fit_in_large_and_small_letters_and_hidden_ones_after_a_dot() {
        assert!(fits("Projects", "pro") && fits("Übung", "üb") && fits("a", ""));
        assert!(!fits("Projects", "Projects2") && !fits("My Projects", "Pro"));
        assert!(!fits(".config", "") && !fits(".config", "c"));
        assert!(fits(".config", ".") && fits(".config", ".C"));
    }

    #[test]
    fn web_pages_are_told_from_folders() {
        let same = ["https://example.org", "HTTP://example.org/a?b=c"];
        for page in same {
            assert_eq!(web_page(page).as_deref(), Some(page));
        }
        assert_eq!(
            web_page("www.example.org").as_deref(),
            Some("https://www.example.org")
        );
        for other in [
            "https://",
            "www.",
            "example.org",
            "~/www.old",
            "smb://box/a",
            "file:///etc",
        ] {
            assert_eq!(web_page(other), None, "{other}");
        }
    }
}
