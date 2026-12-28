//! Icons that are put anywhere.

use std::collections::BTreeMap;

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "album",
    name: "Album",
};

/// A folder with some things that stay and some that don't.
struct Album {
    /// Those that are kept come first.
    names: Vec<String>,
    kept: usize,
    selection: Selection,
    places: BTreeMap<String, (f32, f32)>,
    log: Vec<String>,
}

enum Msg {}

impl Album {
    fn new(names: Vec<String>, kept: usize) -> Album {
        Album {
            names,
            kept,
            selection: Selection::none(),
            places: BTreeMap::new(),
            log: Vec::new(),
        }
    }

    fn icons(&self, cx: &ViewCx) -> View {
        let places = self.names.iter().enumerate();
        let places = places.filter_map(|(at, name)| Some((at, *self.places.get(name)?)));
        Icons::new("album.icons", self.names.len())
            .selection(&self.selection)
            .many()
            .typing()
            .files()
            .free(places)
            .accepts(&[FILES])
            .groups([
                Group::titled("Kept", self.kept),
                Group::titled("Temporary", self.names.len() - self.kept),
            ])
            .show(cx, |at| {
                let name = &self.names[at];
                let folder = name.starts_with("Folder");
                let icon = if folder { "folder" } else { "image" };
                let cell = icon_cell(icon, name, at >= self.kept, cx).id(format!("item.{name}"));
                if folder { cell.takes_drops() } else { cell }
            })
            .surface(Part::Sunk)
    }
}

impl App for Album {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("album", "Album", 420.0, 460.0).min_size(420.0, 460.0)]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        column([self.icons(cx), label("album.log", self.log.join(", "))])
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match event.what {
            What::Select(selection) => self.selection = selection,
            What::Open(at) => self.log.push(format!("open {}", self.names[at])),
            What::Typed(typed) => {
                let name = |at: usize| self.names[at].as_str();
                if let Some(next) = typed.pick(&self.selection, self.names.len(), name) {
                    cx.reveal(event.window.as_str(), "album.icons", next.lead.unwrap_or(0));
                    self.selection = next;
                }
            }
            What::PickUp => {
                let names = self.selection.rows().map(|at| &self.names[at]);
                cx.carry(Carried::files(
                    names.map(|name| format!("/home/ada/{name}")),
                ));
            }
            What::Placed(placed) => {
                for (at, place) in placed {
                    self.places.insert(self.names[at].clone(), place);
                }
            }
            What::Drop(dropped) => {
                let count = dropped.files().len();
                self.log
                    .push(format!("{count} to {:?} {:?}", dropped.row, dropped.group));
            }
            _ => {}
        }
    }

    fn row_of(&self, _: &str, _: &str, name: &str) -> Option<usize> {
        self.names.iter().position(|own| own == name)
    }
}

/// Folder 0, picture 1 and so on. The first seven are kept.
fn album() -> Harness<Album> {
    let name = |at: usize| match at {
        0 => "Folder".to_string(),
        _ => format!("Picture {at}"),
    };
    Harness::new(APP, move |_, _| Album::new((0..10).map(name).collect(), 7))
}

/// The left side of its cell. The icon and the name are in the middle of that, and only they can be pointed at.
fn corner(app: &Harness<Album>, name: &str) -> (f64, f64) {
    let place = app.node(&format!("item.{name}")).bounds;
    ((place.x + place.width / 2.0 - 46.0).floor(), place.y)
}

/// Drags an item by this much.
fn drag(app: &mut Harness<Album>, name: &str, dx: f64, dy: f64) {
    app.take_hold(&format!("item.{name}"));
    let place = app.node(&format!("item.{name}")).bounds;
    // It is taken in its middle.
    let (x, y) = (place.x + place.width / 2.0, place.y + place.height / 2.0);
    app.move_to(x + dx, y + dy);
    app.release_button(MouseButton::Left);
}

/// What the view says that is selected.
fn selected(app: &Harness<Album>) -> Vec<String> {
    let list = app.node("album.icons");
    let groups = list.children.iter().flat_map(|group| &group.children);
    let selected = groups.filter(|item| item.selected && !item.id.is_empty());
    selected.map(|item| item.name.clone()).collect()
}

