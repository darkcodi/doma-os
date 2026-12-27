//! Stands between what programs write and the emulation, and holds back what would eat memory.

use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    vte::ansi::{
        Attr, CharsetIndex, ClearMode, CursorShape, CursorStyle, Handler, Hyperlink, KeyboardModes,
        KeyboardModesApplyBehavior, LineClearMode, Mode, ModifyOtherKeys, PrivateMode, Rgb,
        ScpCharPath, ScpUpdateMode, StandardCharset, TabulationClearMode, cursor_icon::CursorIcon,
    },
};

const LONGEST_LINK: usize = 4096;
const LONGEST_TITLE: usize = 1024;

/// What a program names by itself is kept, and more than once: a title can be put aside, and every cell of a link has it.
pub struct Guard<'a, T> {
    term: &'a mut Term<T>,
    /// A letter has arrived, or a sequence for colors has ended.
    pub has_arrived: bool,
    /// So many letters may still come, and which one was the last.
    letters: usize,
    last: char,
}

impl<'a, T: EventListener> Guard<'a, T> {
    /// For the next so many bytes. Each can be a letter, and eight of them can ask for the last one 65,535 times more. Nobody
    /// needs that for more than the whole screen, and a file full of it would keep the computer busy for hours.
    pub fn new(term: &'a mut Term<T>, bytes: usize) -> Guard<'a, T> {
        let letters = bytes + (2 * term.columns() * term.screen_lines()).max(4096);
        Guard {
            term,
            has_arrived: false,
            letters,
            last: '\0',
        }
    }
}

/// Everything else goes on as it is.
macro_rules! pass {
    ($($name:ident($($arg:ident: $kind:ty),*);)*) => {
        $(#[inline] fn $name(&mut self, $($arg: $kind),*) { Handler::$name(&mut *self.term, $($arg),*) })*
    };
}

impl<T: EventListener> Handler for Guard<'_, T> {
    #[inline]
    fn input(&mut self, sign: char) {
        self.has_arrived = true;
        if self.letters == 0 && sign == self.last {
            return;
        }
        self.letters = self.letters.saturating_sub(1);
        self.last = sign;
        self.term.input(sign);
    }

    #[inline]
    fn terminal_attribute(&mut self, attribute: Attr) {
        self.has_arrived = true;
        self.term.terminal_attribute(attribute);
    }

    fn set_hyperlink(&mut self, link: Option<Hyperlink>) {
        let is_short = |link: &Hyperlink| {
            link.uri.len() + link.id.as_ref().map_or(0, String::len) <= LONGEST_LINK
        };
        self.term.set_hyperlink(link.filter(is_short));
    }

    fn set_title(&mut self, title: Option<String>) {
        self.term.set_title(title.map(|mut title| {
            title.truncate(title.floor_char_boundary(LONGEST_TITLE));
            title
        }));
    }

    pass! {
        set_cursor_style(style: Option<CursorStyle>);
        set_cursor_shape(shape: CursorShape);
        goto(line: i32, column: usize);
        goto_line(line: i32);
        goto_col(column: usize);
        insert_blank(count: usize);
        move_up(rows: usize);
        move_down(rows: usize);
        identify_terminal(which: Option<char>);
        device_status(which: usize);
        move_forward(columns: usize);
        move_backward(columns: usize);
        move_down_and_cr(rows: usize);
        move_up_and_cr(rows: usize);
        put_tab(count: u16);
        backspace();
        carriage_return();
        linefeed();
        bell();
        substitute();
        newline();
        set_horizontal_tabstop();
        scroll_up(rows: usize);
        scroll_down(rows: usize);
        insert_blank_lines(count: usize);
        delete_lines(count: usize);
        erase_chars(count: usize);
        delete_chars(count: usize);
        move_backward_tabs(count: u16);
        move_forward_tabs(count: u16);
        save_cursor_position();
        restore_cursor_position();
        clear_line(mode: LineClearMode);
        clear_screen(mode: ClearMode);
        clear_tabs(mode: TabulationClearMode);
        set_tabs(interval: u16);
        reset_state();
        reverse_index();
        set_mode(mode: Mode);
        unset_mode(mode: Mode);
        report_mode(mode: Mode);
        set_private_mode(mode: PrivateMode);
        unset_private_mode(mode: PrivateMode);
        report_private_mode(mode: PrivateMode);
        set_scrolling_region(top: usize, bottom: Option<usize>);
        set_keypad_application_mode();
        unset_keypad_application_mode();
        set_active_charset(index: CharsetIndex);
        configure_charset(index: CharsetIndex, set: StandardCharset);
        set_color(index: usize, color: Rgb);
        dynamic_color_sequence(prefix: String, index: usize, end: &str);
        reset_color(index: usize);
        clipboard_store(place: u8, text: &[u8]);
        clipboard_load(place: u8, end: &str);
        decaln();
        push_title();
        pop_title();
        text_area_size_pixels();
        text_area_size_chars();
        set_mouse_cursor_icon(icon: CursorIcon);
        report_keyboard_mode();
        push_keyboard_mode(mode: KeyboardModes);
        pop_keyboard_modes(count: u16);
        set_keyboard_mode(mode: KeyboardModes, how: KeyboardModesApplyBehavior);
        set_modify_other_keys(mode: ModifyOtherKeys);
        report_modify_other_keys();
        set_scp(path: ScpCharPath, mode: ScpUpdateMode);
    }
}

/// Ends a control string that never ends by itself. The parser keeps all of it until then, and a file may have a gigabyte
/// after the beginning of one.
#[derive(Default)]
pub struct Endless {
    /// For so many bytes, nothing came that could end one.
    count: usize,
}

/// Longer than anything that a program could want to put on the clipboard.
const LONGEST_STRING: usize = 12 * 1024 * 1024;
/// "Cancel", which does nothing outside of a control string.
const CANCEL: &[u8] = b"\x18";

impl Endless {
    /// Hands the bytes on in one or two parts, with the end between them if it is needed.
    pub fn pass(&mut self, bytes: &[u8], mut on: impl FnMut(&[u8])) {
        let last = memchr::memrchr3(0x07, 0x1b, 0x18, bytes);
        self.count = match last {
            Some(at) => bytes.len() - at,
            None => self.count + bytes.len(),
        };
        if self.count <= LONGEST_STRING {
            return on(bytes);
        }
        self.count = 0;
        // Not in the middle of a letter.
        let at = bytes
            .iter()
            .position(|byte| byte & 0xc0 != 0x80)
            .unwrap_or(0);
        on(&bytes[..at]);
        on(CANCEL);
        on(&bytes[at..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passed(parts: &[&[u8]]) -> usize {
        let (mut endless, mut cancels) = (Endless::default(), 0);
        for part in parts {
            endless.pass(part, |bytes| cancels += usize::from(bytes == CANCEL));
        }
        cancels
    }

    #[test]
    fn only_a_string_without_end_is_ended() {
        let long = vec![b'x'; LONGEST_STRING / 4];
        let ended = [&long[..], b"\x1b[0m"].concat();
        assert_eq!(passed(&[b"\x1b]0;", &long, &long, &long]), 0);
        assert_eq!(passed(&[b"\x1b]0;", &long, &long, &long, &long, &long]), 1);
        assert_eq!(passed(&[&ended, &ended, &ended, &ended, &ended, &ended]), 0);
    }
}
