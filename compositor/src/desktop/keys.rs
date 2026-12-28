//! The keyboard layouts and the one in use, for the taskbar. Apps hear about them on their own way, but only while they have the
//! keyboard.

use doma_desktop::{ToProgram, Topic};

use crate::state::State;

/// By name, such as `German`, and the one in use, counted from 0.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Layouts {
    names: Vec<String>,
    current: u32,
}

impl State {
    /// Something may have changed the layouts or gone on to another one: a key, a line, or a new profile.
    pub(crate) fn tell_layouts(&mut self) {
        let now = self.layouts_now();
        if now != self.desktop.layouts {
            self.desktop.layouts = now;
            let line = self.describe_layouts();
            self.desktop.lines.tell(Topic::Keyboard, &line);
            self.save_soon();
        }
    }

    pub(super) fn describe_layouts(&self) -> ToProgram {
        let Layouts { names, current } = self.desktop.layouts.clone();
        ToProgram::Keyboard {
            layouts: names,
            current,
        }
    }

    /// The name of the one in use, for the compositor after this one.
    pub(super) fn layout_name(&self) -> Option<&str> {
        let Layouts { names, current } = &self.desktop.layouts;
        names.get(*current as usize).map(String::as_str)
    }

    /// Goes on with the layout that was in use before the desktop was replaced. Whoever is typing a password doesn't notice that.
    pub(super) fn go_on_with_layout(&mut self, name: &str) {
        let names = &self.desktop.layouts.names;
        if let Some(at) = names.iter().position(|known| known == name) {
            self.set_layout(at as u32);
        }
    }

    fn layouts_now(&mut self) -> Layouts {
        let keyboard = self.seat.keyboard().clone();
        keyboard.with_xkb_state(self, |context| {
            let Ok(xkb) = context.xkb().lock() else {
                return Layouts::default();
            };
            let names = xkb
                .layouts()
                .map(|layout| xkb.layout_name(layout).to_owned());
            Layouts {
                names: names.collect(),
                current: xkb.active_layout().0,
            }
        })
    }
}
