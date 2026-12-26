//! Small pictures of files, made beside the interface: first what shows, and nothing that was scrolled past.

use std::{
    any::Any,
    collections::HashMap,
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::SystemTime,
};

use image::{DynamicImage, ImageDecoder, ImageError, ImageReader, Limits, error::LimitErrorKind};

use crate::{
    app::{Cx, ViewCx},
    controls::{Fit, Icon, icon_as, image as picture_view},
    look::Picture,
    view::View,
};

/// What pictures may take that nobody shows at the moment. About a thousand icons.
const ROOM: usize = 4 << 20;
/// How many are made at the same time. A photo takes a lot of memory until it is small.
const TOGETHER: usize = 2;
/// Enough for a photo with 80 million pixels. A damaged file may say anything.
const LARGEST: u64 = 256 << 20;

/// Loads small pictures of files, and keeps them for as long as the files stay the same.
///
/// ```
/// # use doma_toolkit::*;
/// # use std::{path::PathBuf, time::SystemTime};
/// struct Album { photos: Vec<(PathBuf, SystemTime)>, small: Thumbnails }
/// enum Msg { SmallPicture }
///
/// impl Album {
///     fn new(_: Start, cx: &mut Cx<Msg>) -> Album {
///         // When this message comes, there is nothing to do: the view is made again after every message.
///         Album { photos: Vec::new(), small: Thumbnails::new(cx, || Msg::SmallPicture) }
///     }
///
///     fn view(&self, cx: &ViewCx) -> View {
///         Icons::new("album.photos", self.photos.len()).show(cx, |at| {
///             let (file, changed) = &self.photos[at];
///             let size = cx.look().size.icon;
///             let picture = self.small.get(cx, file, *changed, size);
///             let icon = Icon { name: "picture".into(), size, temporary: false, dims: true };
///             picture_cell(thumbnail(picture, icon), "Photo", cx)
///         })
///     }
/// }
/// ```
pub struct Thumbnails {
    shared: Arc<Shared>,
}

/// A file, and how many pixels wide and high its picture may be.
type Key = (PathBuf, u32);

struct Shared {
    state: Mutex<State>,
    /// Counts as work of the app until it is dropped.
    begin: Box<dyn Fn() -> Box<dyn Any + Send> + Send + Sync>,
    tell: Box<dyn Fn() + Send + Sync>,
}

#[derive(Default)]
struct State {
    all: HashMap<Key, Held>,
    /// The last view of each window that something is loaded for.
    views: HashMap<u64, u64>,
    /// Counts what was asked for.
    asked: u64,
    /// How many threads make pictures.
    at_work: usize,
    /// The app was told of something new, and hasn't asked since.
    told: bool,
}

struct Held {
    changed: SystemTime,
    /// `None` until it is there, and for what isn't a picture.
    picture: Option<Arc<Picture>>,
    stage: Stage,
    /// The window and the view that asked last.
    view: (u64, u64),
    asked: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Waiting,
    Loading,
    Done,
}

