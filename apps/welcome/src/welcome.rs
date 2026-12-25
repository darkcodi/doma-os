//! The two choices at the first sign-in, and what comes of them.

use doma_lock::card::Edit;
use doma_lock::person::Person;
use serde::{Deserialize, Serialize};

/// What the first profile is called. Settings can change it.
pub const FIRST_PROFILE: &str = "My desktop";

pub const SETTING_UP: &str = "Setting up your desktop…";
pub const OPENING: &str = "Opening…";
const NO_SERVICE: &str = "Doma's profile service doesn't answer. Try again in a moment.";

/// What has to happen next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    /// Have the profile service create the first profile.
    Create { name: String, computer: String },
    /// Open the window that takes the address of a profile, and shows what is in it before anything changes.
    OpenProfile,
    /// Open the home folder, so that the new desktop isn't an empty one.
    OpenFiles,
    /// The welcome window has done its work.
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Page {
    #[default]
    Choose,
    /// What is this computer called? Only if nobody has said so before.
    Name,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
    Creating,
    Opening,
}

/// What survives a restart of the window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    pub page: Page,
    pub computer: Option<String>,
}

/// Why something didn't work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// Nobody answers.
    Unavailable,
    /// The sentence that came back.
    Said(String),
}

#[derive(Debug)]
pub struct Welcome {
    pub person: Person,
    /// Chosen before, for example in the installer.
    computer: Option<String>,
    /// In the field, on [`Page::Name`].
    typed: String,
    page: Page,
    work: Option<Work>,
    trouble: Option<String>,
    closed: bool,
}

impl Welcome {
    /// `computer`: the name that somebody has chosen already. `suggestion`: what the field begins with if there is none.
    pub fn new(person: Person, computer: Option<String>, suggestion: String, saved: Saved) -> Self {
        let page = if computer.is_some() {
            Page::Choose
        } else {
            saved.page
        };
        Welcome {
            person,
            computer,
            typed: saved.computer.unwrap_or(suggestion),
            page,
            work: None,
            trouble: None,
            closed: false,
        }
    }

    pub fn save(&self) -> Saved {
        Saved {
            page: self.page,
            computer: Some(self.typed.clone()),
        }
    }

    pub fn page(&self) -> Page {
        self.page
    }

    pub fn typed(&self) -> &str {
        &self.typed
    }

    pub fn is_busy(&self) -> bool {
        self.work.is_some() || self.closed
    }

