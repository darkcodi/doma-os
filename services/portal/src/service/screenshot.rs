//! `org.freedesktop.impl.portal.Screenshot`: one picture of the screen, for an app that asked for it.
//!
//! xdg-desktop-portal asks the owner whether an app may do this at all, and remembers the answer. Without such an answer, the
//! question comes from here. The picture goes to a folder that only the owner can read, and pictures from before are removed
//! with the next one: an app takes its picture at once.

use std::{
    collections::HashMap,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use doma_permissions::{Kind, Level};
use zbus::{OwnedObjectPath, fdo, message::Header};

use super::{
    Portal, Reply, asking, declined, ended, only_the_frontend,
    options::{self, Options},
    value,
};
use crate::{
    cast::Places,
    dialogs::{AccessRequest, Answer, Choice, Request, ShareRequest, uri},
    rooms,
    screen::{Display, Screen, ScreenError},
};

pub struct Screenshot(pub(super) Portal);

/// Everything there is on the screen.
const SCREEN: u32 = 1;
/// A window that the owner picks.
const WINDOW: u32 = 2;

/// The box in the question.
const ALWAYS: &str = "always";

/// Apps have taken their picture long before.
const OLD: Duration = Duration::from_secs(60 * 60);

/// Rows of red, green, blue and opacity.
pub struct Picture {
    pub size: (u32, u32),
    pub pixels: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
enum Failed {
    #[error(transparent)]
    Screen(#[from] ScreenError),
    #[error("The picture can't be written to {path}: {why}. Check that there is room.")]
    Write { path: PathBuf, why: String },
}

/// Puts the pictures of all displays into one, where they stand on the desktop. Each keeps its pixels if all have the same
/// scale. Otherwise the ones with fewer pixels are made larger, so that nothing is lost.
fn together(displays: &[(Display, Picture)]) -> Option<Picture> {
    let left = displays.iter().map(|(display, _)| display.at.0).min()?;
    let top = displays.iter().map(|(display, _)| display.at.1).min()?;
    let scale = displays
        .iter()
        .filter(|(display, _)| display.size.0 > 0)
        .map(|(display, picture)| f64::from(picture.size.0) / f64::from(display.size.0))
        .fold(1.0, f64::max);
    let place = |at: i32, start: i32| ((f64::from(at) - f64::from(start)) * scale).round() as usize;
    let right = displays
        .iter()
        .map(|(display, _)| place(display.at.0 + display.size.0, left))
        .max()?;
    let bottom = displays
        .iter()
        .map(|(display, _)| place(display.at.1 + display.size.1, top))
        .max()?;
    // As large as twelve of the biggest displays. More would only be a mistake.
    if right == 0 || bottom == 0 || right.checked_mul(bottom)? > 400_000_000 {
        return None;
    }
    // What no display shows is black.
    let mut pixels = [0, 0, 0, 255].repeat(right * bottom);
    for (display, picture) in displays {
        let (x, y) = (place(display.at.0, left), place(display.at.1, top));
        let width = place(display.at.0 + display.size.0, left).min(right) - x;
        let height = place(display.at.1 + display.size.1, top).min(bottom) - y;
        let (from_width, from_height) = (picture.size.0 as usize, picture.size.1 as usize);
        for row in 0..height {
            let from =
                &picture.pixels[row * from_height / height * from_width * 4..][..from_width * 4];
            let into = &mut pixels[((y + row) * right + x) * 4..][..width * 4];
            if width == from_width {
                into.copy_from_slice(from);
                continue;
            }
            for (column, pixel) in into.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let start = column * from_width / width * 4;
                pixel.copy_from_slice(&from[start..start + 4]);
            }
        }
    }
    Some(Picture {
        size: (right as u32, bottom as u32),
        pixels,
    })
}

/// A picture of one source, or of the whole desktop.
pub fn take(screen: &mut Screen, source: Option<&str>) -> Result<Picture, ScreenError> {
    let one = |screen: &mut Screen, id: &str| {
        screen.share(id, false)?;
        let (size, pixels) = screen.picture()?;
        screen.stop();
        Ok::<_, ScreenError>(Picture { size, pixels })
    };
    if let Some(id) = source {
        return one(screen, id);
    }
    let mut displays = Vec::new();
    for source in screen.sources()? {
        if let Some(display) = screen.display(&source.id) {
            displays.push((display, one(screen, &source.id)?));
        }
    }
    if let [_] = displays.as_slice() {
        return Ok(displays.remove(0).1);
    }
    together(&displays).ok_or_else(|| ScreenError::Gone("The screen".into()))
}

fn folder() -> PathBuf {
    let cache = std::env::var_os("XDG_CACHE_HOME").filter(|folder| !folder.is_empty());
    let cache = cache.map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache")
    });
    cache.join("doma/screenshots")
}