impl Thumbnails {
    /// `arrived` makes the message that says that there are new pictures.
    pub fn new<M: Send + 'static>(
        cx: &Cx<M>,
        arrived: impl Fn() -> M + Send + Sync + 'static,
    ) -> Thumbnails {
        let (work, sender) = (cx.work_counter(), cx.sender());
        Thumbnails {
            shared: Arc::new(Shared {
                state: Mutex::default(),
                begin: Box::new(move || Box::new(work())),
                tell: Box::new(move || sender.send(arrived())),
            }),
        }
    }

    /// The picture of a file that was last written at this time, no larger than this many logical pixels in each
    /// direction. If it isn't there yet, it is loaded, and the app is told. A file that isn't a picture never has one.
    ///
    /// Ask while you make a view, and only for what shows, as [`List`](crate::List) and [`Icons`](crate::Icons) do.
    pub fn get(
        &self,
        cx: &ViewCx,
        file: &Path,
        changed: SystemTime,
        size: f32,
    ) -> Option<Arc<Picture>> {
        let key = (file.to_path_buf(), cx.px(size).max(1) as u32);
        let mut state = self.shared.lock();
        if cx.is_trial() {
            let held = state.all.get(&key)?;
            return held.picture.clone().filter(|_| held.changed == changed);
        }
        state.told = false;
        state.asked += 1;
        let (view, asked) = (cx.made, state.asked);
        let held = state.all.entry(key).or_insert_with(|| Held {
            changed,
            picture: None,
            stage: Stage::Waiting,
            view,
            asked,
        });
        // What it showed so far is better than nothing until the new one is there.
        if held.changed != changed {
            (held.changed, held.stage) = (changed, Stage::Waiting);
        }
        (held.view, held.asked) = (view, asked);
        let (picture, waits) = (held.picture.clone(), held.stage == Stage::Waiting);
        if waits || state.views.contains_key(&view.0) {
            state.views.insert(view.0, view.1);
        }
        if waits && state.at_work < TOGETHER {
            self.start(&mut state);
        }
        picture
    }

    /// Starts a thread that ends when there is nothing left to do.
    fn start(&self, state: &mut State) {
        let (shared, running) = (self.shared.clone(), (self.shared.begin)());
        let started = std::thread::Builder::new()
            .name("thumbnails".into())
            .spawn(move || {
                let _running = running;
                shared.work();
            });
        match started {
            Ok(_) => state.at_work += 1,
            Err(error) => tracing::error!("There is no thread left for small pictures: {error}"),
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self) {
        loop {
            let Some((key, changed)) = self.lock().next() else {
                return;
            };
            let picture = small(&key.0, key.1);
            let mut state = self.lock();
            if let Some(held) = state.all.get_mut(&key)
                && held.changed == changed
            {
                held.picture = picture.map(Arc::new);
                held.stage = Stage::Done;
            }
            state.tidy();
            let tell = !std::mem::replace(&mut state.told, true);
            drop(state);
            if tell {
                (self.tell)();
            }
        }
    }
}

impl State {
    /// What to load next. Whoever asks and gets nothing has to stop working.
    fn next(&mut self) -> Option<(Key, SystemTime)> {
        let State { all, views, .. } = self;
        // The last view of the window did without these, so they were scrolled away.
        all.retain(|_, held| {
            held.stage != Stage::Waiting
                || held.picture.is_some()
                || views.get(&held.view.0) == Some(&held.view.1)
        });
        let waiting = all
            .iter_mut()
            .filter(|(_, held)| held.stage == Stage::Waiting)
            .filter(|(_, held)| views.get(&held.view.0) == Some(&held.view.1))
            // The newest view first, and in it from the top.
            .max_by_key(|(_, held)| (held.view.1, std::cmp::Reverse(held.asked)));
        let Some((key, held)) = waiting else {
            views.clear();
            self.at_work -= 1;
            return None;
        };
        held.stage = Stage::Loading;
        Some((key.clone(), held.changed))
    }

    /// Lets go of those that were asked for longest ago, as soon as they take too much. What a window shows is in its
    /// memory anyway, so that doesn't count.
    fn tidy(&mut self) {
        let unused = |held: &Held| {
            let picture = held.picture.as_ref();
            held.stage == Stage::Done && picture.is_none_or(|own| Arc::strong_count(own) == 1)
        };
        // What isn't a picture takes a little, too.
        let bytes = |held: &Held| {
            let picture = held.picture.as_ref();
            256 + picture.map_or(0, |own| own.pixels.len() * 4)
        };
        let mut idle: Vec<(u64, usize)> = self
            .all
            .values()
            .filter(|held| unused(held))
            .map(|held| (held.asked, bytes(held)))
            .collect();
        if idle.iter().map(|(_, bytes)| bytes).sum::<usize>() <= ROOM {
            return;
        }
        idle.sort_unstable_by_key(|(asked, _)| std::cmp::Reverse(*asked));
        // Not at every single picture: afterwards there is room for some.
        let mut room = ROOM / 2;
        let mut oldest = u64::MAX;
        for (asked, bytes) in idle {
            match room.checked_sub(bytes) {
                Some(left) => (room, oldest) = (left, asked),
                None => break,
            }
        }
        self.all
            .retain(|_, held| !unused(held) || held.asked >= oldest);
    }
}

