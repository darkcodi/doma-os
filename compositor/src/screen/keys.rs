//! Which keys a person would press for a letter or a combination, on the keyboard that is set.

use std::collections::HashMap;

use doma_screens::{Chord, Modifier, Refusal};
use smithay::input::keyboard::{Keycode, Keysym, xkb};

use crate::state::State;

/// The kernel counts keys from 0, X11 and Wayland from 8.
const OFFSET: u32 = 8;

/// One key, and the ones that have to be held for it to mean what is wanted. All as in `linux/input-event-codes.h`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stroke {
    pub key: u32,
    pub with: Vec<u32>,
}

/// The keys of the keyboard as it is now. Only used while its lock is held.
struct Board<'a> {
    keymap: &'a xkb::Keymap,
    layout: xkb::LayoutIndex,
    /// Keys that choose another letter of a key, such as Shift and AltGr, and what they do to it.
    choosers: Vec<(u32, xkb::ModMask)>,
}

/// Runs something with the keyboard's layout. Nothing about the keyboard changes.
fn with_board<T>(state: &mut State, work: impl Fn(&Board) -> T) -> Result<T, Refusal> {
    let keyboard = state.seat.keyboard().clone();
    let done = keyboard.with_xkb_state(state, |context| {
        let xkb = context.xkb().lock().ok()?;
        // SAFETY: the keymap is only read, on this thread and while its lock is held, and no reference to it is kept.
        let board = Board::new(unsafe { xkb.keymap() }, xkb.active_layout().0);
        Some(work(&board))
    });
    done.ok_or_else(|| Refusal::refused("The keyboard can't be read right now."))
}

impl<'a> Board<'a> {
    fn new(keymap: &'a xkb::Keymap, layout: xkb::LayoutIndex) -> Board<'a> {
        let mut board = Board {
            keymap,
            layout,
            choosers: Vec::new(),
        };
        for (symbol, usual) in [
            ("Shift_L", 42),
            ("ISO_Level3_Shift", 100),
            ("ISO_Level5_Shift", 0),
        ] {
            if let Some(key) = board.key_named(symbol, usual) {
                let mask = board.what_it_holds(key);
                if mask != 0 {
                    board.choosers.push((key, mask));
                }
            }
        }
        board
    }

    /// Such as `English (US)`.
    fn name(&self) -> &str {
        self.keymap.layout_get_name(self.layout)
    }

    fn codes(&self) -> impl Iterator<Item = Keycode> + use<> {
        // Older apps know only these. Beyond them are keys that hardly any keyboard has, such as one for the euro.
        let last = self.keymap.max_keycode().raw().min(255);
        (self.keymap.min_keycode().raw()..=last).map(Keycode::new)
    }

    /// The key that says this without any other, in whatever layout. `usual` wins if it does.
    fn key_named(&self, name: &str, usual: u32) -> Option<u32> {
        let symbol = xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS);
        let says = |code: Keycode| {
            (0..self.keymap.num_layouts_for_key(code).max(1)).any(|layout| {
                self.keymap
                    .key_get_syms_by_level(code, layout, 0)
                    .contains(&symbol)
            })
        };
        let usual = Keycode::new(usual + OFFSET);
        if says(usual) {
            return Some(usual.raw() - OFFSET);
        }
        self.codes().find(|code| says(*code)).map(evdev)
    }

    /// The modifiers that a key switches on while it is held.
    fn what_it_holds(&self, key: u32) -> xkb::ModMask {
        let mut state = xkb::State::new(self.keymap);
        state.update_key(Keycode::new(key + OFFSET), xkb::KeyDirection::Down);
        state.serialize_mods(xkb::STATE_MODS_DEPRESSED)
    }

