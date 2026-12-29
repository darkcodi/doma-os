//! The icon of a window, small in its title and large in the box of `Alt+Tab`: the one that the window brought, or else the one of its app.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    thread,
    time::Duration,
};

use doma_look::{IconState, Look, LookPlace, Picture};
use doma_toolkit::{Size, px, resize};
use resvg::{tiny_skia, usvg};

use crate::thirdparty::icon::Icon;

/// For an app that has none.
const PLAIN: &str = "app";

/// Larger files aren't icons.
const MOST_BYTES: u64 = 4 << 20;

/// Where a theme has icons, the best ones for a small icon first.
const FOLDERS: [&str; 10] = [
    "16x16/apps",
    "scalable/apps",
    "24x24/apps",
    "32x32/apps",
    "48x48/apps",
    "64x64/apps",
    "128x128/apps",
    "256x256/apps",
    "512x512/apps",
    "22x22/apps",
];

/// More icons than there are open windows on a busy desktop.
const MANY: usize = 256;

/// So long a title waits for a file. Usually it is in memory, and nobody sees the plain icon first. But a drive that has much to do
/// can take a second, and the pointer and all windows would stand still.
const PATIENCE: Duration = Duration::from_millis(4);

/// Lets the titles be painted again, once a file has come after all. Called from another thread.
pub type News = Arc<dyn Fn() + Send + Sync>;

pub(super) struct Icons {
    drawn: doma_look::Icons,
    files: Files,
    /// Files are read on another thread if somebody wants to hear about them.
    pub news: Option<News>,
    /// By app, or by the name that a window gave, and by the size in pixels. `None`: there is none.
    known: HashMap<(String, i32), Option<Arc<Picture>>>,
    /// What is still being read.
    asked: HashMap<(String, i32), Arc<Mutex<Answer>>>,
}

/// What a thread has found, and whether anybody still waits for it.
#[derive(Default)]
struct Answer {
    found: Option<Found>,
    is_late: bool,
}

enum Found {
    /// One of Doma's own.
    Own(String),
    File(Picture),
    Nothing,
}

/// Where the icons of apps are.
#[derive(Clone)]
struct Files {
    /// In logical pixels.
    size: f32,
    /// Folders with `applications/` and `icons/` in them, the most important first.
    data: Vec<PathBuf>,
}

impl Icons {
    /// `size` is in logical pixels.
    pub fn new(place: &LookPlace, look: &Look, size: f32, news: Option<News>) -> Icons {
        let data = data_folders();
        Icons {
            drawn: doma_look::Icons::new(look, place),
            files: Files { size, data },
            news,
            known: HashMap::new(),
            asked: HashMap::new(),
        }
    }

    /// Looks for the icon of an app once more, if it had none the last time. Returns whether that was so.
    pub fn look_again(&mut self, app: &str) -> bool {
        let known = self.known.len();
        self.known
            .retain(|(name, _), picture| name != app || picture.is_some());
        known != self.known.len()
    }

    /// The icon of a window, in the size for this scale.
    pub fn of(&mut self, app: &str, own: Option<&Icon>, scale: f32) -> Arc<Picture> {
        let size = px(self.files.size, scale);
        if let Some(own) = own {
            if let Some(name) = own.name.clone() {
                // An app can have the name of an icon, and then its icon would be another one.
                let key = format!("icon {name}");
                if let Some(picture) = self.find(key, scale, move |files| files.named(&name, size))
                {
                    return picture;
                }
            }
            let fits =
                |(picture, _): &&(crate::picture::Picture, i32)| picture.width as i32 >= size;
            let best = own.pictures.iter().find(fits).or(own.pictures.last());
            if let Some((picture, _)) = best {
                return Arc::new(sized(&multiplied(picture), size));
            }
        }
        let name = app.to_owned();
        self.find(app.to_owned(), scale, move |files| {
            files.of_app(&name, size)
        })
        .unwrap_or_else(|| self.drawn(PLAIN, scale))
    }

    /// Whether an icon that somebody has asked for is still being read.
    pub fn is_waiting(&self) -> bool {
        self.asked
            .values()
            .any(|answer| locked(answer).found.is_none())
    }

    fn drawn(&mut self, name: &str, scale: f32) -> Arc<Picture> {
        self.drawn
            .icon(name, self.files.size, scale, IconState::default())
    }

    /// What is known by this name, or what `look` finds. `None` if there is nothing, or nothing yet.
    fn find(
        &mut self,
        name: String,
        scale: f32,
        look: impl FnOnce(&Files) -> Found + Send + 'static,
    ) -> Option<Arc<Picture>> {
        let key = (name, px(self.files.size, scale));
        if let Some(known) = self.known.get(&key) {
            return known.clone();
        }
        let found = match (self.asked.get(&key), &self.news) {
            (Some(asked), _) => locked(asked).found.take(),
            (None, None) => Some(look(&self.files)),
            (None, Some(news)) => {
                let answer = Arc::new(Mutex::new(Answer::default()));
                let found = ask(&self.files, look, &answer, news.clone());
                if found.is_none() {
                    self.asked.insert(key.clone(), answer);
                }
                found
            }
        }?;
        let picture = match found {
            Found::Own(name) => Some(self.drawn(&name, scale)),
            Found::File(picture) => Some(Arc::new(sized(&picture, key.1))),
            Found::Nothing => None,
        };
        self.asked.remove(&key);
        if self.known.len() > MANY {
            self.known.clear();
        }
        self.known.insert(key, picture.clone());
        picture
    }
}

