//! The table: what the mouse and the keyboard do to it, and how the things on it are drawn.

use crate::cards::Card;
use crate::faces::{Back, Face, picture};
use crate::game::Pile;
use crate::party::Party;
use crate::places::{Goal, Spot, What as Lies};
use doma_toolkit::*;
use serde::{Deserialize, Serialize};

/// What the table tells the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Act {
    /// The pack was clicked.
    Pack,
    /// The closed card on top of this pile was.
    Turn(usize),
    /// A double-click on the top card of a pile sends it to its suit.
    Home(Pile),
    /// A right-click sends everything there that can go.
    AllHome,
    /// The mouse takes so many cards from a pile.
    Lift(Pile, usize),
    /// It lets go of them here, or where they can't stay.
    Drop(Option<Pile>),
    /// The keyboard goes on.
    Go(Way),
    /// It uses what it is at: turns, takes or puts down.
    Use,
    /// It sends the card it is at to its suit.
    SendHome,
    /// It puts back what it has taken.
    LetGo,
    /// All cards are gone, or somebody has seen enough.
    PartyOver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Way {
    Left,
    Right,
    Up,
    Down,
}

/// The cards that hang on the mouse.
#[derive(Debug, Clone, PartialEq)]
pub struct Lifted {
    pub cards: Vec<Card>,
    /// From one to the next.
    pub step: i32,
    pub goals: Vec<Goal>,
}

/// The win.
#[derive(Debug, Clone, PartialEq)]
pub struct Won {
    pub seed: u64,
    /// The cards in turn, and where each one starts.
    pub cards: Vec<(Card, Point)>,
    /// They jump. Otherwise only their trails are left.
    pub goes_on: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Felt {
    pub spots: Vec<Spot>,
    pub lifted: Option<Lifted>,
    /// Where the keyboard is.
    pub cursor: Option<Rect>,
    /// What it has taken.
    pub taken: Option<Rect>,
    pub won: Option<Won>,
}

/// The cards that the button went down on.
#[derive(Debug, Clone, Copy)]
struct Hand {
    from: Pile,
    count: usize,
    /// Where the pointer was then, and where the first card is.
    pressed: Point,
    card: Point,
    at: Point,
    /// It has moved far enough.
    lifts: bool,
}

/// What the table remembers.
#[derive(Default)]
struct Play {
    hand: Option<Hand>,
    /// The card that was clicked last. Only the same one can be double-clicked.
    clicked: Option<Card>,
    party: Option<(u64, Party, Trail)>,
}

/// So far the pointer has to go before a click becomes a drag, in logical pixels.
const FAR: f32 = 3.0;

fn say(act: Act) -> What {
    What::Custom(serde_json::to_value(act).unwrap_or_default())
}

impl Hand {
    /// Where the first card is by now.
    fn card(&self) -> Point {
        self.card
            .offset(self.at.x - self.pressed.x, self.at.y - self.pressed.y)
    }
}

impl Lifted {
    /// The place that the first card covers most of.
    fn goal(&self, card: Rect) -> Option<&Goal> {
        let covers = |goal: &Goal| goal.around.intersect(card).area();
        let over = self.goals.iter().filter(|goal| covers(goal) > 0);
        over.max_by_key(|goal| covers(goal))
    }
}

impl Felt {
    fn press(&self, at: Point, count: u32, cx: &mut InputCx) {
        let shown = |spot: &&Spot| Rect {
            height: spot.shows,
            ..spot.place
        };
        let spot = self
            .spots
            .iter()
            .rev()
            .find(|spot| shown(spot).contains(at));
        let play: &mut Play = cx.state();
        let clicked = play.clicked.take();
        let Some(spot) = spot else { return };
        match spot.what {
            Lies::Pack { .. } => cx.tell(say(Act::Pack)),
            Lies::Closed { is_top: true, .. } => {
                if let Pile::Row(row) = spot.pile {
                    cx.tell(say(Act::Turn(row)));
                }
            }
            Lies::Open { card, count: takes } if takes > 0 => {
                if count == 2 && takes == 1 && clicked == Some(card) {
                    return cx.tell(say(Act::Home(spot.pile)));
                }
                play.clicked = Some(card);
                play.hand = Some(Hand {
                    from: spot.pile,
                    count: takes,
                    pressed: at,
                    card: spot.place.origin(),
                    at,
                    lifts: false,
                });
            }
            _ => {}
        }
    }

