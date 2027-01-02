//! What somebody has changed in a property sheet and not applied yet.

use doma_permissions::{App, Change, Kind};

/// An app as a window shows it: the answers that count, with the changes on top.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    was: App,
    changes: Vec<Change>,
    now: App,
}

impl Draft {
    pub fn new(app: App) -> Draft {
        Draft {
            was: app.clone(),
            changes: Vec::new(),
            now: app,
        }
    }

    /// The app with the changes.
    pub fn app(&self) -> &App {
        &self.now
    }

    /// The app as it still is.
    pub fn was(&self) -> &App {
        &self.was
    }

    /// The error is a sentence for the owner. Then nothing is different.
    pub fn change(&mut self, change: Change) -> Result<(), String> {
        self.now.clone().apply(std::slice::from_ref(&change))?;
        // Only the last word about each thing counts.
        self.changes.retain(|old| !replaces(&change, old));
        self.changes.push(change);
        self.work_out();
        Ok(())
    }

    /// Whether there is something to apply.
    pub fn is_changed(&self) -> bool {
        !self.changes.is_empty() && told(&self.now) != told(&self.was)
    }

    /// What the service has to do. Empty if everything is as it was.
    pub fn changes(&self) -> &[Change] {
        match self.is_changed() {
            true => &self.changes,
            false => &[],
        }
    }

    /// The answers that count are different now. What was changed here and isn't applied stays.
    pub fn read_again(&mut self, app: App) {
        self.was = app;
        self.work_out();
    }

    /// From the beginning, as the service does it. So a change that another one has replaced leaves nothing behind.
    fn work_out(&mut self) {
        self.now = self.was.clone();
        // One by one: what can't be done any more doesn't take the others with it.
        self.changes
            .retain(|change| self.now.apply(std::slice::from_ref(change)).is_ok());
    }

    /// The service has taken all of them.
    pub fn applied(&mut self) {
        self.was = self.now.clone();
        self.changes.clear();
    }
}

/// The same app without what no window says: the order of the lines, whether an answer is written down or the usual one, and how
/// often somebody has said no.
fn told(app: &App) -> App {
    let mut app = app.clone();
    app.noes.clear();
    // Whoever takes it back and gives it again has changed nothing that a window shows.
    app.from_before = None;
    for kind in Kind::ALL {
        app.levels.entry(kind).or_insert(kind.at_first());
    }
    app.own_programs = Some(app.own_programs());
    app.addresses.sort_by(|a, b| a.address.cmp(&b.address));
    app.at_home.sort_by(|a, b| a.address.cmp(&b.address));
    app.files.sort_by(|a, b| a.path.cmp(&b.path));
    app.programs.sort_by(|a, b| a.program.cmp(&b.program));
    app.open_with.sort_by(|a, b| a.program.cmp(&b.program));
    app
}

/// Whether nothing is left of `old` after `new`.
fn replaces(new: &Change, old: &Change) -> bool {
    use Change::*;
    match (new, old) {
        (Forget, _) => true,
        (Level { kind, .. }, Level { kind: before, .. }) => kind == before,
        (OwnPrograms { .. }, OwnPrograms { .. }) | (AllowListed, AllowListed | Level { .. }) => {
            true
        }
        (OpenWith { with, .. }, OpenWith { with: old, .. }) => with == old,
        (Address { address: new }, Address { address: old })
        | (DeviceAtHome { address: new }, DeviceAtHome { address: old }) => {
            new.address == old.address
        }
        (Address { address: new }, RemoveAddress { address: old })
        | (DeviceAtHome { address: new }, RemoveDeviceAtHome { address: old }) => {
            new.address == *old
        }
        (RemoveAddress { address: new }, Address { address: old })
        | (RemoveDeviceAtHome { address: new }, DeviceAtHome { address: old }) => {
            *new == old.address
        }
        (File { file: new }, File { file: old }) => new.path == old.path,
        (Program { program: new }, Program { program: old }) => {
            (&new.program, new.from) == (&old.program, old.from)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_permissions::{Address, Level};

    fn address(name: &str, allow: bool) -> Change {
        let address = Address {
            address: name.into(),
            allow,
            last_used: None,
            until_closed: false,
        };
        Change::Address { address }
    }

    fn shown(draft: &Draft) -> Vec<&str> {
        let all = draft.app().addresses.iter();
        all.map(|line| &*line.address).collect()
    }

    #[test]
    fn what_ends_as_it_was_is_no_change() {
        let mut draft = Draft::new(App::default());
        draft.change(address("example.org", true)).unwrap();
        assert!(draft.is_changed());
        let address = "example.org".into();
        draft.change(Change::RemoveAddress { address }).unwrap();
        assert!(!draft.is_changed());
        assert_eq!(draft.changes(), []);
        let (kind, level) = (Kind::Internet, Level::Ask);
        draft.change(Change::Level { kind, level }).unwrap();
        assert!(!draft.is_changed(), "it was that already");
    }

    #[test]
    fn only_the_last_word_about_something_is_sent() {
        let mut draft = Draft::new(App::default());
        for level in [Level::No, Level::Yes, Level::No] {
            let kind = Kind::Internet;
            draft.change(Change::Level { kind, level }).unwrap();
        }
        assert_eq!(draft.changes().len(), 1);
        draft.change(Change::Forget).unwrap();
        assert_eq!(draft.app().level(Kind::Internet), Level::Ask);
    }

    #[test]
    fn allowing_everything_never_reopens_the_owners_home() {
        let before = App {
            decided: true,
            everything: true,
            // As the service says it.
            from_before: Some(false),
            ..App::default()
        };
        let mut draft = Draft::new(before.clone());
        draft.change(Change::Everything { on: false }).unwrap();
        draft.change(Change::AllowListed).unwrap();
        assert!(draft.is_changed());
        assert_eq!(draft.was(), &before);
        assert!(!draft.app().everything);
        let mut saved = before;
        saved.apply(draft.changes()).unwrap();
        assert_eq!(&saved, draft.app());
        assert_eq!(
            saved.levels,
            Kind::ALL.map(|kind| (kind, Level::Yes)).into()
        );
    }

    #[test]
    fn what_cant_be_leaves_everything_as_it_was() {
        let mut draft = Draft::new(App::default());
        assert!(draft.change(address("no address", true)).is_err());
        assert!(!draft.is_changed() && shown(&draft).is_empty());
    }

    #[test]
    fn news_from_the_service_keep_what_was_typed() {
        let mut draft = Draft::new(App::default());
        draft.change(address("a.org", false)).unwrap();
        let mut news = App::default();
        news.apply(&[address("b.org", true)]).unwrap();
        draft.read_again(news);
        assert_eq!(shown(&draft), ["b.org", "a.org"]);
        draft.applied();
        assert!(!draft.is_changed());
        assert_eq!(shown(&draft).len(), 2);
    }
}
