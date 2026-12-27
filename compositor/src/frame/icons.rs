//! The icon of a window, small in its title and large in the box of `Alt+Tab`: the one that the window brought, or else the one of its app.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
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

pub(super) struct Icons {
    drawn: doma_look::Icons,
    /// In logical pixels.
    size: f32,
    /// Folders with `applications/` and `icons/` in them, the most important first.
    data: Vec<PathBuf>,
    /// By app, or by the name that a window gave, and by the size in pixels.
    known: HashMap<(String, i32), Arc<Picture>>,
    /// The apps that got the plain one. An app can be installed while the compositor runs, and then it has one of its own.
    plain: HashSet<String>,
}

impl Icons {
    /// `size` is in logical pixels.
    pub fn new(place: &LookPlace, look: &Look, size: f32) -> Icons {
        Icons {
            drawn: doma_look::Icons::new(look, place),
            size,
            data: data_folders(),
            known: HashMap::new(),
            plain: HashSet::new(),
        }
    }

    /// Looks for the icon of an app once more, if it had none the last time. Returns whether that was so.
    pub fn look_again(&mut self, app: &str) -> bool {
        let was_plain = self.plain.remove(app);
        if was_plain {
            self.known.retain(|(name, _), _| name != app);
        }
        was_plain
    }

    /// The icon of a window, in the size for this scale.
    pub fn of(&mut self, app: &str, own: Option<&Icon>, scale: f32) -> Arc<Picture> {
        let size = px(self.size, scale);
        if let Some(own) = own {
            if let Some(name) = &own.name
                && let Some(picture) = self.named(name, scale)
            {
                return picture;
            }
            let fits =
                |(picture, _): &&(crate::picture::Picture, i32)| picture.width as i32 >= size;
            let best = own.pictures.iter().find(fits).or(own.pictures.last());
            if let Some((picture, _)) = best {
                return Arc::new(sized(&multiplied(picture), size));
            }
        }
        if let Some(known) = self.known.get(&(app.to_owned(), size)) {
            return known.clone();
        }
        let last = app.rsplit('.').next().unwrap_or(app).to_lowercase();
        let picture = self.named(&last, scale).or_else(|| {
            let name = self
                .name_in_menu(app)
                .or_else(|| self.name_in_menu(&last))?;
            self.named(&name, scale)
        });
        if let Some(picture) = picture {
            return self.keep(app, size, picture);
        }
        let plain = self
            .drawn
            .icon(PLAIN, self.size, scale, IconState::default());
        let plain = self.keep(app, size, plain);
        self.plain.insert(app.to_owned());
        plain
    }

    /// The icon with this name: one of Doma's, or one from the icon theme.
    fn named(&mut self, name: &str, scale: f32) -> Option<Arc<Picture>> {
        let short = name.rsplit('.').next().unwrap_or(name).to_lowercase();
        if doma_look::icon_names().any(|icon| icon == short) {
            return Some(
                self.drawn
                    .icon(&short, self.size, scale, IconState::default()),
            );
        }
        let size = px(self.size, scale);
        // An app can have the name of an icon, and then its icon would be another one.
        let key = format!("icon {name}");
        if let Some(known) = self.known.get(&(key.clone(), size)) {
            return Some(known.clone());
        }
        let picture = read(&self.file(name)?, size as u32)?;
        Some(self.keep(&key, size, Arc::new(sized(&picture, size))))
    }

    fn keep(&mut self, name: &str, size: i32, picture: Arc<Picture>) -> Arc<Picture> {
        if self.known.len() > MANY {
            self.known.clear();
            self.plain.clear();
        }
        self.known.insert((name.to_owned(), size), picture.clone());
        picture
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
    fn an_app_that_was_installed_meanwhile_gets_its_own_icon() {
        let place = LookPlace::find();
        let mut icons = Icons::new(&place, &place.load().0, 16.0);
        let data = tempfile::tempdir().expect("a folder");
        icons.data = vec![data.path().to_owned()];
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
}
