//! Apps that earlier versions of Doma called something else.
//!
//! An update replaces the desktop while they are open, and History goes back to the version before. So their windows, their
//! places and what they have saved are found under either name.

const RENAMED: &[(&str, &str)] = &[("files", "explorer"), ("tray", "changes")];

/// What this version calls an app.
pub fn present(app: &str) -> &str {
    let renamed = RENAMED.iter().find(|(earlier, _)| *earlier == app);
    renamed.map_or(app, |(_, present)| present)
}

/// What earlier versions called an app, if that was something else.
pub fn earlier(app: &str) -> Option<&'static str> {
    let renamed = RENAMED.iter().find(|(_, present)| *present == app);
    renamed.map(|(earlier, _)| *earlier)
}

/// Whether both names mean the same app.
pub fn same(one: &str, other: &str) -> bool {
    present(one) == present(other)
}

/// The other name of an app, whichever this one is.
pub fn other(app: &str) -> Option<&str> {
    let present = present(app);
    if present == app {
        earlier(app)
    } else {
        Some(present)
    }
}