/// Reads a picture and makes it small.
fn small(file: &Path, most: u32) -> Option<Picture> {
    // Reading anything else might take forever.
    if !std::fs::metadata(file).ok()?.is_file() {
        return None;
    }
    let read = || -> image::ImageResult<DynamicImage> {
        let file = BufReader::new(File::open(file)?);
        let mut reader = ImageReader::new(file).with_guessed_format()?;
        let mut limits = Limits::default();
        limits.max_alloc = Some(LARGEST);
        reader.limits(limits);
        let mut decoder = reader.into_decoder()?;
        if decoder.total_bytes() > LARGEST {
            return Err(ImageError::Limits(
                LimitErrorKind::InsufficientMemory.into(),
            ));
        }
        // A phone that was held upright only writes down that it was.
        let turned = decoder.orientation();
        let mut picture = DynamicImage::from_decoder(decoder)?;
        if let Ok(turned) = turned {
            picture.apply_orientation(turned);
        }
        Ok(picture)
    };
    let picture = read()
        .inspect_err(|error| tracing::debug!(%error, ?file, "no small picture"))
        .ok()?;
    // Whatever shows through has to fade its color first, or the color of nothing gets into the edges.
    let picture = if picture.color().has_alpha() {
        let mut all = picture.into_rgba8();
        let faded = |color: u8, by: u8| ((u16::from(color) * u16::from(by) + 127) / 255) as u8;
        for image::Rgba([r, g, b, a]) in all.pixels_mut() {
            (*r, *g, *b) = (faded(*r, *a), faded(*g, *a), faded(*b, *a));
        }
        DynamicImage::from(all)
    } else {
        picture
    };
    let (width, height) = (picture.width(), picture.height());
    let by = (f64::from(most) / f64::from(width.max(height).max(1))).min(1.0);
    let length = |own: u32| (f64::from(own) * by).round().max(1.0) as u32;
    let small = picture.thumbnail_exact(length(width), length(height));
    let small = small.into_rgba8();
    Some(Picture {
        width: small.width(),
        height: small.height(),
        pixels: small.pixels().map(|pixel| pixel.0).collect(),
    })
}

