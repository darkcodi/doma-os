//! How the keyboard behaves. Which layouts it has is in `system.keyboard`, because the unlock screen needs them, too.

use serde::{Deserialize, Serialize};

/// Everything about the keys that counts at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Keyboard {
    /// Milliseconds until a held key repeats.
    pub repeat_after: u32,
    /// How often it does then.
    pub repeats_per_second: u32,
    /// Num Lock is on when a session begins.
    pub num_lock: bool,
    pub caps_lock: CapsLock,
    /// What changes over to the next layout.
    pub next_layout: NextLayout,
    /// The two letters in the taskbar. With a single layout there are none.
    pub show_layout: bool,
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard {
            repeat_after: 400,
            repeats_per_second: 30,
            num_lock: false,
            caps_lock: CapsLock::Capitals,
            next_layout: NextLayout::SuperSpace,
            show_layout: true,
        }
    }
}

/// What the key with that name does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CapsLock {
    #[default]
    Capitals,
    Ctrl,
    Esc,
    Nothing,
}

impl CapsLock {
    pub const ALL: [CapsLock; 4] = [
        CapsLock::Capitals,
        CapsLock::Ctrl,
        CapsLock::Esc,
        CapsLock::Nothing,
    ];

    pub fn title(self) -> &'static str {
        match self {
            CapsLock::Capitals => "Writes capitals",
            CapsLock::Ctrl => "Is another Ctrl",
            CapsLock::Esc => "Is another Esc",
            CapsLock::Nothing => "Does nothing",
        }
    }
}

/// The keys that change over to the next layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NextLayout {
    #[default]
    SuperSpace,
    /// These two count when they are let go and nothing else was pressed, so `Alt+Shift+Tab` stays what it is.
    LeftAltShift,
    CtrlShift,
    /// Then [`Keyboard::caps_lock`] counts for nothing. With Shift, the key still writes capitals.
    CapsLock,
    None,
}

impl NextLayout {
    pub const ALL: [NextLayout; 5] = [
        NextLayout::SuperSpace,
        NextLayout::LeftAltShift,
        NextLayout::CtrlShift,
        NextLayout::CapsLock,
        NextLayout::None,
    ];

    pub fn title(self) -> &'static str {
        match self {
            NextLayout::SuperSpace => "Super+Space",
            NextLayout::LeftAltShift => "Left Alt+Shift",
            NextLayout::CtrlShift => "Ctrl+Shift",
            NextLayout::CapsLock => "Caps Lock",
            NextLayout::None => "None",
        }
    }
}

/// Whether a shortcut of one's own has the keys that would change over. It comes first.
pub fn next_layout_is_taken(next: NextLayout, shortcuts: &[crate::Shortcut]) -> bool {
    let keys = crate::canonical_keys(next.title());
    shortcuts.iter().any(|own| Ok(&own.keys) == keys.as_ref())
}
