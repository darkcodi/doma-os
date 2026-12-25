//! Third-party apps on a virtual screen: a desktop file for each app of a version, and a window that stands in for it.
//!
//! Nothing is downloaded or built on a virtual screen. But the desktop looks for apps where a real system has them, below
//! `sw/share/applications`, so an installed app gets into the menus, opens with its shortcut and is gone in a version that
//! doesn't have it, just as with a real one. Its window says what it is.

use crate::screen::Screen;
use doma_profile::Profile;
use doma_toolkit::{
    App, AppInfo, Cx, Event, Start, View, ViewCx, What, WindowSpec, column, icon, label, spacer,
};
use std::fs;
use std::path::Path;
use std::process::ExitCode;

/// The names of the apps in the profile of this screen. None if there is no profile yet, or a broken one.
pub fn of_profile(screen: &Screen) -> Vec<String> {
    #[derive(serde::Deserialize)]
    struct Local {
        computer: String,
    }
    let folder = std::env::var_os("DOMA_PROFILE")
        .map_or_else(|| screen.home.join(".config/doma"), Into::into);
    let local = fs::read_to_string(screen.state.join("local.toml")).unwrap_or_default();
    let computer = toml::from_str::<Local>(&local).map(|local| local.computer);
    Profile::load(&folder, None)
        .and_then(|profile| profile.setup(computer.ok().as_deref()))
        .map(|setup| setup.software.apps)
        .unwrap_or_default()
}

/// Puts these apps into the folder of a system.
pub fn install(system: &Path, apps: &[String]) -> std::io::Result<()> {
    let folder = system.join("sw/share/applications");
    fs::create_dir_all(&folder)?;
    let program = std::env::current_exe()?;
    // Only a name that is a file name. Any other couldn't be installed for real either.
    for app in apps.iter().filter(|app| is_plain(app)) {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={}\nExec=\"{}\" app {app}\nIcon={app}\nStartupWMClass={app}\n",
            title(app),
            program.display(),
        );
        fs::write(folder.join(format!("{app}.desktop")), text)?;
    }
    Ok(())
}

fn is_plain(name: &str) -> bool {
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
    fn only_plain_names_get_a_desktop_file() {
        let system = tempfile::tempdir().unwrap();
        let apps = ["blender", "../../evil", "a b", "", "kdePackages.kate"].map(String::from);
        install(system.path(), &apps).unwrap();
        let folder = system.path().join("sw/share/applications");
        let mut files: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|file| file.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        assert_eq!(files, ["blender.desktop", "kdePackages.kate.desktop"]);
        let text = fs::read_to_string(folder.join("blender.desktop")).unwrap();
        assert!(text.contains("\nName=Blender\n") && text.contains("\" app blender\n"));
    }
}
