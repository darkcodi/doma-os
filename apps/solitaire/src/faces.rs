//! How a card looks. Numbers and suits are shapes in here, and the courts and backs are drawings in `assets`. All of it is
//! our own.
//!
//! A card is put together once for every size it is shown in. Its edges stand on whole pixels, so that they are sharp at every
//! scale.

use crate::cards::{ACE, Card, Suit};
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write;
use std::sync::Arc;

/// What is on the other side of all cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Back {
    #[default]
    Weave,
    Lattice,
    Houses,
    Canal,
    Night,
    Lake,
    Lighthouse,
    Window,
}

impl Back {
    pub const ALL: [Back; 8] = [
        Back::Weave,
        Back::Lattice,
        Back::Houses,
        Back::Canal,
        Back::Night,
        Back::Lake,
        Back::Lighthouse,
        Back::Window,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Back::Weave => "Weave",
            Back::Lattice => "Lattice",
            Back::Houses => "Houses",
            Back::Canal => "By the canal",
            Back::Night => "At night",
            Back::Lake => "Lake",
            Back::Lighthouse => "Lighthouse",
            Back::Window => "Cat in the window",
        }
    }

    fn drawing(self) -> &'static str {
        match self {
            Back::Weave => include_str!("../assets/backs/weave.svg"),
            Back::Lattice => include_str!("../assets/backs/lattice.svg"),
            Back::Houses => include_str!("../assets/backs/houses.svg"),
            Back::Canal => include_str!("../assets/backs/canal.svg"),
            Back::Night => include_str!("../assets/backs/night.svg"),
            Back::Lake => include_str!("../assets/backs/lake.svg"),
            Back::Lighthouse => include_str!("../assets/backs/lighthouse.svg"),
            Back::Window => include_str!("../assets/backs/window.svg"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Face {
    Open(Card),
    Closed(Back),
    /// A place without a card.
    Empty,
    /// The place of the pack, if the open cards may become the pack again.
    Again,
    /// The same if they may not.
    Over,
}

/// A suit, around its middle and in a box of 16 by 16.
fn sign(suit: Suit) -> &'static str {
    match suit {
        Suit::Hearts => {
            "M0 7.6C-1.6 4.8 -7.4 1.2 -7.4 -3.2C-7.4 -5.8 -5.6 -7.3 -3.7 -7.3C-1.9 -7.3 -.6 -6.1 0 -4.6C.6 -6.1 1.9 -7.3 \
             3.7 -7.3C5.6 -7.3 7.4 -5.8 7.4 -3.2C7.4 1.2 1.6 4.8 0 7.6Z"
        }
        Suit::Diamonds => {
            "M0 -8C1.6 -5 3.8 -2.2 6.2 0C3.8 2.2 1.6 5 0 8C-1.6 5 -3.8 2.2 -6.2 0C-3.8 -2.2 -1.6 -5 0 -8Z"
        }
        Suit::Spades => {
            "M0 -7.8C1.6 -5 7.4 -1.6 7.4 2.4C7.4 4.7 5.7 6 3.9 6C2.4 6 1.3 5.3 .7 4.2C.9 5.9 1.7 7.2 3 7.8H-3C-1.7 7.2 \
             -.9 5.9 -.7 4.2C-1.3 5.3 -2.4 6 -3.9 6C-5.7 6 -7.4 4.7 -7.4 2.4C-7.4 -1.6 -1.6 -5 0 -7.8Z"
        }
        Suit::Clubs => {
            "M0 -7.6C2.1 -7.6 3.7 -6 3.7 -4C3.7 -2.8 3.1 -1.7 2.2 -1C2.7 -1.2 3.3 -1.3 3.9 -1.3C6 -1.3 7.6 .3 7.6 2.4C7.6 \
             4.4 6 6 3.9 6C2.4 6 1.2 5.2 .7 4C.9 5.8 1.7 7.2 3 7.8H-3C-1.7 7.2 -.9 5.8 -.7 4C-1.2 5.2 -2.4 6 -3.9 6C-6 6 \
             -7.6 4.4 -7.6 2.4C-7.6 .3 -6 -1.3 -3.9 -1.3C-3.3 -1.3 -2.7 -1.2 -2.2 -1C-3.1 -1.7 -3.7 -2.8 -3.7 -4C-3.7 -6 \
             -2.1 -7.6 0 -7.6Z"
        }
    }
}

/// The numbers and letters from the ace to the king, as lines in a box of 10 by 13.
const RANKS: [&str; 13] = [
    "M1 12.5L5 1L9 12.5M2.6 8.6H7.4",
    "M1.4 4.2C1.4 2.2 3 1 5 1C7 1 8.6 2.2 8.6 4.1C8.6 6.6 4.4 8.6 1.4 12H9",
    "M1.6 1H8.2L4.6 5.4C7.2 5.2 8.8 6.6 8.8 8.6C8.8 10.8 7.2 12 5 12C3 12 1.6 11 1.2 9.4",
    "M7 12.5V1L1 8.8H9.4",
    "M8.2 1H2.4L1.9 6C2.8 5.2 3.8 4.9 5 4.9C7.2 4.9 8.7 6.3 8.7 8.4C8.7 10.6 7.2 12 5 12C3.1 12 1.7 11.1 1.2 9.6",
    "M8 2C7.2 1.3 6.3 1 5.3 1C2.7 1 1.3 3.3 1.3 7C1.3 10.3 2.7 12 5 12C7.2 12 8.7 10.5 8.7 8.4C8.7 6.3 7.2 5 5.2 5C3.2 5 \
     1.6 6.2 1.3 8",
    "M1.2 1H8.8C6.4 4.4 4.6 8 4.2 12.5",
    "M5 6C3.2 6 1.9 5 1.9 3.5C1.9 2 3.2 1 5 1C6.8 1 8.1 2 8.1 3.5C8.1 5 6.8 6 5 6C2.8 6 1.3 7.2 1.3 9C1.3 10.8 2.8 12 5 \
     12C7.2 12 8.7 10.8 8.7 9C8.7 7.2 7.2 6 5 6Z",
    "M2 11C2.8 11.7 3.7 12 4.7 12C7.3 12 8.7 9.7 8.7 6C8.7 2.7 7.3 1 5 1C2.8 1 1.3 2.5 1.3 4.6C1.3 6.7 2.8 8 4.8 8C6.8 8 \
     8.4 6.8 8.7 5",
    "M1 1V12.5M7 1C5.2 1 4.2 2.9 4.2 6.5C4.2 10.1 5.2 12 7 12C8.8 12 9.8 10.1 9.8 6.5C9.8 2.9 8.8 1 7 1Z",
    "M7.4 1V8.8C7.4 10.9 6.2 12 4.4 12C2.6 12 1.5 10.9 1.4 9.2M4.8 1H9.2",
    "M5 1C2.6 1 1.2 3.1 1.2 6.5C1.2 9.9 2.6 12 5 12C7.4 12 8.8 9.9 8.8 6.5C8.8 3.1 7.4 1 5 1ZM5.2 8.8L9 13",
    "M2 1V12.5M8.6 1L2 7.6M4.4 5.4L9 12.5",
];

/// Where the suits stand on a card of 88 by 124: the columns, and the rows from the top.
const LEFT: f32 = 28.0;
const MIDDLE: f32 = 44.0;
const RIGHT: f32 = 60.0;
const HALF: f32 = 62.0;

fn signs(rank: u8) -> Vec<(f32, f32)> {
    let both = |rows: &[f32]| -> Vec<(f32, f32)> {
        rows.iter()
            .flat_map(|y| [(LEFT, *y), (RIGHT, *y)])
            .collect()
    };
    let four = [22.0, 102.0];
    let six = [22.0, HALF, 102.0];
    let eight = [22.0, 49.0, 75.0, 102.0];
    let (mut all, middle): (Vec<_>, &[f32]) = match rank {
        2 => (vec![], &four),
        3 => (vec![], &six),
        4 => (both(&four), &[]),
        5 => (both(&four), &[HALF]),
        6 => (both(&six), &[]),
        7 => (both(&six), &[42.0]),
        8 => (both(&six), &[42.0, 82.0]),
        9 => (both(&eight), &[HALF]),
        10 => (both(&eight), &[35.5, 88.5]),
        _ => (vec![], &[HALF]),
    };
    all.extend(middle.iter().map(|y| (MIDDLE, *y)));
    all
}

/// The upper half of a court, 50 by 51, and the belt around its middle, which is the same from both sides.
fn court(card: Card) -> (&'static str, &'static str) {
    macro_rules! of {
        ($suit:literal) => {
            (
                match card.rank {
                    11 => include_str!(concat!("../assets/courts/jack-of-", $suit, ".svg")),
                    12 => include_str!(concat!("../assets/courts/queen-of-", $suit, ".svg")),
                    _ => include_str!(concat!("../assets/courts/king-of-", $suit, ".svg")),
                },
                include_str!(concat!("../assets/courts/belt-of-", $suit, ".svg")),
            )
        };
    }
    match card.suit {
        Suit::Clubs => of!("clubs"),
        Suit::Diamonds => of!("diamonds"),
        Suit::Hearts => of!("hearts"),
        Suit::Spades => of!("spades"),
    }
}

/// The three houses, small and white around the edges, inside of the ace of spades.
const HOUSES: &str = r##"<g transform="translate(31.5 52) scale(.78)" stroke="#fff" stroke-width="1.2" stroke-linejoin="round">
<path d="M0 22V14L5 8L10 14V22Z" fill="#4a84bd"/><path d="M11 22V8L16 2L21 8V22Z" fill="#ffc81f"/>
<path d="M22 22V14L27 8L32 14V22Z" fill="#d9553a"/></g>"##;

/// What is between the first tag of a drawing and the last one.
fn inside(svg: &str) -> &str {
    let from = svg.find('>').map_or(0, |at| at + 1);
    let to = svg.rfind("</svg>").unwrap_or(svg.len());
    &svg[from.min(to)..to]
}

/// The whole card as SVG. Its lines are whole pixels wide at this scale, and stand on whole ones.
fn svg(face: Face, look: &Look, scale: f32) -> String {
    let [wide, high] = look.size.solitaire.card;
    let line = scale.floor().max(1.0) / scale;
    let whole = |at: f32| (at * scale).round() / scale;
    let framed = |x: f32, y: f32, right: f32, bottom: f32| {
        let (x, y) = (whole(x) + line / 2.0, whole(y) + line / 2.0);
        let (w, h) = (
            whole(right) - line / 2.0 - x,
            whole(bottom) - line / 2.0 - y,
        );
        format!(r#"x="{x}" y="{y}" width="{w}" height="{h}" stroke-width="{line}""#)
    };
    let place = |sign: &str| {
        let (edge, ink) = (look.color(Paint::TableLine), look.color(Paint::TableSign));
        format!(
            r#"<g fill="none"><rect {} rx="{}" stroke="{edge}"/><path d="{sign}" stroke="{ink}" stroke-width="6"/></g></svg>"#,
            framed(0.0, 0.0, wide, high),
            look.size.solitaire.corner - line / 2.0
        )
    };
    let start = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {wide} {high}">"#);
    let sign = match face {
        Face::Empty => Some(""),
        Face::Again => Some("M22 62a22 22 0 1 0 44 0a22 22 0 1 0 -44 0Z"),
        Face::Over => Some("M25 43L63 81M63 43L25 81"),
        _ => None,
    };
    if let Some(sign) = sign {
        return start + &place(sign);
    }
    let (paper, edge) = (look.color(Paint::CardPaper), look.color(Paint::CardEdge));
    let corner = look.size.solitaire.corner - line / 2.0;
    let mut out = format!(
        r#"{start}<rect {} rx="{corner}" fill="{paper}" stroke="{edge}"/>"#,
        framed(0.0, 0.0, wide, high)
    );
    match face {
        Face::Open(card) => open(card, look, &framed, &mut out),
        Face::Closed(back) => {
            let _ = write!(
                out,
                r#"<clipPath id="inside"><rect x="4" y="4" width="80" height="116" rx="2"/></clipPath>
<g clip-path="url(#inside)"><g transform="translate(4 4)">{}</g></g>"#,
                inside(back.drawing())
            );
        }
        _ => {}
    }
    out.push_str("</svg>");
    out
}

fn open(card: Card, look: &Look, framed: &dyn Fn(f32, f32, f32, f32) -> String, out: &mut String) {
    let (ink, frame) = match card.suit.is_red() {
        true => (Paint::CardRed, Paint::CardFrameRed),
        false => (Paint::CardBlack, Paint::CardFrameBlack),
    };
    let (ink, frame) = (look.color(ink), look.color(frame));
    let shape = sign(card.suit);
    let at = |x: f32, y: f32, size: f32, turned: bool| {
        let size = size / 16.0 * if turned { -1.0 } else { 1.0 };
        format!(r#"<path transform="translate({x} {y}) scale({size})" d="{shape}" fill="{ink}"/>"#)
    };
    let corner = format!(
        r#"<path transform="translate(5.5 4)" d="{}" fill="none" stroke="{ink}" stroke-width="2" stroke-miterlimit="8"/>{}"#,
        RANKS[usize::from(card.rank - 1) % RANKS.len()],
        at(10.5, 21.8, 9.0, false)
    );
    // What is printed twice: once more from below.
    let twice = |half: &str| format!(r#"{half}<g transform="rotate(180 44 62)">{half}</g>"#);
    out.push_str(&twice(&corner));
    if card.rank > 10 {
        let (half, belt) = court(card);
        let half = format!(
            r#"<g transform="translate(19 11)">{}{}</g>"#,
            inside(half),
            at(6.6, 8.4, 10.5, false)
        );
        let _ = write!(
            out,
            r#"<clipPath id="half"><path d="M19 11h50v51h-50Z"/></clipPath>
{}<g transform="translate(19 11)">{}</g><rect {} fill="none" stroke="{frame}"/>"#,
            twice(&format!(r#"<g clip-path="url(#half)">{half}</g>"#)),
            inside(belt),
            framed(18.0, 10.0, 70.0, 114.0)
        );
        return;
    }
    let size = match (card.rank, card.suit) {
        // The three houses are in it.
        (ACE, Suit::Spades) => 50.0,
        (ACE, _) => 40.0,
        _ => 17.0,
    };
    for (x, y) in signs(card.rank) {
        out.push_str(&at(x, y, size, y > HALF));
    }
    if card.rank == ACE && card.suit == Suit::Spades {
        out.push_str(HOUSES);
    }
}

/// More than all cards and backs at one scale.
const KEPT: usize = 80;

/// The picture of a card for this scale. It is drawn once.
pub fn picture(face: Face, look: &Look, scale: f32) -> Arc<Picture> {
    thread_local! {
        static DRAWN: RefCell<HashMap<(Face, u32), Arc<Picture>>> = RefCell::default();
    }
    DRAWN.with_borrow_mut(|drawn| {
        if let Some(known) = drawn.get(&(face, scale.to_bits())) {
            return known.clone();
        }
        if drawn.len() >= KEPT {
            // The window is on another display now.
            drawn.retain(|(_, other), _| *other == scale.to_bits());
        }
        let [wide, high] = look.size.solitaire.card.map(|side| px(side, scale) as u32);
        let picture = Picture::from_svg(&svg(face, look, scale), wide, high);
        let picture = Arc::new(picture.unwrap_or(Picture {
            width: wide,
            height: high,
            pixels: vec![[255; 4]; (wide * high) as usize].into(),
        }));
        drawn.insert((face, scale.to_bits()), picture.clone());
        picture
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_face_is_a_drawing_and_no_two_are_the_same() {
        let look = Look::built_in();
        let open = Card::all().map(Face::Open);
        let faces: Vec<Face> = open.chain(Back::ALL.map(Face::Closed)).collect();
        for scale in [1.0, 1.5, 2.0] {
            let [wide, high] = look.size.solitaire.card.map(|side| (side * scale) as u32);
            let mut seen: Vec<Picture> = Vec::new();
            for face in &faces {
                let picture = Picture::from_svg(&svg(*face, look, scale), wide, high)
                    .unwrap_or_else(|| panic!("{face:?} is no drawing"));
                assert!(!seen.contains(&picture), "{face:?} looks like another one");
                // The corners are cut off, and the edge is a sharp line.
                let edge = look.color(Paint::CardEdge).premultiplied();
                assert_eq!(picture.pixel(0, 0)[3], 0, "{face:?} at {scale}");
                let line = scale.floor() as u32;
                for at in 0..line {
                    assert_eq!(picture.pixel(at, high / 2), edge, "{face:?} at {scale}");
                    assert_eq!(picture.pixel(wide / 2, high - 1 - at), edge, "{face:?}");
                }
                assert_ne!(picture.pixel(line, high / 2), edge, "{face:?} at {scale}");
                seen.push(picture);
            }
        }
    }

    #[test]
    fn a_card_has_as_many_signs_as_it_is_worth() {
        for rank in ACE..=10 {
            assert_eq!(signs(rank).len(), usize::from(rank));
        }
    }
}
