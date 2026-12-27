//! The part of a preview's window that shows the other desktop, and passes on what a person does in it.

use crate::keys::{Keys, Out};
use crate::screen::{Button as Pressed, Say, Screen, Told};
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;

/// A preview's display, while its window is open. Ends the conversation when it is dropped.
pub struct Viewer {
    screen: Screen,
    say: mpsc::UnboundedSender<Say>,
    keys: Keys,
    picture: Option<Arc<Picture>>,
    trouble: Option<&'static str>,
    /// On both clipboards.
    copied: Option<String>,
    /// The size the desktop inside was asked to have.
    asked: Cell<(u32, u32)>,
}

/// What a person did, on its way from the control to the app.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Did {
    Enter,
    Leave,
    /// A Linux key code.
    Key(u32, bool),
    /// In pixels of the picture.
    Pointer(u32, u32),
    /// A Linux button code.
    Button(u32, bool),
    Wheel(i32, i32),
}

impl Viewer {
    pub fn start<M: Send + 'static>(
        socket: PathBuf,
        cx: &mut Cx<M>,
        wrap: impl Fn(Told) -> M + Send + Sync + 'static,
    ) -> Viewer {
        let (say, said) = mpsc::unbounded_channel();
        let screen = Screen::default();
        let theirs = screen.clone();
        cx.listen(move |sender| async move {
            let tell = move |told| sender.send(wrap(told));
            crate::screen::show(socket, theirs, said, tell).await;
        });
        Viewer {
            screen,
            say,
            keys: Keys::default(),
            picture: None,
            trouble: None,
            copied: None,
            asked: Cell::default(),
        }
    }

    /// Whether every key goes in.
    pub fn has_the_keys(&self) -> bool {
        self.keys.are_inside()
    }

    fn say(&self, what: Say) {
        // If the machine is gone, there is nobody to tell.
        let _ = self.say.send(what);
    }

    /// The owner's clipboard, read when they go inside.
    pub fn copied_outside(&mut self, text: &str) {
        if !text.is_empty() && self.copied.as_deref() != Some(text) {
            self.copied = Some(text.to_owned());
            self.say(Say::Copied(text.to_owned()));
        }
    }

    /// Returns what belongs on the owner's clipboard, if somebody has copied something inside.
    pub fn told(&mut self, told: Told) -> Option<String> {
        match told {
            Told::Changed => {
                let mut frame = self.screen.frame();
                if frame.take_changed().is_some() {
                    // The desktop inside covers everything, so no pixel lets anything through.
                    self.picture = Some(Arc::new(Picture {
                        width: frame.width,
                        height: frame.height,
                        pixels: frame.rgba.as_chunks::<4>().0.to_vec().into(),
                    }));
                    self.trouble = None;
                }
            }
            Told::OnTheCard => {
                self.trouble = Some(
                    "The graphics card draws this preview, and this window can’t show that yet.",
                );
            }
            Told::Copied(text) => {
                self.copied = Some(text.clone());
                // Something inside may do this at any time, but only while the owner is in there too.
                return self.has_the_keys().then_some(text);
            }
            // The service says what became of the machine.
            Told::Over(_) => self.leave(),
        }
        None
    }

    /// Something happened to the control of this viewer.
    /// Returns whether the owner went inside just now, so that their clipboard has to come along.
    pub fn did(&mut self, what: &serde_json::Value) -> bool {
        let Ok(did) = serde_json::from_value(what.clone()) else {
            return false;
        };
        let enters = did == Did::Enter;
        match did {
            Did::Enter => self.keys.enter(),
            Did::Leave => self.leave(),
            Did::Key(code, down) => {
                for out in self.keys.key(code, down) {
                    self.pass(out);
                }
            }
            Did::Pointer(x, y) => self.say(Say::Pointer { x, y }),
            Did::Button(code, down) => {
                let button = match code {
                    0x110 => Pressed::Left,
                    0x111 => Pressed::Right,
                    0x112 => Pressed::Middle,
                    0x113 => Pressed::Back,
                    0x114 => Pressed::Forward,
                    _ => return false,
                };
                self.say(Say::Button { button, down });
            }
            Did::Wheel(dx, dy) => self.say(Say::Wheel { dx, dy }),
        }
        enters
    }

    fn pass(&self, out: Out) {
        match out {
            Out::Press(code) => self.say(Say::Press(code)),
            Out::Release(code) => self.say(Say::Release(code)),
            // The control has asked the compositor for less already.
            Out::LetGo => {}
        }
    }

    pub fn leave(&mut self) {
        for out in self.keys.leave() {
            self.pass(out);
        }
    }

    /// The desktop inside, as large as there is room. `around` is what the window has beside it and above and below it.
    pub fn view(&self, id: &str, name: &str, around: (f32, f32), cx: &ViewCx) -> View {
        let (width, height) = cx.window_size();
        let room = |side: f32| (side * cx.scale()).round().max(1.0) as u32;
        let wanted = (room(width - around.0), room(height - around.1));
        // The desktop inside follows the window. Asking again for the same changes nothing.
        if !cx.is_trial() && self.asked.replace(wanted) != wanted {
            self.say(Say::Size {
                width: wanted.0,
                height: wanted.1,
            });
        }
        let Some(picture) = &self.picture else {
            let words = self.trouble.unwrap_or("Waiting for the first picture");
            return doma_share::ui::empty(words);
        };
        let control = Desktop {
            picture: picture.clone(),
            inside: self.has_the_keys(),
        };
        View::of(id, Kit::Canvas, control)
            .name(name)
            .value(if self.has_the_keys() {
                "inside"
            } else {
                "outside"
            })
            .grow()
            .clip()
    }
}