fn locked(answer: &Mutex<Answer>) -> MutexGuard<'_, Answer> {
    answer.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Looks on another thread. Waits for a moment, and after that `news` says when it is done.
fn ask(
    files: &Files,
    look: impl FnOnce(&Files) -> Found + Send + 'static,
    answer: &Arc<Mutex<Answer>>,
    news: News,
) -> Option<Found> {
    let (files, theirs) = (files.clone(), answer.clone());
    let (tell, done) = mpsc::sync_channel(1);
    let started = thread::Builder::new().spawn(move || {
        let found = look(&files);
        let mut answer = locked(&theirs);
        answer.found = Some(found);
        let is_late = answer.is_late;
        drop(answer);
        let _ = tell.send(());
        if is_late {
            news();
        }
    });
    if let Err(error) = started {
        tracing::warn!("No icons can be read: {error}");
        return Some(Found::Nothing);
    }
    let _ = done.recv_timeout(PATIENCE);
    let mut answer = locked(answer);
    answer.is_late = answer.found.is_none();
    answer.found.take()
}

/// As in the taskbar, `org.telegram.desktop` has the Telegram drawing. Keep the full name for files.
fn drawing_name(name: &str) -> String {
    let name = name.strip_suffix(".desktop").unwrap_or(name);
    name.rsplit('.').next().unwrap_or(name).to_lowercase()
}

impl Files {
    /// The icon with this name: one of Doma's, or one from the icon theme.
    fn named(&self, name: &str, size: i32) -> Found {
        let short = drawing_name(name);
        if doma_look::icon_names().any(|icon| icon == short) {
            return Found::Own(short);
        }
        let picture = self.file(name).and_then(|file| read(&file, size as u32));
        picture.map_or(Found::Nothing, Found::File)
    }

    fn of_app(&self, app: &str, size: i32) -> Found {
        let last = drawing_name(app);
        let found = self.named(&last, size);
        if !matches!(found, Found::Nothing) {
            return found;
        }
        let name = self.name_in_menu(app).or_else(|| self.name_in_menu(&last));
        name.map_or(Found::Nothing, |name| self.named(&name, size))
    }

    /// What the desktop file of an app says about its icon.
    fn name_in_menu(&self, app: &str) -> Option<String> {
        if app.is_empty() || app.contains('/') {
            return None;
        }
        let read = |data: &PathBuf| {
            std::fs::read_to_string(data.join(format!("applications/{app}.desktop"))).ok()
        };
        let text = self.data.iter().find_map(read)?;
        let name = text.lines().find_map(|line| line.strip_prefix("Icon="))?;
        Some(name.trim().to_owned())
    }

    fn file(&self, name: &str) -> Option<PathBuf> {
        if name.starts_with('/') {
            return Some(PathBuf::from(name));
        }
        // Anything else that isn't a plain name could lead out of the folders.
        if name.is_empty() || name.contains('/') || name.starts_with('.') {
            return None;
        }
        let endings = |path: PathBuf| {
            ["png", "svg"]
                .map(|ending| path.join(format!("{name}.{ending}")))
                .into_iter()
                .find(|file| file.is_file())
        };
        self.data
            .iter()
            .find_map(|data| {
                let theme = data.join("icons/hicolor");
                // Most don't exist, and one look saves a dozen.
                theme.is_dir().then_some(())?;
                // The first two of a small icon are too small to be made larger, or good at any size.
                let best = if self.size > 16.0 {
                    &["32x32/apps", "48x48/apps", "scalable/apps"][..]
                } else {
                    &[]
                };
                best.iter()
                    .chain(&FOLDERS)
                    .find_map(|folder| endings(theme.join(folder)))
            })
            .or_else(|| {
                self.data
                    .iter()
                    .find_map(|data| endings(data.join("pixmaps")))
            })
    }
}

fn data_folders() -> Vec<PathBuf> {
    let list = |name: &str| std::env::var_os(name).unwrap_or_default();
    let own = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")));
    let mut shared: Vec<PathBuf> = std::env::split_paths(&list("XDG_DATA_DIRS")).collect();
    if shared.is_empty() {
        shared = vec!["/usr/local/share".into(), "/usr/share".into()];
    }
    let all = own.into_iter().chain(shared);
    all.filter(|path| path.is_absolute()).collect()
}