fn log(app: &Harness<Album>) -> String {
    app.node("album.log").name
}

fn painted(app: &mut Harness<Album>) {
    let (pixels, most) = app.repaint("album");
    assert!(most <= 2, "{pixels} pixels are up to {most} off");
}

#[test]
fn an_icon_stays_where_it_is_put_and_the_others_close_up() {
    let mut app = album();
    let (first, second) = (corner(&app, "Folder"), corner(&app, "Picture 1"));
    drag(&mut app, "Folder", 150.0, 90.0);
    let after = corner(&app, "Folder");
    assert!((after.0 - first.0 - 150.0).abs() <= 1.0, "{after:?}");
    assert!((after.1 - first.1 - 90.0).abs() <= 1.0, "{after:?}");
    assert_eq!(corner(&app, "Picture 1"), first);
    assert_eq!(corner(&app, "Picture 2"), second);
    assert_eq!(log(&app), "", "nobody was asked to move a file");
    painted(&mut app);
    if let Ok(folder) = std::env::var("PICTURES") {
        app.save_picture(format!("{folder}/free.png")).unwrap();
    }
    // A click finds it there.
    app.click("item.Picture 3");
    app.click("item.Folder");
    assert_eq!(selected(&app), ["Folder"]);
}

#[test]
fn several_icons_keep_their_distance() {
    let mut app = album();
    app.click("item.Picture 1");
    app.click_with("item.Picture 2", MouseButton::Left, Mods::CTRL);
    let before = (corner(&app, "Picture 1"), corner(&app, "Picture 2"));
    drag(&mut app, "Picture 2", 20.0, 75.0);
    let after = (corner(&app, "Picture 1"), corner(&app, "Picture 2"));
    assert_eq!(after.1.0 - after.0.0, before.1.0 - before.0.0);
    assert!(after.0.1 > before.0.1 + 70.0 && after.1.1 == after.0.1);
}

#[test]
fn across_the_line_and_into_a_folder_it_is_about_the_file() {
    let mut app = album();
    let before = corner(&app, "Picture 1");
    app.take_hold("item.Picture 1");
    app.hover("item.Picture 8");
    app.release_button(MouseButton::Left);
    app.take_hold("item.Picture 1");
    app.hover("item.Folder");
    painted(&mut app);
    app.release_button(MouseButton::Left);
    assert_eq!(log(&app), "1 to None Some(1), 1 to Some(0) Some(0)");
    assert_eq!(corner(&app, "Picture 1"), before);
}

#[test]
fn what_comes_from_elsewhere_is_never_taken_for_an_icon_of_this_view() {
    let mut app = album();
    let before = corner(&app, "Folder");
    // Something of its own left, and the folder is still selected.
    app.take_hold("item.Folder");
    app.press("Esc");
    app.release_button(MouseButton::Left);
    app.drag_in(&[(FILES, b"file:///home/ada/new")]);
    app.hover("item.Folder");
    app.release_button(MouseButton::Left);
    app.drag_in(&[(FILES, b"file:///home/ada/new")]);
    app.hover("item.Picture 3");
    app.release_button(MouseButton::Left);
    assert_eq!(log(&app), "1 to Some(0) Some(0), 1 to None Some(0)");
    assert_eq!(corner(&app, "Folder"), before);
}

#[test]
fn arrows_and_letters_find_icons_that_were_moved() {
    let mut app = album();
    drag(&mut app, "Picture 6", 0.0, 90.0);
    app.click("item.Picture 2");
    app.press("Down");
    assert_eq!(selected(&app), ["Picture 6"]);
    app.press("Up");
    assert_eq!(selected(&app), ["Picture 2"]);
    app.type_text("fol");
    assert_eq!(selected(&app), ["Folder"]);
}

