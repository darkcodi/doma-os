//! What others do for the viewer: Explorer shows a file and puts it into the Trash, and the profile keeps the wallpaper.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use doma_explorer::{disk::trash, home::Home, model::Opener, outside::apps::Apps};
use doma_printing::window;
use doma_profile::Change;
use doma_toolkit::Carried;
use serde_json::json;

/// More than this isn't worth the wait, and the file itself does for most programs.
const LARGEST_COPY: u64 = 32 << 20;

/// The home folder and the places in it, as a test can have them, too.
#[derive(Clone)]
pub struct Places {
    pub home: PathBuf,
    /// `~/.local/share`, or what `XDG_DATA_HOME` says.
    pub data: PathBuf,
    /// Where Explorer keeps how each folder is shown.
    pub looks: PathBuf,
    /// What is installed.
    pub apps: Apps,
    /// Shows the print window, and waits until it is gone.
    pub print: Arc<dyn Fn(window::Ask) -> Result<(), String> + Send + Sync>,
}

impl Places {
    pub fn from_environment() -> Places {
        let home = std::env::home_dir().unwrap_or_else(|| "/".into());
        let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
        Places {
            data: data
                .filter(|data| data.is_absolute())
                .unwrap_or_else(|| home.join(".local/share")),
            looks: crate::folder::explorers_state(&home),
            apps: Apps::from_environment(&home),
            print: Arc::new(|ask| window::show(&ask, [])),
            home,
        }
    }
}

/// Puts a picture into the Trash, where it can come back from.
pub fn to_trash(places: &Places, file: &Path) -> Result<(), String> {
    let trash = trash::Trash::new(Home::new(&places.home), &places.data);
    let put = trash.put(file, None, &mut trash::Quiet);
    put.map(drop).map_err(|why| {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        format!("“{name}” can't be moved to the Trash: {why}.")
    })
}

/// The file for the print window, which has it read once more, in its full size.
pub fn to_print(file: &Path, turns: u8, handle: String) -> window::Ask {
    let title = file.file_name().unwrap_or_default();
    window::Ask {
        app: "viewer".into(),
        window: handle,
        title: title.to_string_lossy().into_owned(),
        what: window::Content::file(file, turns),
    }
}

/// The file, and what is in it for programs that take pictures. Nothing is made anew for that.
pub fn copied(file: &Path) -> Carried {
    let name = file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let carried = Carried::taken(&[file], false).icon("image").words(name);
    let ending = file.extension().unwrap_or_default().to_ascii_lowercase();
    let form = match ending.to_str() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg" | "jpe" | "jfif") => "image/jpeg",
        _ => return carried,
    };
    let is_small =
        std::fs::metadata(file).is_ok_and(|about| about.is_file() && about.len() <= LARGEST_COPY);
    match std::fs::read(file) {
        Ok(bytes) if is_small => carried.also(form, bytes),
        _ => carried,
    }
}

/// Makes it the wallpaper. The profile service copies it into the profile.
pub async fn set_wallpaper(file: PathBuf) -> Result<(), String> {
    let file = file
        .to_str()
        .ok_or("Its name can't be written into the profile.")?;
    let change = Change::Set {
        key: "appearance.wallpaper".into(),
        value: json!({ "file": file, "fit": "fill" }),
        computers: Default::default(),
    };
    let changes = serde_json::to_string(&[change]).map_err(|e| e.to_string())?;
    let ask = async {
        let bus = zbus::Connection::session().await?;
        doma_bus::ProfileProxy::new(&bus)
            .await?
            .apply(&changes)
            .await
    };
    ask.await.map(drop).map_err(|e| {
        tracing::warn!("The wallpaper can't be set: {e}");
        "The profile can't be changed at the moment.".to_owned()
    })
}

/// Opens it with another app, as a double-click in Explorer would with the usual one.
pub async fn open_with(app: Opener, file: PathBuf) -> Result<(), String> {
    let ask = async {
        let bus = zbus::Connection::session().await?;
        let session = doma_bus::SessionProxy::new(&bus).await?;
        session.open(&app.id, &[&file.to_string_lossy()], "").await
    };
    ask.await.map(drop).map_err(|e| {
        tracing::warn!("{} can't be opened: {e}", app.id);
        format!("{} can't be opened.", app.name)
    })
}

/// Shows it in its folder.
pub async fn show_in_folder(file: PathBuf) -> Result<(), String> {
    let uri = Carried::files([&file]);
    let uri = uri
        .forms
        .first()
        .map(|(_, uri)| String::from_utf8_lossy(uri).trim().to_owned());
    let ask = async {
        let bus = zbus::Connection::session().await?;
        let place = (
            "org.freedesktop.FileManager1",
            "/org/freedesktop/FileManager1",
        );
        let files = vec![uri.unwrap_or_default()];
        let interface = Some("org.freedesktop.FileManager1");
        bus.call_method(Some(place.0), place.1, interface, "ShowItems", &(files, ""))
            .await
    };
    ask.await.map(drop).map_err(|e| {
        tracing::warn!("The folder can't be shown: {e}");
        "Explorer doesn't answer.".to_owned()
    })
}