/// The picture, and everything done to it.
#[derive(Debug, PartialEq)]
struct Desktop {
    picture: Arc<Picture>,
    inside: bool,
}

impl Desktop {
    /// Where the picture is in the control: all of it shows, in the middle.
    fn place(&self, room: Size) -> (Rect, f32) {
        let own = (
            self.picture.width.max(1) as f32,
            self.picture.height.max(1) as f32,
        );
        let by = (room.width as f32 / own.0).min(room.height as f32 / own.1);
        // While the desktop inside follows a new size, a pixel more or less is no reason to blur everything.
        let by = if (by - 1.0).abs() < 0.01 { 1.0 } else { by };
        let size = Size::new((own.0 * by).round() as i32, (own.1 * by).round() as i32);
        let middle = Rect::new(0, 0, room.width, room.height).centered(size);
        // One that is a little too large goes beyond the end of the window, and never over the bar.
        let at = (middle.x.max(0), middle.y.max(0));
        (Rect::new(at.0, at.1, size.width, size.height), by)
    }

    fn point(&self, at: Point, room: Size) -> Did {
        let (place, by) = self.place(room);
        let inside = |v: i32, most: u32| ((v as f32 / by) as i64).clamp(0, most as i64 - 1) as u32;
        Did::Pointer(
            inside(at.x - place.x, self.picture.width.max(1)),
            inside(at.y - place.y, self.picture.height.max(1)),
        )
    }
}

fn tell(cx: &mut InputCx, did: Did) {
    if let Ok(did) = serde_json::to_value(did) {
        cx.tell(What::Custom(did));
    }
}

fn enter(cx: &mut InputCx) {
    cx.state::<Keys>().enter();
    cx.all_keys(true);
    tell(cx, Did::Enter);
}

impl Control for Desktop {
    fn draw(&self, cx: &mut DrawCx) {
        let room = cx.rect();
        let (place, _) = self.place(room.size());
        if place != Rect::new(0, 0, room.width, room.height) {
            let around = cx.color(Paint::Shadow);
            cx.fill(room, around);
        }
        cx.picture(self.picture.clone(), place.translate(room.x, room.y));
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let room = cx.rect().size();
        match input {
            Input::Focus => {
                enter(cx);
                true
            }
            Input::Blur | Input::Lost => {
                cx.state::<Keys>().leave();
                cx.all_keys(false);
                tell(cx, Did::Leave);
                true
            }
            Input::Move { at } => {
                tell(cx, self.point(*at, room));
                true
            }
            Input::Press { button, at, .. } => {
                if !self.inside {
                    cx.focus();
                    enter(cx);
                }
                tell(cx, self.point(*at, room));
                tell(cx, Did::Button(button_code(*button), true));
                true
            }
            Input::Release { button, at, .. } => {
                tell(cx, self.point(*at, room));
                tell(cx, Did::Button(button_code(*button), false));
                true
            }
            Input::Wheel { dx, dy, .. } => {
                let notch = cx.px(cx.look().size.scroll.step).max(1);
                let steps = |d: i32| d.signum() * (d.abs() / notch).max((d != 0) as i32);
                tell(cx, Did::Wheel(steps(*dx), steps(*dy)));
                true
            }
            // The system inside repeats keys by itself, and has a keyboard layout of its own.
            Input::Key(press) if self.inside => {
                if let Some(code) = press.code.filter(|_| !press.repeat) {
                    cx.state::<Keys>().key(code, true);
                    tell(cx, Did::Key(code, true));
                }
                true
            }
            Input::KeyUp(code) if self.inside => {
                // The way out, which every desktop inside has to share. The app comes to the same conclusion.
                if cx.state::<Keys>().key(*code, false).contains(&Out::LetGo) {
                    cx.all_keys(false);
                }
                tell(cx, Did::Key(*code, false));
                true
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        false
    }
}

fn button_code(button: MouseButton) -> u32 {
    match button {
        MouseButton::Left => 0x110,
        MouseButton::Right => 0x111,
        MouseButton::Middle => 0x112,
        MouseButton::Back => 0x113,
        MouseButton::Forward => 0x114,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desktop(width: u32, height: u32) -> Desktop {
        Desktop {
            picture: Image::plain(
                Color {
                    r: 1,
                    g: 2,
                    b: 3,
                    a: 255,
                },
                width,
                height,
            ),
            inside: true,
        }
    }

    #[test]
    fn the_pointer_is_where_it_looks() {
        let exact = desktop(900, 500);
        assert_eq!(
            exact.point(Point::new(10, 20), Size::new(900, 500)),
            Did::Pointer(10, 20)
        );
        // Twice as large, and with room above and below.
        let small = desktop(400, 200);
        let room = Size::new(800, 500);
        assert_eq!(
            small.point(Point::new(100, 150), room),
            Did::Pointer(50, 50)
        );
        assert_eq!(
            small.point(Point::new(-50, 900), room),
            Did::Pointer(0, 199)
        );
    }
}