#[test]
fn an_icon_beyond_the_edge_can_be_reached() {
    let mut app = Harness::new(APP, |_, _| {
        let mut album = Album::new(vec!["Near".into(), "Far".into()], 2);
        album.places.insert("Far".into(), (900.0, 700.0));
        album
    });
    app.click("item.Near");
    app.type_text("far");
    let (list, far) = (app.node("album.icons").bounds, app.node("item.Far").bounds);
    assert!(far.x >= list.x && far.x + far.width <= list.x + list.width);
    assert!(far.y >= list.y && far.y + far.height <= list.y + list.height);
    painted(&mut app);
    app.click("item.Far");
    assert_eq!(selected(&app), ["Far"]);
}

#[test]
fn places_are_the_same_at_every_scale() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let mut app = Harness::with(APP, scale, serde_json::Value::Null, Vec::new(), |_, _| {
            Album::new((0..6).map(|at| format!("Picture {at}")).collect(), 6)
        });
        drag(&mut app, "Picture 2", 11.0, 95.0);
        let first = corner(&app, "Picture 2");
        // Nothing drifts when it is given back.
        drag(&mut app, "Picture 2", 40.0, 0.0);
        drag(&mut app, "Picture 2", -40.0, 0.0);
        assert_eq!(corner(&app, "Picture 2"), first, "at {scale}");
        painted(&mut app);
    }
}

const ONE_CLICK: Clicks = Clicks {
    double_click: 400,
    one_click: true,
};

#[test]
fn one_click_opens_an_item_if_the_owner_wants_that() {
    let mut app = album();
    app.click("item.Folder");
    app.double_click("item.Picture 1");
    assert_eq!(log(&app), "open Picture 1");

    app.set_clicks(ONE_CLICK);
    app.click("item.Folder");
    assert_eq!(log(&app), "open Picture 1, open Folder");
    // Somebody who is used to two clicks doesn't open it twice.
    app.double_click("item.Picture 2");
    assert_eq!(log(&app), "open Picture 1, open Folder, open Picture 2");
    // Keys that select more go on doing that, and what is dragged isn't opened.
    app.click_with("item.Picture 3", MouseButton::Left, Mods::CTRL);
    assert_eq!(selected(&app), ["Picture 2", "Picture 3"]);
    drag(&mut app, "Picture 2", 0.0, 90.0);
    assert_eq!(log(&app), "open Picture 1, open Folder, open Picture 2");
}

#[test]
fn pointing_at_an_item_selects_it_after_a_moment() {
    let pass = |app: &mut Harness<Album>| app.pass(std::time::Duration::from_secs(1));
    let mut app = album();
    app.hover("item.Folder");
    pass(&mut app);
    assert!(selected(&app).is_empty());

    app.set_clicks(ONE_CLICK);
    // On the way to another one, nothing is selected.
    app.hover("item.Picture 1");
    app.hover("item.Picture 2");
    assert!(selected(&app).is_empty());
    pass(&mut app);
    assert_eq!(selected(&app), ["Picture 2"]);
    // One of several stays one of several, so that all of them can be dragged.
    app.click_with("item.Folder", MouseButton::Left, Mods::CTRL);
    app.hover("item.Picture 2");
    pass(&mut app);
    assert_eq!(selected(&app), ["Folder", "Picture 2"]);
    // Somebody holds Ctrl and takes a moment before the next click.
    app.hold(Mods::CTRL);
    app.hover("item.Picture 3");
    pass(&mut app);
    app.click_with("item.Picture 3", MouseButton::Left, Mods::CTRL);
    assert_eq!(selected(&app), ["Folder", "Picture 2", "Picture 3"]);
    assert_eq!(log(&app), "");
}

#[test]
fn a_slow_double_click_counts_if_the_owner_wants_that() {
    let mut app = album();
    // The harness has 1000 milliseconds between two clicks.
    let mut opens = |double_click: u32| {
        app.set_clicks(Clicks {
            double_click,
            ..Clicks::default()
        });
        app.click("item.Picture 9");
        app.click("item.Picture 1");
        app.click("item.Picture 1");
        log(&app)
    };
    assert_eq!(opens(900), "");
    assert_eq!(opens(1000), "open Picture 1");
}