    /// What is going on, in words.
    pub fn working(&self) -> Option<&'static str> {
        self.work.map(|work| match work {
            Work::Creating => SETTING_UP,
            Work::Opening => OPENING,
        })
    }

    /// What went wrong, or what is wrong with the name.
    pub fn trouble(&self) -> Option<String> {
        self.trouble.clone().or_else(|| self.name_trouble())
    }

    /// Whether the name in the field can be used.
    pub fn can_create(&self) -> bool {
        !self.is_busy() && doma_profile::check_computer_name(self.typed.trim()).is_ok()
    }

    /// **Start fresh.** With a name for the computer, that is all there is to click.
    pub fn start_fresh(&mut self) -> Vec<Do> {
        if self.is_busy() {
            return vec![];
        }
        self.trouble = None;
        match self.computer.clone() {
            Some(computer) => self.create_for(computer),
            None => {
                self.page = Page::Name;
                vec![]
            }
        }
    }

    /// **Open a profile.**
    pub fn open_profile(&mut self) -> Vec<Do> {
        if self.is_busy() {
            return vec![];
        }
        self.trouble = None;
        self.work = Some(Work::Opening);
        vec![Do::OpenProfile]
    }

    /// Something was typed in the field.
    pub fn edit(&mut self, edit: Edit) {
        let mut text = self.typed.clone();
        match edit {
            Edit::Insert(more) => text.push_str(more.expose()),
            Edit::Backspace => drop(text.pop()),
            Edit::Clear => text.clear(),
        }
        self.typing(&text);
    }

    /// The field has this text now.
    pub fn typing(&mut self, text: &str) {
        if self.is_busy() {
            return;
        }
        self.trouble = None;
        // Small letters only, because the name is a folder and a hostname too. Nobody has to know that.
        self.typed = text.to_lowercase();
    }

    /// The button on [`Page::Name`], or `Return`.
    pub fn create(&mut self) -> Vec<Do> {
        if self.page != Page::Name || !self.can_create() {
            return vec![];
        }
        self.create_for(self.typed.trim().to_owned())
    }

    /// Back to the two choices. `Esc` does the same.
    pub fn back(&mut self) {
        if !self.is_busy() {
            self.page = Page::Choose;
            self.trouble = None;
        }
    }

    /// What became of [`Do::Create`].
    pub fn created(&mut self, result: Result<(), Trouble>) -> Vec<Do> {
        if self.work != Some(Work::Creating) {
            return vec![];
        }
        self.work = None;
        match result {
            Ok(()) => self.finish(),
            Err(trouble) => {
                self.trouble = Some(words(trouble));
                vec![]
            }
        }
    }

    /// What became of [`Do::OpenProfile`]. The window stays, in case the owner thinks again.
    pub fn opened(&mut self, result: Result<(), Trouble>) {
        if self.work == Some(Work::Opening) {
            self.work = None;
            self.trouble = result.err().map(words);
        }
    }

    /// There is a profile now, whoever made it: this window, **Use on This Machine** or the `doma` command.
    pub fn profile_is_there(&mut self) -> Vec<Do> {
        // While this window creates it, the answer to that is on its way and does the same.
        if self.closed || self.work == Some(Work::Creating) {
            return vec![];
        }
        self.closed = true;
        vec![Do::Close]
    }

    fn create_for(&mut self, computer: String) -> Vec<Do> {
        self.work = Some(Work::Creating);
        self.trouble = None;
        vec![Do::Create {
            name: FIRST_PROFILE.into(),
            computer,
        }]
    }

    fn finish(&mut self) -> Vec<Do> {
        self.closed = true;
        vec![Do::OpenFiles, Do::Close]
    }

    fn name_trouble(&self) -> Option<String> {
        let name = self.typed.trim();
        // An empty field needs no telling off. The button waits.
        if self.page != Page::Name || name.is_empty() {
            return None;
        }
        doma_profile::check_computer_name(name).err().map(|_| {
            if name == "localhost" {
                "Every computer calls itself localhost. Choose another name.".into()
            } else if name.len() > 63 {
                "That name is too long.".into()
            } else {
                "Use letters from a to z, digits and \"-\" in between.".into()
            }
        })
    }
}