/// A small picture in the place of an icon, or the icon as long as there is none.
#[track_caller]
pub fn thumbnail(picture: Option<Arc<Picture>>, instead: Icon) -> View {
    match picture {
        Some(picture) => picture_view(picture, Fit::Whole)
            .size(instead.size, instead.size)
            .rigid(),
        None => icon_as(instead),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::{App, AppInfo, Start, WindowSpec},
        collections::List,
        controls::text,
        event::{Event, Selection, What},
        harness::Harness,
        view::row,
    };

    /// So many pictures, all of them shown in one list.
    struct Album {
        files: Vec<PathBuf>,
        size: f32,
        chosen: Selection,
        small: Thumbnails,
        shared: Arc<Mutex<Option<Arc<Shared>>>>,
    }

    impl App for Album {
        type Msg = ();

        fn windows(&self) -> Vec<WindowSpec> {
            vec![WindowSpec::new("main", "Album", 300.0, 400.0).min_size(300.0, 400.0)]
        }

        fn view(&self, _: &str, cx: &ViewCx) -> View {
            *self.shared.lock().unwrap() = Some(self.small.shared.clone());
            List::new("album", self.files.len())
                .row_height(40.0)
                .selection(&self.chosen)
                .show(cx, |at| {
                    let time = SystemTime::UNIX_EPOCH;
                    let picture = self.small.get(cx, &self.files[at], time, self.size);
                    let icon = Icon {
                        name: "image".into(),
                        size: self.size,
                        temporary: false,
                        dims: false,
                    };
                    row([thumbnail(picture, icon), text(at.to_string())]).id(format!("photo.{at}"))
                })
        }

        fn event(&mut self, event: Event, _: &mut Cx<()>) {
            if let What::Select(chosen) = event.what {
                self.chosen = chosen;
            }
        }
    }

    fn album(count: usize, size: f32) -> (Harness<Album>, Arc<Shared>, tempfile::TempDir) {
        let folder = tempfile::tempdir().unwrap();
        let files: Vec<PathBuf> = (0..count)
            .map(|at| folder.path().join(format!("{at}.png")))
            .collect();
        for file in &files {
            let side = size as u32;
            image::RgbImage::new(side, side).save(file).unwrap();
        }
        let shared: Arc<Mutex<Option<Arc<Shared>>>> = Arc::default();
        let out = shared.clone();
        let info = AppInfo {
            id: "album",
            name: "Album",
        };
        // The pictures are far too large for their rows.
        let app = Harness::unreviewed(info, move |_: Start, cx| Album {
            files: files.clone(),
            size,
            chosen: Selection::none(),
            small: Thumbnails::new(cx, || ()),
            shared: shared.clone(),
        });
        let shared = out.lock().unwrap().clone().unwrap();
        (app, shared, folder)
    }

    #[test]
    fn what_was_scrolled_past_is_not_loaded() {
        let (mut app, shared, _folder) = album(600, 32.0);
        app.click("photo.0");
        // Faster than anybody could load them.
        for _ in 0..30 {
            app.press("PageDown");
        }
        app.press("End");
        app.wait();
        let state = shared.lock();
        let last = |(key, _): &(&Key, &Held)| key.0.ends_with("599.png");
        assert!(state.all.iter().find(last).unwrap().1.picture.is_some());
        let waiting = |held: &&Held| held.stage != Stage::Done;
        assert_eq!(state.all.values().filter(waiting).count(), 0);
        assert!(state.all.len() < 600, "{}", state.all.len());
        assert_eq!((state.at_work, state.views.len()), (0, 0));
    }

    #[test]
    fn memory_goes_back_and_what_shows_stays() {
        // Each of them takes 1 MB, and about twenty rows are there at a time.
        let (mut app, shared, _folder) = album(60, 512.0);
        app.wait();
        app.click("photo.0");
        for _ in 0..12 {
            app.press("PageDown");
            app.wait();
        }
        let state = shared.lock();
        let bytes = |held: &Held| held.picture.as_ref().map_or(0, |own| own.pixels.len() * 4);
        let all: usize = state.all.values().map(bytes).sum();
        assert!(all <= 26 << 20, "{all} bytes");
        let shown = |held: &&Held| {
            let picture = held.picture.as_ref();
            picture.is_some_and(|own| Arc::strong_count(own) > 1)
        };
        assert!(state.all.values().filter(shown).count() >= 10);
    }

    #[test]
    fn the_newest_view_comes_first_and_in_it_the_top() {
        let mut state = State::default();
        let mut ask = |name: &str, window: u64, view: u64| {
            state.asked += 1;
            state.views.insert(window, view);
            let held = Held {
                changed: SystemTime::UNIX_EPOCH,
                picture: None,
                stage: Stage::Waiting,
                view: (window, view),
                asked: state.asked,
            };
            state.all.insert((name.into(), 32), held);
        };
        ask("scrolled away", 1, 1);
        ask("other window", 2, 2);
        ask("top", 1, 3);
        ask("below", 1, 3);
        state.at_work = 1;
        let order: Vec<PathBuf> = std::iter::from_fn(|| Some(state.next()?.0.0)).collect();
        assert_eq!(order, ["top", "below", "other window"].map(PathBuf::from));
        assert_eq!(state.at_work, 0);
    }
}