    /// The easiest way to get this symbol, in the layout that is in use and then in the others.
    fn stroke(&self, wanted: impl Fn(Keysym) -> bool, others: bool) -> Option<Stroke> {
        let mut layouts = vec![self.layout];
        if others {
            layouts.extend((0..self.keymap.num_layouts()).filter(|l| *l != self.layout));
        }
        layouts.into_iter().find_map(|layout| {
            self.codes()
                .flat_map(|code| {
                    (0..self.keymap.num_levels_for_key(code, layout)).map(move |level| (code, level))
                })
                .filter(|(code, level)| {
                    // A key that types several letters at once isn't meant.
                    matches!(self.keymap.key_get_syms_by_level(*code, layout, *level), [one] if wanted(*one))
                })
                .filter_map(|(code, level)| {
                    Some(Stroke {
                        key: evdev(code),
                        with: self.held_for(code, layout, level)?,
                    })
                })
                .min_by_key(|stroke| (stroke.with.len(), stroke.key))
        })
    }

    /// What to hold for this level of a key, as little as possible.
    fn held_for(
        &self,
        code: Keycode,
        layout: xkb::LayoutIndex,
        level: xkb::LevelIndex,
    ) -> Option<Vec<u32>> {
        let mut masks = [xkb::ModMask::default(); 32];
        let count = self
            .keymap
            .key_get_mods_for_level(code, layout, level, &mut masks);
        let masks = masks.get(..count)?;
        (0..1usize << self.choosers.len())
            .map(|choice| {
                self.choosers
                    .iter()
                    .enumerate()
                    .filter(|(at, _)| choice & (1 << at) != 0)
                    .map(|(_, chooser)| *chooser)
                    .collect::<Vec<_>>()
            })
            .filter(|held| {
                let mask = held.iter().fold(0, |all, (_, mask)| all | mask);
                masks.contains(&mask)
            })
            .min_by_key(Vec::len)
            .map(|held| held.into_iter().map(|(key, _)| key).collect())
    }
}

fn evdev(code: Keycode) -> u32 {
    code.raw().saturating_sub(OFFSET)
}

/// The keys of modifiers, in the same order.
pub(super) fn modifiers(state: &mut State, wanted: &[Modifier]) -> Result<Vec<u32>, Refusal> {
    with_board(state, |board| {
        wanted
            .iter()
            .map(|modifier| {
                let usual = match modifier {
                    Modifier::Ctrl => 29,
                    Modifier::Alt => 56,
                    Modifier::Shift => 42,
                    Modifier::Super => 125,
                };
                board.key_named(modifier.keysym(), usual).ok_or_else(|| {
                    Refusal::unsupported(format!("This keyboard has no {} key.", modifier.as_str()))
                })
            })
            .collect()
    })?
}