    fn moved(&self, at: Point, cx: &mut InputCx) -> bool {
        let far = cx.px(FAR);
        let play: &mut Play = cx.state();
        let Some(hand) = &mut play.hand else {
            return false;
        };
        hand.at = at;
        let way = (at.x - hand.pressed.x)
            .abs()
            .max((at.y - hand.pressed.y).abs());
        if !hand.lifts && way >= far {
            hand.lifts = true;
            let lift = Act::Lift(hand.from, hand.count);
            play.clicked = None;
            cx.tell(say(lift));
        }
        true
    }

    /// The button is up, or something else has ended the drag.
    fn let_go(&self, lands: bool, cx: &mut InputCx) {
        let card = self.card(cx);
        let hand = cx.state::<Play>().hand.take();
        if let Some(hand) = hand.filter(|hand| hand.lifts) {
            let place = Rect::from_size(card).translate(hand.card().x, hand.card().y);
            let goal = self.lifted.as_ref().and_then(|lifted| lifted.goal(place));
            let pile = goal.filter(|_| lands).map(|goal| goal.pile);
            cx.tell(say(Act::Drop(pile)));
        }
    }

    fn card(&self, cx: &InputCx) -> Size {
        let [wide, high] = cx.look().size.solitaire.card;
        Size::new(cx.px(wide), cx.px(high))
    }

    fn key(&self, press: &KeyPress, cx: &mut InputCx) -> bool {
        if self.won.as_ref().is_some_and(|won| won.goes_on) {
            if !press.mods.is_none() {
                return false;
            }
            cx.tell(say(Act::PartyOver));
            return true;
        }
        if !press.mods.is_none() {
            return false;
        }
        let act = match press.key {
            Key::Left => Act::Go(Way::Left),
            Key::Right => Act::Go(Way::Right),
            Key::Up => Act::Go(Way::Up),
            Key::Down => Act::Go(Way::Down),
            Key::Char(' ') => Act::Use,
            Key::Return => Act::SendHome,
            Key::Escape if self.taken.is_some() => Act::LetGo,
            _ => return false,
        };
        if !press.repeat || matches!(act, Act::Go(_)) {
            cx.tell(say(act));
        }
        true
    }

    /// The next picture of the win.
    fn go_on(&self, passed: std::time::Duration, cx: &mut InputCx) {
        let (size, card, scale) = (cx.rect().size(), self.card(cx), cx.scale());
        let play: &mut Play = cx.state();
        let Some((seed, mut party, mut trail)) = play.party.take() else {
            return;
        };
        let look = cx.look();
        party.pass(passed, size, card, scale, |card, at| {
            trail.stamp(&picture(Face::Open(card), look, scale), at);
        });
        let is_over = party.is_over();
        cx.state::<Play>().party = Some((seed, party, trail));
        if is_over {
            cx.tell(say(Act::PartyOver));
        }
    }

    /// A line around a card, and a veil over it.
    fn mark(&self, place: Rect, veil: bool, cx: &mut DrawCx) {
        let sizes = &cx.look.size.solitaire;
        let color = cx.look.color(Paint::Select);
        let (width, radius) = (cx.px(sizes.mark), sizes.corner * cx.scale());
        if veil {
            cx.fill(place.inset(width), color.faded(0.25));
        }
        cx.push(Op::Outline {
            rect: place,
            width,
            radius,
            color,
        });
    }
}

impl Control for Felt {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, green) = (cx.rect(), cx.look.color(Paint::Table));
        cx.fill(rect, green);
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        let corner = place.origin();
        cx.clip(place);
        if let Some(won) = &self.won {
            let play: &mut Play = cx.state();
            let fits = |(seed, _, trail): &(u64, Party, Trail)| {
                *seed == won.seed && trail.size() == place.size()
            };
            if !play.party.as_ref().is_some_and(fits) {
                let party = match play.party.take() {
                    // The window has another size. The card in the air goes on, and the trails begin anew.
                    Some((seed, party, _)) if seed == won.seed => party,
                    _ => Party::new(won.cards.clone(), won.seed),
                };
                play.party = Some((won.seed, party, Trail::new(place.size())));
            }
            if let Some(trail) = play.party.as_ref().map(|(_, _, trail)| trail.clone()) {
                cx.trail(&trail, corner);
            }
            if won.goes_on {
                cx.again();
            }
            return;
        }
        let hand = {
            let play: &mut Play = cx.state();
            // Its pictures take as much memory as the window.
            play.party = None;
            play.hand
        };
        if let Some(taken) = self.taken {
            self.mark(taken.translate(corner.x, corner.y), true, cx);
        }
        if let Some(cursor) = self.cursor
            && cx.mood().focused
            && cx.mood().active
        {
            self.mark(cursor.translate(corner.x, corner.y), false, cx);
        }
        let (Some(lifted), Some(hand)) = (&self.lifted, hand.filter(|hand| hand.lifts)) else {
            return;
        };
        let [wide, high] = cx.look.size.solitaire.card.map(|side| cx.px(side));
        let first = Rect::new(hand.card().x, hand.card().y, wide, high);
        if let Some(goal) = lifted.goal(first) {
            self.mark(goal.mark.translate(corner.x, corner.y), true, cx);
        }
        for (at, card) in lifted.cards.iter().enumerate() {
            let picture = picture(Face::Open(*card), cx.look, cx.scale());
            let down = corner.y + at as i32 * lifted.step;
            cx.picture(picture, first.translate(corner.x, down));
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let party = self.won.as_ref().is_some_and(|won| won.goes_on);
        match input {
            Input::Again(passed) => self.go_on(*passed, cx),
            Input::Press { .. } if party => cx.tell(say(Act::PartyOver)),
            Input::Press {
                button: MouseButton::Left,
                at,
                count,
            } => self.press(*at, *count, cx),
            // Whoever holds a card means that one.
            Input::Press {
                button: MouseButton::Right,
                ..
            } if cx.state::<Play>().hand.is_none() => cx.tell(say(Act::AllHome)),
            Input::Move { at } => return self.moved(*at, cx),
            Input::Release {
                button: MouseButton::Left,
                at,
                ..
            } => {
                self.moved(*at, cx);
                self.let_go(true, cx);
            }
            Input::Lost => self.let_go(false, cx),
            Input::Key(press) => return self.key(press, cx),
            _ => return false,
        }
        true
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        false
    }
}

