//! A copy of what a service shows on the bus: its objects, their interfaces and their properties.
//!
//! What a service sends is never trusted to be there or to have the right type. Everything that is missing or odd reads as
//! nothing, so an adapter shows less instead of failing.

use std::collections::{BTreeMap, HashMap};
use zbus::{OwnedVariant, Variant};

pub(crate) type Values = HashMap<String, OwnedVariant>;
type Interfaces = BTreeMap<String, Values>;

/// The objects of one service, by path.
#[derive(Debug, Default)]
pub(crate) struct Mirror {
    objects: BTreeMap<String, Interfaces>,
}

/// One object. Reading from an object that isn't there gives nothing.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Object<'a> {
    pub path: &'a str,
    interfaces: Option<&'a Interfaces>,
}

impl Mirror {
    /// Replaces one interface of an object.
    pub fn put(&mut self, path: &str, interface: &str, values: Values) {
        let object = self.objects.entry(path.to_owned()).or_default();
        object.insert(interface.to_owned(), values);
    }

    /// Changes single properties. Returns whether there is such an interface.
    pub fn change(
        &mut self,
        path: &str,
        interface: &str,
        changed: Values,
        gone: &[String],
    ) -> bool {
        let Some(values) = self
            .objects
            .get_mut(path)
            .and_then(|object| object.get_mut(interface))
        else {
            return false;
        };
        values.extend(changed);
        for name in gone {
            values.remove(name);
        }
        true
    }

    /// Takes interfaces away, and the object with its last one. Returns whether anything went.
    pub fn remove(&mut self, path: &str, gone: impl Fn(&str) -> bool) -> bool {
        let Some(object) = self.objects.get_mut(path) else {
            return false;
        };
        let before = object.len();
        object.retain(|interface, _| !gone(interface));
        let changed = object.len() != before;
        if object.is_empty() {
            self.objects.remove(path);
        }
        changed
    }

    pub fn object<'a>(&'a self, path: &'a str) -> Object<'a> {
        Object {
            path,
            interfaces: self.objects.get(path),
        }
    }

    /// Every object with this interface, in the order of their paths.
    pub fn with<'a>(&'a self, interface: &'a str) -> impl Iterator<Item = Object<'a>> {
        self.objects
            .iter()
            .filter(move |(_, interfaces)| interfaces.contains_key(interface))
            .map(|(path, interfaces)| Object {
                path,
                interfaces: Some(interfaces),
            })
    }
}

impl<'a> Object<'a> {
    pub fn has(&self, interface: &str) -> bool {
        self.interfaces.is_some_and(|i| i.contains_key(interface))
    }

    pub fn value(&self, interface: &str, name: &str) -> Option<&'a Variant<'static>> {
        let value = self.interfaces?.get(interface)?.get(name)?;
        Some(value)
    }

    /// False if it isn't there.
    pub fn flag(&self, interface: &str, name: &str) -> bool {
        matches!(self.value(interface, name), Some(Variant::Bool(true)))
    }

    /// Any whole number that isn't negative.
    pub fn number(&self, interface: &str, name: &str) -> Option<u64> {
        whole(self.value(interface, name)?)
    }

    pub fn real(&self, interface: &str, name: &str) -> Option<f64> {
        match self.value(interface, name)? {
            Variant::F64(n) if n.is_finite() => Some(*n),
            _ => None,
        }
    }

