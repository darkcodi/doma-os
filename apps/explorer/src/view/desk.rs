//! The desktop: the wallpaper, and the icons on it.

use super::field::{Field, own_form};
use super::folder::NAME;
use super::places::{Grid, Places};
use crate::kinds::Kind as FileKind;
use crate::model::{DESK, Explorer, Folder, Thing};
use doma_toolkit::*;
use std::sync::Arc;

/// The control behind the icons.
pub const ICONS: &str = "desktop.icons";
/// What follows names the display.
pub const OTHER: &str = "desktop@";

/// One thing on the desktop.
pub struct Thing_ {
    /// Tells it apart: its name, or something with a `/` if it is no file.
    key: String,
    name: String,
    icon: String,
    temporary: bool,
    link: bool,
    icon_path: std::path::PathBuf,
    folder: bool,
    /// It lies in `~/Desktop`, and isn't always there.
    file: bool,
}

impl Thing_ {
    /// The end of its ID: the name, or the first one that **My Computer** had.
    fn id(&self) -> &str {
        match self.key.as_str() {
            "/Doma" => "Doma",
            _ => &self.name,
        }
    }
}

/// Everything on the desktop, in the order of the keyboard: what is always there first, then the files.
fn all(files: &Explorer, folder: &Folder) -> Vec<Thing_> {
    let fixed = files.fixed().into_iter().map(|fixed| Thing_ {
        key: fixed.key(),
        temporary: false,
        link: false,
        icon_path: Default::default(),
        file: false,
        folder: fixed.thing == Thing::Trash || files.folder_of(&fixed.thing).is_some(),
        name: fixed.name,
        icon: fixed.icon,
    });
    let entries = folder.shown().map(|entry| Thing_ {
        key: crate::home::shown(&entry.name),
        name: crate::home::shown(&entry.name),
        icon: match entry.kind {
            FileKind::Folder => files
                .home()
                .icon(&folder.path.join(entry.target_or_name()))
                .into(),
            kind => kind.icon().into(),
        },
        temporary: folder.state_of(&entry.name).0.is_temporary(),
        link: entry.link.is_some(),
        icon_path: entry.target_or_name().to_owned(),
        folder: entry.folder,
        file: true,
    });
    fixed.chain(entries).collect()
}

/// Where the icons are, in physical pixels. They fill columns from the upper left, above the taskbar.
fn places(folder: &Folder, icons: &[Thing_], cx: &ViewCx) -> Places {
    let sizes = &cx.look().size.desk;
    let (width, height) = cx.window_size();
    let height = height - cx.look().size.taskbar.height;
    let [wide, high] = sizes.cell;
    let grid = Grid {
        cell: (cx.px(wide), cx.px(high)),
        corner: (cx.px(sizes.left), cx.px(sizes.top)),
        height: cx.px(height),
    };
    Places::new(icons.len(), grid, |at| {
        let (x, y) = folder.look.places.get(&icons[at].key)?;
        // On a smaller display than before, everything can still be reached.
        let x = (*x as f32).min(width - wide).max(0.0);
        let y = (*y as f32).min(height - high).max(0.0);
        Some((cx.px(x), cx.px(y)))
    })
}

/// The wallpaper, or the color of the desk where there is none yet.
#[derive(Debug, Clone, PartialEq)]
struct Ground_(Option<Arc<Picture>>);

impl Control for Ground_ {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        match &self.0 {
            // It has the size of the display. While that changes, it is pulled into shape for a moment.
            Some(picture) => cx.picture(picture.clone(), place),
            None => {
                let desk = cx.look.color(Paint::Desk);
                cx.fill(place, desk);
            }
        }
    }
}

/// The name below an icon, in up to two lines. The whole of it shows while it is selected.
#[derive(Debug, Clone, PartialEq)]
struct Name {
    text: String,
    whole: bool,
    /// On a picture, white letters need a ground of their own.
    ground: bool,
}

/// How many lines a name takes while it isn't selected.
const LINES: i32 = 2;

impl Name {
    /// The text as it fits. `lay` says how high something is.
    fn spec(&self, width: i32, line: i32, mut lay: impl FnMut(&TextSpec) -> Size) -> TextSpec {
        let spec = |text: &str| TextSpec {
            align: TextAlign::Center,
            ..TextSpec::new(text, Type::Label).wrapped(width)
        };
        let fits = |size: Size| size.height <= LINES * line;
        let all = spec(&self.text);
        if self.whole || fits(lay(&all)) {
            return all;
        }
        let ends: Vec<usize> = self.text.char_indices().map(|(at, _)| at).collect();
        let cut = |at: usize| spec(&format!("{}…", self.text[..ends[at]].trim_end()));
        let (mut most, mut least) = (ends.len() - 1, 0);
        while least < most {
            let middle = (least + most).div_ceil(2);
            if fits(lay(&cut(middle))) {
                least = middle;
            } else {
                most = middle - 1;
            }
        }
        cut(least)
    }

