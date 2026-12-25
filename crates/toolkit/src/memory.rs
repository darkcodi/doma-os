//! What controls remember between two pictures: scroll positions, cursors, half-typed text.

use std::{
    any::Any,
    collections::{HashMap, HashSet},
};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

/// Something a control remembers even after the app was stopped and started again.
///
/// An older or newer version of the app may read what this one saved. Give every field a default
/// (`#[serde(default)]` on the type), and anything it can't read is forgotten instead of failing.
pub trait Keep: Default + Serialize + DeserializeOwned + 'static {
    /// What it is called in the saved file, such as `"scroll"`.
    const NAME: &'static str;
}

/// The memory of one window.
#[derive(Default)]
pub(crate) struct Memory {
    slots: HashMap<u64, Vec<Slot>>,
    /// What was saved, by control ID and name, until the control asks for it.
    waiting: Map<String, Value>,
}

struct Slot {
    value: Box<dyn Any>,
    keep: Option<Kept>,
}

struct Kept {
    id: String,
    name: &'static str,
    save: fn(&dyn Any) -> Option<Value>,
}

impl Memory {
    /// With what an earlier run saved. Anything that isn't readable is left out.
    pub fn restored(saved: &Value) -> Memory {
        Memory {
            slots: HashMap::new(),
            waiting: saved.as_object().cloned().unwrap_or_default(),
        }
    }

    pub fn state<T: Default + 'static>(&mut self, key: u64) -> &mut T {
        self.slot(key, |_| (T::default(), None))
    }

    /// The value, if the control ever touched it.
    pub fn peek<T: 'static>(&self, key: u64) -> Option<&T> {
        self.slots
            .get(&key)?
            .iter()
            .find_map(|slot| slot.value.downcast_ref())
    }

    /// The value, if the control touched it or an earlier run of the app saved it.
    pub fn peek_kept<T: Keep>(&self, key: u64, id: &str) -> Option<T> {
        match self.peek::<T>(key) {
            Some(value) => T::deserialize(serde_json::to_value(value).ok()?).ok(),
            None => T::deserialize(self.waiting.get(id)?.get(T::NAME)?).ok(),
        }
    }

    pub fn kept<T: Keep>(&mut self, key: u64, id: &str) -> &mut T {
        self.slot(key, |waiting| {
            let value = waiting
                .get(id)
                .and_then(|all| all.get(T::NAME))
                .and_then(|saved| T::deserialize(saved).ok())
                .unwrap_or_default();
            let keep = (!id.is_empty()).then(|| Kept {
                id: id.to_string(),
                name: T::NAME,
                save: |value| serde_json::to_value(value.downcast_ref::<T>()?).ok(),
            });
            (value, keep)
        })
    }

    fn slot<T: 'static>(
        &mut self,
        key: u64,
        new: impl FnOnce(&Map<String, Value>) -> (T, Option<Kept>),
    ) -> &mut T {
        let slots = self.slots.entry(key).or_default();
        let at = slots.iter().position(|slot| slot.value.is::<T>());
        let at = at.unwrap_or_else(|| {
            let (value, keep) = new(&self.waiting);
            slots.push(Slot {
                value: Box::new(value),
                keep,
            });
            slots.len() - 1
        });
        slots[at]
            .value
            .downcast_mut()
            .expect("the slot was found by this type")
    }

    /// Forgets controls that are gone. What they kept is still saved, in case they come back.
    pub fn retain(&mut self, alive: &HashSet<u64>) {
        let Memory { slots, waiting } = self;
        slots.retain(|key, slots| {
            let stays = alive.contains(key);
            if !stays {
                slots.iter().for_each(|slot| slot.put(waiting));
            }
            stays
        });
    }

    /// Everything worth saving, by control ID and then by name.
    pub fn save(&self) -> Value {
        let mut all = self.waiting.clone();
        self.slots
            .values()
            .flatten()
            .for_each(|slot| slot.put(&mut all));
        all.sort_keys();
        Value::Object(all)
    }
}

impl Slot {
    fn put(&self, all: &mut Map<String, Value>) {
        let Some(keep) = &self.keep else { return };
        let Some(value) = (keep.save)(self.value.as_ref()) else {
            return;
        };
        let entry = all
            .entry(keep.id.clone())
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        if let Some(entry) = entry.as_object_mut() {
            entry.insert(keep.name.to_string(), value);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use serde_json::json;

    use super::*;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Scroll {
        y: f64,
    }

    impl Keep for Scroll {
        const NAME: &'static str = "scroll";
    }

    #[test]
    fn what_is_kept_comes_back_by_id() {
        let mut memory = Memory::default();
        memory.kept::<Scroll>(7, "files.list").y = 120.0;
        *memory.state::<u32>(7) = 3;
        let saved = memory.save();
        assert_eq!(saved, json!({"files.list": {"scroll": {"y": 120.0}}}));

        let mut later = Memory::restored(&saved);
        assert_eq!(later.kept::<Scroll>(99, "files.list").y, 120.0);
        assert_eq!(*later.state::<u32>(99), 0);
    }

    #[test]
    fn what_nobody_understands_is_ignored_and_stays() {
        let saved = json!({
            "files.list": {"scroll": {"y": 5.0, "speed": 2}, "from-the-future": [1, 2]},
            "gone": {"scroll": "nonsense"},
            "odd": 7,
        });
        let mut memory = Memory::restored(&saved);
        assert_eq!(memory.kept::<Scroll>(1, "files.list").y, 5.0);
        assert_eq!(memory.kept::<Scroll>(2, "gone").y, 0.0);
        assert_eq!(memory.kept::<Scroll>(3, "odd").y, 0.0);
        let again = memory.save();
        assert_eq!(again["files.list"]["from-the-future"], json!([1, 2]));
    }

    #[test]
    fn a_control_that_comes_back_finds_what_it_kept() {
        let mut memory = Memory::default();
        memory.kept::<Scroll>(1, "a").y = 9.0;
        memory.retain(&HashSet::new());
        assert!(memory.peek::<Scroll>(1).is_none());
        assert_eq!(memory.kept::<Scroll>(1, "a").y, 9.0);
    }

    #[test]
    fn a_control_without_an_id_saves_nothing() {
        let mut memory = Memory::default();
        memory.kept::<Scroll>(1, "").y = 9.0;
        assert_eq!(memory.save(), json!({}));
    }
}
