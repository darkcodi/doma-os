//! What packages 5 and 7 bring under the same names. As soon as theirs is there, it is taken instead of these, and this file goes.

use doma_key_programs::keys::Key;
use doma_vault::{Entry, Result, Stamp, Vault};

pub trait VaultLater {
    fn recovery_id(&self) -> Option<String> {
        None
    }
    fn for_recovery(&self, _bytes: &[u8]) -> Result<Vec<u8>> {
        Err(doma_vault::Error::NothingThere)
    }
}
impl VaultLater for Vault {}

pub trait EntryLater {
    fn erase(&mut self, at: Stamp);
}
impl EntryLater for Entry {
    fn erase(&mut self, at: Stamp) {
        let names: Vec<String> = self.names().map(Into::into).collect();
        for name in names {
            self.set(&name, None, at.clone());
        }
        self.forget_earlier();
        self.delete(at);
    }
}

pub trait KeyLater: Sized {
    fn from_file(_text: &str) -> Option<Self> {
        None
    }
    fn origin(&self) -> String {
        String::new()
    }
}
impl KeyLater for Key {}