    /// The most that a line of it takes: all of the cell, so that **My Computer** is one line. What is around it reaches a
    /// little into the next cells then.
    fn width(look: &Look, scale: f32) -> i32 {
        (look.size.desk.cell[0] * scale).round() as i32
    }

    fn line(look: &Look, scale: f32) -> i32 {
        (look.text(Type::Label).line * scale).round() as i32
    }
}

impl Control for Name {
    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let width = Name::width(cx.look, cx.scale());
        let line = Name::line(cx.look, cx.scale());
        let mut spec = self.spec(width, line, |spec| cx.text(spec).size());
        // As wide as its longest line, and not as the room for it.
        spec.align = TextAlign::Start;
        cx.text(&spec).size()
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (place, ink) = (cx.inner(), cx.ink());
        if self.ground && !cx.view().selected {
            let (around, desk) = (cx.rect(), cx.look.color(Paint::Desk));
            cx.fill(around, desk);
        }
        let width = Name::width(cx.look, cx.scale());
        let line = Name::line(cx.look, cx.scale());
        let mut spec = self.spec(width, line, |spec| cx.lay_out_as(spec).size());
        // Centered in its own width, so that it begins at the edge of the box around it. Its lines stay the same: what
        // didn't fit into the cell doesn't fit into less.
        spec.width = Some(place.width);
        let name = cx.lay_out_as(&spec);
        cx.text_in(&name, place.origin(), ink);
    }
}

/// The desktop of the display with the icons.
pub fn window(
    files: &Explorer,
    folder: &Folder,
    selection: &Selection,
    wallpaper: (Option<Arc<Picture>>, Option<String>),
    logo: super::folder::ModelLogo,
    cx: &ViewCx,
) -> View {
    let icons = all(files, folder);
    let places = places(folder, &icons, cx);
    let views: Vec<View> = icons
        .iter()
        .enumerate()
        .filter_map(|(at, one)| {
            let place = places.of(at)?;
            let left = place.x as f32 / cx.scale();
            let top = place.y as f32 / cx.scale();
            let naming = files
                .renaming(DESK)
                .filter(|rename| one.file && folder.path.join(&one.key) == rename.path);
            let naming = naming.map(|rename| rename_field(NAME, rename.name.as_str(), cx));
            Some(
                icon_view(one, at, selection, naming, wallpaper.0.is_some(), logo, cx)
                    .at(left, top),
            )
        })
        .collect();
    let field = Field {
        places,
        selection: selection.clone(),
        folders: icons.iter().map(|one| one.folder).collect(),
        own: own_form(ICONS, &folder.path),
    };
    let field = View::of(ICONS, Kit::List, field)
        .name("Desktop")
        .children(views)
        .with_menu()
        .first_focus()
        .pinned(0.0, 0.0, 0.0, 0.0);
    behind(wallpaper).child(field)
}

/// A display without icons. The picture comes with the name of its file, so that a test can see which one shows.
pub fn behind((wallpaper, file): (Option<Arc<Picture>>, Option<String>)) -> View {
    let ground = View::of("desktop.wallpaper", Kit::Image, Ground_(wallpaper))
        .name("Wallpaper")
        .value(file.unwrap_or_default())
        .pinned(0.0, 0.0, 0.0, 0.0);
    stack([ground]).grow()
}

fn icon_view(
    one: &Thing_,
    at: usize,
    selection: &Selection,
    naming: Option<View>,
    ground: bool,
    logo: super::folder::ModelLogo,
    cx: &ViewCx,
) -> View {
    let sizes = &cx.look().size.desk;
    let selected = selection.contains(at);
    let icon = Icon {
        name: one.icon.clone(),
        size: cx.look().size.icon,
        temporary: one.temporary,
        dims: true,
    };
    let picture = logo
        .show(icon, &one.icon_path, one.link)
        // In the middle, and if that is between two pixels, further right. The name as well.
        .margins(0.0, 0.0, 0.0, 1.0)
        .selected(selected);
    let name = Name {
        text: one.name.clone(),
        // Of several, each has its two lines.
        whole: selected && selection.len() == 1,
        ground,
    };
    let beside = sizes.label_padding;
    let name = View::of("", Role::None, name)
        .surface(Part::DeskLabel)
        .paddings(0.0, beside, 1.0, beside)
        .margins(0.0, 0.0, 0.0, 1.0)
        .selected(selected);
    let name = match naming {
        Some(field) => field.max_width(sizes.cell[0]),
        None => name,
    };
    column([picture, name])
        .align(Align::Center)
        .gap(sizes.label_gap)
        .width(sizes.cell[0])
        .id(format!("desktop.item.{}", one.id()))
        .role(if one.folder { Role::Folder } else { Role::File })
        .name(one.name.as_str())
        .selected(selected)
        .with_menu()
}

/// The keys of all icons, in their order.
pub fn keys(files: &Explorer, folder: &Folder) -> Vec<std::ffi::OsString> {
    let fixed = files.fixed().into_iter().map(|fixed| fixed.key().into());
    fixed
        .chain(folder.shown().map(|entry| entry.name.clone()))
        .collect()
}
