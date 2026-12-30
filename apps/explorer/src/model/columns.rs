//! Which columns **Details** has.

use super::*;

/// One of the columns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColumnOf {
    pub id: &'static str,
    pub title: &'static str,
    /// In logical pixels.
    pub width: f32,
    pub right: bool,
    /// Shows unless somebody has hidden it.
    pub usual: bool,
    pub sort: Sort,
}

const fn column(id: &'static str, title: &'static str, width: f32, sort: Sort) -> ColumnOf {
    ColumnOf {
        id,
        title,
        width,
        right: false,
        usual: true,
        sort,
    }
}

/// All of them in their order, but for the name, which always shows. Nothing here costs a further look at the disk.
pub const COLUMNS: [ColumnOf; 7] = [
    ColumnOf {
        right: true,
        ..column("size", "Size", 64.0, Sort::Size)
    },
    ColumnOf {
        usual: false,
        ..column("items", "Items", 64.0, Sort::Items)
    },
    column("type", "Type", 72.0, Sort::Type),
    column("changed", "Changed", 120.0, Sort::Changed),
    ColumnOf {
        usual: false,
        ..column("created", "Created", 120.0, Sort::Created)
    },
    column("after-restart", "After restart", 88.0, Sort::AfterRestart),
    column("repository", "Repository", 80.0, Sort::Repository),
];

impl Habits {
    /// The columns that show beside the name, in their order.
    pub fn columns_shown(&self) -> impl Iterator<Item = &'static ColumnOf> {
        COLUMNS.iter().filter(|column| self.shows(column))
    }

    fn shows(&self, column: &ColumnOf) -> bool {
        let chosen = self.columns_chosen.get(column.id).copied();
        chosen.unwrap_or(column.usual)
    }
}

impl Explorer {
    /// The menu on the names of the columns.
    pub fn columns_menu(&self) -> Vec<Item> {
        // A list without names says nothing.
        let name = Item::new("explorer.column.name", "Name", "").tick(true);
        let others = COLUMNS.iter().map(|column| {
            let id = format!("explorer.column.{}", column.id);
            Item::new(id, column.title, "").tick(self.habits().shows(column))
        });
        [name.only_if(false)].into_iter().chain(others).collect()
    }

    /// Hides a column, or shows it again. It counts for every window, as the widths do.
    pub(super) fn switch_column(&mut self, id: &str) {
        let Some(column) = COLUMNS.iter().find(|column| column.id == id) else {
            return;
        };
        let shows = !self.habits().shows(column);
        let chosen = &mut self.habits_mut().columns_chosen;
        // Only what somebody has chosen is written down.
        match shows == column.usual {
            true => chosen.remove(id),
            false => chosen.insert(id.to_owned(), shows),
        };
    }
}