/// An icon file, PNG or SVG. An SVG is drawn in this size.
fn read(path: &Path, size: u32) -> Option<Picture> {
    let file = std::fs::metadata(path).ok()?;
    if !file.is_file() || file.len() > MOST_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if path.extension()? == "svg" {
        return svg(&bytes, size);
    }
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    // A small file can say that it is huge.
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 << 20);
    reader.limits(limits);
    let picture = reader.decode().ok()?.to_rgba8();
    Some(multiplied(&crate::picture::Picture {
        width: picture.width(),
        height: picture.height(),
        pixels: picture.into_raw(),
    }))
}

fn svg(bytes: &[u8], size: u32) -> Option<Picture> {
    // An icon never loads other files.
    let mut resolvers = usvg::Resolvers::default();
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default(), &resolvers).ok()?;
    let by = size as f32 / tree.size().width().max(tree.size().height());
    let mut pixels = tiny_skia::Pixmap::new(size, size)?;
    let to = tiny_skia::Transform::from_scale(by, by);
    resvg::render(&tree, to, &mut pixels.as_mut());
    Some(Picture {
        width: size,
        height: size,
        pixels: pixels.data().as_chunks::<4>().0.to_vec().into(),
    })
}

/// The compositor's pictures have plain colors, and drawings have them multiplied with the opacity.
fn multiplied(picture: &crate::picture::Picture) -> Picture {
    let pixels = picture.pixels.as_chunks::<4>().0.iter();
    Picture {
        width: picture.width,
        height: picture.height,
        pixels: pixels
            .map(|[r, g, b, a]| doma_look::Color::new(*r, *g, *b, *a).premultiplied())
            .collect(),
    }
}

/// In a square of this size. One that is as large already stays as it is.
fn sized(picture: &Picture, size: i32) -> Picture {
    if (picture.width as i32, picture.height as i32) == (size, size) {
        return picture.clone();
    }
    resize(picture, Size::new(size, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telegram_gets_its_own_icon_instead_of_the_desktop() {
        let files = Files {
            size: 16.0,
            data: Vec::new(),
        };
        let id = "org.telegram.desktop";
        for icon in [files.of_app(id, 16), files.named(id, 16)] {
            assert!(matches!(icon, Found::Own(name) if name == "telegram"));
        }
        assert!(matches!(files.of_app("desktop", 16), Found::Own(name) if name == "desktop"));
    }

    #[test]
    fn an_app_that_was_installed_meanwhile_gets_its_own_icon() {
        let place = LookPlace::find();
        let mut icons = Icons::new(&place, &place.load().0, 16.0, None);
        let data = tempfile::tempdir().expect("a folder");
        icons.files.data = vec![data.path().to_owned()];
        let plain = icons.of("org.example.Blobby", None, 1.0);

        let theme = data.path().join("icons/hicolor/scalable/apps");
        std::fs::create_dir_all(&theme).expect("a theme");
        std::fs::create_dir_all(data.path().join("applications")).expect("a menu");
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#f00"/></svg>"##;
        std::fs::write(theme.join("ball.svg"), svg).expect("an icon");
        let entry = data.path().join("applications/org.example.Blobby.desktop");
        std::fs::write(entry, "[Desktop Entry]\nIcon=ball\n").expect("an app");
        let same = icons.of("org.example.Blobby", None, 1.0);
        assert!(
            Arc::ptr_eq(&plain, &same),
            "nobody reads the disk for each frame"
        );

        assert!(icons.look_again("org.example.Blobby"));
        let own = icons.of("org.example.Blobby", None, 1.0);
        assert_eq!(own.pixels[0], [255, 0, 0, 255]);
        assert!(!icons.look_again("org.example.Blobby"), "it has one now");
    }

    #[test]
    fn a_title_doesnt_wait_for_a_slow_drive() {
        let place = LookPlace::find();
        let look = place.load().0;
        let (tell, news) = mpsc::channel();
        let news_come = Arc::new(move || tell.send(()).unwrap());
        let mut icons = Icons::new(&place, &look, look.size.icon_small, Some(news_come));
        let picture = || Picture {
            width: 1,
            height: 1,
            pixels: vec![[1, 2, 3, 255]].into(),
        };

        let (drive, slow) = mpsc::channel::<()>();
        let waits = move |_: &Files| {
            slow.recv().unwrap();
            Found::File(picture())
        };
        assert!(icons.find("slow".into(), 1.0, waits).is_none());
        // Painted again meanwhile, and nobody asks the drive for the same once more.
        let never = |_: &Files| -> Found { panic!("asked again") };
        assert!(icons.find("slow".into(), 1.0, never).is_none());
        assert!(icons.is_waiting());
        assert!(news.try_recv().is_err());

        drive.send(()).unwrap();
        news.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(!icons.is_waiting());
        for _ in 0..2 {
            let icon = icons.find("slow".into(), 1.0, never).unwrap();
            assert_eq!(icon.width, look.size.icon_small as u32);
        }
        // One that isn't there is looked for only once.
        assert!(icons.find("none".into(), 1.0, |_| Found::Nothing).is_none());
        assert!(icons.find("none".into(), 1.0, never).is_none());
    }
}
