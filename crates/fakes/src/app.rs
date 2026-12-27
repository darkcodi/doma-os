//! Third-party apps on a virtual screen: a desktop file for each app of a version, and a window that stands in for it.
//!
//! Nothing is downloaded or built on a virtual screen. But the desktop finds apps where a real one has them, in a set of apps or
//! in the system (see [`crate::store`]). So an installed app gets into the menus, opens with its shortcut and is gone in a
//! version that doesn't have it, just as a real one. Its window says what it is.

use crate::screen::Screen;
use crate::store::write;
use doma_profile::Profile;
use doma_toolkit::{
    App, AppInfo, Cx, Event, Start, View, ViewCx, What, WindowSpec, column, icon, label, spacer,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Where the files of an app are, in its package and in everything that has links to it.
pub const PROGRAMS: &str = "bin";
pub const DESKTOP_FILES: &str = "share/applications";

/// The profile of this screen.
pub fn profile(screen: &Screen) -> PathBuf {
    std::env::var_os("DOMA_PROFILE").map_or_else(|| screen.home.join(".config/doma"), Into::into)
}

/// The names of the apps in the profile of this screen. None if there is no profile yet, or a broken one.
pub fn of_profile(screen: &Screen) -> Vec<String> {
    #[derive(serde::Deserialize)]
    struct Local {
        computer: String,
    }
    let folder = profile(screen);
    let local = fs::read_to_string(screen.state.join("local.toml")).unwrap_or_default();
    let computer = toml::from_str::<Local>(&local).map(|local| local.computer);
    Profile::load(&folder, None)
        .and_then(|profile| profile.setup(computer.ok().as_deref()))
        .map(|setup| setup.software.apps)
        .unwrap_or_default()
}

/// Puts an app into a folder: something to start by its name, and what the menus want to know.
pub fn install(folder: &Path, app: &str) -> std::io::Result<()> {
    let (programs, files) = (folder.join(PROGRAMS), folder.join(DESKTOP_FILES));
    fs::create_dir_all(&programs)?;
    fs::create_dir_all(&files)?;
    // Any other name can't be installed for real either.
    if !is_plain(app) {
        return Ok(());
    }
    let program = std::env::current_exe()?;
    let program = program.display();
    let text = format!(
        "[Desktop Entry]\nType=Application\nName={}\nExec=\"{program}\" app {app}\nIcon={app}\nStartupWMClass={app}\n",
        title(app),
    );
    write(&files.join(format!("{app}.desktop")), &text, 0o644)?;
    let text = format!("#!/bin/sh\nexec \"{program}\" app {app}\n");
    write(&programs.join(app), &text, 0o755)
}

/// Whether this can be the name of a file, and so of an app.
pub fn is_plain(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
}

/// `Blender` for `blender` and `Kate` for `kdePackages.kate`.
fn title(app: &str) -> String {
    let last = app.rsplit('.').next().unwrap_or(app);
    let mut letters = last.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// Opens the window that stands in for this app, until somebody closes it.
pub fn run(name: &str) -> Result<ExitCode, String> {
    if !is_plain(name) {
        return Err(format!("\"{name}\" isn't the name of an app."));
    }
    // Once for the life of this program.
    let info = AppInfo {
        id: String::from(name).leak(),
        name: title(name).leak(),
    };
    Ok(doma_toolkit::run(info, |_: Start, _: &mut Cx<()>| {
        Pretended(info)
    }))
}

struct Pretended(AppInfo);

impl App for Pretended {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("main", self.0.name, 560.0, 360.0)]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        let known = doma_look::icon_names().find(|icon| *icon == self.0.id);
        let id = |part: &str| format!("{}.{part}", self.0.id);
        column([
            spacer(),
            icon(known.unwrap_or("app"), 48.0).align_self(doma_toolkit::Align::Center),
            label(id("title"), self.0.name).strong().text_center(),
            label(
                id("about"),
                "This window stands in for the app. Nothing is installed on a virtual screen.",
            )
            .soft()
            .text_center(),
            spacer(),
        ])
        .gap(9.0)
        .padding(12.0)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<()>) {
        if matches!(event.what, What::Close) {
            cx.quit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_called_as_people_call_it() {
        assert_eq!(title("blender"), "Blender");
        assert_eq!(title("kdePackages.kate"), "Kate");
        assert_eq!(title(""), "");
    }

    #[test]
    fn only_plain_names_get_files() {
        let folder = tempfile::tempdir().unwrap();
        for app in ["blender", "../../evil", "a b", "", "kdePackages.kate"] {
            install(folder.path(), app).unwrap();
        }
        let files = |name: &str| {
            let files = fs::read_dir(folder.path().join(name)).unwrap();
            let mut files: Vec<_> = files
                .map(|file| file.unwrap().file_name().into_string().unwrap())
                .collect();
            files.sort();
            files
        };
        assert_eq!(
            files(DESKTOP_FILES),
            ["blender.desktop", "kdePackages.kate.desktop"]
        );
        assert_eq!(files(PROGRAMS), ["blender", "kdePackages.kate"]);
        let file = folder.path().join(DESKTOP_FILES).join("blender.desktop");
        let text = fs::read_to_string(file).unwrap();
        assert!(text.contains("\nName=Blender\n") && text.contains("\" app blender\n"));
    }
}
