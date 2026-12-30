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
