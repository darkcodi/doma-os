//! Input methods, for Japanese and other languages with more letters than a keyboard has: `zwp_text_input_v3`.
//!
//! The field with the keyboard says where its cursor is and what is around it. The input method answers with the text it
//! has so far, and in the end with the finished one.

use wayland_client::{
    Connection, Dispatch, QueueHandle, globals::GlobalList, protocol::wl_seat::WlSeat,
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
    zwp_text_input_v3::{self, ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3},
};

use super::Shell;
use crate::{
    control::{Input, TextArea},
    host::WinId,
};

/// The protocol allows 4000 bytes of text around the cursor.
const AROUND: usize = 1900;

/// What the shell knows about the input method.
#[derive(Default)]
pub(super) struct Method {
    manager: Option<ZwpTextInputManagerV3>,
    input: Option<ZwpTextInputV3>,
    /// The compositor sends what the input method writes to this program.
    entered: bool,
    /// The field that is written in.
    field: Option<(WinId, TextArea)>,
    /// What the input method was told last. The same again would only make it answer again.
    sent: Option<TextArea>,
    /// Whether a text shows that isn't finished.
    unfinished: bool,
    news: News,
}

/// What an input method said until it says that it is done.
#[derive(Debug, Default, PartialEq)]
struct News {
    unfinished: Option<(String, i32, i32)>,
    text: Option<String>,
    /// Bytes to delete before and after the cursor.
    delete: (u32, u32),
}

impl News {
    /// The same as input for the field, in the order the protocol asks for.
    fn into_input(self, unfinished: bool) -> Vec<Input> {
        let mut input = Vec::new();
        if self.text.is_some() || self.delete != (0, 0) {
            input.push(Input::Commit {
                text: self.text.unwrap_or_default(),
                delete_before: self.delete.0 as usize,
                delete_after: self.delete.1 as usize,
            });
        }
        match self.unfinished.filter(|(text, ..)| !text.is_empty()) {
            Some((text, start, end)) => {
                // Less than 0 hides the cursor. Anything that isn't a place in the text is as good as that.
                let place = |at: i32| {
                    usize::try_from(at)
                        .ok()
                        .filter(|at| text.is_char_boundary(*at))
                };
                let cursor = place(start).zip(place(end));
                input.push(Input::Preedit { text, cursor });
            }
            None if unfinished && input.is_empty() => input.push(Input::Preedit {
                text: String::new(),
                cursor: None,
            }),
            None => {}
        }
        input
    }
}

/// The text around the cursor, as much as may be sent, and the cursor in it.
fn around(area: &TextArea) -> (&str, usize) {
    let from = area
        .around
        .floor_char_boundary(area.at.saturating_sub(AROUND));
    let to = area
        .around
        .floor_char_boundary(area.at.saturating_add(AROUND));
    (&area.around[from..to], area.at - from)
}

impl Method {
    pub fn bind(globals: &GlobalList, qh: &QueueHandle<Shell>) -> Method {
        Method {
            manager: globals.bind(qh, 1..=1, ()).ok(),
            ..Method::default()
        }
    }

    /// There is a keyboard to write with.
    pub fn use_seat(&mut self, seat: &WlSeat, qh: &QueueHandle<Shell>) {
        if let (None, Some(manager)) = (&self.input, &self.manager) {
            self.input = Some(manager.get_text_input(seat, qh, ()));
        }
    }
}

impl Shell {
    /// A field got the keyboard, its cursor moved, or it lost the keyboard.
    pub(super) fn write_in(&mut self, id: WinId, area: Option<TextArea>) {
        match area {
            Some(area) => self.method.field = Some((id, area)),
            // The next field may have told already that it has the keyboard.
            None if self
                .method
                .field
                .as_ref()
                .is_some_and(|(own, _)| *own == id) =>
            {
                self.method.field = None;
            }
            None => {}
        }
        self.tell_method();
    }

