//! Which numbers belong to which name, as the name servers have said it to this app.

use std::collections::HashMap;
use std::net::IpAddr;
use std::rc::Rc;

/// More numbers than any app talks to. Of those that were looked up longest ago, nobody knows the name any more.
const NUMBERS: usize = 4096;
const NAMES: usize = 1024;
/// So many names for one number, and so many that lead to one name. Servers for many sites have more, but not in one app at once.
const EACH: usize = 16;

#[derive(Default)]
pub struct Names {
    of_number: Remembered<IpAddr>,
    /// The name that another one led to, such as `cdn.example.net` in a record of `example.org`.
    behind: Remembered<Rc<str>>,
}

struct Remembered<K> {
    names: HashMap<K, (u64, Vec<Rc<str>>)>,
    count: u64,
}

impl<K> Default for Remembered<K> {
    fn default() -> Self {
        Remembered {
            names: HashMap::new(),
            count: 0,
        }
    }
}

impl<K: std::hash::Hash + Eq + Clone> Remembered<K> {
    fn put(&mut self, key: K, name: &Rc<str>, limit: usize) {
        if self.names.len() >= limit && !self.names.contains_key(&key) {
            let oldest = self.names.iter().min_by_key(|(_, (when, _))| *when);
            if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
                self.names.remove(&oldest);
            }
        }
        self.count += 1;
        let (when, names) = self.names.entry(key).or_default();
        *when = self.count;
        names.retain(|n| n != name);
        names.insert(0, name.clone());
        names.truncate(EACH);
    }

    fn get(&self, key: &K) -> &[Rc<str>] {
        self.names.get(key).map_or(&[], |(_, names)| names)
    }
}

impl Names {
    pub fn number(&mut self, name: &Rc<str>, ip: IpAddr) {
        self.of_number
            .put(doma_permissions::canonical(ip), name, NUMBERS);
    }

    pub fn leads_to(&mut self, name: &Rc<str>, other: &str) {
        if **name != *other {
            self.behind.put(other.into(), name, NAMES);
        }
    }

    /// The names that a number was looked up for, the latest first.
    pub fn of(&self, ip: IpAddr) -> &[Rc<str>] {
        self.of_number.get(&doma_permissions::canonical(ip))
    }

    /// The names whose answers led to this one.
    pub fn before(&self, name: &str) -> &[Rc<str>] {
        self.behind.get(&name.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn remembers_so_many_and_no_more() {
        let mut names = Names::default();
        let ip = |n: u32| IpAddr::from(Ipv4Addr::from(n));
        for n in 0..NUMBERS as u32 + 10 {
            names.number(&"a.example".into(), ip(n));
        }
        assert_eq!(names.of_number.names.len(), NUMBERS);
        assert!(names.of(ip(9)).is_empty());
        assert_eq!(names.of(ip(10)).len(), 1);
        for n in 0..100 {
            names.number(&format!("{n}.example").into(), ip(10));
        }
        names.number(&"95.example".into(), ip(10));
        assert_eq!(names.of(ip(10)).len(), EACH);
        assert_eq!(&*names.of(ip(10))[0], "95.example");
        assert_eq!(&*names.of(ip(10))[1], "99.example");
    }
}
