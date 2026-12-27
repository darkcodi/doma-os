//! The three houses of the logo by day, at night, and with a light in one window.

/// The color of a window by day.
const PANE: &str = "#fff3c4";
/// A window without a light at night, and one with it.
const DARK: &str = "#26344f";
const LAMP: &str = "#ffdf70";
/// What the night makes of the other colors.
const DUSK: [u8; 3] = [12, 22, 48];
pub const PANES: usize = 8;

pub struct Logo {
    pub day: String,
}

impl Logo {
    /// `day` is the inside of the drawing.
    pub fn new(day: String) -> Logo {
        let panes = parts(&day).filter(|part| is_pane(part)).count();
        assert_eq!(panes, PANES, "the windows of the logo");
        Logo { day }
    }

    pub fn night(&self) -> String {
        parts(&self.day)
            .map(|part| match is_pane(part) {
                true => part.replace(PANE, DARK),
                false => at_night(part),
            })
            .collect()
    }

    /// One window with the light on, and nothing else: groups and their places, without anything that is drawn.
    pub fn lamp(&self, number: usize) -> String {
        let mut lamp = String::new();
        let mut panes = 0..;
        for part in parts(&self.day) {
            if is_pane(part) && panes.next() == Some(number) {
                lamp.push_str(&part.replace(PANE, LAMP));
            } else if !part.ends_with("/>") {
                lamp.push_str(part);
            }
        }
        lamp
    }
}

/// Each tag, with the space before it.
fn parts(drawing: &str) -> impl Iterator<Item = &str> {
    drawing.split_inclusive('>')
}

fn is_pane(part: &str) -> bool {
    part.ends_with("/>") && part.contains(PANE)
}

fn at_night(part: &str) -> String {
    let mut pieces = part.split('#');
    let mut night = String::from(pieces.next().unwrap_or_default());
    for piece in pieces {
        night.push('#');
        let color = piece
            .get(..6)
            .and_then(|color| u32::from_str_radix(color, 16).ok());
        let Some(color) = color else {
            night.push_str(piece);
            continue;
        };
        let [_, day @ ..] = color.to_be_bytes();
        for (day, dusk) in day.into_iter().zip(DUSK) {
            let mixed = f64::from(day) * 0.32 + f64::from(dusk) * 0.68;
            night.push_str(&format!("{:02x}", mixed.round() as u8));
        }
        night.push_str(&piece[6..]);
    }
    night
}