    fn tell_method(&mut self) {
        let method = &mut self.method;
        let Some(input) = method.input.as_ref().filter(|_| method.entered) else {
            return;
        };
        let Some((id, area)) = &method.field else {
            if method.sent.take().is_some() {
                input.disable();
                input.commit();
                method.unfinished = false;
            }
            return;
        };
        if method.sent.as_ref() == Some(area) {
            return;
        }
        let first = method
            .sent
            .as_ref()
            .is_none_or(|sent| sent.password != area.password);
        if first {
            input.enable();
            let (hint, purpose) = if area.password {
                let hint = ContentHint::HiddenText | ContentHint::SensitiveData;
                (hint, ContentPurpose::Password)
            } else {
                (ContentHint::None, ContentPurpose::Normal)
            };
            input.set_content_type(hint, purpose);
        }
        if !area.password {
            let (text, at) = around(area);
            input.set_surrounding_text(text.into(), at as i32, at as i32);
            input.set_text_change_cause(ChangeCause::Other);
        }
        let scale = self.host.win(*id).map_or(1.0, |win| win.scale);
        let logical = |px: i32| (px as f32 / scale).round() as i32;
        let cursor = area.cursor;
        input.set_cursor_rectangle(
            logical(cursor.x),
            logical(cursor.y),
            logical(cursor.width).max(1),
            logical(cursor.height).max(1),
        );
        input.commit();
        method.sent = Some(area.clone());
    }
}

impl Dispatch<ZwpTextInputV3, ()> for Shell {
    fn event(
        shell: &mut Shell,
        _: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Shell>,
    ) {
        use zwp_text_input_v3::Event;
        let method = &mut shell.method;
        match event {
            Event::Enter { .. } => {
                method.entered = true;
                method.sent = None;
                shell.tell_method();
            }
            Event::Leave { .. } => {
                if let Some(input) = method.input.as_ref().filter(|_| method.sent.is_some()) {
                    input.disable();
                    input.commit();
                }
                method.entered = false;
                method.sent = None;
                method.unfinished = false;
                method.news = News::default();
            }
            Event::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                method.news.unfinished = text.map(|text| (text, cursor_begin, cursor_end));
            }
            Event::CommitString { text } => method.news.text = text,
            Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => method.news.delete = (before_length, after_length),
            Event::Done { .. } => {
                let news = std::mem::take(&mut method.news);
                let input = news.into_input(method.unfinished);
                method.unfinished = matches!(
                    input.last(),
                    Some(Input::Preedit { text, .. }) if !text.is_empty()
                );
                if let Some((id, _)) = method.field {
                    for input in &input {
                        shell.host.tell_focused(id, input);
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpTextInputManagerV3, ()> for Shell {
    fn event(
        _: &mut Shell,
        _: &ZwpTextInputManagerV3,
        _: zwp_text_input_manager_v3::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Shell>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_word_comes_before_the_next_unfinished_one() {
        let news = News {
            unfinished: Some(("か".into(), 3, 3)),
            text: Some("日本".into()),
            delete: (3, 0),
        };
        assert_eq!(
            news.into_input(true),
            [
                Input::Commit {
                    text: "日本".into(),
                    delete_before: 3,
                    delete_after: 0,
                },
                Input::Preedit {
                    text: "か".into(),
                    cursor: Some((3, 3)),
                },
            ]
        );
    }

    #[test]
    fn an_unfinished_word_can_be_given_up() {
        let nothing = Input::Preedit {
            text: String::new(),
            cursor: None,
        };
        assert_eq!(News::default().into_input(true), [nothing]);
        assert_eq!(News::default().into_input(false), []);
        let odd = News {
            unfinished: Some(("か".into(), 1, 99)),
            ..News::default()
        };
        let odd = odd.into_input(false);
        assert!(matches!(&odd[..], [Input::Preedit { cursor: None, .. }]));
    }

    #[test]
    fn only_a_part_of_a_long_text_is_sent() {
        let area = TextArea {
            around: "ä".repeat(5000),
            at: 5000,
            ..TextArea::default()
        };
        let (text, at) = around(&area);
        assert!(text.len() <= 4000);
        assert_eq!(&text[..at], "ä".repeat(at / 2));
    }
}