fn tidy(folder: &Path, now: SystemTime) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let old = entry
            .metadata()
            .and_then(|data| data.modified())
            .is_ok_and(|changed| now.duration_since(changed).is_ok_and(|age| age > OLD));
        if old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn write(folder: &Path, picture: &Picture) -> Result<PathBuf, Failed> {
    let now = SystemTime::now();
    let since = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let path = folder.join(format!("{}.png", since.as_nanos()));
    let failed = |why: String| Failed::Write {
        path: path.clone(),
        why,
    };
    make(folder).map_err(|error| failed(error.to_string()))?;
    tidy(folder, now);
    encode(&path, picture).map_err(|error| failed(error.to_string()))?;
    Ok(path)
}

fn make(folder: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
}

/// Writes a new file. One that is there already is an error.
fn encode(path: &Path, picture: &Picture) -> std::io::Result<()> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    encode_to(file, picture).inspect_err(|_| {
        let _ = std::fs::remove_file(path);
    })
}

fn encode_to(file: std::fs::File, picture: &Picture) -> std::io::Result<()> {
    let encoder = image::codecs::png::PngEncoder::new(std::io::BufWriter::new(file));
    let (width, height) = picture.size;
    let color = image::ExtendedColorType::Rgba8;
    let written = image::ImageEncoder::write_image(encoder, &picture.pixels, width, height, color);
    written.map_err(std::io::Error::other)
}

/// The home folder that an app in a room has of its own, and the one that it takes that for.
fn homes(room: &str) -> (PathBuf, PathBuf) {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let data = std::env::var_os("XDG_DATA_HOME").filter(|folder| !folder.is_empty());
    let data = data.map_or_else(|| home.join(".local/share"), PathBuf::from);
    (data.join("doma/rooms").join(room).join("home"), home)
}

/// Puts the picture where an app in a room finds it: into a folder of its own home. Returns where that is for the app.
///
/// The app can put anything there, such as a link to a folder of the owner. So no link is followed, and no file replaced.
fn write_into(own: &Path, home: &Path, picture: &Picture) -> Result<PathBuf, Failed> {
    use rustix::fs::{CWD, Mode, OFlags, mkdirat, openat};
    let since = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let name = format!("{}.png", since.as_nanos());
    let written = || -> std::io::Result<()> {
        let folder = OFlags::DIRECTORY | OFlags::CLOEXEC;
        let mut at = openat(CWD, own, folder, Mode::empty())?;
        for name in [".cache", "screenshots"] {
            match mkdirat(&at, name, Mode::RWXU) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
            at = openat(&at, name, folder | OFlags::NOFOLLOW, Mode::empty())?;
        }
        let new = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC;
        let file = openat(&at, &name, new, Mode::RUSR | Mode::WUSR)?;
        encode_to(file.into(), picture)
    };
    let inside = home.join(".cache/screenshots").join(&name);
    written().map_err(|error| Failed::Write {
        path: inside.clone(),
        why: error.to_string(),
    })?;
    Ok(inside)
}

/// A picture of the whole screen for the owner, who pressed the key for it. It goes to the folder `Pictures`, and stays.
pub fn for_the_owner(places: &Places, home: &Path) -> Result<PathBuf, String> {
    let mut screen = places.screen().map_err(|error| error.to_string())?;
    let picture = take(&mut screen, None).map_err(|error| error.to_string())?;
    drop(screen);
    let folder = home.join("Pictures");
    let now = jiff::ZonedDateTime::now()
        .strftime("%Y-%m-%d %H.%M.%S")
        .to_string();
    let name = |at: u32| match at {
        1 => format!("Screen {now}.png"),
        more => format!("Screen {now} {more}.png"),
    };
    let mut at = 1;
    loop {
        let path = folder.join(name(at));
        match make(&folder).and_then(|()| encode(&path, &picture)) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && at < 100 => at += 1,
            Err(error) => {
                let why = error.to_string();
                return Err(Failed::Write { path, why }.to_string());
            }
        }
    }
}

