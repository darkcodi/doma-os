//! What Doma plays when something happens. The session manager plays it, and the sounds themselves come from `crates/tunes`.

use serde::{Deserialize, Serialize};

/// Which sounds belong to what happens, and how loud they are.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Sounds {
    /// Whether anything of this is heard at all.
    pub on: bool,
    /// 100 is as loud as the sounds were made. How loud the loudspeaker is comes on top, and is none of the profile's business.
    pub volume: u8,
    pub start: SoundChoice,
    pub leave: SoundChoice,
    pub question: SoundChoice,
    pub warning: SoundChoice,
    pub wrong: SoundChoice,
    pub notification: SoundChoice,
    pub plugged: SoundChoice,
    pub unplugged: SoundChoice,
    pub battery_low: SoundChoice,
    pub trash: SoundChoice,
    pub locked: SoundChoice,
    pub unlocked: SoundChoice,
}

impl Default for Sounds {
    fn default() -> Self {
        let doma = || SoundChoice::Doma;
        Sounds {
            on: true,
            volume: 100,
            start: doma(),
            leave: doma(),
            question: doma(),
            warning: doma(),
            wrong: doma(),
            notification: doma(),
            plugged: doma(),
            unplugged: doma(),
            battery_low: doma(),
            trash: doma(),
            locked: doma(),
            unlocked: doma(),
        }
    }
}

impl Sounds {
    pub fn of(&self, event: SoundEvent) -> &SoundChoice {
        match event {
            SoundEvent::Start => &self.start,
            SoundEvent::Leave => &self.leave,
            SoundEvent::Question => &self.question,
            SoundEvent::Warning => &self.warning,
            SoundEvent::Wrong => &self.wrong,
            SoundEvent::Notification => &self.notification,
            SoundEvent::Plugged => &self.plugged,
            SoundEvent::Unplugged => &self.unplugged,
            SoundEvent::BatteryLow => &self.battery_low,
            SoundEvent::Trash => &self.trash,
            SoundEvent::Locked => &self.locked,
            SoundEvent::Unlocked => &self.unlocked,
        }
    }
}

/// What can happen. Its name is the key in `[sounds]`, the name of Doma's own file, and the word on the bus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SoundEvent {
    Start,
    Leave,
    Question,
    Warning,
    /// Something went wrong.
    Wrong,
    Notification,
    Plugged,
    Unplugged,
    BatteryLow,
    /// It was emptied.
    Trash,
    Locked,
    Unlocked,
}

impl SoundEvent {
    /// In the order of the list in Sounds and Multimedia, which is that of their titles.
    pub const ALL: [SoundEvent; 12] = [
        SoundEvent::Question,
        SoundEvent::Warning,
        SoundEvent::BatteryLow,
        SoundEvent::Plugged,
        SoundEvent::Unplugged,
        SoundEvent::Notification,
        SoundEvent::Locked,
        SoundEvent::Unlocked,
        SoundEvent::Start,
        SoundEvent::Leave,
        SoundEvent::Wrong,
        SoundEvent::Trash,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SoundEvent::Start => "start",
            SoundEvent::Leave => "leave",
            SoundEvent::Question => "question",
            SoundEvent::Warning => "warning",
            SoundEvent::Wrong => "wrong",
            SoundEvent::Notification => "notification",
            SoundEvent::Plugged => "plugged",
            SoundEvent::Unplugged => "unplugged",
            SoundEvent::BatteryLow => "battery-low",
            SoundEvent::Trash => "trash",
            SoundEvent::Locked => "locked",
            SoundEvent::Unlocked => "unlocked",
        }
    }

    /// `None` for a word that this version doesn't know.
    pub fn named(name: &str) -> Option<SoundEvent> {
        SoundEvent::ALL
            .into_iter()
            .find(|event| event.name() == name)
    }

    pub fn title(self) -> &'static str {
        match self {
            SoundEvent::Question => "A question",
            SoundEvent::Warning => "A warning",
            SoundEvent::BatteryLow => "Battery low",
            SoundEvent::Plugged => "Device plugged in",
            SoundEvent::Unplugged => "Device unplugged",
            SoundEvent::Notification => "Notification",
            SoundEvent::Locked => "Screen locked",
            SoundEvent::Unlocked => "Screen unlocked",
            SoundEvent::Start => "Sign in",
            SoundEvent::Leave => "Sign out or shut down",
            SoundEvent::Wrong => "Something went wrong",
            SoundEvent::Trash => "Trash emptied",
        }
    }
}

/// What to play: `doma`, `none`, or a file in the profile such as `assets/ding.wav`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum SoundChoice {
    /// The one that comes with Doma.
    #[default]
    Doma,
    None,
    File(String),
}

impl From<String> for SoundChoice {
    fn from(text: String) -> Self {
        match text.as_str() {
            "doma" => SoundChoice::Doma,
            "none" => SoundChoice::None,
            _ => SoundChoice::File(text),
        }
    }
}

impl From<SoundChoice> for String {
    fn from(choice: SoundChoice) -> Self {
        match choice {
            SoundChoice::Doma => "doma".into(),
            SoundChoice::None => "none".into(),
            SoundChoice::File(file) => file,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_have_one_name_everywhere() {
        let setup = serde_json::to_value(Sounds::default()).unwrap();
        for event in SoundEvent::ALL {
            assert_eq!(serde_json::to_value(event).unwrap(), event.name());
            assert_eq!(SoundEvent::named(event.name()), Some(event));
            assert_eq!(setup[event.name()], "doma", "{event:?}");
            let one = serde_json::json!({ event.name(): "none" });
            let one: Sounds = serde_json::from_value(one).unwrap();
            assert_eq!(one.of(event), &SoundChoice::None);
        }
        // `on` and `volume`
        assert_eq!(setup.as_object().unwrap().len(), SoundEvent::ALL.len() + 2);
        assert!(SoundEvent::ALL.is_sorted_by_key(|event| event.title()));
    }
}
