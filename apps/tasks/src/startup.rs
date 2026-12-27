//! What starts at sign-in. That is a part of the profile, so a change shows among Your changes like one from Control Panel.

use crate::app::TaskManager;
use doma_profile::Startup;
use doma_taskbar::model::apps::{App as Installed, Icon};
use doma_toolkit::*;

pub const LIST: &str = "tasks.startup";
/// The window that has all apps, for one more.
pub const ADD: &str = "add";
pub const APPS: &str = "add.apps";

pub fn columns() -> Columns {
    let sizes = &Look::built_in().size.tasks;
    Columns::new([
        Column::growing("name", "Name", sizes.name).unsorted(),
        Column::new("kind", "What", sizes.status).unsorted(),
        Column::new("starts", "Starts", sizes.time).unsorted(),
    ])
}

/// The rows of the list: what starts, and then what somebody has turned off here, so that it can be turned on again.
pub fn rows<'a>(on: &'a [Startup], off: &'a [Startup]) -> Vec<(&'a Startup, bool)> {
    let off = off.iter().filter(|entry| !on.contains(entry));
    let on = on.iter().map(|entry| (entry, true));
    on.chain(off.map(|entry| (entry, false))).collect()
}

pub fn view(app: &TaskManager, cx: &ViewCx) -> View {
    let Some(rows) = app.startup_rows() else {
        return paragraph("What starts at sign-in is in your profile, and that can't be read now.");
    };
    let chosen = app.startup.filter(|at| *at < rows.len());
    let columns = app.startups.fit(cx, LIST);
    let list = List::new(LIST, rows.len())
        .name("Startup")
        .selection(&Selection::maybe(chosen))
        .columns(&columns)
        .show(cx, |at| {
            let (entry, starts) = rows[at];
            let (name, icon, kind) = about(app, entry);
            let cells = [
                named_with(app.icon(&icon, 16.0), name.as_str()).cut_end(),
                text(kind),
                text(if starts { "Yes" } else { "No" }),
            ];
            let row = columns.row(cx, cells);
            row.id(format!("tasks.startup.{at}")).name(name)
        })
        .surface(Part::Sunk)
        .grow();
    let starts = chosen.is_none_or(|at| rows[at].1);
    column([
        paragraph(
            "These start when you sign in. A change goes into your setup, like in Control Panel, and counts from the next time.",
        )
        .rigid(),
        list,
        buttons([
            button(
                "tasks.startup.turn",
                if starts { "Don't start" } else { "Start again" },
            )
            .disabled(chosen.is_none()),
            button("tasks.startup.add", "Add…"),
            button("tasks.startup.services", "Services…"),
        ]),
    ])
    .gap(10.0)
}

fn about(app: &TaskManager, entry: &Startup) -> (String, Icon, &'static str) {
    match (&entry.open, &entry.run) {
        (Some(id), _) => {
            let Installed { name, icon, .. } = app.catalog.of_window(id);
            (name, icon, "App")
        }
        (None, run) => {
            let run = run.clone().unwrap_or_default();
            (run, Icon::Look("terminal".into()), "Command")
        }
    }
}

/// All apps, by name.
pub fn choice(app: &TaskManager) -> Vec<&Installed> {
    app.catalog.installed().collect()
}

pub fn add_spec() -> WindowSpec {
    let sizes = &Look::built_in().size.tasks;
    let mut spec = WindowSpec::dialog(ADD, "Start at sign-in", crate::app::MAIN, sizes.new);
    spec.size = Extent::Fixed(sizes.new, sizes.new);
    spec
}

pub fn add(app: &TaskManager, chosen: Option<usize>, cx: &ViewCx) -> View {
    let all = choice(app);
    let list = List::new(APPS, all.len())
        .name("Apps")
        .selection(&Selection::maybe(chosen))
        .show(cx, |at| {
            let one = all[at];
            named_with(app.icon(&one.icon, 16.0), one.name.as_str())
                .cut_end()
                .id(format!("add.app.{}", one.id))
                .name(one.name.as_str())
        })
        .first_focus()
        .surface(Part::Sunk)
        .grow();
    column([
        paragraph("Which app should start when you sign in?").rigid(),
        list,
        buttons([
            button("add.ok", "OK")
                .disabled(chosen.is_none())
                .on_return(),
            button("add.cancel", "Cancel").on_escape(),
        ]),
    ])
    .gap(10.0)
    .padding(10.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_turned_off_here_stays_in_the_list() {
        let app = |name: &str| Startup {
            open: Some(name.into()),
            run: None,
        };
        let (on, off) = (
            [app("firefox"), app("signal")],
            [app("signal"), app("gimp")],
        );
        let rows = rows(&on, &off);
        let rows: Vec<_> = rows
            .iter()
            .map(|(one, on)| (one.open.as_deref().unwrap(), *on))
            .collect();
        // Somebody has turned Signal on again in the profile itself.
        assert_eq!(rows, [("firefox", true), ("signal", true), ("gimp", false)]);
    }
}
