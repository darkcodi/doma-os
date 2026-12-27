//! Two looks for Tailscale in Settings and in the tray, until the owner has chosen one. Then this file goes, and with it
//! whatever only the other look uses.

/// `DOMA_TAILSCALE_LOOK=b` chooses the second one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TailscaleLook {
    /// A list with columns, and a sign of its own in the tray.
    #[default]
    List,
    /// Large icons as in My Network Places, and a part of the menu that the sign for the network has.
    Places,
}

impl TailscaleLook {
    pub fn chosen() -> TailscaleLook {
        match std::env::var("DOMA_TAILSCALE_LOOK").as_deref() {
            Ok("b") => TailscaleLook::Places,
            _ => TailscaleLook::List,
        }
    }
}
