//! The switches under `[services]` of a profile, for pages that have one. All of them together are in Services (`apps/services`).

use crate::desk::Desk;
use doma_bus::types::PendingState;

pub(super) fn is_on(setup: &doma_profile::Setup, key: &str) -> bool {
    let name = key.strip_prefix("services.").unwrap_or(key);
    setup.services.get(name).copied().unwrap_or(false)
}

/// Where a change of this setting stands that isn't active yet.
pub(super) fn pending(desk: &Desk, key: &str) -> Option<PendingState> {
    let pending = &desk.status().pending;
    Some(pending.iter().find(|p| p.difference.key == key)?.state)
}

pub(super) fn note(desk: &Desk, key: &str) -> Option<&'static str> {
    Some(match pending(desk, key)? {
        PendingState::Waiting | PendingState::Built => "Not active yet",
        PendingState::Building => "Building",
        PendingState::Failed => "Didn't work. See Your changes",
        PendingState::NeedsRestart => "Active after a restart",
        PendingState::NeedsSignIn => "Active after you sign in again",
    })
}