/// A card, a pack of them, or an empty place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lying {
    pub what: Lies,
    /// What is on the other side of all cards.
    pub back: Back,
    /// The open cards may become the pack again.
    pub goes_on: bool,
}

impl Control for Lying {
    fn draw(&self, cx: &mut DrawCx) {
        let sizes = &cx.look.size.solitaire;
        let [wide, high] = sizes.card.map(|side| cx.px(side));
        let place = cx.rect();
        let whole = Rect::new(place.x, place.y, wide, high);
        let (face, times) = match self.what {
            Lies::Empty => (Face::Empty, 1),
            // In the place of the pack is a sign: a circle, or a cross if the game ends with these cards.
            Lies::Pack { high: 0 } if self.goes_on => (Face::Again, 1),
            Lies::Pack { high: 0 } => (Face::Over, 1),
            Lies::Pack { high } => (Face::Closed(self.back), high),
            Lies::Closed { .. } => (Face::Closed(self.back), 1),
            Lies::Open { card, .. } => (Face::Open(card), 1),
        };
        let [right, down] = sizes.heap.map(|step| cx.px(step));
        let picture = picture(face, cx.look, cx.scale());
        // The rest is below the next card.
        cx.clip(place);
        for at in 0..times as i32 {
            cx.picture(picture.clone(), whole.translate(at * right, at * down));
        }
    }
}

/// A back to choose. It is used like a round choice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackChoice(pub Back);

impl Control for BackChoice {
    fn draw(&self, cx: &mut DrawCx) {
        let sizes = &cx.look.size.solitaire;
        let (place, around) = (cx.rect(), cx.px(sizes.mark * 2.0));
        let is_chosen = cx.view().checked == Some(true);
        if is_chosen {
            cx.push(Op::Outline {
                rect: place,
                width: cx.px(sizes.mark),
                radius: (sizes.corner + sizes.mark * 2.0) * cx.scale(),
                color: cx.look.color(Paint::Select),
            });
        }
        let picture = picture(Face::Closed(self.0), cx.look, cx.scale());
        cx.picture(picture, place.inset(around));
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let at = Back::ALL.iter().position(|back| *back == self.0);
        let across = Back::ALL.len() / 2;
        if let (Input::Key(press), Some(at)) = (input, at)
            && press.mods.is_none()
        {
            let to = match press.key {
                Key::Left => at.checked_sub(1),
                Key::Right => Some(at + 1),
                Key::Up => at.checked_sub(across),
                Key::Down => Some(at + across),
                _ => None,
            };
            if press.key == Key::Return {
                // That is for the button.
                return false;
            }
            if let Some(back) = to.and_then(|to| Back::ALL.get(to)) {
                let id = crate::view::back_id(*back);
                cx.tell_for(id.clone(), What::Activate);
                cx.focus_on(id);
                return true;
            }
        }
        if let Input::Press { count: 2, .. } = input {
            cx.tell(What::Open(0));
        }
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn focusable(&self) -> bool {
        // As with round choices, Tab comes to the chosen one.
        true
    }
}
