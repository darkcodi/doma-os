//! What somebody has changed in a property sheet and not applied yet.

use doma_permissions::{App, Change};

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

    pub fn change(&mut self, change: Change) {
        // Only the last word about each thing counts.
        self.changes.retain(|old| !replaces(&change, old));
        self.changes.push(change);
        self.work_out();
    }

    /// Whether there is something to apply.
    pub fn is_changed(&self) -> bool {
        self.now != self.was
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

    /// The service has taken all of them.
    pub fn applied(&mut self) {
        self.was = self.now.clone();
        self.changes.clear();
    }

    fn work_out(&mut self) {
        self.now = self.was.clone();
        for change in &self.changes {
            apply(&mut self.now, change);
        }
    }
}

/// Whether nothing is left of `old` after `new`.
fn replaces(new: &Change, old: &Change) -> bool {
    use Change::*;
    match (new, old) {
        (Forget, _) => true,
        (Level { kind, .. }, Level { kind: before, .. }) => kind == before,
        (OwnPrograms { .. }, OwnPrograms { .. }) | (Everything { .. }, Everything { .. }) => true,
        (Address { address: new }, Address { address: old }) => new.address == old.address,
        (Address { address: new }, RemoveAddress { address: old }) => new.address == *old,
        (RemoveAddress { address: new }, Address { address: old }) => *new == old.address,
        (DeviceAtHome { address: new }, DeviceAtHome { address: old }) => {
            new.address == old.address
        }
        (DeviceAtHome { address: new }, RemoveDeviceAtHome { address: old }) => new.address == *old,
        (RemoveDeviceAtHome { address: new }, DeviceAtHome { address: old }) => *new == old.address,
        (File { file: new }, File { file: old }) => new.path == old.path,
        (File { file: new }, RemoveFile { path: old }) => new.path == *old,
        (RemoveFile { path: new }, File { file: old }) => *new == old.path,
        (Program { program: new }, Program { program: old }) => {
            (&new.program, new.from) == (&old.program, old.from)
        }
        _ => false,
    }
}

/// Does to an app what the service does with a change.
pub fn apply(app: &mut App, change: &Change) {
    fn put<T: Clone>(all: &mut Vec<T>, new: &T, same: impl Fn(&T) -> bool) {
        match all.iter_mut().find(|old| same(old)) {
            Some(old) => *old = new.clone(),
            None => all.push(new.clone()),
        }
    }
    match change {
        Change::Level { kind, level } => {
            app.levels.insert(*kind, *level);
        }
        Change::OwnPrograms { level } => app.own_programs = Some(*level),
        Change::Address { address } => put(&mut app.addresses, address, |old| {
            old.address == address.address
        }),
        Change::RemoveAddress { address } => app.addresses.retain(|old| old.address != *address),
        Change::DeviceAtHome { address } => put(&mut app.at_home, address, |old| {
            old.address == address.address
        }),
        Change::RemoveDeviceAtHome { address } => app.at_home.retain(|old| old.address != *address),
        Change::File { file } => put(&mut app.files, file, |old| old.path == file.path),
        Change::RemoveFile { path } => app.files.retain(|old| old.path != *path),
        Change::Program { program } => put(&mut app.programs, program, |old| {
            (&old.program, old.from) == (&program.program, program.from)
        }),
        Change::RemoveProgram { program, from } => app
            .programs
            .retain(|old| (&old.program, old.from) != (program, *from)),
        Change::Everything { on } => app.everything = *on,
        Change::Forget => {
            *app = App {
                app: std::mem::take(&mut app.app),
                name: std::mem::take(&mut app.name),
                icon: std::mem::take(&mut app.icon),
                source: app.source,
                last_opened: app.last_opened,
                ..App::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_permissions::{Address, Kind, Level};

    fn address(name: &str, allow: bool) -> Change {
        let address = Address {
            address: name.into(),
            allow,
            last_used: None,
            until_closed: false,
        };
        Change::Address { address }
    }

    #[test]
    fn what_ends_as_it_was_is_no_change() {
        let mut draft = Draft::new(App::default());
        draft.change(address("example.org", true));
        assert!(draft.is_changed());
        draft.change(Change::RemoveAddress {
            address: "example.org".into(),
        });
        assert!(!draft.is_changed());
        assert_eq!(draft.changes(), []);
    }

    #[test]
    fn only_the_last_word_about_something_is_sent() {
        let mut draft = Draft::new(App::default());
        for level in [Level::No, Level::Yes, Level::No] {
            let kind = Kind::Internet;
            draft.change(Change::Level { kind, level });
        }
        assert_eq!(draft.changes().len(), 1);
        draft.change(Change::Forget);
        assert_eq!(draft.app().level(Kind::Internet), Level::Ask);
    }

    #[test]
    fn news_from_the_service_keep_what_was_typed() {
        let mut draft = Draft::new(App::default());
        draft.change(address("a.org", false));
        let mut news = App::default();
        apply(&mut news, &address("b.org", true));
        draft.read_again(news);
        let shown: Vec<&str> = draft.app().addresses.iter().map(|a| &*a.address).collect();
        assert_eq!(shown, ["b.org", "a.org"]);
        draft.applied();
        assert!(!draft.is_changed());
        assert_eq!(draft.app().addresses.len(), 2);
    }
}
