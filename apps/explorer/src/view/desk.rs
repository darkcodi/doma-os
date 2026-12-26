//! The desktop: the wallpaper, and the icons on it.

use super::field::{Field, own_form};
use super::folder::icon_of;
use super::places::{Ground, Places, Zone};
use crate::model::{Explorer, Folder, Thing};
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
    folder: bool,
    trash: bool,
}

/// Everything on the desktop, in the order of the keyboard: what is always there first, then the files.
fn all(files: &Explorer, folder: &Folder) -> Vec<Thing_> {
    let fixed = files.fixed().into_iter().map(|fixed| Thing_ {
        key: fixed.key(),
        temporary: false,
        folder: fixed.thing == Thing::Trash || files.folder_of(&fixed.thing).is_some(),
        trash: fixed.thing == Thing::Trash,
        name: fixed.name,
        icon: fixed.icon,
    });
    let entries = folder.shown().map(|entry| Thing_ {
        key: crate::home::shown(&entry.name),
        name: crate::home::shown(&entry.name),
        icon: icon_of(entry.kind).into(),
        temporary: folder.state_of(&entry.name).0.is_temporary(),
        folder: entry.folder,
        trash: false,
    });
    fixed.chain(entries).collect()
}

/// Where the icons are, in physical pixels. They fill columns from the upper right, beside the taskbar.
fn places(folder: &Folder, icons: &[Thing_], cx: &ViewCx) -> Places {
    let sizes = &cx.look().size.desk;
    let (width, height) = cx.window_size();
    let icon = cx.look().size.icon_desk;
    let high = icon + sizes.label_gap + cx.look().size.icon_small + 2.0;
    let first = width - cx.look().size.deskbar.width - sizes.icon_right;
    let last = height - sizes.trash_bottom;
    let down = (((last - sizes.top) / sizes.step).floor() as usize).max(1);
    let mut slots = 0..;
    let cells = icons.iter().map(|one| {
        let (x, y) = match folder.look.places.get(&one.key) {
            // On a smaller display than before, everything can still be reached.
            Some((x, y)) => (
                (*x as f32).min(width - sizes.icon_width).max(0.0),
                (*y as f32).min(height - high).max(0.0),
            ),
            None if one.trash => (first, last),
            None => {
                let slot = slots.next().unwrap_or(0);
                let column = (slot / down) as f32;
                (
                    (first - column * (sizes.icon_width + BETWEEN)).max(0.0),
                    sizes.top + (slot % down) as f32 * sizes.step,
                )
            }
        };
        Rect::new(cx.px(x), cx.px(y), cx.px(sizes.icon_width), cx.px(high))
    });
    let cells: Vec<Rect> = cells.collect();
    let zone = Zone {
        ground: Ground::Plain,
        first: 0,
        count: cells.len(),
        top: 0,
        bottom: cx.px(height),
        inside: 0,
    };
    Places::Cells {
        zones: vec![zone],
        cells,
    }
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

/// A name on the wallpaper. Its shadow makes it readable on any picture.
#[derive(Debug, Clone, PartialEq)]
struct Name(String);

/// Between two columns of icons.
const BETWEEN: f32 = 10.0;

/// The shadows of the design. The soft one is made of several copies, because text isn't blurred.
const HARD: Color = Color::new(0, 0, 0, 140);
const SOFT: Color = Color::new(0, 0, 0, 26);

impl Name {
    /// The text, no wider than the icon's place.
    fn spec(&self, width: i32) -> TextSpec {
        TextSpec {
            overflow: Overflow::Middle,
            ..TextSpec::new(self.0.as_str(), Type::Desk).within(width)
        }
    }
}

/// How wide a name with its background can be, in physical pixels: up to the names in the next column.
fn widest(look: &Look, scale: f32) -> i32 {
    ((look.size.desk.icon_width + BETWEEN) * scale).floor() as i32
}

impl Control for Name {
    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let sizes = &cx.look.size.desk;
        let beside = 2 * cx.px(sizes.label_padding);
        let spec = self.spec(widest(cx.look, cx.scale()) - beside);
        let size = cx.text(&spec).size();
        Size::new(size.width + beside, size.height)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        let sizes = &cx.look.size.desk;
        let beside = cx.px(sizes.label_padding);
        let spec = self.spec(place.width - 2 * beside);
        let name = cx.lay_out_as(&spec);
        let at = place.origin().offset(beside, 0);
        if cx.view().selected {
            cx.surface_as(Part::DeskLabel, State::Selected, place);
            let ink = cx.look.color(Paint::SelectInk);
            cx.text_in(&name, at, ink);
            return;
        }
        let near = cx.px(1.0);
        for (x, y) in [
            (-1, 0),
            (1, 0),
            (-1, -1),
            (1, -1),
            (-1, 1),
            (1, 1),
            (0, -1),
            (0, 2),
        ] {
            cx.text_in(&name, at.offset(x * near, y * near), SOFT);
        }
        cx.text_in(&name, at.offset(0, near), HARD);
        let ink = cx.look.color(Paint::InkDesk);
        cx.text_in(&name, at, ink);
    }
}

/// The desktop of the display with the icons.
pub fn window(
    files: &Explorer,
    folder: &Folder,
    selection: &Selection,
    wallpaper: (Option<Arc<Picture>>, Option<String>),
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
            Some(icon_view(one, selection.contains(at), cx).at(left, top))
        })
        .collect();
    let field = Field {
        places,
        selection: selection.clone(),
        folders: icons.iter().map(|one| one.folder).collect(),
        own: own_form(ICONS, &folder.path),
        free: true,
        still: true,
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

fn icon_view(one: &Thing_, selected: bool, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.desk;
    let picture = icon_as(Icon {
        name: one.icon.clone(),
        size: cx.look().size.icon_desk,
        temporary: one.temporary,
        dims: true,
    })
    .selected(selected);
    let name = View::of("", Role::None, Name(one.name.clone())).selected(selected);
    column([picture, name])
        .align(Align::Center)
        .gap(sizes.label_gap)
        .width(sizes.icon_width)
        .id(format!("desktop.item.{}", one.name))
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
