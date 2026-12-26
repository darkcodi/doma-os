//! The name of every control in the dialogs.

pub mod chooser {
    pub const WINDOW: &str = "chooser";
    pub const BACK: &str = "chooser.back";
    pub const FORWARD: &str = "chooser.forward";
    pub const UP: &str = "chooser.up";
    /// The folder that is open. Its menu has the folders above it and the other places.
    pub const FOLDER: &str = "chooser.folder";
    pub const NEW_FOLDER: &str = "chooser.new-folder";
    pub const PLACES: &str = "chooser.places";
    pub const LIST: &str = "chooser.list";
    /// Opens a menu with the next three.
    pub const VIEWS: &str = "chooser.views";
    pub const AS_LIST: &str = "chooser.view-list";
    pub const AS_DETAILS: &str = "chooser.view-details";
    pub const HIDDEN: &str = "chooser.show-hidden";
    pub const NAME: &str = "chooser.name";
    pub const NAME_PROBLEM: &str = "chooser.name-problem";
    pub const FILTER: &str = "chooser.filter";
    /// Whether what is chosen, or saved, survives a restart. The same value as `explorer.persistence`.
    pub const PERSISTENCE: &str = "chooser.persistence";
    pub const ASKING: &str = "chooser.asking";
    pub const NOTICE: &str = "chooser.notice";
    pub const CANCEL: &str = "chooser.cancel";
    pub const ACCEPT: &str = "chooser.accept";
    pub const QUESTION: &str = "chooser.question";
    pub const QUESTION_YES: &str = "chooser.question.yes";
    pub const QUESTION_NO: &str = "chooser.question.no";
    pub const QUESTION_NAME: &str = "chooser.question.name";
    pub fn item(name: &str) -> String {
        format!("chooser.item.{name}")
    }
    pub fn place(title: &str) -> String {
        format!("chooser.place.{title}")
    }
    pub fn choice(id: &str) -> String {
        format!("chooser.choice.{id}")
    }
}

pub mod access {
    pub const WINDOW: &str = "access";
    pub const TITLE: &str = "access.title";
    pub const TEXT: &str = "access.text";
    pub const ASKING: &str = "access.asking";
    pub const ALLOW: &str = "access.allow";
    pub const DENY: &str = "access.deny";
    pub fn choice(id: &str) -> String {
        format!("access.choice.{id}")
    }
}

pub mod share {
    pub const WINDOW: &str = "share-screen";
    pub const LIST: &str = "share-screen.list";
    pub const REMEMBER: &str = "share-screen.remember";
    pub const SHARE: &str = "share-screen.share";
    pub const CANCEL: &str = "share-screen.cancel";
    pub fn source(id: &str) -> String {
        format!("share-screen.source.{id}")
    }
}
