//! How this window puts the toolkit's controls together.

use crate::ids;
use doma_toolkit::*;

/// A box around controls that belong together, with its title on the border.
#[track_caller]
pub fn group(id: &str, title: impl Into<String>, inside: impl IntoIterator<Item = View>) -> View {
    doma_toolkit::group(id, title, inside).gap(8.0)
}

/// The same on a white page, where nothing has a box.
#[track_caller]
pub fn section(id: &str, title: &str, inside: impl IntoIterator<Item = View>) -> View {
    column([text(title).strong()])
        .children(inside)
        .gap(6.0)
        .id(id)
        .role(Kit::Group)
        .name(title)
        .rigid()
}

/// Wide enough for the longest label of a form in this window.
const LABELS: f32 = 76.0;

/// Labels at the left and their controls beside them.
#[track_caller]
pub fn form(lines: impl IntoIterator<Item = (&'static str, View)>) -> View {
    doma_toolkit::form(
        lines
            .into_iter()
            .map(|(words, control)| line(words, control)),
    )
    .label_width(Track::Is(LABELS.into()))
}

/// How far something is. Without a number, the words beside it say what is going on.
#[track_caller]
pub fn progress(id: &str, name: &str, percent: Option<u8>) -> View {
    doma_toolkit::progress(
        id,
        name,
        percent.map(|percent| f64::from(percent.min(100)) / 100.0),
    )
}

/// The sign before a line in a list of what is checked or done, always as wide.
pub fn sign(sign: Option<View>) -> View {
    row(sign).justify(Justify::Center).size(16.0, 16.0).rigid()
}

/// Something that is in order.
pub fn tick() -> View {
    sign(Some(glyph("check").ink(Paint::Yes)))
}

/// A plain color.
#[track_caller]
pub fn fill(paint: Paint) -> View {
    View::of("", Role::None, Fill(paint)).rigid()
}

#[derive(Debug, PartialEq)]
struct Fill(Paint);

impl Control for Fill {
    fn draw(&self, cx: &mut DrawCx) {
        let color = cx.color(self.0);
        let place = cx.rect();
        cx.fill(place, color);
    }
}

/// The columns of the lists, as wide as the owner pulled them.
pub struct Tables {
    disks: Columns,
    networks: Columns,
    versions: Columns,
}

impl Default for Tables {
    fn default() -> Tables {
        let of = |columns: Vec<Column>| Columns::new(columns.into_iter().map(Column::unsorted));
        Tables {
            disks: of(vec![
                Column::growing("disk", "Disk", 120.0),
                Column::new("size", "Size", 64.0).right(),
                Column::new("now", "On it now", 216.0),
            ]),
            networks: of(vec![
                Column::growing("network", "Network", 120.0),
                Column::new("state", "State", 190.0),
            ]),
            versions: of(vec![
                Column::growing("version", "Version", 120.0),
                Column::new("when", "When", 110.0),
                Column::new("computer", "Computer", 90.0),
            ]),
        }
    }
}

impl Tables {
    pub fn get(&self, list: &str) -> &Columns {
        match list {
            ids::DISK_LIST => &self.disks,
            ids::NETWORK_LIST => &self.networks,
            _ => &self.versions,
        }
    }

    pub fn set(&mut self, list: &str, columns: Columns) {
        match list {
            ids::DISK_LIST => self.disks = columns,
            ids::NETWORK_LIST => self.networks = columns,
            ids::REPOSITORY_VERSIONS => self.versions = columns,
            _ => {}
        }
    }
}

/// A check box in a row of a list. The list has the keyboard, so `Tab` passes hundreds of these in one step.
#[derive(Debug, PartialEq)]
pub struct Tick(CheckBox);

impl Tick {
    #[track_caller]
    pub fn view(id: String, words: &str, on: bool) -> View {
        let tick = Tick(CheckBox {
            kind: CheckKind::Check,
            on,
            neighbors: None,
        });
        View::of(id, Kit::CheckBox, tick)
            .name(words)
            .checked(on)
            .child(text(words).role(Role::None).grow())
    }
}

impl Control for Tick {
    fn lay(&self, view: &View, look: &Look) -> Lay {
        self.0.lay(view, look)
    }

    fn draw(&self, cx: &mut DrawCx) {
        self.0.draw(cx);
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        self.0.input(input, cx)
    }
}