    /// `None` for an empty text, too. Services send one where they have nothing to say.
    pub fn text(&self, interface: &str, name: &str) -> Option<&'a str> {
        match self.value(interface, name)? {
            Variant::Str(text) if !text.is_empty() => Some(text.as_str()),
            _ => None,
        }
    }

    pub fn texts(&self, interface: &str, name: &str) -> Vec<&'a str> {
        let Some(Variant::Array(array)) = self.value(interface, name) else {
            return Vec::new();
        };
        let texts = array.iter().filter_map(|value| match value {
            Variant::Str(text) => Some(text.as_str()),
            _ => None,
        });
        texts.collect()
    }

    /// The path of another object. `/` is how a service says that there is none.
    pub fn link(&self, interface: &str, name: &str) -> Option<&'a str> {
        match self.value(interface, name)? {
            Variant::ObjectPath(path) if path.as_str() != "/" => Some(path.as_str()),
            _ => None,
        }
    }

    pub fn bytes(&self, interface: &str, name: &str) -> Option<Vec<u8>> {
        bytes(self.value(interface, name)?)
    }

    /// A list of byte strings, such as paths.
    pub fn byte_list(&self, interface: &str, name: &str) -> Vec<Vec<u8>> {
        match self.value(interface, name) {
            Some(Variant::Array(list)) => list.iter().filter_map(bytes).collect(),
            _ => Vec::new(),
        }
    }
}

fn whole(value: &Variant<'_>) -> Option<u64> {
    match value {
        Variant::U8(n) => Some((*n).into()),
        Variant::U16(n) => Some((*n).into()),
        Variant::U32(n) => Some((*n).into()),
        Variant::U64(n) => Some(*n),
        Variant::I16(n) => (*n).try_into().ok(),
        Variant::I32(n) => (*n).try_into().ok(),
        Variant::I64(n) => (*n).try_into().ok(),
        _ => None,
    }
}

fn bytes(value: &Variant<'_>) -> Option<Vec<u8>> {
    let Variant::Array(array) = value else {
        return None;
    };
    array
        .iter()
        .map(|byte| match byte {
            Variant::U8(byte) => Some(*byte),
            _ => None,
        })
        .collect()
}

/// Properties for tests.
#[cfg(test)]
pub(crate) fn values<const N: usize>(values: [(&str, Variant<'static>); N]) -> Values {
    values
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.try_into_owned().unwrap()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::ObjectPath;

    fn sample() -> Mirror {
        let mut mirror = Mirror::default();
        mirror.put(
            "/a",
            "x.One",
            values([
                ("On", true.into()),
                ("Count", 7u8.into()),
                ("Below", (-1i32).into()),
                ("Name", "".into()),
                ("Next", ObjectPath::try_from("/").unwrap().into()),
                ("Raw", vec![1u8, 2].into()),
                ("NaN", f64::NAN.into()),
            ]),
        );
        mirror.put("/a", "x.Two", Values::new());
        mirror
    }

    #[test]
    fn what_is_missing_or_odd_reads_as_nothing() {
        let mirror = sample();
        let a = mirror.object("/a");
        assert!(a.flag("x.One", "On"));
        assert_eq!(a.number("x.One", "Count"), Some(7));
        assert_eq!(a.number("x.One", "Below"), None);
        assert_eq!(a.number("x.One", "On"), None);
        assert_eq!(a.text("x.One", "Name"), None);
        assert_eq!(a.link("x.One", "Next"), None);
        assert_eq!(a.bytes("x.One", "Raw"), Some(vec![1, 2]));
        assert_eq!(a.bytes("x.One", "On"), None);
        assert_eq!(a.real("x.One", "NaN"), None);
        assert!(!a.flag("x.None", "On"));
        assert!(!mirror.object("/b").flag("x.One", "On"));
    }

    #[test]
    fn an_object_goes_with_its_last_interface() {
        let mut mirror = sample();
        assert!(mirror.remove("/a", |i| i == "x.Two"));
        assert!(!mirror.remove("/a", |i| i == "x.Two"));
        assert_eq!(mirror.with("x.One").count(), 1);
        assert!(mirror.remove("/a", |_| true));
        assert_eq!(mirror.with("x.One").count(), 0);
    }

    #[test]
    fn a_change_to_something_unknown_adds_nothing() {
        let mut mirror = sample();
        assert!(!mirror.change("/b", "x.One", values([("On", true.into())]), &[]));
        assert!(!mirror.object("/b").has("x.One"));
        let gone = ["Count".to_owned()];
        assert!(mirror.change("/a", "x.One", values([("On", false.into())]), &gone));
        assert!(!mirror.object("/a").flag("x.One", "On"));
        assert_eq!(mirror.object("/a").number("x.One", "Count"), None);
    }
}