impl Screenshot {
    /// In a room, the owner can also allow it for good.
    async fn may(&self, app: &str, window: &str, room: Option<&str>) -> Option<Answer> {
        let asking = asking(app, window);
        let title = format!("Let {} take a picture of the screen?", asking.called());
        let choices = room.is_some().then(|| Choice {
            id: ALWAYS.into(),
            label: format!("Always allow {} to record the screen", asking.called()),
            options: Vec::new(),
            value: "false".into(),
        });
        let choices = choices.into_iter().collect();
        let request = AccessRequest {
            asking,
            title,
            subtitle: "It sees everything that is open right now.".into(),
            body: String::new(),
            allow: None,
            deny: None,
            icon: Some("display".into()),
            choices,
        };
        self.0
            .ask_about_screen(room, Request::Access(request))
            .await
    }

    async fn work(
        &self,
        bus: &zbus::Connection,
        caller: &rooms::Caller,
        app: &str,
        window: &str,
        options: &Options,
    ) -> Reply {
        let room = caller.app();
        let level = match room {
            Some(room) => {
                rooms::used(bus, room, doma_permissions::Request::Screen).await;
                Some(rooms::level(bus, room, Kind::Screen, caller.managed()).await)
            }
            None => None,
        };
        if level == Some(Level::No) {
            return declined();
        }
        let target: Option<u32> = options::get(options, "target");
        let picks =
            target == Some(WINDOW) || target.is_none() && options::is_on(options, "interactive");
        let source = if picks {
            // Picking something is a yes as well.
            let request = ShareRequest {
                picture: true,
                asking: asking(app, window),
                screens: target.is_none(),
                windows: true,
                multiple: false,
                remember: false,
                always: false,
            };
            match self.0.ask_about_screen(room, Request::Share(request)).await {
                Some(Answer::Shared { mut sources, .. }) if !sources.is_empty() => {
                    Some(sources.swap_remove(0))
                }
                Some(Answer::No) => return declined(),
                _ => return ended(),
            }
        } else {
            // What xdg-desktop-portal remembers doesn't count for an app in a room.
            let asks = match level {
                Some(level) => level == Level::Ask,
                None => !options::is_on(options, "permission_store_checked"),
            };
            if asks {
                match self.may(app, window, room).await {
                    Some(Answer::Allowed { choices }) => {
                        let always = choices.iter().any(|(id, on)| id == ALWAYS && on == "true");
                        if let Some(room) = room.filter(|_| always) {
                            rooms::always_screen(bus, room).await;
                        }
                    }
                    Some(Answer::No) => return declined(),
                    _ => return ended(),
                }
            }
            None
        };
        let places = self.0.places.clone();
        // Drawing, copying and packing take a moment. Nobody else should wait for that.
        if !caller.live() {
            return ended();
        }
        let room = room.filter(|_| !caller.managed()).map(str::to_owned);
        let taken = tokio::task::spawn_blocking(move || {
            let mut screen = places.screen()?;
            let picture = take(&mut screen, source.as_deref())?;
            drop(screen);
            match room {
                Some(room) => {
                    let (own, home) = homes(&room);
                    write_into(&own, &home, &picture)
                }
                None => write(&places.pictures.unwrap_or_else(folder), &picture),
            }
        });
        match taken.await {
            Ok(Ok(path)) => {
                if caller.managed()
                    && !rooms::chosen(
                        bus,
                        caller,
                        std::slice::from_ref(&path),
                        false,
                        doma_launch_proof::picker::Access::Read,
                    )
                    .await
                {
                    return ended();
                }
                (
                    0,
                    HashMap::from([("uri".to_owned(), value(uri::of(&path)))]),
                )
            }
            Ok(Err(error)) => {
                tracing::warn!("There is no screenshot: {error}");
                ended()
            }
            Err(error) => {
                tracing::error!("Taking a screenshot crashed: {error}");
                ended()
            }
        }
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Screenshot")]
impl Screenshot {
    async fn screenshot(
        &self,
        handle: OwnedObjectPath,
        app_id: &str,
        parent_window: &str,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<Reply> {
        only_the_frontend(&header, bus).await?;
        let caller = self.0.caller(bus, handle.as_str(), app_id).await?;
        let app_id = caller.app().unwrap_or(app_id);
        let work = self.work(bus, &caller, app_id, parent_window, &options);
        let reply = self.0.answer(bus, handle, work).await;
        if reply.0 == 0
            && (options::get::<u32>(&options, "target") == Some(WINDOW)
                || options::is_on(&options, "interactive"))
        {
            let bus = bus.clone();
            let who = asking(app_id, parent_window).called();
            tokio::spawn(async move {
                let hints = HashMap::<&str, zbus::Variant<'_>>::new();
                let actions: Vec<&str> = Vec::new();
                let body = (
                    "Doma",
                    0u32,
                    "",
                    "One picture sent",
                    format!("{who} received a picture."),
                    actions,
                    hints,
                    -1i32,
                );
                let _ = bus
                    .call_method(
                        Some("org.freedesktop.Notifications"),
                        "/org/freedesktop/Notifications",
                        Some("org.freedesktop.Notifications"),
                        "Notify",
                        &body,
                    )
                    .await;
            });
        }
        Ok(reply)
    }

    /// Picking a color needs a magnifying glass over the whole screen, which doesn't exist yet. The app hears that it didn't
    /// work.
    async fn pick_color(
        &self,
        _handle: OwnedObjectPath,
        _app_id: &str,
        _parent_window: &str,
        _options: Options,
    ) -> Reply {
        ended()
    }

    #[zbus(property)]
    fn available_targets(&self) -> u32 {
        SCREEN | WINDOW
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(
        at: (i32, i32),
        size: (i32, i32),
        pixels: (u32, u32),
        color: u8,
    ) -> (Display, Picture) {
        let display = Display {
            name: String::new(),
            at,
            size,
        };
        let pixels_of = [color, color, color, 255].repeat((pixels.0 * pixels.1) as usize);
        let picture = Picture {
            size: pixels,
            pixels: pixels_of,
        };
        (display, picture)
    }

    #[test]
    fn displays_stand_beside_each_other_as_on_the_desk() {
        // The right one has twice the scale and stands two pixels lower.
        let all = [
            display((-4, 0), (4, 4), (4, 4), 10),
            display((0, 2), (2, 2), (4, 4), 20),
        ];
        let picture = together(&all).unwrap();
        assert_eq!(picture.size, (12, 8));
        let at = |x: usize, y: usize| picture.pixels[(y * 12 + x) * 4];
        assert_eq!((at(0, 0), at(7, 7)), (10, 10));
        assert_eq!((at(8, 3), at(8, 4), at(11, 7)), (0, 20, 20));
        assert!(together(&[]).is_none());
        assert!(together(&[display((0, 0), (0, 0), (0, 0), 0)]).is_none());
    }

    #[test]
    fn pictures_are_private_and_do_not_pile_up() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("doma/screenshots");
        let (_, picture) = display((0, 0), (2, 2), (2, 2), 7);
        let old = write(&folder, &picture).unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&old), mode(&folder)), (0o600, 0o700));
        tidy(&folder, SystemTime::now());
        assert!(old.exists());
        tidy(&folder, SystemTime::now() + OLD * 2);
        assert!(!old.exists());
    }

    #[test]
    fn an_app_in_a_room_gets_its_picture_and_leads_nobody_elsewhere() {
        let folder = tempfile::tempdir().unwrap();
        let (own, secret) = (folder.path().join("own"), folder.path().join("secret"));
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(&secret).unwrap();
        let picture = Picture {
            size: (1, 1),
            pixels: vec![1, 2, 3, 255],
        };
        let inside = write_into(&own, Path::new("/home/ana"), &picture).unwrap();
        assert!(inside.starts_with("/home/ana/.cache/screenshots"));
        let outside = own.join(inside.strip_prefix("/home/ana").unwrap());
        assert_eq!(
            image::open(outside).unwrap().to_rgba8().get_pixel(0, 0).0,
            [1, 2, 3, 255]
        );

        std::fs::remove_dir_all(own.join(".cache/screenshots")).unwrap();
        std::os::unix::fs::symlink(&secret, own.join(".cache/screenshots")).unwrap();
        assert!(write_into(&own, Path::new("/home/ana"), &picture).is_err());
        assert_eq!(std::fs::read_dir(&secret).unwrap().count(), 0);
    }
}