fn words(trouble: Trouble) -> String {
    match trouble {
        Trouble::Unavailable => NO_SERVICE.into(),
        Trouble::Said(text) if text.trim().is_empty() => "That didn't work. Try again.".into(),
        Trouble::Said(text) => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named() -> Welcome {
        window(Some("desktop"), Saved::default())
    }

    fn unnamed() -> Welcome {
        window(None, Saved::default())
    }

    fn window(computer: Option<&str>, saved: Saved) -> Welcome {
        Welcome::new(
            Person::new("ana", Some("Ana")),
            computer.map(str::to_owned),
            "laptop".into(),
            saved,
        )
    }

    fn create(computer: &str) -> [Do; 1] {
        [Do::Create {
            name: "My desktop".into(),
            computer: computer.into(),
        }]
    }

    #[test]
    fn with_a_name_one_click_is_enough() {
        let mut welcome = named();
        assert_eq!(welcome.start_fresh(), create("desktop"));
        assert_eq!(welcome.working(), Some(SETTING_UP));
        assert_eq!(welcome.start_fresh(), [], "two clicks make one profile");
        assert_eq!(welcome.open_profile(), []);
        assert_eq!(welcome.created(Ok(())), [Do::OpenFiles, Do::Close]);
        assert_eq!(welcome.created(Ok(())), []);
        assert_eq!(welcome.profile_is_there(), []);
    }

    #[test]
    fn without_a_name_it_asks_for_one() {
        let mut welcome = unnamed();
        assert_eq!(welcome.start_fresh(), []);
        assert_eq!((welcome.page(), welcome.typed()), (Page::Name, "laptop"));
        welcome.typing("Studio-2");
        assert_eq!(welcome.create(), create("studio-2"));
    }

    #[test]
    fn a_name_that_cant_be_used_is_said_while_typing() {
        let mut welcome = unnamed();
        welcome.start_fresh();
        for (name, words) in [
            ("my computer", "a to z"),
            ("-x", "a to z"),
            ("localhost", "Every computer"),
            (&"a".repeat(64), "too long"),
        ] {
            welcome.typing(name);
            assert!(welcome.trouble().unwrap().contains(words), "{name}");
            assert_eq!(welcome.create(), []);
        }
        welcome.typing("  ");
        assert_eq!(welcome.trouble(), None);
        assert!(!welcome.can_create());
        welcome.typing(" desktop ");
        assert_eq!(welcome.create(), create("desktop"));
    }

    #[test]
    fn a_refusal_is_shown_and_can_be_tried_again() {
        let mut welcome = named();
        welcome.start_fresh();
        assert_eq!(welcome.created(Err(Trouble::Unavailable)), []);
        assert_eq!(welcome.trouble().as_deref(), Some(NO_SERVICE));
        assert!(!welcome.is_busy());
        assert_eq!(welcome.start_fresh(), create("desktop"));
        assert_eq!(welcome.trouble(), None);
        welcome.created(Err(Trouble::Said("The disk is full.".into())));
        assert_eq!(welcome.trouble().as_deref(), Some("The disk is full."));
    }

    #[test]
    fn opening_a_profile_leaves_the_window_there() {
        let mut welcome = named();
        assert_eq!(welcome.open_profile(), [Do::OpenProfile]);
        assert!(welcome.is_busy());
        welcome.opened(Ok(()));
        assert!(!welcome.is_busy());
        assert_eq!(welcome.start_fresh(), create("desktop"));
        welcome.opened(Err(Trouble::Unavailable));
        assert_eq!(welcome.trouble(), None, "that answer comes too late");
    }

    #[test]
    fn a_profile_from_elsewhere_closes_it() {
        let mut welcome = named();
        assert_eq!(welcome.profile_is_there(), [Do::Close]);
        assert_eq!(welcome.profile_is_there(), []);
        assert_eq!(welcome.start_fresh(), []);
    }

    /// The service says "there is one" before it answers. Files opens all the same, and once.
    #[test]
    fn its_own_profile_isnt_one_from_elsewhere() {
        let mut welcome = named();
        welcome.start_fresh();
        assert_eq!(welcome.profile_is_there(), []);
        assert_eq!(welcome.created(Ok(())), [Do::OpenFiles, Do::Close]);
    }

    #[test]
    fn a_restart_comes_back_to_the_same_page() {
        let mut welcome = unnamed();
        welcome.start_fresh();
        welcome.typing("studio");
        let saved: Saved =
            serde_json::from_str(&serde_json::to_string(&welcome.save()).unwrap()).unwrap();
        let welcome = window(None, saved.clone());
        assert_eq!((welcome.page(), welcome.typed()), (Page::Name, "studio"));
        // Named in the meantime: nothing to ask any more.
        assert_eq!(window(Some("desktop"), saved).page(), Page::Choose);
        // Written by another version.
        let other: Saved = serde_json::from_str(r#"{"computer":null,"more":1}"#).unwrap();
        assert_eq!(window(None, other).typed(), "laptop");
    }

    #[test]
    fn back_leads_to_the_choices() {
        let mut welcome = unnamed();
        welcome.start_fresh();
        welcome.typing("??");
        welcome.back();
        assert_eq!((welcome.page(), welcome.trouble()), (Page::Choose, None));
        assert_eq!(welcome.create(), [], "that button isn't there");
    }
}
