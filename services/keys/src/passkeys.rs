//! Makes a passkey and signs with it, on top of `doma_keys_firefox::passkeys`. `firefox.rs` calls it. Package 4.

use doma_keys::firefox::{FromPage, ToPage};
use doma_keys::{Asker, Core};

/// The answer to `GetPasskey` and `CreatePasskey`. May wait for the owner's click. `Enough` for the same `passkey` closes the list with
/// [`Core::close`], and then this comes back.
///
/// **Nobody has written it yet.** Without a credential, Firefox asks for a security key, as if Doma Keys weren't there.
pub fn answer(_core: &dyn Core, _by: &Asker, asked: &FromPage) -> ToPage {
    ToPage::Answer {
        number: asked.number,
        credential: None,
        refused: None,
    }
}

/// The answer to `Ready`. **Nobody has written it yet.**
pub fn ready(_core: &dyn Core, asked: &FromPage) -> ToPage {
    ToPage::Ready {
        number: asked.number,
        passkeys: false,
    }
}

/// The page doesn't wait any more.
pub fn enough(_core: &dyn Core, _by: &Asker, _asked: &FromPage) {}

/// The messenger has hung up.
pub fn gone(_core: &dyn Core, _by: &Asker) {}

/// Which passkey a row of the list stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {}

/// The passkeys for the list at this field.
pub fn at_field(_core: &dyn Core, _asked: &FromPage) -> Vec<(doma_keys::firefox::Choice, Wanted)> {
    Vec::new()
}

/// Somebody has clicked that row.
pub fn chosen(core: &dyn Core, by: &Asker, asked: &FromPage, _wanted: &Wanted) -> ToPage {
    answer(core, by, asked)
}