/// Everything to press for a combination, in this order. It is let go the other way round.
pub(super) fn chord(state: &mut State, chord: &Chord) -> Result<Vec<u32>, Refusal> {
    let mut keys = modifiers(state, &chord.held)?;
    let Some(name) = chord.keysym() else {
        return Ok(keys);
    };
    let symbol = xkb::keysym_from_name(&name, xkb::KEYSYM_NO_FLAGS);
    let stroke = with_board(state, |board| {
        board.stroke(|found| found == symbol, true).ok_or_else(|| {
            Refusal::unsupported(format!(
                "No key of this keyboard is {}. Its layout is {}.",
                chord.key.as_deref().unwrap_or(&name),
                board.name()
            ))
        })
    })??;
    // Ctrl++ takes Shift on many keyboards. A person holds it without thinking.
    for key in stroke.with {
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys.push(stroke.key);
    Ok(keys)
}

/// The keys for a text. Either all of it can be typed, or nothing is.
pub(super) fn text(state: &mut State, text: &str) -> Result<Vec<Stroke>, Refusal> {
    let text = text.replace("\r\n", "\n");
    with_board(state, |board| {
        let mut known: HashMap<char, Stroke> = HashMap::new();
        text.chars()
            .map(|letter| {
                if let Some(stroke) = known.get(&letter) {
                    return Ok(stroke.clone());
                }
                let stroke = board
                    .stroke(|symbol| types(symbol, letter), false)
                    .ok_or_else(|| {
                        let shown = match letter {
                            '\0'..=' ' | '\u{7f}'..='\u{9f}' => {
                                format!("U+{:04X}", u32::from(letter))
                            }
                            _ => format!("\"{letter}\""),
                        };
                        Refusal::unsupported(format!(
                            "No key of this keyboard types {shown}, so nothing was typed. Its layout is {}.",
                            board.name()
                        ))
                    })?;
                known.insert(letter, stroke.clone());
                Ok(stroke)
            })
            .collect()
    })?
}

fn types(symbol: Keysym, letter: char) -> bool {
    match letter {
        '\n' | '\r' => symbol == Keysym::Return,
        '\t' => symbol == Keysym::Tab,
        '\u{8}' => symbol == Keysym::BackSpace,
        letter if letter.is_control() => false,
        letter => {
            symbol == xkb::utf32_to_keysym(letter.into())
                // Those on the number pad change with Num Lock.
                && !(xkb::keysyms::KEY_KP_Space..=xkb::keysyms::KEY_KP_Equal).contains(&symbol.raw())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A keyboard with these layouts, and its first one in use.
    fn with(layouts: &str, work: impl Fn(&Board)) {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(
            &context,
            "",
            "",
            layouts,
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        );
        work(&Board::new(&keymap.expect("a keymap"), 0));
    }

    fn types_with(board: &Board, letter: char) -> Option<(u32, Vec<u32>)> {
        let stroke = board.stroke(|symbol| types(symbol, letter), false)?;
        Some((stroke.key, stroke.with))
    }

    const SHIFT: u32 = 42;
    const ALT_GR: u32 = 100;

    #[test]
    fn letters_are_typed_as_on_an_american_keyboard() {
        with("us", |board| {
            assert_eq!(types_with(board, 'a'), Some((30, vec![])));
            assert_eq!(types_with(board, 'A'), Some((30, vec![SHIFT])));
            assert_eq!(types_with(board, '1'), Some((2, vec![])));
            assert_eq!(types_with(board, '!'), Some((2, vec![SHIFT])));
            assert_eq!(types_with(board, '+'), Some((13, vec![SHIFT])));
            assert_eq!(types_with(board, ' '), Some((57, vec![])));
            assert_eq!(types_with(board, '\n'), Some((28, vec![])));
            assert_eq!(types_with(board, '\t'), Some((15, vec![])));
            assert_eq!(types_with(board, 'ü'), None);
            assert_eq!(types_with(board, '\u{1b}'), None);
            assert_eq!(board.name(), "English (US)");
        });
    }

    #[test]
    fn other_layouts_have_other_keys() {
        with("de", |board| {
            assert_eq!(types_with(board, 'z'), Some((21, vec![])));
            assert_eq!(types_with(board, 'ü'), Some((26, vec![])));
            assert_eq!(types_with(board, '@'), Some((16, vec![ALT_GR])));
            assert_eq!(types_with(board, '€'), Some((18, vec![ALT_GR])));
        });
        with("us,de", |board| {
            assert_eq!(types_with(board, 'ü'), None, "another one is in use");
        });
    }

    #[test]
    fn a_shortcut_is_found_in_a_layout_without_latin_letters() {
        with("gr,us", |board| {
            let b = xkb::keysym_from_name("b", xkb::KEYSYM_NO_FLAGS);
            assert_eq!(board.stroke(|symbol| symbol == b, false), None);
            let stroke = board.stroke(|symbol| symbol == b, true);
            assert_eq!(stroke.map(|stroke| stroke.key), Some(48));
        });
    }

    #[test]
    fn modifiers_have_their_usual_keys() {
        with("us", |board| {
            for (name, key) in [
                ("Control_L", 29),
                ("Alt_L", 56),
                ("Shift_L", 42),
                ("Super_L", 125),
            ] {
                assert_eq!(board.key_named(name, key), Some(key), "{name}");
            }
        });
    }
}
